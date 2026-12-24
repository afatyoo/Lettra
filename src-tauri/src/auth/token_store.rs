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

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct DevToken {
    email: String,
    token: String,
}

/// Berkas dev berisi daftar `{email, token}`. Versi lama berisi satu objek saja; tetap terbaca.
#[derive(Deserialize)]
#[serde(untagged)]
enum DevFile {
    List(Vec<DevToken>),
    Single(DevToken),
}

fn parse_dev(raw: &[u8]) -> Vec<DevToken> {
    match serde_json::from_slice::<DevFile>(raw) {
        Ok(DevFile::List(l)) => l,
        Ok(DevFile::Single(t)) => vec![t],
        Err(_) => Vec::new(),
    }
}

fn upsert(mut list: Vec<DevToken>, email: &str, token: &str) -> Vec<DevToken> {
    list.retain(|t| t.email != email);
    list.push(DevToken { email: email.to_string(), token: token.to_string() });
    list
}

fn read_dev(path: &PathBuf) -> Vec<DevToken> {
    std::fs::read(path).map(|raw| parse_dev(&raw)).unwrap_or_default()
}

fn write_dev(path: &PathBuf, list: &[DevToken]) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let body = serde_json::to_vec(list).map_err(|e| e.to_string())?;
    std::fs::write(path, body).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn file_load(path: &PathBuf, email: &str) -> Option<String> {
    read_dev(path).into_iter().find(|t| t.email == email).map(|t| t.token)
}

fn file_save(path: &PathBuf, email: &str, token: &str) -> Result<(), String> {
    write_dev(path, &upsert(read_dev(path), email, token))
}

fn file_delete(path: &PathBuf, email: &str) -> Result<(), String> {
    let mut list = read_dev(path);
    list.retain(|t| t.email != email);
    if list.is_empty() {
        let _ = std::fs::remove_file(path);
        Ok(())
    } else {
        write_dev(path, &list)
    }
}

/// Pesan yang bisa ditindaklanjuti. Di Linux tempat simpannya program terpisah yang bisa saja tidak terpasang.
fn explain(e: Error) -> String {
    if cfg!(target_os = "linux") && matches!(e, Error::NoStorageAccess(_) | Error::PlatformFailure(_) | Error::NoDefaultStore) {
        return "Lettra tidak bisa membuka penyimpanan kata sandi sistem. Pasang dan buka kunci GNOME Keyring atau KWallet, lalu coba lagi.".into();
    }
    e.to_string()
}

fn entry(email: &str) -> Result<Entry, String> {
    Entry::new(SERVICE, email).map_err(explain)
}

pub fn save(email: &str, refresh_token: &str) -> Result<(), String> {
    if let Some(path) = store_file() {
        return file_save(&path, email, refresh_token);
    }
    entry(email)?.set_password(refresh_token).map_err(explain)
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
            Err(e) => return Err(explain(e)),
        };
        if let Some(token) = &migrated {
            file_save(&path, email, token)?;
        }
        return Ok(migrated);
    }
    match entry(email)?.get_password() {
        Ok(v) => Ok(Some(v)),
        Err(Error::NoEntry) => Ok(None),
        Err(e) => Err(explain(e)),
    }
}

pub fn delete(email: &str) -> Result<(), String> {
    if let Some(path) = store_file() {
        return file_delete(&path, email);
    }
    match entry(email)?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(e) => Err(explain(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn berkas_dev_format_lama_satu_entri_tetap_terbaca() {
        let l = parse_dev(br#"{"email":"a@x.test","token":"t1"}"#);
        assert_eq!(l, vec![DevToken { email: "a@x.test".into(), token: "t1".into() }]);
    }

    #[test]
    fn berkas_dev_format_daftar_dan_isi_rusak() {
        let l = parse_dev(br#"[{"email":"a@x.test","token":"t1"},{"email":"b@x.test","token":"t2"}]"#);
        assert_eq!(l.len(), 2);
        assert!(parse_dev(b"bukan json").is_empty());
    }

    #[test]
    fn berkas_dev_simpan_baca_hapus_per_akun() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("token.json");
        std::fs::write(&p, br#"{"email":"a@x.test","token":"lama"}"#).unwrap();
        file_save(&p, "b@x.test", "t2").unwrap();
        file_save(&p, "a@x.test", "t1").unwrap();
        assert_eq!(file_load(&p, "a@x.test").as_deref(), Some("t1"));
        assert_eq!(file_load(&p, "b@x.test").as_deref(), Some("t2"));
        file_delete(&p, "a@x.test").unwrap();
        assert_eq!(file_load(&p, "a@x.test"), None);
        assert_eq!(file_load(&p, "b@x.test").as_deref(), Some("t2"));
        file_delete(&p, "b@x.test").unwrap();
        assert!(!p.exists());
    }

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
