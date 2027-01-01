//! Menyamakan store dengan server.
use crate::mime::{is_inline_pgp, wrap_of, Wrap};
use crate::jmap::{Error, Session};
use crate::store::{Attachment, Body, Email, Mailbox, Store};
use serde_json::{json, Value};
use std::sync::Mutex;

pub type Db = Mutex<Store>;
const PAGE: usize = 100;
pub const EMAIL_STATE: &str = "emailState";
const STATE: &str = EMAIL_STATE;
/// Semua email sejak tanggal ini ada di cache. Email dari pencarian bisa lebih tua tanpa email di antaranya,
/// jadi "muat lebih lama" tidak boleh berpatokan pada email tertua.
const SINCE: &str = "jmap.since";

/// Tanggal yang sama untuk satu folder yang sudah dimuat lebih jauh.
fn since_key(mailbox: &str) -> String {
    format!("jmap.since.{mailbox}")
}

fn first_day() -> String {
    (chrono::Utc::now() - chrono::Duration::days(30)).format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Cache dari versi lama belum punya catatan: pakai email tertua tiap folder, seperti sebelumnya.
fn note_range(st: &Store) -> Result<(), String> {
    if st.meta(SINCE)?.is_some() {
        return Ok(());
    }
    for b in st.mailboxes()? {
        if let Some(oldest) = st.oldest_in(&b.id)? {
            st.set_meta(&since_key(&b.id), &oldest)?;
        }
    }
    st.set_meta(SINCE, &first_day())
}

/// Batas email yang sudah termuat di satu folder.
fn loaded_since(st: &Store, mailbox: &str) -> Result<Option<String>, String> {
    note_range(st)?;
    match st.meta(&since_key(mailbox))? {
        Some(at) => Ok(Some(at)),
        None => st.meta(SINCE),
    }
}

/// Catat batch lebih lama yang baru dimuat, dan simpan isinya.
fn keep_older(st: &mut Store, mailbox: &str, emails: &[Email]) -> Result<(), String> {
    if let Some(oldest) = emails.iter().map(|m| m.received_at.as_str()).min() {
        st.set_meta(&since_key(mailbox), oldest)?;
    }
    crate::ops::from_server(st, emails)
}

fn db(d: &Db) -> std::sync::MutexGuard<'_, Store> {
    d.lock().unwrap_or_else(|p| p.into_inner())
}

/// Header mentah, untuk mengenali email yang dienkripsi atau ditandatangani.
const CONTENT_TYPE: &str = "header:Content-Type";

