//! Perintah untuk layar Pengaturan, jendela tulis, dan tampilan baca.
use super::ring::{self, KeyInfo, Method};
use super::{pgp, seal, wkd};
use crate::commands::{self, AppState};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;

const MAX_FILE: usize = 5 * 1024 * 1024;

/// Draft email terenkripsi disimpan di jendela aplikasi dalam keadaan disegel.
#[tauri::command(async)]
pub fn draft_seal(text: String) -> Result<String, String> {
    ring::global()?.seal_text("draft", &text)
}

#[tauri::command(async)]
pub fn draft_open(sealed: String) -> Result<String, String> {
    ring::global()?.open_text("draft", &sealed)
}

#[tauri::command(async)]
pub fn crypt_keys() -> Result<Vec<KeyInfo>, String> {
    ring::global()?.list()
}

#[tauri::command(async)]
pub fn crypt_generate(name: String, email: String, post_quantum: bool) -> Result<KeyInfo, String> {
    let list = crate::ops::parse_addresses(&email)?;
    let [one] = list.as_slice() else { return Err("Alamat email tidak valid".into()) };
    let address = one["email"].as_str().unwrap_or_default().to_ascii_lowercase();
    ring::global()?.add_pgp_secret(&pgp::generate(&name, &address, post_quantum)?)
}

#[tauri::command(async)]
pub fn crypt_import(data_base64: String, password: String) -> Result<Vec<KeyInfo>, String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let data = zeroize::Zeroizing::new(STANDARD.decode(data_base64).map_err(|_| "Berkas ini tidak berisi kunci atau sertifikat yang dikenal")?);
    if data.len() > MAX_FILE {
        return Err("Berkas ini terlalu besar untuk sebuah kunci".into());
    }
    ring::global()?.import(&data, &password)
}

#[tauri::command(async)]
pub fn crypt_delete(id: String) -> Result<(), String> {
    ring::global()?.remove(&id)
}

/// Simpan ke folder Unduhan: bagian publik, atau cadangan lengkap kalau `password` diisi.
#[tauri::command(async)]
pub fn crypt_export(app: AppHandle, id: String, password: Option<String>) -> Result<String, String> {
    let r = ring::global()?;
    let info = r.one(&id)?;
    let (ext, data) = match &password {
        Some(p) => r.export_secret(&id, p)?,
        None => r.export_public(&id)?,
    };
    let who = info.emails.first().cloned().unwrap_or(info.name);
    let part = match (password.is_some(), crate::lang::is_english()) {
        (true, true) => "private",
        (true, false) => "pribadi",
        (false, true) => "public",
        (false, false) => "publik",
    };
    let dir = app.path().download_dir().map_err(|e| e.to_string())?;
    let path = commands::unique_download_path(&dir, &commands::safe_name(&format!("{who} {part}.{ext}")));
    std::fs::write(&path, &data).map_err(|e| e.to_string())?;
    let _ = app.opener().reveal_item_in_dir(&path);
    Ok(path.display().to_string())
}

/// Simpan kunci pengirim yang ikut di email. `id` harus kunci yang tadi dilihat pengguna.
#[tauri::command]
pub async fn crypt_save_sender(state: State<'_, AppState>, account: Option<String>, email_id: String, id: String) -> Result<KeyInfo, String> {
    let a = commands::owner(&state, account)?;
    let raw = commands::sealed_source(&a, &email_id).await?;
    super::open::save_offer(&raw, &commands::sender_of(&a, &email_id)?, ring::global()?, &id)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    method: Method,
    /// Ada kunci sendiri untuk alamat pengirim.
    can_sign: bool,
    can_encrypt: bool,
    /// Penerima yang belum punya kunci.
    missing: Vec<String>,
    /// Semua kunci yang dipakai, termasuk milik pengirim, memakai post-quantum.
    post_quantum: bool,
}

/// Apa yang bisa dipakai untuk email ini, per cara. Alamat yang belum selesai diketik dilewati.
#[tauri::command(async)]
pub fn crypt_check(state: State<'_, AppState>, account: Option<String>, identity_id: Option<String>, to: String) -> Result<Vec<Choice>, String> {
    let from = commands::sender_address(&*commands::owner(&state, account)?, identity_id.as_deref());
    let whole: Vec<&str> = to.split([',', ';']).filter(|p| crate::ops::parse_addresses(p).is_ok_and(|l| !l.is_empty())).collect();
    let r = ring::global()?;
    [Method::Pgp, Method::Smime]
        .into_iter()
        .map(|method| Ok(Choice { method, post_quantum: method == Method::Pgp && seal::post_quantum(r, &whole.join(","), &from)?, can_sign: r.can_sign(method, &from)?, can_encrypt: r.can_encrypt_self(method, &from)?, missing: seal::missing(r, method, &whole.join(","))? }))
        .collect()
}

/// Hasil mencari kunci satu penerima di domainnya.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Lookup {
    email: String,
    key: Option<KeyInfo>,
    /// Pernah ada kunci lain untuk alamat ini, jadi pemiliknya mengganti kunci atau ada yang tidak beres.
    changed: bool,
    /// Domainnya tidak bisa ditanya. `None` berarti sudah ditanya.
    problem: Option<String>,
}

const LOOKUP_MAX: usize = 20;
const LOOKUP_OFF: &str = "Pencarian kunci di domain penerima belum dinyalakan";

/// Tanya domain tiap penerima. Tidak ada yang disimpan sampai pengguna memilihnya.
#[tauri::command]
pub async fn crypt_lookup(state: State<'_, AppState>, account: Option<String>, emails: Vec<String>) -> Result<Vec<Lookup>, String> {
    use futures_util::StreamExt;
    if !commands::setting_on(&*commands::owner(&state, account)?, "keyLookup", false) {
        return Err(LOOKUP_OFF.into());
    }
    let r = ring::global()?;
    futures_util::stream::iter(emails.into_iter().take(LOOKUP_MAX))
        .map(|email| async move {
            let email = email.trim().to_ascii_lowercase();
            let (key, problem) = match wkd::lookup(&email).await {
                Ok(k) => (k.map(|k| ring::pgp_info(&k, false, chrono::Utc::now())), None),
                Err(e) => (None, Some(e)),
            };
            let changed = match &key {
                Some(k) => r.had_other(&email, &k.id)?,
                None => false,
            };
            Ok(Lookup { email, key, changed, problem })
        })
        .buffered(4)
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect()
}

/// Simpan kunci yang tadi ditemukan. `id` harus sidik jari yang dilihat pengguna.
#[tauri::command(async)]
pub fn crypt_lookup_save(email: String, id: String) -> Result<KeyInfo, String> {
    ring::global()?.add_found(wkd::shown(&email, &id).ok_or("Kunci tidak ditemukan")?)
}
