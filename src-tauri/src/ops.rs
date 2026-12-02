//! Antrean aksi: diterapkan ke store dulu, lalu dikirim ke server.
use crate::jmap::{Error, Session};
use crate::store::{Op, Store};
use crate::sync::Db;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Upload {
    pub name: String,
    pub mime: String,
    /// Isi berkas dalam base64, disimpan di antrean supaya tetap ada saat offline.
    /// Kosong kalau lampiran hanya menunjuk blob yang sudah ada di server.
    #[serde(default)]
    pub data: String,
    /// Blob yang sudah ada di server, dipakai saat meneruskan email.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blob_id: Option<String>,
    /// Content-ID untuk gambar yang ditempel di badan email.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cid: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Outgoing {
    pub to: String,
    #[serde(default)]
    pub cc: String,
    #[serde(default)]
    pub bcc: String,
    pub subject: String,
    pub html: String,
    pub text: String,
    #[serde(default)]
    pub in_reply_to: Option<String>,
    #[serde(default)]
    pub attachments: Vec<Upload>,
    /// Diisi aplikasi. Dipakai untuk memastikan tidak terkirim dua kali.
    #[serde(default)]
    pub message_id: String,
    /// Identitas pengirim yang dipilih. Kosong berarti identitas pertama.
    #[serde(default)]
    pub identity_id: Option<String>,
    /// Tunda kirim dalam detik: 0, 10, 20, 30, atau 60.
    #[serde(default)]
    pub hold_seconds: u32,
    #[serde(default)]
    pub request_receipt: bool,
    /// "normal", "high", atau "low".
    #[serde(default)]
    pub priority: String,
    #[serde(default)]
    pub reply_to: String,
}

/// Amplop pengiriman dengan penundaan (parameter HOLDFOR).
pub fn build_envelope(from: &str, recipients: &[String], hold: u32) -> Option<Value> {
    if hold == 0 {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    let mut rcpt = Vec::new();
    for address in recipients {
        let key = address.trim().to_lowercase();
        if key.is_empty() || !seen.insert(key) {
            continue;
        }
        rcpt.push(json!({ "email": address.trim() }));
    }
    if rcpt.is_empty() {
        return None;
    }
    Some(json!({
        "mailFrom": { "email": from, "parameters": { "HOLDFOR": hold.to_string() } },
        "rcptTo": rcpt,
    }))
}

/// Header tambahan: permintaan tanda baca dan prioritas.
pub fn extra_headers(request_receipt: bool, priority: &str, identity_email: &str) -> Value {
    let mut map = serde_json::Map::new();
    if request_receipt && !identity_email.is_empty() {
        map.insert("header:Disposition-Notification-To:asText".into(), json!(identity_email));
    }
    match priority {
        "high" => {
            map.insert("header:X-Priority:asText".into(), json!("1"));
        }
        "low" => {
            map.insert("header:X-Priority:asText".into(), json!("5"));
        }
        _ => {}
    }
    Value::Object(map)
}

fn db(d: &Db) -> std::sync::MutexGuard<'_, Store> {
    d.lock().unwrap_or_else(|p| p.into_inner())
}

/// "Nama <a@x>, b@y" menjadi daftar alamat JMAP.
pub fn parse_addresses(s: &str) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for part in s.split([',', ';']).map(str::trim).filter(|p| !p.is_empty()) {
        let (name, email) = match part.rsplit_once('<') {
            Some((n, e)) => (n.trim().trim_matches('"').to_string(), e.trim_end_matches('>').trim()),
            None => (String::new(), part),
        };
        let valid = email.split_once('@').is_some_and(|(u, d)| !u.is_empty() && !d.is_empty()) && !email.contains(char::is_whitespace);
        if !valid {
            return Err(format!("Alamat tidak valid: {part}"));
        }
        out.push(if name.is_empty() { json!({ "email": email }) } else { json!({ "name": name, "email": email }) });
    }
    Ok(out)
}

