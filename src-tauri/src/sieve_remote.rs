//! Aturan masuk di server: membaca dan menyimpan skrip Sieve `lettra-aturan`.
//! Skrip lain di server (misalnya `managed`) tidak pernah dibaca isinya atau diubah.
use crate::jmap::Session;
use crate::sieve::{self, Rule};
use serde::Serialize;
use serde_json::{json, Value};

pub const SIEVE_NAME: &str = "lettra-aturan";

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SieveState {
    pub rules: Vec<Rule>,
    pub editable: bool,
    pub other_active: Option<String>,
    pub raw: Option<String>,
}

async fn scripts(s: &Session) -> Result<Vec<Value>, String> {
    let r = s.call("SieveScript/get", json!({ "ids": Value::Null })).await?;
    Ok(r["list"].as_array().cloned().unwrap_or_default())
}

async fn text_of(s: &Session, blob_id: &str) -> Result<String, String> {
    let bytes = s.download(blob_id, "aturan.sieve", "application/sieve").await?;
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

fn other_active(list: &[Value]) -> Option<String> {
    list.iter()
        .find(|x| x["isActive"].as_bool() == Some(true) && x["name"].as_str() != Some(SIEVE_NAME))
        .and_then(|x| x["name"].as_str())
        .map(str::to_string)
}

fn ours(list: &[Value]) -> Option<&Value> {
    list.iter().find(|x| x["name"].as_str() == Some(SIEVE_NAME))
}

fn failed(r: &Value, key: &str) -> Option<String> {
    let m = r[key].as_object().filter(|m| !m.is_empty())?;
    let (_, e) = m.iter().next()?;
    let kind = e["type"].as_str().unwrap_or("error");
    let detail = e["description"].as_str().unwrap_or("");
    Some(if detail.is_empty() { format!("Server menolak ({kind})") } else { format!("Server menolak ({kind}): {detail}") })
}

/// Aturan Lettra di server. Skrip buatan tempat lain tidak bisa disunting dan hanya ditampilkan mentah.
pub async fn load(s: &Session) -> Result<SieveState, String> {
    let list = scripts(s).await?;
    let other_active = other_active(&list);
    let Some(script) = ours(&list) else {
        return Ok(SieveState { rules: Vec::new(), editable: true, other_active, raw: None });
    };
    let blob = script["blobId"].as_str().unwrap_or_default();
    let teks = if blob.is_empty() { String::new() } else { text_of(s, blob).await? };
    Ok(match sieve::parse_header(&teks) {
        Some(rules) => SieveState { rules, editable: true, other_active, raw: None },
        None => SieveState { rules: Vec::new(), editable: false, other_active, raw: Some(teks.chars().take(20_000).collect()) },
    })
}

/// Simpan aturan: validasi, buat skrip, minta server memeriksanya, lalu perbarui atau buat dan aktifkan.
/// `Err("OTHER_ACTIVE:<nama>")` berarti skrip lain sedang aktif dan `replace_active` belum diizinkan.
pub async fn save(s: &Session, rules: &[Rule], folders: &[String], replace_active: bool) -> Result<(), String> {
    sieve::validate_rules(rules, folders)?;
    let blob = s.upload(sieve::generate(rules).into_bytes(), "application/sieve").await?;
    let cek = s.call("SieveScript/validate", json!({ "blobId": blob })).await?;
    if cek["error"].is_object() || cek["error"].is_string() {
        let pesan = cek["error"]["description"].as_str().or_else(|| cek["error"].as_str()).unwrap_or("Skrip ditolak server");
        return Err(pesan.to_string());
    }
    let list = scripts(s).await?;
    let lain = other_active(&list);
    if let (Some(nama), false) = (&lain, replace_active) {
        return Err(format!("OTHER_ACTIVE:{nama}"));
    }
    match ours(&list) {
        Some(script) => {
            let id = script["id"].as_str().unwrap_or_default().to_string();
            let r = s.call("SieveScript/set", json!({ "update": { id.clone(): { "blobId": blob } } })).await?;
            if let Some(e) = failed(&r, "notUpdated") {
                return Err(e);
            }
            // Aktifkan kalau belum aktif (misalnya setelah skrip lain menggantikannya).
            if script["isActive"].as_bool() != Some(true) {
                let r = s.call("SieveScript/set", json!({ "onSuccessActivateScript": id })).await?;
                if let Some(e) = failed(&r, "notUpdated") {
                    return Err(e);
                }
            }
        }
        None => {
            let r = s
                .call("SieveScript/set", json!({ "create": { "s1": { "name": SIEVE_NAME, "blobId": blob } }, "onSuccessActivateScript": "#s1" }))
                .await?;
            if let Some(e) = failed(&r, "notCreated") {
                return Err(e);
            }
        }
    }
    Ok(())
}

/// Tambahkan aturan "blokir pengirim" ke aturan Lettra yang ada.
pub async fn block_sender(s: &Session, email: &str, folders: &[String], junk: Option<&str>) -> Result<(), String> {
    let state = load(s).await?;
    if !state.editable {
        return Err("Aturan di server dibuat di tempat lain. Buka Pengaturan, Aturan.".into());
    }
    let alamat = email.trim();
    if sieve::sudah_diblokir(&state.rules, alamat) {
        return Ok(());
    }
    let mut baru = state.rules;
    baru.push(sieve::block_rule(alamat, junk));
    save(s, &baru, folders, false).await
}
