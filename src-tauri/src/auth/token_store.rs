use keyring::{Entry, Error};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const SERVICE: &str = "id.web.afatyo.lettra";

/// Saat mengembangkan aplikasi, binary di-rebuild terus sehingga tanda tangannya
/// berubah dan macOS menanyakan izin keychain pada setiap build baru. Untuk itu
/// mode dev bisa memakai berkas biasa lewat `LETTRA_TOKEN_FILE`. Tanpa variabel itu
/// (termasuk semua build rilis) token tetap disimpan di keychain sistem.
fn store_file() -> Option<PathBuf> {
    std::env::var("LETTRA_TOKEN_FILE").ok().map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).map(PathBuf::from)
}

#[derive(Serialize, Deserialize)]
struct DevToken {
    email: String,
    token: String,
}

fn file_load(path: &PathBuf, email: &str) -> Option<String> {
    let raw = std::fs::read(path).ok()?;
    let saved: DevToken = serde_json::from_slice(&raw).ok()?;
    (saved.email == email).then_some(saved.token)
}

fn file_save(path: &PathBuf, email: &str, token: &str) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let body = serde_json::to_vec(&DevToken { email: email.to_string(), token: token.to_string() }).map_err(|e| e.to_string())?;
    std::fs::write(path, body).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn entry(email: &str) -> Result<Entry, String> {
    Entry::new(SERVICE, email).map_err(|e| e.to_string())
}

pub fn save(email: &str, refresh_token: &str) -> Result<(), String> {
    if let Some(path) = store_file() {
        return file_save(&path, email, refresh_token);
    }
    entry(email)?.set_password(refresh_token).map_err(|e| e.to_string())
}

pub fn load(email: &str) -> Result<Option<String>, String> {
    if let Some(path) = store_file() {
        if let Some(token) = file_load(&path, email) {
            return Ok(Some(token));
        }
        // Sekali saja: pindahkan token dari keychain ke berkas dev, lalu pakai berkas itu.
        let migrated = match entry(email)?.get_password() {
            Ok(v) => Some(v),
            Err(Error::NoEntry) => None,
            Err(e) => return Err(e.to_string()),
        };
        if let Some(token) = &migrated {
            file_save(&path, email, token)?;
        }
        return Ok(migrated);
    }
    match entry(email)?.get_password() {
        Ok(v) => Ok(Some(v)),
        Err(Error::NoEntry) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

pub fn delete(email: &str) -> Result<(), String> {
    if let Some(path) = store_file() {
        let _ = std::fs::remove_file(path);
        return Ok(());
    }
    match entry(email)?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "menulis ke keychain OS"]
    fn simpan_baca_hapus() {
        let email = "uji-keychain@lettra.test";
        save(email, "nilai-uji").unwrap();
        assert_eq!(load(email).unwrap().as_deref(), Some("nilai-uji"));
        delete(email).unwrap();
        assert_eq!(load(email).unwrap(), None);
    }
}
