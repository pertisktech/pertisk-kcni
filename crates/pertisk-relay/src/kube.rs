use anyhow::{Context, Result};
use serde_json::Value;

const TOKEN_PATH: &str = "/var/run/secrets/kubernetes.io/serviceaccount/token";
const CA_PATH: &str = "/var/run/secrets/kubernetes.io/serviceaccount/ca.crt";

/// Minimal in-cluster API client. The token is re-read on every request so
/// projected ServiceAccount token rotation is picked up.
#[derive(Clone)]
pub struct Kube {
    http: reqwest::Client,
    base: String,
}

impl Kube {
    pub fn in_cluster() -> Result<Self> {
        let host = std::env::var("KUBERNETES_SERVICE_HOST")
            .context("KUBERNETES_SERVICE_HOST is not set; the relay runs in-cluster")?;
        let port = std::env::var("KUBERNETES_SERVICE_PORT").unwrap_or_else(|_| "443".into());
        let host = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host
        };
        let mut builder = reqwest::Client::builder()
            .use_rustls_tls()
            .timeout(std::time::Duration::from_secs(30));
        if let Ok(ca) = std::fs::read(CA_PATH) {
            builder = builder.add_root_certificate(reqwest::Certificate::from_pem(&ca)?);
        }
        Ok(Self {
            http: builder.build()?,
            base: format!("https://{host}:{port}"),
        })
    }

    pub fn token() -> Result<String> {
        Ok(std::fs::read_to_string(TOKEN_PATH)
            .context("read ServiceAccount token")?
            .trim()
            .to_string())
    }

    pub async fn get_optional(&self, path: &str) -> Result<Option<Value>> {
        let resp = self
            .http
            .get(format!("{}{path}", self.base))
            .bearer_auth(Self::token()?)
            .send()
            .await
            .with_context(|| format!("GET {path}"))?;
        let status = resp.status();
        if status.as_u16() == 404 {
            return Ok(None);
        }
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            anyhow::bail!("GET {path} failed: {status} {body}");
        }
        Ok(Some(serde_json::from_str(&body)?))
    }

    pub async fn get(&self, path: &str) -> Result<Value> {
        self.get_optional(path)
            .await?
            .ok_or_else(|| anyhow::anyhow!("GET {path} failed: 404"))
    }

    pub async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let resp = self
            .http
            .post(format!("{}{path}", self.base))
            .bearer_auth(Self::token()?)
            .json(body)
            .send()
            .await
            .with_context(|| format!("POST {path}"))?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            anyhow::bail!("POST {path} failed: {status} {text}");
        }
        Ok(serde_json::from_str(&text)?)
    }
}