/// Menerapkan aksi ke store supaya UI langsung berubah.
pub fn apply_local(store: &mut Store, kind: &str, p: &Value) -> Result<(), String> {
    let id = p["id"].as_str().unwrap_or_default().to_string();
    match kind {
        "label" => {
            let slug = p["label"].as_str().unwrap_or_default();
            let value = p["value"].as_bool().unwrap_or(false);
            return store.set_keyword(&id, &format!("$label-{slug}"), value);
        }
        "junk" => {
            let spam = p["value"].as_bool().unwrap_or(true);
            store.set_keyword(&id, "$junk", spam)?;
            return store.set_keyword(&id, "$notjunk", !spam);
        }
        "flag" | "seen" | "move" => {
            let Some(mut m) = store.email(&id)? else { return Ok(()) };
            let on = p["value"] == json!(true);
            if kind == "flag" {
                m.flagged = on;
            } else if kind == "seen" {
                m.unread = !on;
            } else {
                m.mailbox_ids = vec![p["mailbox"].as_str().unwrap_or_default().to_string()];
            }
            store.upsert_emails(&[m])
        }
        "destroy" => store.delete_emails(&[id]),
        _ => Ok(()),
    }
}

fn patch(kind: &str, p: &Value) -> Value {
    let on = p["value"] == json!(true);
    let keyword = |name: &str| {
        let mut o = serde_json::Map::new();
        o.insert(format!("keywords/{name}"), if on { json!(true) } else { Value::Null });
        Value::Object(o)
    };
    match kind {
        "flag" => keyword("$flagged"),
        "seen" => keyword("$seen"),
        _ => json!({ "mailboxIds": { (p["mailbox"].as_str().unwrap_or_default()): true } }),
    }
}

fn rejected(r: &Value, key: &str, id: &str) -> Result<(), Error> {
    match r[key].get(id) {
        Some(err) => Err(Error::Rejected(format!("{} {}", err["type"].as_str().unwrap_or("error"), err["description"].as_str().unwrap_or("")))),
        None => Ok(()),
    }
}

/// Mencari lewat isi folder. Filter header Message-ID tidak mengembalikan hasil di Stalwart 1.2.2.
async fn find_existing(s: &Session, folders: &[Option<&str>], message_id: &str) -> Result<Option<String>, Error> {
    for folder in folders.iter().flatten() {
        let q = s.call("Email/query", json!({
            "filter": { "inMailbox": folder },
            "sort": [{ "property": "receivedAt", "isAscending": false }],
            "limit": 50,
        })).await?;
        if q["ids"].get(0).is_none() {
            continue;
        }
        let r = s.call("Email/get", json!({ "ids": q["ids"], "properties": ["id", "messageId"] })).await?;
        let found = r["list"].as_array().into_iter().flatten().find(|m| m["messageId"][0] == json!(message_id));
        if let Some(id) = found.and_then(|m| m["id"].as_str()) {
            return Ok(Some(id.to_string()));
        }
    }
    Ok(None)
}

/// Unggah lampiran (atau pakai ulang blob yang sudah ada), lalu bentuk daftar lampiran JMAP.
async fn upload_attachments(s: &Session, list: &[Upload]) -> Result<Vec<Value>, Error> {
    let mut out = Vec::new();
    for a in list {
        // Lampiran hasil teruskan: blobnya sudah ada di akun yang sama, jadi dipakai ulang.
        if let Some(blob) = a.blob_id.as_deref().filter(|b| !b.is_empty()) {
            let mut item = json!({ "blobId": blob, "type": a.mime, "name": a.name, "disposition": "attachment" });
            if let Some(cid) = a.cid.as_deref().filter(|c| !c.is_empty()) {
                item["disposition"] = json!("inline");
                item["cid"] = json!(cid);
            }
            out.push(item);
            continue;
        }
        use base64::{Engine, engine::general_purpose::STANDARD};
        let data = STANDARD.decode(&a.data).map_err(|e| Error::Rejected(e.to_string()))?;
        let size = data.len();
        let blob = s.upload(data, &a.mime).await?;
        let mut item = json!({ "blobId": blob, "type": a.mime, "name": a.name, "size": size, "disposition": "attachment" });
        if let Some(cid) = a.cid.as_deref().filter(|c| !c.is_empty()) {
            item["disposition"] = json!("inline");
            item["cid"] = json!(cid);
        }
        out.push(item);
    }
    Ok(out)
}

