//! Identitas pengirim dari server (`Identity/get`), disimpan di `meta`.

use crate::jmap::{Error, Session};
use crate::store::Store;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Mutex;

type Db = Mutex<Store>;
const KEY: &str = "identities";
const MAX_NAME: usize = 100;
const MAX_SIGNATURE: usize = 1000;

fn db(store: &Db) -> std::sync::MutexGuard<'_, Store> {
    store.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    pub id: String,
    pub name: String,
    pub email: String,
    pub reply_to: String,
    pub text_signature: String,
}

pub fn parse_identity(v: &Value) -> Identity {
    Identity {
        id: v["id"].as_str().unwrap_or_default().to_string(),
        name: v["name"].as_str().unwrap_or_default().to_string(),
        email: v["email"].as_str().unwrap_or_default().to_string(),
        reply_to: v["replyTo"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|r| r["email"].as_str())
            .unwrap_or_default()
            .to_string(),
        text_signature: v["textSignature"].as_str().unwrap_or_default().to_string(),
    }
}

/// Nama dan tanda tangan identitas diperiksa sebelum dikirim.
pub fn validate_identity_update(name: &str, text_signature: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("Nama pengirim harus diisi".into());
    }
    if name.trim().chars().count() > MAX_NAME {
        return Err(format!("Nama paling banyak {MAX_NAME} karakter"));
    }
    if text_signature.chars().count() > MAX_SIGNATURE {
        return Err(format!("Tanda tangan paling banyak {MAX_SIGNATURE} karakter"));
    }
    Ok(())
}

/// Daftar identitas yang tersimpan di cache.
pub fn cached(store: &Db) -> Vec<Identity> {
    db(store)
        .meta(KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<Vec<Identity>>(&raw).ok())
        .unwrap_or_default()
}

/// Sinkronkan identitas pengirim dari server.
pub async fn sync(s: &Session, store: &Db) -> Result<(), Error> {
    let r = s.call("Identity/get", json!({})).await?;
    let list: Vec<Identity> = r["list"].as_array().into_iter().flatten().map(parse_identity).collect();
    let raw = serde_json::to_string(&list).map_err(|e| Error::Rejected(e.to_string()))?;
    db(store).set_meta(KEY, &raw).map_err(Error::Rejected)?;
    Ok(())
}

/// Perbarui nama dan tanda tangan satu identitas di server.
pub async fn update(s: &Session, store: &Db, id: &str, name: &str, text_signature: &str) -> Result<Identity, Error> {
    validate_identity_update(name, text_signature).map_err(Error::Rejected)?;
    let patch = json!({ "name": name.trim(), "textSignature": text_signature });
    let r = s
        .call("Identity/set", json!({ "update": { id: patch } }))
        .await?;
    if !r["notUpdated"].as_object().map(|m| m.is_empty()).unwrap_or(true) {
        let detail = r["notUpdated"][id]["description"].as_str().unwrap_or("Server menolak perubahan identitas");
        return Err(Error::Rejected(detail.to_string()));
    }
    sync(s, store).await?;
    cached(store).into_iter().find(|i| i.id == id).ok_or_else(|| Error::Rejected("Identitas tidak ditemukan".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_identitas_lengkap() {
        let v = json!({ "id": "i1", "name": "Budi", "email": "budi@contoh.test", "replyTo": [{ "email": "balas@contoh.test" }], "textSignature": "Salam" });
        let i = parse_identity(&v);
        assert_eq!(i.id, "i1");
        assert_eq!(i.name, "Budi");
        assert_eq!(i.email, "budi@contoh.test");
        assert_eq!(i.reply_to, "balas@contoh.test");
        assert_eq!(i.text_signature, "Salam");
    }

    #[test]
    fn parse_identitas_dengan_kolom_null() {
        let v = json!({ "id": "i1", "name": null, "email": "budi@contoh.test", "replyTo": null, "textSignature": null });
        let i = parse_identity(&v);
        assert!(i.name.is_empty());
        assert!(i.reply_to.is_empty());
        assert!(i.text_signature.is_empty());
    }

    #[test]
    fn validasi_perubahan_identitas() {
        assert!(validate_identity_update("Budi", "Salam").is_ok());
        assert!(validate_identity_update("", "Salam").is_err());
        assert!(validate_identity_update("   ", "Salam").is_err());
        assert!(validate_identity_update(&"x".repeat(101), "Salam").is_err());
        assert!(validate_identity_update("Budi", &"x".repeat(1001)).is_err());
    }
}
