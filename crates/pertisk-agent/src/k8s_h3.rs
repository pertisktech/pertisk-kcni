//! HTTP/3 (QUIC) transport to a pertisk-k8s-rusts apiserver, which serves the
//! API on UDP at the same address as TCP. Every request and watch is one stream
//! on a single shared QUIC connection.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use bytes::{Buf, Bytes};
use http::{Method, Request, StatusCode};
use quinn::crypto::rustls::QuicClientConfig;
use tracing::{info, warn};

type SendRequest = h3::client::SendRequest<h3_quinn::OpenStreams, Bytes>;
type Stream = h3::client::RequestStream<h3_quinn::BidiStream<Bytes>, Bytes>;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// After a failed dial, use TCP for this long before trying QUIC again.
const RETRY_AFTER: Duration = Duration::from_secs(60);

#[derive(Clone)]
struct Pooled {
    connection: quinn::Connection,
    send: SendRequest,
}

pub struct H3 {
    addr: SocketAddr,
    host: String,
    tls: Arc<QuicClientConfig>,
    pooled: tokio::sync::Mutex<Option<Pooled>>,
    retry_at: StdMutex<Option<Instant>>,
}

pub struct Response {
    pub status: StatusCode,
    stream: Stream,
}

impl Response {
    pub async fn chunk(&mut self) -> Result<Option<Bytes>> {
        Ok(self
            .stream
            .recv_data()
            .await?
            .map(|mut chunk| chunk.copy_to_bytes(chunk.remaining())))
    }

    pub async fn text(mut self) -> String {
        let mut body = Vec::new();
        while let Ok(Some(chunk)) = self.chunk().await {
            body.extend_from_slice(&chunk);
        }
        String::from_utf8_lossy(&body).into_owned()
    }
}

impl H3 {
    /// `host` must name the apiserver certificate (an IP SAN works).
    pub fn new(host: &str, port: u16, ca_pem: Option<&[u8]>) -> Result<Self> {
        let ip = host.trim_start_matches('[').trim_end_matches(']');
        let addr = SocketAddr::new(
            ip.parse().context("KUBERNETES_SERVICE_HOST is not an IP")?,
            port,
        );
        Ok(Self {
            addr,
            host: ip.to_string(),
            tls: client_tls(ca_pem)?,
            pooled: tokio::sync::Mutex::new(None),
            retry_at: StdMutex::new(None),
        })
    }

    /// `None` means QUIC is unavailable right now and nothing was sent, so the
    /// caller should use TCP.
    pub async fn request(
        &self,
        method: &Method,
        path: &str,
        token: &str,
        content_type: Option<&str>,
        body: Option<Bytes>,
    ) -> Option<Result<Response>> {
        if self
            .retry_at
            .lock()
            .expect("retry lock")
            .is_some_and(|at| Instant::now() < at)
        {
            return None;
        }
        let mut retried = false;
        let mut stream = loop {
            let head = match self.head(method, path, token, content_type) {
                Ok(head) => head,
                Err(err) => return Some(Err(err)),
            };
            let pooled = self.checkout().await?;
            let mut send = pooled.send.clone();
            match send.send_request(head).await {
                Ok(stream) => break stream,
                // The stream never opened, so nothing reached the apiserver.
                Err(err) if !retried => {
                    warn!(error = %err, "HTTP/3 connection to apiserver lost; reconnecting");
                    self.evict(&pooled.connection).await;
                    retried = true;
                }
                Err(_) => return None,
            }
        };
        Some(
            async {
                if let Some(body) = body.filter(|b| !b.is_empty()) {
                    stream.send_data(body).await?;
                }
                stream.finish().await?;
                let status = stream.recv_response().await?.status();
                Ok(Response { status, stream })
            }
            .await,
        )
    }

