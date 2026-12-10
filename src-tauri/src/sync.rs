//! Menyamakan store dengan server.
use crate::jmap::{Error, Session};
use crate::store::{Attachment, Body, Email, Mailbox, Store};
use serde_json::{json, Value};
use std::sync::Mutex;

pub type Db = Mutex<Store>;
const PAGE: usize = 100;
pub const EMAIL_STATE: &str = "emailState";
const STATE: &str = EMAIL_STATE;

fn db(d: &Db) -> std::sync::MutexGuard<'_, Store> {
    d.lock().unwrap_or_else(|p| p.into_inner())
}

fn props() -> Value {
    json!(["id", "threadId", "mailboxIds", "keywords", "from", "to", "cc", "replyTo", "subject", "preview", "receivedAt", "hasAttachment", "size"])
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn addresses(v: &Value) -> String {
    v.as_array().into_iter().flatten().map(|a| {
        let email = text(&a["email"]);
        match a["name"].as_str().filter(|n| !n.is_empty()) {
            // Koma di nama dibuang supaya daftar alamat tetap bisa dipisah.
            Some(n) => format!("{} <{email}>", n.replace([',', '<', '>'], " ")),
            None => email,
        }
    }).collect::<Vec<_>>().join(", ")
}

pub fn parse_email(v: &Value) -> Email {
    let from = &v["from"][0];
    let from_email = text(&from["email"]);
    Email {
        id: text(&v["id"]),
        thread_id: text(&v["threadId"]),
        from_name: from["name"].as_str().filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| from_email.clone()),
        from_email,
        to: addresses(&v["to"]),
        cc: addresses(&v["cc"]),
        reply_to: addresses(&v["replyTo"]),
        subject: text(&v["subject"]),
        preview: text(&v["preview"]),
        received_at: text(&v["receivedAt"]),
        unread: v["keywords"]["$seen"] != json!(true),
        flagged: v["keywords"]["$flagged"] == json!(true),
        has_attachment: v["hasAttachment"] == json!(true),
        size: v["size"].as_u64().unwrap_or(0),
        mailbox_ids: v["mailboxIds"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default(),
        keywords: v["keywords"].as_object().map(|o| o.iter().filter(|(_, on)| **on == json!(true)).map(|(k, _)| k.clone()).collect()).unwrap_or_default(),
    }
}

pub fn parse_mailbox(m: &Value) -> Mailbox {
    Mailbox {
        id: text(&m["id"]),
        name: text(&m["name"]),
        role: m["role"].as_str().map(str::to_string),
        unread: m["unreadEmails"].as_u64().unwrap_or(0),
        total: m["totalEmails"].as_u64().unwrap_or(0),
        sort: m["sortOrder"].as_u64().unwrap_or(0),
        ..Default::default()
    }
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

async fn get_emails(s: &Session, list: &[String]) -> Result<Vec<Email>, Error> {
    let mut out = Vec::new();
    for chunk in list.chunks(PAGE) {
        let r = s.call("Email/get", json!({ "ids": chunk, "properties": props() })).await?;
        out.extend(r["list"].as_array().into_iter().flatten().map(parse_email));
    }
    Ok(out)
}

/// Seluruh percakapan, termasuk email yang ada di folder lain (mis. balasan kita di Terkirim).
pub async fn thread(s: Option<&Session>, store: &Db, thread_id: &str) -> Result<Vec<Email>, Error> {
    let cached = db(store).emails_in_thread(thread_id)?;
    let Some(s) = s else { return Ok(cached) };
    // Sync sudah menarik semua email baru dari semua folder, jadi percakapan yang
    // sudah punya lebih dari satu email tidak perlu ditanyakan lagi ke server.
    if cached.len() > 1 {
        return Ok(cached);
    }
    let r = s.call("Email/query", json!({ "filter": { "threadId": thread_id }, "limit": 100 })).await?;
    let ids: Vec<String> = r["ids"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
    if ids.is_empty() {
        return Ok(cached);
    }
    let emails = get_emails(s, &ids).await?;
    db(store).upsert_emails(&emails)?;
    Ok(db(store).emails_in_thread(thread_id)?)
}

pub async fn mailboxes(s: &Session, store: &Db) -> Result<(), Error> {
    let mut r = s.call("Mailbox/get", json!({})).await?;
    if !r["list"].as_array().into_iter().flatten().any(|m| m["role"] == json!("archive")) {
        // Gagal membuat (misalnya nama sudah dipakai) tidak menghentikan sync.
        s.call("Mailbox/set", json!({ "create": { "a": { "name": "Archive", "role": "archive" } } })).await?;
        r = s.call("Mailbox/get", json!({})).await?;
    }
    let list: Vec<Mailbox> = r["list"].as_array().into_iter().flatten().map(parse_mailbox).collect();
    db(store).replace_mailboxes(&list)?;
    Ok(())
}

/// Sync pertama: email 30 hari terakhir. State diambil lebih dulu supaya
/// perubahan yang terjadi selama sync tidak terlewat.
async fn initial(s: &Session, store: &Db) -> Result<Vec<Email>, Error> {
    let state = text(&s.call("Email/get", json!({ "ids": [] })).await?["state"]);
    let after = (chrono::Utc::now() - chrono::Duration::days(30)).format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let mut found = Vec::new();
    loop {
        let q = s.call("Email/query", json!({
            "filter": { "after": after },
            "sort": [{ "property": "receivedAt", "isAscending": false }],
            "position": found.len(), "limit": PAGE,
        })).await?;
        let page = ids(&q["ids"]);
        let n = page.len();
        found.extend(page);
        if n < PAGE {
            break;
        }
    }
    let emails = get_emails(s, &found).await?;
    let mut st = db(store);
    st.clear_emails()?;
    st.upsert_emails(&emails)?;
    st.set_meta(STATE, &state)?;
    Ok(emails)
}

/// Mengembalikan email baru (untuk notifikasi). Sync pertama tidak menghasilkan notifikasi.
pub async fn run(s: &Session, store: &Db) -> Result<Vec<Email>, Error> {
    mailboxes(s, store).await?;
    let since = db(store).meta(STATE)?;
    let Some(mut since) = since else {
        initial(s, store).await?;
        return Ok(Vec::new());
    };
    let mut fresh = Vec::new();
    loop {
        let r = match s.call("Email/changes", json!({ "sinceState": since, "maxChanges": PAGE })).await {
            Err(Error::Resync) => {
                initial(s, store).await?;
                return Ok(Vec::new());
            }
            other => other?,
        };
        let created = ids(&r["created"]);
        let mut changed = created.clone();
        changed.extend(ids(&r["updated"]));
        let emails = get_emails(s, &changed).await?;
        let destroyed = ids(&r["destroyed"]);
        since = text(&r["newState"]);
        {
            let mut st = db(store);
            st.upsert_emails(&emails)?;
            st.delete_emails(&destroyed)?;
            st.set_meta(STATE, &since)?;
        }
        fresh.extend(emails.into_iter().filter(|m| created.contains(&m.id)));
        if r["hasMoreChanges"] != json!(true) {
            return Ok(fresh);
        }
    }
}

/// Email lebih lama dari yang sudah ada di folder. Mengembalikan jumlah yang diambil.
pub async fn older(s: &Session, store: &Db, mailbox_id: &str) -> Result<usize, Error> {
    let oldest = db(store).oldest_in(mailbox_id)?;
    let mut filter = json!({ "inMailbox": mailbox_id });
    if let Some(o) = oldest {
        filter["before"] = json!(o);
    }
    let q = s.call("Email/query", json!({ "filter": filter, "sort": [{ "property": "receivedAt", "isAscending": false }], "limit": 50 })).await?;
    let emails = get_emails(s, &ids(&q["ids"])).await?;
    db(store).upsert_emails(&emails)?;
    Ok(emails.len())
}

pub async fn search(s: &Session, store: &Db, query: &str) -> Result<Vec<Email>, Error> {
    let q = s.call("Email/query", json!({ "filter": { "text": query }, "sort": [{ "property": "receivedAt", "isAscending": false }], "limit": 100 })).await?;
    let found = ids(&q["ids"]);
    let emails = get_emails(s, &found).await?;
    let mut st = db(store);
    st.upsert_emails(&emails)?;
    Ok(st.by_ids(&found)?)
}

/// Mengambil email berdasarkan daftar id dari server, menyimpannya ke cache, dan mengembalikannya sesuai urutan id.
pub async fn fetch_ids(s: &Session, store: &Db, found: &[String]) -> Result<Vec<Email>, Error> {
    let emails = get_emails(s, found).await?;
    let mut st = db(store);
    st.upsert_emails(&emails)?;
    Ok(st.by_ids(found)?)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn parse_body(v: &Value) -> Body {
    let value = |part: &Value| part["partId"].as_str().map(|id| text(&v["bodyValues"][id]["value"])).unwrap_or_default();
    let join = |key: &str, mime: &str| v[key].as_array().into_iter().flatten().filter(|p| p["type"] == json!(mime)).map(value).collect::<String>();
    let plain = join("textBody", "text/plain");
    let mut html = join("htmlBody", "text/html");
    if html.is_empty() {
        html = format!("<div style=\"white-space:pre-wrap;font-family:system-ui\">{}</div>", escape(&plain));
    }
    let attachments = v["attachments"].as_array().into_iter().flatten().map(|a| Attachment {
        blob_id: text(&a["blobId"]),
        name: a["name"].as_str().unwrap_or("lampiran").to_string(),
        mime: a["type"].as_str().unwrap_or("application/octet-stream").to_string(),
        size: a["size"].as_u64().unwrap_or(0),
        cid: a["cid"].as_str().map(crate::sanitize::cid_key).filter(|c| !c.is_empty()),
    }).collect();
    let receipt = v["header:Disposition-Notification-To:asText"].as_str().unwrap_or_default();
    let post = v["header:List-Unsubscribe-Post:asText"].as_str().unwrap_or_default();
    let urls: Vec<String> = v["header:List-Unsubscribe:asURLs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| u.as_str().map(str::to_string))
        .collect();
    let unsubscribe = crate::labels::pick_unsubscribe(&urls, post);
    Body {
        html,
        text: plain,
        attachments,
        message_id: text(&v["messageId"][0]),
        inline: Default::default(),
        receipt_requested: !receipt.trim().is_empty(),
        unsubscribe,
    }
}

/// Isi email, dari cache kalau sudah pernah dibuka.
pub async fn body(s: Option<&Session>, store: &Db, id: &str) -> Result<Body, Error> {
    if let Some(b) = db(store).body(id)? {
        return Ok(b);
    }
    let s = s.ok_or_else(|| Error::Offline("isi email belum pernah diunduh".into()))?;
    let r = s.call("Email/get", json!({
        "ids": [id],
        "properties": [
            "textBody", "htmlBody", "attachments", "bodyValues", "messageId",
            "header:Disposition-Notification-To:asText",
            "header:List-Unsubscribe:asURLs", "header:List-Unsubscribe-Post:asText",
        ],
        "fetchHTMLBodyValues": true, "fetchTextBodyValues": true,
        "maxBodyValueBytes": 2_000_000,
    })).await?;
    let first = r["list"].get(0).ok_or_else(|| Error::Rejected("Email tidak ditemukan".into()))?;
    let mut b = parse_body(first);
    // Gambar tertanam diunduh sekarang supaya membuka email tidak butuh koneksi lagi.
    const INLINE_MAX: u64 = 1_000_000;
    let parts: Vec<(String, String, String, String)> = b.attachments.iter()
        .filter_map(|a| match (&a.cid, crate::sanitize::image_mime_ok(&a.mime), a.size <= INLINE_MAX) {
            (Some(cid), true, true) => Some((cid.clone(), a.blob_id.clone(), a.mime.clone(), a.name.clone())),
            _ => None,
        })
        .collect();
    for (cid, blob_id, mime, name) in parts {
        // Satu gambar gagal diunduh tidak boleh menggagalkan seluruh email.
        let Ok(bytes) = s.download(&blob_id, &name, &mime).await else { continue };
        use base64::{Engine, engine::general_purpose::STANDARD};
        b.inline.insert(cid, format!("data:{mime};base64,{}", STANDARD.encode(bytes)));
    }
    db(store).set_body(id, &b)?;
    Ok(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mengurai_email() {
        let m = parse_email(&json!({
            "id": "a", "threadId": "t", "mailboxIds": {"in": true}, "keywords": {"$flagged": true},
            "from": [{"name": "", "email": "b@x.test"}], "to": [{"name": "Si, A", "email": "a@x.test"}],
            "subject": "Hai", "receivedAt": "2026-12-01T00:00:00Z"
        }));
        assert!(m.unread && m.flagged);
        assert_eq!(m.from_name, "b@x.test");
        assert_eq!(m.to, "Si  A <a@x.test>");
        assert_eq!(m.mailbox_ids, ["in"]);
    }

    #[test]
    fn isi_teks_biasa_diubah_ke_html_aman() {
        let b = parse_body(&json!({
            "textBody": [{"partId": "1", "type": "text/plain"}],
            "htmlBody": [{"partId": "1", "type": "text/plain"}],
            "bodyValues": {"1": {"value": "<script>x</script> & teks"}}
        }));
        assert!(b.html.contains("&lt;script&gt;"));
        assert_eq!(b.text, "<script>x</script> & teks");
    }
}