/// Isi draft yang disimpan di folder Draft server.
pub struct DraftSave<'a> {
    pub id: Option<&'a str>,
    pub to: &'a str,
    pub cc: &'a str,
    pub bcc: &'a str,
    pub subject: &'a str,
    pub html: &'a str,
    pub text: &'a str,
    pub attachments: &'a [Upload],
}

/// Simpan draft ke folder Draft server, lalu kembalikan id email di server.
pub async fn draft_save(s: &Session, drafts: &str, d: &DraftSave<'_>) -> Result<String, Error> {
    let identities = s.call("Identity/get", json!({})).await?;
    let identity = identities["list"].get(0).ok_or_else(|| Error::Rejected("Akun tidak punya identitas pengirim".into()))?;
    let attachments = upload_attachments(s, d.attachments).await?;
    let mut email = json!({
        "mailboxIds": { drafts: true },
        "keywords": { "$draft": true, "$seen": true },
        "from": [{ "name": identity["name"], "email": identity["email"] }],
        "to": parse_addresses(d.to)?,
        "cc": parse_addresses(d.cc)?,
        "bcc": parse_addresses(d.bcc)?,
        "subject": d.subject,
        "textBody": [{ "partId": "t", "type": "text/plain" }],
        "htmlBody": [{ "partId": "h", "type": "text/html" }],
        "bodyValues": { "t": { "value": d.text }, "h": { "value": d.html } },
        "attachments": attachments,
    });
    if !attachments.is_empty() {
        // Biar klien lain tahu ada lampiran tanpa membuka isinya.
        email["hasAttachment"] = json!(true);
    } else {
        email.as_object_mut().map(|o| o.remove("hasAttachment"));
    }
    match d.id {
        Some(id) if !id.is_empty() => {
            let r = s.call("Email/set", json!({ "update": { id: email } })).await?;
            if r["notUpdated"].get(id).is_some() {
                return Err(Error::Rejected("Draft gagal diperbarui".into()));
            }
            Ok(id.to_string())
        }
        _ => {
            let r = s.call("Email/set", json!({ "create": { "d": email } })).await?;
            r["created"]["d"]["id"].as_str().map(str::to_string).ok_or_else(|| Error::Rejected("Draft gagal dibuat".into()))
        }
    }
}

/// Hapus draft di server, mis. setelah terkirim atau dibuang.
pub async fn draft_destroy(s: &Session, id: &str) -> Result<(), Error> {
    s.call("Email/set", json!({ "destroy": [id] })).await?;
    Ok(())
}

