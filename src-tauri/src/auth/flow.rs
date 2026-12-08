use super::pkce;
use crate::jmap::Error;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use url::Url;

#[derive(serde::Deserialize)]
struct Metadata {
    authorization_endpoint: String,
    token_endpoint: String,
    #[serde(default)]
    scopes_supported: Vec<String>,
}

#[derive(serde::Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: Option<u64>,
}

pub async fn login(
    server: &Url,
    email: &str,
    open: impl FnOnce(&str) -> Result<(), String>,
) -> Result<Tokens, String> {
    let http = http()?;
    let meta = metadata(&http, server).await?;

    // Token hanya boleh dikirim lewat HTTPS, atau ke server development di loopback.
    let authorize = crate::discovery::resolve_advertised(server, &meta.authorization_endpoint)?;
    let token = crate::discovery::resolve_advertised(server, &meta.token_endpoint)?;

    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let verifier = pkce::random_token();
    let state = pkce::random_token();
    let url = pkce::authorize_url(authorize.as_str(), &redirect, &state, &pkce::challenge(&verifier), email, &pkce::scope_for(&meta.scopes_supported))?;
    open(url.as_str())?;

    let code = tokio::time::timeout(Duration::from_secs(300), wait_code(&listener, &state))
        .await
        .map_err(|_| "Login kelamaan, coba lagi".to_string())??;

    http.post(token)
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", pkce::CLIENT_ID),
            ("code", code.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Gagal menukar kode login: {e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())
}

async fn metadata(http: &reqwest::Client, server: &Url) -> Result<Metadata, Error> {
    let url = server.join("/.well-known/oauth-authorization-server").map_err(|e| Error::Rejected(e.to_string()))?;
    let r = http.get(url).send().await.map_err(|e| Error::Offline(e.without_url().to_string()))?;
    if !r.status().is_success() {
        return Err(Error::Offline(format!("HTTP {}", r.status())));
    }
    r.json().await.map_err(|e| Error::Offline(e.without_url().to_string()))
}

pub async fn refresh(server: &Url, refresh_token: &str) -> Result<Tokens, Error> {
    let http = http()?;
    let meta = metadata(&http, server).await?;
    let token = crate::discovery::resolve_advertised(server, &meta.token_endpoint)?;
    let r = http
        .post(token)
        .form(&[("grant_type", "refresh_token"), ("client_id", pkce::CLIENT_ID), ("refresh_token", refresh_token)])
        .send()
        .await
        .map_err(|e| Error::Offline(e.without_url().to_string()))?;
    match r.status().as_u16() {
        200 => r.json().await.map_err(|e| Error::Offline(e.without_url().to_string())),
        400 | 401 | 403 => Err(Error::Unauthorized),
        s => Err(Error::Offline(format!("HTTP {s}"))),
    }
}

fn http() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())
}

async fn wait_code(listener: &TcpListener, state: &str) -> Result<String, String> {
    loop {
        let (mut stream, _) = listener.accept().await.map_err(|e| e.to_string())?;
        let mut line = String::new();
        // Koneksi yang diam (prakoneksi browser) atau putus tidak boleh menahan login.
        let read = async {
            let mut reader = BufReader::new((&mut stream).take(8192));
            reader.read_line(&mut line).await
        };
        if !matches!(tokio::time::timeout(Duration::from_secs(2), read).await, Ok(Ok(_))) {
            continue;
        }
        let result = pkce::parse_callback(&line, state);
        let body = if result.is_ok() { crate::lang::tr("Login berhasil. Kembali ke Lettra.", "Signed in. Go back to Lettra.") } else { crate::lang::tr("Permintaan ditolak.", "Request refused.") };
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(reply.as_bytes()).await;
        // Permintaan asing atau state salah diabaikan, tetap menunggu.
        if let Ok(code) = result {
            return Ok(code);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpStream;

    #[tokio::test]
    async fn koneksi_diam_tidak_menahan_callback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _idle = TcpStream::connect(addr).await.unwrap();
        let mut real = TcpStream::connect(addr).await.unwrap();
        real.write_all(b"GET /callback?code=abc&state=st HTTP/1.1\r\n\r\n").await.unwrap();
        let code = tokio::time::timeout(Duration::from_secs(8), wait_code(&listener, "st")).await;
        assert_eq!(code.expect("tertahan koneksi diam").unwrap(), "abc");
    }
}
