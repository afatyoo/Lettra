//! Perintah server untuk folder, pengosongan, dan balasan otomatis, lepas dari state Tauri
//! supaya bisa diuji langsung ke server.
use crate::jmap::{self, Session};
use crate::{bulk, folders, vacation, vacation::Vacation};
use serde_json::{json, Value};

/// Kumpulkan id email yang cocok dengan filter, halaman demi halaman.
pub async fn folder_ids(s: &Session, filter: Value) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    loop {
        let r = s
            .call("Email/query", json!({ "filter": filter, "position": out.len(), "limit": bulk::CHUNK }))
            .await
            .map_err(|e| e.to_string())?;
        let page: Vec<String> = r["ids"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
        let got = page.len();
        out.extend(page);
        if got < bulk::CHUNK {
            break;
        }
    }
    Ok(out)
}

/// Tandai semua email belum dibaca di satu folder, kecuali `skip`. Mengembalikan jumlah yang diterima server.
pub async fn mark_folder_read(s: &Session, mailbox: &str, skip: &std::collections::HashSet<String>) -> Result<u32, String> {
    let filter = json!({ "operator": "AND", "conditions": [{ "inMailbox": mailbox }, { "notKeyword": "$seen" }] });
    let mut ids = folder_ids(s, filter).await?;
    ids.retain(|id| !skip.contains(id));
    let mut total = 0u32;
    for chunk in bulk::chunk_ids(&ids, bulk::CHUNK) {
        let mut update = serde_json::Map::new();
        for id in &chunk {
            update.insert(id.clone(), json!({ "keywords/$seen": true }));
        }
        let r = s.call("Email/set", json!({ "update": update })).await.map_err(|e| e.to_string())?;
        total += r["updated"].as_object().map(|m| m.len()).unwrap_or(0) as u32;
    }
    Ok(total)
}

/// Hapus permanen semua email di satu folder. Pemanggil yang memastikan foldernya Sampah atau Junk.
pub async fn empty_folder(s: &Session, mailbox: &str) -> Result<u32, String> {
    let ids = folder_ids(s, json!({ "inMailbox": mailbox })).await?;
    let mut total = 0u32;
    for chunk in bulk::chunk_ids(&ids, bulk::CHUNK) {
        let r = s.call("Email/set", json!({ "destroy": chunk })).await.map_err(|e| e.to_string())?;
        total += r["destroyed"].as_array().map(|a| a.len()).unwrap_or(0) as u32;
    }
    Ok(total)
}

pub async fn folder_create(s: &Session, name: &str) -> Result<String, String> {
    let name = folders::validate_folder_name(name)?;
    let r = s.call("Mailbox/set", json!({ "create": { "f": { "name": name } } })).await?;
    if let Some(err) = r["notCreated"].get("f") {
        let detail = err["description"].as_str().unwrap_or_default();
        return Err(if detail.is_empty() { "Server menolak membuat folder".to_string() } else { detail.to_string() });
    }
    jmap::created_id(&r, "f").ok_or_else(|| "Server tidak mengembalikan folder baru".to_string())
}

pub async fn folder_rename(s: &Session, id: &str, name: &str) -> Result<(), String> {
    let name = folders::validate_folder_name(name)?;
    let r = s.call("Mailbox/set", json!({ "update": { id: { "name": name } } })).await?;
    if !r["notUpdated"].as_object().map(|m| m.is_empty()).unwrap_or(true) {
        return Err("Server menolak perubahan nama folder".into());
    }
    Ok(())
}

pub async fn folder_delete(s: &Session, id: &str) -> Result<(), String> {
    let r = s.call("Mailbox/set", json!({ "destroy": [id] })).await?;
    if let Some(err) = r["notDestroyed"].get(id) {
        let kind = err["type"].as_str().unwrap_or_default();
        return Err(if kind == "mailboxHasEmail" {
            "Folder masih berisi email. Pindahkan atau hapus emailnya dulu.".into()
        } else {
            "Server menolak menghapus folder".to_string()
        });
    }
    Ok(())
}

fn vacation_account(s: &Session) -> String {
    s.account_for(jmap::VACATION).unwrap_or(&s.account_id).to_string()
}

pub async fn vacation_get(s: &Session) -> Result<Vacation, String> {
    if !s.supports(jmap::VACATION) {
        return Err("Server tidak mendukung balasan otomatis.".into());
    }
    let r = s.call("VacationResponse/get", json!({ "accountId": vacation_account(s) })).await?;
    Ok(vacation::parse_vacation(&r))
}

pub async fn vacation_set(s: &Session, v: &Vacation) -> Result<(), String> {
    if !s.supports(jmap::VACATION) {
        return Err("Server tidak mendukung balasan otomatis.".into());
    }
    vacation::validate(v)?;
    let r = s
        .call("VacationResponse/set", json!({ "accountId": vacation_account(s), "update": { "singleton": vacation::build_update(v) } }))
        .await?;
    if !r["notUpdated"].as_object().map(|m| m.is_empty()).unwrap_or(true) {
        let detail = r["notUpdated"]["singleton"]["description"].as_str().unwrap_or("");
        return Err(if detail.is_empty() { "Server menolak balasan otomatis".to_string() } else { detail.to_string() });
    }
    Ok(())
}

/// Berhenti berlangganan sekali klik lewat POST List-Unsubscribe=One-Click.
pub async fn unsubscribe(url: &str, one_click: bool) -> Result<(), String> {
    let parsed = url::Url::parse(url).map_err(|_| "Alamat berhenti berlangganan tidak valid")?;
    match parsed.scheme() {
        "https" => {
            if !one_click {
                return Err("Tautan ini harus dibuka di browser".into());
            }
            // Alamat berasal dari header email dan dikendalikan pengirim: tolak yang mengarah ke
            // jaringan lokal, lalu sematkan koneksi ke alamat yang sudah diperiksa.
            let host = crate::safe_url::check_unsubscribe_url(&parsed)?;
            let addrs = crate::safe_url::resolve_public(&host).await?;
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(10))
                .resolve_to_addrs(&host, &addrs)
                .build()
                .map_err(|e| e.to_string())?;
            let r = client
                .post(parsed.as_str())
                .header("content-type", "application/x-www-form-urlencoded")
                .body("List-Unsubscribe=One-Click")
                .send()
                .await
                .map_err(|e| e.to_string())?;
            if r.status().is_success() {
                Ok(())
            } else {
                Err(format!("Server menjawab HTTP {}", r.status()))
            }
        }
        "mailto" => Err("Tautan berhenti berlangganan lewat email".into()),
        _ => Err("Jenis tautan ini tidak didukung".into()),
    }
}