    fn head(
        &self,
        method: &Method,
        path: &str,
        token: &str,
        content_type: Option<&str>,
    ) -> Result<Request<()>> {
        let authority = if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.addr.port())
        } else {
            format!("{}:{}", self.host, self.addr.port())
        };
        let mut builder = Request::builder()
            .method(method.clone())
            .uri(format!("https://{authority}{path}"))
            .header("authorization", format!("Bearer {token}"))
            .header("accept", "application/json");
        if let Some(content_type) = content_type {
            builder = builder.header("content-type", content_type);
        }
        Ok(builder.body(())?)
    }

    async fn checkout(&self) -> Option<Pooled> {
        let mut slot = self.pooled.lock().await;
        if let Some(pooled) = slot.as_ref() {
            if pooled.connection.close_reason().is_none() {
                return Some(pooled.clone());
            }
        }
        *slot = None;
        match self.dial().await {
            Ok(pooled) => {
                info!(addr = %self.addr, "Kubernetes API over HTTP/3");
                *self.retry_at.lock().expect("retry lock") = None;
                *slot = Some(pooled.clone());
                Some(pooled)
            }
            Err(err) => {
                warn!(addr = %self.addr, error = %err, "HTTP/3 to apiserver unavailable; using TCP");
                *self.retry_at.lock().expect("retry lock") = Some(Instant::now() + RETRY_AFTER);
                None
            }
        }
    }

    async fn evict(&self, dead: &quinn::Connection) {
        let mut slot = self.pooled.lock().await;
        if slot
            .as_ref()
            .is_some_and(|p| p.connection.stable_id() == dead.stable_id())
        {
            *slot = None;
        }
    }

    async fn dial(&self) -> Result<Pooled> {
        let bind: SocketAddr = if self.addr.is_ipv6() {
            "[::]:0".parse()?
        } else {
            "0.0.0.0:0".parse()?
        };
        let mut endpoint = quinn::Endpoint::client(bind)?;
        let mut config = quinn::ClientConfig::new(self.tls.clone());
        config.transport_config(Arc::new(transport_config()));
        endpoint.set_default_client_config(config);
        let connection =
            tokio::time::timeout(HANDSHAKE_TIMEOUT, endpoint.connect(self.addr, &self.host)?)
                .await
                .context("QUIC handshake timed out")??;
        let (mut driver, send) =
            h3::client::new(h3_quinn::Connection::new(connection.clone())).await?;
        tokio::spawn(async move {
            let _ = futures::future::poll_fn(|cx| driver.poll_close(cx)).await;
            drop(endpoint);
        });
        Ok(Pooled { connection, send })
    }
}

fn client_tls(ca_pem: Option<&[u8]>) -> Result<Arc<QuicClientConfig>> {
    let mut roots = rustls::RootCertStore::empty();
    if let Some(ca_pem) = ca_pem {
        for cert in rustls_pemfile::certs(&mut &ca_pem[..]) {
            roots.add(cert.context("parse CA certificate")?)?;
        }
    }
    // Same provider reqwest uses here; aws-lc-rs would add a C build to the image.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"h3".to_vec()];
    Ok(Arc::new(QuicClientConfig::try_from(tls)?))
}

fn transport_config() -> quinn::TransportConfig {
    let mut transport = quinn::TransportConfig::default();
    // Server idle timeout is 45s; keep-alives keep idle watches open.
    transport.keep_alive_interval(Some(Duration::from_secs(10)));
    transport.max_idle_timeout(Some(
        Duration::from_secs(30)
            .try_into()
            .expect("30s fits IdleTimeout"),
    ));
    transport.stream_receive_window(quinn::VarInt::from_u32(8 * 1024 * 1024));
    transport.receive_window(quinn::VarInt::from_u32(32 * 1024 * 1024));
    transport.datagram_receive_buffer_size(None);
    transport
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_head_targets_the_service_host_with_bearer_auth() {
        let h3 = H3::new("10.1.1.12", 6443, None).unwrap();
        let head = h3
            .head(
                &Method::PATCH,
                "/api/v1/nodes/n1",
                "tok",
                Some("application/merge-patch+json"),
            )
            .unwrap();
        assert_eq!(
            head.uri().to_string(),
            "https://10.1.1.12:6443/api/v1/nodes/n1"
        );
        assert_eq!(head.headers()["authorization"], "Bearer tok");
        assert_eq!(
            head.headers()["content-type"],
            "application/merge-patch+json"
        );

        let v6 = H3::new("[fd00::1]", 6443, None).unwrap();
        let head = v6.head(&Method::GET, "/version", "tok", None).unwrap();
        assert_eq!(head.uri().to_string(), "https://[fd00::1]:6443/version");
    }

    #[test]
    fn hostnames_are_left_to_tcp() {
        assert!(H3::new("kubernetes.default.svc", 443, None).is_err());
    }
}