async fn send(s: &Session, store: &Db, o: &Outgoing) -> Result<(), Error> {
    let (drafts, sent) = {
        let st = db(store);
        let drafts = st.mailbox_by_role("drafts")?.map(|m| m.id);
        let sent = st.mailbox_by_role("sent")?.map(|m| m.id);
        (drafts, sent)
    };
    let drafts = drafts.or_else(|| sent.clone()).ok_or_else(|| Error::Rejected("Folder Draft tidak ada".into()))?;

    let identities = s.call("Identity/get", json!({})).await?;
    let list = identities["list"].as_array().cloned().unwrap_or_default();
    let wanted = o.identity_id.as_deref().unwrap_or_default();
    let identity = list
        .iter()
        .find(|i| !wanted.is_empty() && i["id"].as_str() == Some(wanted))
        .or_else(|| list.first())
        .ok_or_else(|| Error::Rejected("Akun tidak punya identitas pengirim".into()))?
        .clone();
    let identity_id = identity["id"].as_str().unwrap_or_default().to_string();
    let identity_email = identity["email"].as_str().unwrap_or_default().to_string();

    // Percobaan sebelumnya mungkin sudah sampai server walau koneksi putus.
    let existing = find_existing(s, &[Some(drafts.as_str()), sent.as_deref()], &o.message_id).await?;
    if let Some(id) = &existing {
        let subs = s.call("EmailSubmission/query", json!({ "filter": { "emailIds": [id] } })).await?;
        if subs["ids"].get(0).is_some() {
            return Ok(());
        }
    }

    let email_id = match existing {
        Some(id) => id,
        None => {
            let attachments = upload_attachments(s, &o.attachments).await?;
            let mut email = json!({
                "mailboxIds": { (drafts.as_str()): true },
                "keywords": { "$draft": true, "$seen": true },
                "from": [{ "name": identity["name"], "email": identity["email"] }],
                "to": parse_addresses(&o.to)?,
                "cc": parse_addresses(&o.cc)?,
                "bcc": parse_addresses(&o.bcc)?,
                "subject": o.subject,
                "messageId": [o.message_id],
                "textBody": [{ "partId": "t", "type": "text/plain" }],
                "htmlBody": [{ "partId": "h", "type": "text/html" }],
                "bodyValues": { "t": { "value": o.text }, "h": { "value": o.html } },
                "attachments": attachments,
            });
            if let Some(r) = o.in_reply_to.as_ref().filter(|r| !r.is_empty()) {
                email["inReplyTo"] = json!([r]);
                email["references"] = json!([r]);
            }
            if !o.reply_to.trim().is_empty() {
                email["replyTo"] = json!(parse_addresses(&o.reply_to)?);
            }
            let headers = extra_headers(o.request_receipt, &o.priority, &identity_email);
            if let Some(map) = headers.as_object() {
                for (key, value) in map {
                    email[key] = value.clone();
                }
            }
            let r = s.call("Email/set", json!({ "create": { "m": email } })).await?;
            rejected(&r, "notCreated", "m")?;
            r["created"]["m"]["id"].as_str().ok_or_else(|| Error::Rejected("Email gagal dibuat".into()))?.to_string()
        }
    };

    let mut done = json!({ "keywords/$draft": null });
    if let Some(sent) = &sent {
        done["mailboxIds"] = json!({ (sent.as_str()): true });
    }
    // Amplop hanya perlu kalau pengiriman ditunda.
    let recipients: Vec<String> = [&o.to, &o.cc, &o.bcc]
        .iter()
        .flat_map(|list| list.split([',', ';']))
        .map(|item| match item.rsplit_once('<') {
            Some((_, email)) => email.trim_end_matches('>').trim().to_string(),
            None => item.trim().to_string(),
        })
        .filter(|email| !email.is_empty())
        .collect();
    let envelope = build_envelope(&identity_email, &recipients, o.hold_seconds);
    let mut submission = json!({ "emailId": email_id, "identityId": identity_id });
    if let Some(env) = &envelope {
        submission["envelope"] = env.clone();
    }
    let r = s.call("EmailSubmission/set", json!({
        "create": { "s": submission },
        "onSuccessUpdateEmail": { "#s": done },
    })).await?;
    rejected(&r, "notCreated", "s")?;

    if envelope.is_some() {
        let submission_id = r["created"]["s"]["id"].as_str().unwrap_or_default().to_string();
        let send_at = chrono::Utc::now() + chrono::Duration::seconds(o.hold_seconds as i64);
        let record = json!({
            "submissionId": submission_id,
            "emailId": email_id,
            "sendAt": send_at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            "subject": o.subject,
        });
        db(store).set_meta("lastHeldSubmission", &record.to_string())?;
    }
    Ok(())
}

