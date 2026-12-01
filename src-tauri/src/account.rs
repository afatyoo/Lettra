//! Akun yang tersimpan, access token, dan koneksi ke server.
use crate::auth::{flow, token_store};
use crate::jmap::{Error, Session};
use crate::store::Store;
use crate::sync::Db;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use url::Url;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Account {
    pub email: String,
    pub server: Url,
}

pub struct Active {
    pub account: Account,
    pub db: Db,
    /// Access token tidak pernah keluar dari proses Rust.
    token: tokio::sync::Mutex<Option<(String, Instant)>>,
    /// Mencegah dua sync atau flush berjalan bersamaan.
    pub busy: tokio::sync::Mutex<()>,
}

fn account_file(dir: &Path) -> PathBuf {
    dir.join("account.json")
}

fn db_file(dir: &Path, email: &str) -> PathBuf {
    let name: String = email.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    dir.join(format!("{name}.db"))
}

fn open(dir: &Path, account: Account, token: Option<(String, Instant)>) -> Result<Arc<Active>, String> {
    let db = Mutex::new(Store::open(&db_file(dir, &account.email))?);
    Ok(Arc::new(Active { account, db, token: tokio::sync::Mutex::new(token), busy: Default::default() }))
}

fn expiry(t: &flow::Tokens) -> Instant {
    Instant::now() + Duration::from_secs(t.expires_in.unwrap_or(600).saturating_sub(60))
}

pub fn sign_in(dir: &Path, account: Account, tokens: flow::Tokens) -> Result<Arc<Active>, String> {
    let refresh = tokens.refresh_token.as_ref().ok_or("Server tidak memberi refresh token")?;
    token_store::save(&account.email, refresh)?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(account_file(dir), serde_json::to_vec(&account).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let until = expiry(&tokens);
    open(dir, account, Some((tokens.access_token, until)))
}

/// Akun yang masuk sebelumnya, tanpa menghubungi server (supaya bisa dibuka offline).
pub fn restore(dir: &Path) -> Result<Option<Arc<Active>>, String> {
    let Ok(raw) = std::fs::read(account_file(dir)) else { return Ok(None) };
    let account: Account = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
    if token_store::load(&account.email)?.is_none() {
        return Ok(None);
    }
    Ok(Some(open(dir, account, None)?))
}

pub fn sign_out(dir: &Path, email: &str) -> Result<(), String> {
    token_store::delete(email)?;
    let db = db_file(dir, email);
    for f in [account_file(dir), db.clone(), db.with_extension("db-wal"), db.with_extension("db-shm")] {
        match std::fs::remove_file(&f) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

impl Active {
    async fn token(&self, force: bool) -> Result<String, Error> {
        // Kunci dipegang selama refresh: server memutar refresh token, jadi tidak boleh paralel.
        let mut cached = self.token.lock().await;
        if let Some((t, until)) = cached.as_ref() {
            if !force && Instant::now() < *until {
                return Ok(t.clone());
            }
        }
        let refresh = token_store::load(&self.account.email)?.ok_or(Error::Unauthorized)?;
        let tokens = flow::refresh(&self.account.server, &refresh).await?;
        if let Some(next) = &tokens.refresh_token {
            token_store::save(&self.account.email, next)?;
        }
        *cached = Some((tokens.access_token.clone(), expiry(&tokens)));
        Ok(tokens.access_token)
    }

    pub async fn session(&self) -> Result<Session, Error> {
        let token = self.token(false).await?;
        match Session::connect(&self.account.server, format!("Bearer {token}")).await {
            Err(Error::Unauthorized) => {
                let token = self.token(true).await?;
                Session::connect(&self.account.server, format!("Bearer {token}")).await
            }
            other => other,
        }
    }
}