fn props() -> Value {
    json!(["id", "threadId", "mailboxIds", "keywords", "from", "to", "cc", "replyTo", "subject", "preview", "receivedAt", "hasAttachment", "size", CONTENT_TYPE])
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn addresses(v: &Value) -> String {
    v.as_array().into_iter().flatten().map(|a| {
        let email = text(&a["email"]);
        match a["name"].as_str().filter(|n| !n.is_empty()) {
            // Koma dan titik koma di nama dibuang supaya daftar alamat tetap bisa dipisah.
            Some(n) => format!("{} <{email}>", n.replace([',', ';', '<', '>'], " ")),
            None => email,
        }
    }).collect::<Vec<_>>().join(", ")
}

pub fn parse_email(v: &Value) -> Email {
    let from = &v["from"][0];
    let from_email = text(&from["email"]);
    let preview = text(&v["preview"]);
    let wrap = wrap_of(v[CONTENT_TYPE].as_str().unwrap_or_default());
    let encrypted = wrap == Wrap::Encrypted || is_inline_pgp(&preview);
    Email {
        id: text(&v["id"]),
        thread_id: text(&v["threadId"]),
        from_name: from["name"].as_str().filter(|n| !n.is_empty()).map(str::to_string).unwrap_or_else(|| from_email.clone()),
        from_email,
        to: addresses(&v["to"]),
        cc: addresses(&v["cc"]),
        reply_to: addresses(&v["replyTo"]),
        subject: text(&v["subject"]),
        preview: if encrypted { String::new() } else { preview },
        encrypted,
        received_at: text(&v["receivedAt"]),
        unread: v["keywords"]["$seen"] != json!(true),
        flagged: v["keywords"]["$flagged"] == json!(true),
        has_attachment: v["hasAttachment"] == json!(true) && !matches!(wrap, Wrap::Encrypted | Wrap::SignedInside),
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

/// Folder JMAP dengan susunan bertingkat dari `parentId`: kedalaman, jalur lengkap untuk urutan,
/// dan urutan milik folder teratasnya supaya subfolder selalu tepat di bawah induknya.
pub fn nest_mailboxes(list: &[Value]) -> Vec<Mailbox> {
    let by_id: std::collections::HashMap<String, &Value> = list.iter().map(|m| (text(&m["id"]), m)).collect();
    list.iter()
        .map(|m| {
            let mut mb = parse_mailbox(m);
            let mut names = vec![mb.name.clone()];
            let mut top = m;
            let mut cur = m;
            for _ in 0..32 {
                let Some(parent) = cur["parentId"].as_str().and_then(|p| by_id.get(p)) else { break };
                names.push(text(&parent["name"]));
                top = parent;
                cur = parent;
            }
            if names.len() > 1 {
                names.reverse();
                mb.depth = (names.len() - 1) as u32;
                mb.path = names.join("/");
                mb.sort = top["sortOrder"].as_u64().unwrap_or(0);
            }
            mb
        })
        .collect()
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

async fn get_emails(s: &Session, list: &[String]) -> Result<Vec<Email>, Error> {
    let mut out = Vec::new();
    for chunk in list.chunks(PAGE) {
        let r = s.call("Email/get", json!({ "ids": chunk, "properties": props() })).await?;
        let list = r["list"].as_array().map(Vec::as_slice).unwrap_or_default();
        // Server menghitung tanda tangan sebagai lampiran. Untuk email yang ditandatangani, lihat isinya.
        let signed: Vec<&Value> = list.iter().filter(|m| m["hasAttachment"] == json!(true) && wrap_of(m[CONTENT_TYPE].as_str().unwrap_or_default()) == Wrap::Signed).map(|m| &m["id"]).collect();
        let mut bare = std::collections::HashSet::new();
        if !signed.is_empty() {
            let r = s.call("Email/get", json!({ "ids": signed, "properties": ["id", "attachments"], "bodyProperties": ["type"] })).await?;
            bare.extend(r["list"].as_array().into_iter().flatten().filter(|m| only_seals(&m["attachments"])).map(|m| text(&m["id"])));
        }
        out.extend(list.iter().map(parse_email).map(|mut m| {
            m.has_attachment &= !bare.contains(&m.id);
            m
        }));
    }
    Ok(out)
}

/// Yang terlampir hanya tanda tangannya.
fn only_seals(attachments: &Value) -> bool {
    attachments.as_array().is_some_and(|l| l.iter().all(|p| crate::mime::is_seal_part(p["type"].as_str().unwrap_or_default())))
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
    let r = s.call("Thread/get", json!({ "ids": [thread_id] })).await?;
    let ids = ids(&r["list"][0]["emailIds"]);
    if ids.is_empty() {
        return Ok(cached);
    }
    let emails = get_emails(s, &ids).await?;
    {
        let mut st = db(store);
        note_range(&st)?;
        crate::ops::from_server(&mut st, &emails)?;
    }
    Ok(db(store).emails_in_thread(thread_id)?)
}

pub async fn mailboxes(s: &Session, store: &Db) -> Result<(), Error> {
    let mut r = s.call("Mailbox/get", json!({})).await?;
    if !r["list"].as_array().into_iter().flatten().any(|m| m["role"] == json!("archive")) {
        // Gagal membuat (misalnya nama sudah dipakai) tidak menghentikan sync.
        s.call("Mailbox/set", json!({ "create": { "a": { "name": "Archive", "role": "archive" } } })).await?;
        r = s.call("Mailbox/get", json!({})).await?;
    }
    let list = nest_mailboxes(r["list"].as_array().map(Vec::as_slice).unwrap_or_default());
    db(store).replace_mailboxes(&list)?;
    Ok(())
}

/// Semua id email yang cocok, terbaru dulu. Server boleh memberi halaman lebih kecil dari `limit`,
/// jadi baru halaman kosong yang berarti habis.
pub async fn query_ids(s: &Session, filter: Value) -> Result<Vec<String>, Error> {
    let (mut found, mut seen, mut position) = (Vec::new(), std::collections::HashSet::new(), 0);
    loop {
        let q = s.call("Email/query", json!({
            "filter": filter,
            "sort": [{ "property": "receivedAt", "isAscending": false }],
            "position": position, "limit": PAGE,
        })).await?;
        let page = ids(&q["ids"]);
        position += page.len();
        let before = found.len();
        // Email yang masuk di tengah jalan menggeser halaman, jadi id yang sama bisa muncul lagi.
        found.extend(page.into_iter().filter(|id| seen.insert(id.clone())));
        if found.len() == before {
            return Ok(found);
        }
    }
}

/// Sync pertama: email 30 hari terakhir. State diambil lebih dulu supaya
/// perubahan yang terjadi selama sync tidak terlewat.
async fn initial(s: &Session, store: &Db) -> Result<Vec<Email>, Error> {
    let state = text(&s.call("Email/get", json!({ "ids": [] })).await?["state"]);
    let after = first_day();
    let found = query_ids(s, json!({ "after": after })).await?;
    let emails = get_emails(s, &found).await?;
    let mut st = db(store);
    st.clear_emails()?;
    for b in st.mailboxes()? {
        st.remove_meta(&since_key(&b.id))?;
    }
    st.set_meta(SINCE, &after)?;
    crate::ops::from_server(&mut st, &emails)?;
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
    note_range(&db(store))?;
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
            crate::ops::from_server(&mut st, &emails)?;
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
    let since = loaded_since(&db(store), mailbox_id)?;
    let filter = json!({ "inMailbox": mailbox_id, "before": since });
    let q = s.call("Email/query", json!({ "filter": filter, "sort": [{ "property": "receivedAt", "isAscending": false }], "limit": 50 })).await?;
    let mut emails = get_emails(s, &ids(&q["ids"])).await?;
    // Batch berikutnya dimulai sebelum waktu email tertua ini, jadi yang waktunya sama harus ikut sekarang.
    if let Some(oldest) = emails.iter().map(|m| m.received_at.clone()).min() {
        if let Ok(at) = chrono::DateTime::parse_from_rfc3339(&oldest) {
            let next = (at.to_utc() + chrono::Duration::seconds(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            let mut same = query_ids(s, json!({ "inMailbox": mailbox_id, "after": oldest, "before": next })).await?;
            same.retain(|id| !emails.iter().any(|m| m.id == *id));
            emails.extend(get_emails(s, &same).await?);
        }
    }
    keep_older(&mut db(store), mailbox_id, &emails)?;
    Ok(emails.len())
}

/// Mengambil email berdasarkan daftar id dari server, menyimpannya ke cache, dan mengembalikannya sesuai urutan id.
pub async fn fetch_ids(s: &Session, store: &Db, found: &[String]) -> Result<Vec<Email>, Error> {
    let emails = get_emails(s, found).await?;
    let mut st = db(store);
    note_range(&st)?;
    crate::ops::from_server(&mut st, &emails)?;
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
        ..Default::default()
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
    #[test]
    fn nests_jmap_folders_under_parent() {
        let list = vec![
            serde_json::json!({ "id": "a", "name": "Impor backup", "sortOrder": 10 }),
            serde_json::json!({ "id": "b", "name": "Inbox", "parentId": "a", "sortOrder": 0 }),
            serde_json::json!({ "id": "c", "name": "Proyek", "parentId": "b" }),
            serde_json::json!({ "id": "x", "name": "Loop", "parentId": "x" }),
        ];
        let out = super::nest_mailboxes(&list);
        assert_eq!((out[0].depth, out[0].path.as_str()), (0, ""));
        assert_eq!((out[1].depth, out[1].path.as_str(), out[1].sort), (1, "Impor backup/Inbox", 10));
        assert_eq!((out[2].depth, out[2].path.as_str()), (2, "Impor backup/Inbox/Proyek"));
        assert!(out[3].depth <= 32);
    }
    use super::*;

    #[test]
    fn email_hasil_pencarian_tidak_membuat_muat_lebih_lama_melompat() {
        let mut st = Store::memory().unwrap();
        st.replace_mailboxes(&[Mailbox { id: "in".into(), name: "Masuk".into(), ..Default::default() }, Mailbox { id: "kosong".into(), name: "Kosong".into(), ..Default::default() }]).unwrap();
        let mail = |id: &str, at: &str| Email { id: id.into(), received_at: at.into(), mailbox_ids: vec!["in".into()], ..Default::default() };
        // Cache dari versi lama, sebelum ada catatan.
        st.upsert_emails(&[mail("a", "2026-11-20T00:00:00Z")]).unwrap();
        note_range(&st).unwrap();
        st.upsert_emails(&[mail("cari", "2020-01-01T00:00:00Z")]).unwrap();
        assert_eq!(loaded_since(&st, "in").unwrap().as_deref(), Some("2026-11-20T00:00:00Z"));
        assert_eq!(loaded_since(&st, "kosong").unwrap(), st.meta(SINCE).unwrap());

        keep_older(&mut st, "in", &[mail("c", "2026-10-02T00:00:00Z"), mail("b", "2026-10-01T00:00:00Z")]).unwrap();
        assert_eq!(loaded_since(&st, "in").unwrap().as_deref(), Some("2026-10-01T00:00:00Z"));
        keep_older(&mut st, "in", &[]).unwrap();
        assert_eq!(loaded_since(&st, "in").unwrap().as_deref(), Some("2026-10-01T00:00:00Z"));
        assert!(st.email("b").unwrap().is_some());
    }

    #[test]
    fn titik_koma_di_nama_tidak_memecah_daftar_alamat() {
        let list = addresses(&json!([{ "name": "Budi; PT Maju", "email": "budi@x.test" }, { "name": "Doe, John", "email": "john@x.test" }]));
        assert_eq!(crate::ops::parse_addresses(&list).unwrap().len(), 2, "{list}");
    }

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