/// Batalkan pengiriman tertunda terakhir, lalu kembalikan email ke folder Draft.
pub async fn undo_held(s: &Session, store: &Db) -> Result<String, Error> {
    let raw = db(store).meta("lastHeldSubmission")?.ok_or_else(|| Error::Rejected("Tidak ada pengiriman yang bisa dibatalkan".into()))?;
    let record: Value = serde_json::from_str(&raw).map_err(|e| Error::Rejected(e.to_string()))?;
    let submission_id = record["submissionId"].as_str().unwrap_or_default().to_string();
    let email_id = record["emailId"].as_str().unwrap_or_default().to_string();

    let get = s.call("EmailSubmission/get", json!({ "ids": [submission_id] })).await?;
    let status = get["list"].get(0).and_then(|x| x["undoStatus"].as_str()).unwrap_or_default().to_string();
    if status != "pending" {
        return Err(Error::Rejected("Email sudah terkirim dan tidak bisa dibatalkan.".into()));
    }
    s.call("EmailSubmission/set", json!({ "update": { submission_id: { "undoStatus": "canceled" } } })).await?;

    let (drafts, sent) = {
        let st = db(store);
        (st.mailbox_by_role("drafts")?.map(|m| m.id), st.mailbox_by_role("sent")?.map(|m| m.id))
    };
    let mut patch = json!({ "keywords/$draft": true });
    if let Some(sent_id) = &sent {
        patch[format!("mailboxIds/{sent_id}")] = Value::Null;
    }
    if let Some(draft_id) = &drafts {
        patch[format!("mailboxIds/{draft_id}")] = json!(true);
    }
    s.call("Email/set", json!({ "update": { email_id.clone(): patch } })).await?;
    db(store).remove_meta("lastHeldSubmission")?;
    Ok(email_id)
}

/// Memeriksa jawaban `MDN/send`: ada entri di `notSent` berarti server menolak.
pub fn check_mdn_response(r: &Value) -> Result<(), String> {
    let Some(ditolak) = r["notSent"].as_object().filter(|m| !m.is_empty()) else { return Ok(()) };
    let (_, err) = ditolak.iter().next().expect("tidak kosong");
    let jenis = err["type"].as_str().unwrap_or("error");
    let detail = err["description"].as_str().unwrap_or("");
    Err(if detail.is_empty() { format!("Server menolak tanda baca ({jenis})") } else { format!("Server menolak tanda baca ({jenis}): {detail}") })
}

/// Kirim tanda baca untuk satu email (permintaan dari pengirim lewat `Disposition-Notification-To`).
/// Server menandai email dengan `$mdnsent` supaya tidak ditanyakan lagi.
pub async fn send_mdn(s: &Session, store: &Db, email_id: &str) -> Result<(), Error> {
    let identity = crate::identity::cached(store).into_iter().next().ok_or_else(|| Error::Rejected("Identitas pengirim belum ada".into()))?;
    let mdn = json!({
        "forEmailId": email_id,
        "subject": "Tanda baca",
        "textBody": "Email Anda sudah dibaca.",
        "disposition": { "actionMode": "manual-action", "sendingMode": "mdn-sent-manually", "type": "displayed" },
    });
    // Server mensyaratkan penanda `$mdnsent` dipasang oleh panggilan yang sama (RFC 9007), bukan Email/set terpisah.
    let r = s
        .call("MDN/send", json!({
            "identityId": identity.id,
            "send": { "m1": mdn },
            "onSuccessUpdateEmail": { "#m1": { "keywords/$mdnsent": true } },
        }))
        .await?;
    check_mdn_response(&r).map_err(Error::Rejected)
}

