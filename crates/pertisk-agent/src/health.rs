use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{Context, Result};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tracing::{error, info};

pub fn spawn(addr: String, ready: Arc<AtomicBool>) {
    tokio::spawn(async move {
        if let Err(err) = serve(addr, ready).await {
            error!(error = %err, "health server exited");
        }
    });
}

async fn serve(addr: String, ready: Arc<AtomicBool>) -> Result<()> {
    let listener = TcpListener::bind(&addr)
        .await
        .with_context(|| format!("bind health {addr}"))?;
    info!(%addr, "health listening");
    loop {
        let (mut stream, _) = listener.accept().await?;
        let ready = Arc::clone(&ready);
        tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req.split_whitespace().nth(1).unwrap_or("/");
            let (status, body) = match path {
                "/healthz" | "/health" => ("200 OK", "ok\n"),
                "/readyz" | "/ready" => {
                    if ready.load(Ordering::Relaxed) {
                        ("200 OK", "ok\n")
                    } else {
                        ("503 Service Unavailable", "not ready\n")
                    }
                }
                _ => ("404 Not Found", "not found\n"),
            };
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        });
    }
}
