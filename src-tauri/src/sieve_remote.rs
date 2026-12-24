//! Aturan masuk di server: membaca dan menyimpan skrip Sieve `lettra-aturan`.
//! Skrip lain di server (misalnya `managed`) tidak pernah dibaca isinya atau diubah.
use crate::jmap::Session;
use crate::sieve::{self, Rule};
use serde::Serialize;
use serde_json::{json, Value};

pub const SIEVE_NAME: &str = "lettra-aturan";

#[derive(Serialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct SieveState {
    pub rules: Vec<Rule>,
    pub editable: bool,
    pub other_active: Option<String>,
    pub raw: Option<String>,
    /// Aturannya dijalankan Lettra di komputer ini, bukan oleh server.
    pub local: bool,
    /// Skrip di server dibuat versi Lettra yang lebih lama.
    #[serde(skip)]
    pub outdated: bool,
}

/// Keadaan dari isi skrip Lettra. Skrip buatan tempat lain hanya ditampilkan mentah.
pub fn state_of(text: &str, other_active: Option<String>) -> SieveState {
    match sieve::parse_header(text) {
        Some(rules) => SieveState { outdated: text != sieve::generate_with(&rules, &rules, sieve::parse_vacation(text).as_ref()), rules, editable: true, other_active, ..Default::default() },
        None => SieveState { other_active, raw: Some(text.chars().take(20_000).collect()), ..Default::default() },
    }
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
        return Ok(SieveState { editable: true, other_active, ..Default::default() });
    };
    let blob = script["blobId"].as_str().unwrap_or_default();
    let teks = if blob.is_empty() { String::new() } else { text_of(s, blob).await? };
    let state = state_of(&teks, other_active);
    // Skrip versi lama membandingkan alamat beserta namanya, jadi blokirnya tidak pernah cocok.
    if state.outdated && script["isActive"].as_bool() == Some(true) {
        let _ = store(s, sieve::generate_with(&state.rules, &state.rules, sieve::parse_vacation(&teks).as_ref()), false).await;
    }
    Ok(state)
}

/// Simpan aturan: validasi, buat skrip, minta server memeriksanya, lalu perbarui atau buat dan aktifkan.
/// `Err("OTHER_ACTIVE:<nama>")` berarti skrip lain sedang aktif dan `replace_active` belum diizinkan.
pub async fn save(s: &Session, rules: &[Rule], folders: &[String], replace_active: bool) -> Result<(), String> {
    sieve::validate_rules(rules, folders)?;
    // Balasan cuti bisa ada di skrip yang sama bila akunnya juga dipakai lewat IMAP.
    let vacation = own(s).await?.and_then(|(_, old)| sieve::parse_vacation(&old));
    store(s, sieve::generate_with(rules, rules, vacation.as_ref()), replace_active).await
}

/// Id dan isi skrip Lettra di server, bila ada.
pub async fn own(s: &Session) -> Result<Option<(String, String)>, String> {
    let list = scripts(s).await?;
    let Some(script) = ours(&list) else { return Ok(None) };
    let text = match script["blobId"].as_str().unwrap_or_default() {
        "" => String::new(),
        blob => text_of(s, blob).await?,
    };
    Ok(Some((script["id"].as_str().unwrap_or_default().to_string(), text)))
}

/// Unggah skrip dan minta server memeriksanya. Mengembalikan blob-nya.
async fn checked(s: &Session, script: String) -> Result<String, String> {
    let blob = s.upload(script.into_bytes(), "application/sieve").await?;
    let cek = s.call("SieveScript/validate", json!({ "blobId": blob })).await?;
    if cek["error"].is_object() || cek["error"].is_string() {
        let pesan = cek["error"]["description"].as_str().or_else(|| cek["error"].as_str()).unwrap_or("Skrip ditolak server");
        return Err(pesan.to_string());
    }
    Ok(blob)
}

/// Ganti isi skrip Lettra saja. Skrip mana yang aktif tidak berubah.
pub async fn update(s: &Session, id: &str, script: String) -> Result<(), String> {
    let blob = checked(s, script).await?;
    let r = s.call("SieveScript/set", json!({ "update": { id: { "blobId": blob } } })).await?;
    failed(&r, "notUpdated").map_or(Ok(()), Err)
}

async fn store(s: &Session, script: String, replace_active: bool) -> Result<(), String> {
    let blob = checked(s, script).await?;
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