async fn execute(s: &Session, store: &Db, op: &Op) -> Result<(), Error> {
    let id = op.payload["id"].as_str().unwrap_or_default();
    match op.kind.as_str() {
        "label" => {
            let slug = op.payload["label"].as_str().unwrap_or_default();
            let value = op.payload["value"].as_bool().unwrap_or(false);
            let patch = json!({ format!("keywords/$label-{slug}"): if value { json!(true) } else { Value::Null } });
            let r = s.call("Email/set", json!({ "update": { id: patch } })).await?;
            rejected(&r, "notUpdated", id)
        }
        "junk" => {
            let spam = op.payload["value"].as_bool().unwrap_or(true);
            let patch = if spam {
                json!({ "keywords/$junk": true, "keywords/$notjunk": Value::Null })
            } else {
                json!({ "keywords/$notjunk": true, "keywords/$junk": Value::Null })
            };
            let r = s.call("Email/set", json!({ "update": { id: patch } })).await?;
            rejected(&r, "notUpdated", id)
        }
        "flag" | "seen" | "move" => {
            let r = s.call("Email/set", json!({ "update": { id: patch(&op.kind, &op.payload) } })).await?;
            rejected(&r, "notUpdated", id)
        }
        "destroy" => {
            let r = s.call("Email/set", json!({ "destroy": [id] })).await?;
            match r["notDestroyed"][id]["type"].as_str() {
                Some("notFound") | None => Ok(()),
                Some(t) => Err(Error::Rejected(t.to_string())),
            }
        }
        "send" => {
            let o: Outgoing = serde_json::from_value(op.payload.clone()).map_err(|e| Error::Rejected(e.to_string()))?;
            send(s, store, &o).await
        }
        other => Err(Error::Rejected(format!("Aksi tidak dikenal: {other}"))),
    }
}

/// Menjalankan antrean berurutan. Aksi yang ditolak dibatalkan; email gagal kirim
/// tetap di Kotak Keluar. Mengembalikan pesan penolakan.
pub async fn flush(s: &Session, store: &Db) -> Result<Vec<String>, Error> {
    let queued = db(store).ops()?;
    let mut problems = Vec::new();
    for op in queued {
        // Email yang sudah ditolak menunggu pengguna: kirim ulang atau buang.
        if op.kind == "send" && op.error.is_some() {
            continue;
        }
        match execute(s, store, &op).await {
            Ok(()) => db(store).delete_op(op.id)?,
            Err(Error::Rejected(m)) => {
                problems.push(m.clone());
                let st = db(store);
                if op.kind == "send" {
                    st.set_op_error(op.id, &m)?;
                } else {
                    st.delete_op(op.id)?;
                    // Perubahan lokal dibatalkan dengan sync ulang penuh.
                    st.remove_meta("emailState")?;
                }
            }
            Err(other) => return Err(other),
        }
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Email;

    #[test]
    fn alamat() {
        let a = parse_addresses("Budi <budi@x.test>; c@y.test,").unwrap();
        assert_eq!(a[0], json!({ "name": "Budi", "email": "budi@x.test" }));
        assert_eq!(a[1], json!({ "email": "c@y.test" }));
        assert!(parse_addresses("bukan-email").is_err());
        assert!(parse_addresses("a b@x.test").is_err());
    }

    #[test]
    fn aksi_lokal_dan_patch() {
        let mut s = Store::memory().unwrap();
        s.upsert_emails(&[Email { id: "a".into(), unread: true, mailbox_ids: vec!["in".into()], ..Default::default() }]).unwrap();
        apply_local(&mut s, "seen", &json!({ "id": "a", "value": true })).unwrap();
        apply_local(&mut s, "move", &json!({ "id": "a", "mailbox": "arsip" })).unwrap();
        let m = s.email("a").unwrap().unwrap();
        assert!(!m.unread);
        assert_eq!(m.mailbox_ids, ["arsip"]);
        assert_eq!(patch("flag", &json!({ "value": false })), json!({ "keywords/$flagged": null }));
        assert_eq!(patch("move", &json!({ "mailbox": "x" })), json!({ "mailboxIds": { "x": true } }));
    }

    #[test]
    fn jawaban_mdn_gagal_dikenali() {
        let ok = json!({ "accountId": "c", "sent": { "m1": {} } });
        assert!(check_mdn_response(&ok).is_ok());
        let kosong = json!({ "accountId": "c" });
        assert!(check_mdn_response(&kosong).is_ok(), "server yang tidak mengirim `sent` tetap dianggap berhasil kalau tidak ada `notSent`");
        let ditolak = json!({ "notSent": { "m1": { "type": "mdnAlreadySent", "description": "Sudah dikirim" } } });
        let galat = check_mdn_response(&ditolak).unwrap_err();
        assert!(galat.contains("mdnAlreadySent") && galat.contains("Sudah dikirim"), "{galat}");
    }
}
