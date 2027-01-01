//! Antrean aksi: diterapkan ke store dulu, lalu dikirim ke server.
use crate::jmap::{Error, Session};
use crate::store::{Email, Op, Store};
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

impl Upload {
    /// Isinya ikut di antrean. Berkas kosong (0 byte) juga sah: dikenali karena tidak menunjuk blob di server.
    pub fn has_data(&self) -> bool {
        !self.data.is_empty() || self.blob_id.as_deref().unwrap_or_default().is_empty()
    }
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
    /// Kirim terjadwal: waktu mutlak dalam UTC, menggantikan `hold_seconds`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub send_at: Option<String>,
    #[serde(default)]
    pub request_receipt: bool,
    /// "normal", "high", atau "low".
    #[serde(default)]
    pub priority: String,
    #[serde(default)]
    pub reply_to: String,
    /// Balasan undangan (iCalendar METHOD:REPLY) yang dikirim sebagai isi email, akun IMAP.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub calendar: String,
    /// Tanda tangan dan enkripsi (OpenPGP atau S/MIME).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protect: Option<crate::crypt::seal::Protect>,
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
        "contact_save" => {
            let input: crate::contacts::ContactInput = serde_json::from_value(p.clone()).map_err(|e| e.to_string())?;
            let id = local_id(p);
            let book = store.meta("defaultAddressBook")?.unwrap_or_default();
            let existing = store.contacts(None)?.into_iter().find(|c| c.id == id);
            let mut card = crate::contacts::build_create(&input, &book);
            card["id"] = json!(id);
            let mut c = crate::contacts::parse_contact(&card);
            if let Some(old) = existing {
                c.uid = old.uid;
                c.address_book_id = old.address_book_id;
            }
            store.upsert_contacts(&[c])
        }
        "contact_delete" => store.delete_contacts(&[id]),
        "event_save" => {
            let input: crate::calendar::EventInput = serde_json::from_value(p.clone()).map_err(|e| e.to_string())?;
            let id = local_id(p);
            if input.whole_series {
                return crate::ews_pim::apply_series(store, &id, p);
            }
            let existing = store.event(&id)?;
            // Akun JMAP: satu kejadian disimpan di serinya.
            if existing.is_none() && crate::occurrence::split(&id).is_some() {
                return crate::occurrence::apply(store, &id, p);
            }
            store.upsert_events(&[crate::calendar::local_event(&input, &id, existing.as_ref())])
        }
        "event_answer" => {
            let Some(mut e) = store.event(&local_id(p))? else { return Ok(()) };
            let me = p["mine"].as_array().into_iter().flatten().filter_map(|m| m.as_str()).find_map(|m| e.participants.iter().position(|x| x.email.eq_ignore_ascii_case(m)));
            if let Some(me) = me {
                e.participants[me].status = p["status"].as_str().unwrap_or_default().to_string();
            }
            store.upsert_events(&[e])
        }
        "event_delete" => {
            if p["series"] == true {
                return crate::ews_pim::hide_series(store, &id);
            }
            crate::occurrence::hide(store, &id)?;
            store.delete_events(&[id])
        }
        _ => Ok(()),
    }
}

/// Id yang dipakai di cache: id server, atau id sementara `local-…` untuk item baru.
pub fn local_id(p: &Value) -> String {
    p["id"].as_str().filter(|s| !s.is_empty()).or_else(|| p["tempId"].as_str()).unwrap_or_default().to_string()
}

/// Kunci state sync yang dihapus bila aksi jenis ini ditolak server.
pub fn state_key(kind: &str) -> &'static str {
    match kind {
        "contact_save" | "contact_delete" => "contactState",
        "event_save" | "event_delete" => "eventState",
        _ => "emailState",
    }
}

/// Jenis aksi kontak dan acara yang lewat antrean.
pub const PIM_KINDS: [&str; 5] = ["contact_save", "contact_delete", "event_save", "event_delete", "event_answer"];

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
    }
    let old = d.id.filter(|id| !id.is_empty());
    if let Some(id) = old {
        let r = s.call("Email/set", json!({ "update": { id: email.clone() } })).await?;
        if r["notUpdated"].get(id).is_none() {
            return Ok(id.to_string());
        }
    }
    // Isi email di JMAP boleh tidak bisa diubah (RFC 8621), dan draft lama bisa sudah dihapus di klien lain:
    // buat yang baru dulu, baru buang yang lama.
    let r = s.call("Email/set", json!({ "create": { "d": email } })).await?;
    let id = r["created"]["d"]["id"].as_str().map(str::to_string).ok_or_else(|| Error::Rejected("Draft gagal dibuat".into()))?;
    if let Some(old) = old {
        let _ = draft_destroy(s, old).await;
    }
    Ok(id)
}

/// Hapus draft di server, mis. setelah terkirim atau dibuang.
pub async fn draft_destroy(s: &Session, id: &str) -> Result<(), Error> {
    s.call("Email/set", json!({ "destroy": [id] })).await?;
    Ok(())
}

/// Susun email yang ditandatangani atau dienkripsi, unggah, lalu masukkan ke folder Draft.
async fn import_protected(s: &Session, drafts: &str, identity: &Value, o: &Outgoing) -> Result<String, Error> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let email = identity["email"].as_str().unwrap_or_default();
    let mut files = Vec::new();
    for a in &o.attachments {
        let data = match a.blob_id.as_deref().filter(|b| !b.is_empty()) {
            Some(blob) => s.download(blob, &a.name, &a.mime).await?,
            None => STANDARD.decode(&a.data).map_err(|_| Error::Rejected(format!("Lampiran rusak: {}", a.name)))?,
        };
        files.push((a.name.clone(), a.mime.clone(), data, a.cid.clone().filter(|c| !c.is_empty())));
    }
    let name = identity["name"].as_str().unwrap_or_default().trim().to_string();
    let from = lettre::message::Mailbox::new(Some(name).filter(|n| !n.is_empty()), email.parse().map_err(|_| Error::Rejected(format!("Alamat tidak valid: {email}")))?);
    let raw = crate::crypt::seal::apply_global(crate::smtp::build(from, o, &files)?.formatted(), o, email)?;
    let blob = s.upload(raw, "message/rfc822").await?;
    let r = s.call("Email/import", json!({ "emails": { "m": { "blobId": blob, "mailboxIds": { (drafts): true }, "keywords": { "$draft": true, "$seen": true } } } })).await?;
    rejected(&r, "notCreated", "m")?;
    r["created"]["m"]["id"].as_str().map(str::to_string).ok_or_else(|| Error::Rejected("Email gagal dibuat".into()))
}

/// Identitas yang dipilih pengguna. Yang sudah dihapus dari server tidak diganti diam-diam dengan alamat lain.
fn pick_identity<'a>(list: &'a [Value], wanted: &str) -> Result<&'a Value, Error> {
    let first = list.first().ok_or_else(|| Error::Rejected("Akun tidak punya identitas pengirim".into()))?;
    if wanted.is_empty() {
        return Ok(first);
    }
    list.iter().find(|i| i["id"].as_str() == Some(wanted)).ok_or_else(|| Error::Rejected("Alamat pengirim yang dipilih sudah tidak ada di akun ini. Pilih Ubah, lalu kirim dari alamat lain.".into()))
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
    let identity = pick_identity(&list, o.identity_id.as_deref().unwrap_or_default())?.clone();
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

    let protected = o.protect.as_ref().is_some_and(|p| p.active());
    let email_id = match existing {
        Some(id) => id,
        // Tanda tangan dihitung dari byte email, jadi emailnya disusun di sini, bukan oleh server.
        None if protected => import_protected(s, &drafts, &identity, o).await?,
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

    let mut submission = json!({ "emailId": email_id, "identityId": identity_id });
    if protected {
        // Bcc tidak ada di header email yang disusun sendiri, jadi penerimanya disebut di sini.
        let to = [parse_addresses(&o.to)?, parse_addresses(&o.cc)?, parse_addresses(&o.bcc)?].concat();
        submission["envelope"] = json!({ "mailFrom": { "email": identity_email }, "rcptTo": to.iter().map(|a| json!({ "email": a["email"] })).collect::<Vec<_>>() });
    }
    let mut done = json!({ "keywords/$draft": null });
    if let Some(sent) = &sent {
        done["mailboxIds"] = json!({ (sent.as_str()): true });
    }
    let r = s.call("EmailSubmission/set", json!({
        "create": { "s": submission },
        "onSuccessUpdateEmail": { "#s": done },
    })).await?;
    rejected(&r, "notCreated", "s")
}

/// Sisa waktu tunda kirim. `None` berarti sudah boleh dikirim.
pub fn held_for(op: &Op) -> Option<std::time::Duration> {
    let after = chrono::DateTime::parse_from_rfc3339(op.payload["sendAfter"].as_str()?).ok()?;
    (after.to_utc() - chrono::Utc::now()).to_std().ok()
}

/// Di IMAP dan Exchange id email berubah begitu dipindah, jadi pemindahan ditahan sedikit lebih lama
/// dari tombol Urungkan di layar (6 detik).
pub const MOVE_HOLD: std::time::Duration = std::time::Duration::from_secs(7);

/// Terapkan aksi email ke cache dan masukkan ke antrean, beserta keadaan emailnya sebelum itu
/// supaya bisa dikembalikan kalau ditolak server. `hold`: pemindahan ditahan dulu selama `MOVE_HOLD`.
pub fn queue_email(st: &mut Store, kind: &str, mut payload: Value, hold: bool) -> Result<(), String> {
    if let Some(m) = st.email(payload["id"].as_str().unwrap_or_default())? {
        payload["before"] = serde_json::to_value(&m).map_err(|e| e.to_string())?;
    }
    if hold && kind == "move" {
        payload["sendAfter"] = json!((chrono::Utc::now() + MOVE_HOLD).to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    }
    apply_local(st, kind, &payload)?;
    st.push_op(kind, &payload).map(|_| ())
}

/// Simpan email dari server, lalu terapkan lagi aksi yang masih antre: jawaban server bisa lebih tua dari aksi pengguna.
pub(crate) fn from_server(st: &mut Store, emails: &[Email]) -> Result<(), String> {
    st.upsert_emails(emails)?;
    let ids: std::collections::HashSet<&str> = emails.iter().map(|m| m.id.as_str()).collect();
    for op in st.ops()? {
        if EMAIL_KINDS.contains(&op.kind.as_str()) && op.payload["id"].as_str().is_some_and(|id| ids.contains(id)) {
            apply_local(st, &op.kind, &op.payload)?;
        }
    }
    Ok(())
}

fn before(op: &Op) -> Option<Email> {
    serde_json::from_value(op.payload["before"].clone()).ok()
}

/// Jam komputer yang mundur tidak boleh menahan pemindahan lebih lama dari seharusnya.
fn move_held(op: &Op) -> bool {
    op.kind == "move" && held_for(op).is_some_and(|left| left <= MOVE_HOLD)
}

/// Pemindahan yang ditahan boleh dikirim sekarang juga.
pub fn release_moves(st: &Store) -> Result<(), String> {
    for mut op in st.ops()?.into_iter().filter(|o| o.kind == "move" && held_for(o).is_some()) {
        op.payload["sendAfter"] = json!("1970-01-01T00:00:00Z");
        st.set_op_payload(op.id, &op.payload)?;
    }
    Ok(())
}

/// Ada pemindahan yang belum sampai ke server.
pub fn moving(st: &Store) -> Result<bool, String> {
    Ok(st.ops()?.iter().any(|o| o.kind == "move"))
}

/// Antrean untuk putaran sinkron, sudah diringkas. Email keluar punya jalur sendiri di `outbox::send_due`,
/// dan pemindahan yang masih ditahan menunggu putaran berikutnya.
pub fn ready(st: &Store) -> Result<Vec<Op>, String> {
    let mut ops: Vec<Op> = st.ops()?.into_iter().filter(|o| o.kind != "send").collect();
    let stale = redundant(&ops);
    // Mulai dari yang terbaru, supaya aksi yang tersisa membawa keadaan paling awal.
    for id in stale.iter().rev() {
        let Some(i) = ops.iter().position(|o| o.id == *id) else { continue };
        let old = ops.remove(i);
        if let Some(next) = ops[i..].iter_mut().find(|o| replaces(o, &old)) {
            next.payload["before"] = old.payload["before"].clone();
            st.set_op_payload(next.id, &next.payload)?;
        }
        st.delete_op(old.id)?;
    }
    let mut out = Vec::new();
    for op in ops {
        // Diurungkan sebelum terkirim: emailnya masih di folder asalnya.
        let undone = op.kind == "move" && op.payload["sendAfter"].is_string() && before(&op).is_some_and(|m| m.mailbox_ids.len() == 1 && op.payload["mailbox"] == json!(m.mailbox_ids[0]));
        // Pemindahan yang terputus bisa sudah sampai sebagian: server yang membereskannya.
        if undone && st.meta(&crate::imap::trail_key(op.payload["id"].as_str().unwrap_or_default()))?.is_none() {
            st.delete_op(op.id)?;
        } else if !move_held(&op) {
            out.push(op);
        }
    }
    Ok(out)
}

/// Masukkan email ke antrean, ditahan dulu selama `hold_seconds` atau sampai `send_at`. Mengembalikan id antreannya.
pub fn queue_send(st: &Store, account: &str, mut message: Outgoing) -> Result<i64, String> {
    let hold = chrono::Utc::now() + chrono::Duration::seconds(message.hold_seconds as i64);
    let stamp = |at: chrono::DateTime<chrono::Utc>| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    message.send_at = match message.send_at.as_deref().filter(|t| !t.is_empty()) {
        Some(text) => Some(stamp(crate::outbox::send_time(text, chrono::Utc::now())?)),
        None => None,
    };
    let domain = account.split('@').nth(1).unwrap_or("lettra.local");
    message.message_id = format!("{}@{domain}", crate::auth::pkce::random_token());
    let original = std::mem::take(&mut message.html);
    message.html = crate::sanitize::clean(&original, true);
    let mut payload = serde_json::to_value(&message).map_err(|e| e.to_string())?;
    payload["account"] = json!(account);
    // Penanda tanda tangan hilang saat dibersihkan, padahal dipakai kalau email dibuka lagi.
    payload["draftHtml"] = json!(original);
    if let Some(at) = &message.send_at {
        payload["sendAfter"] = json!(at);
    } else if message.hold_seconds > 0 {
        payload["sendAfter"] = json!(stamp(hold));
    }
    st.push_op("send", &payload)
}

/// Hentikan email di antrean dan kembalikan isinya untuk jendela tulis. Emailnya tetap di Kotak Keluar
/// sampai jendela tulis terbuka, supaya tidak hilang kalau aplikasi tertutup di antaranya.
pub fn cancel_send(st: &Store, id: i64) -> Result<Value, String> {
    let op = st.ops()?.into_iter().find(|o| o.id == id && o.kind == "send").ok_or("Email sudah terkirim dan tidak bisa dibatalkan")?;
    crate::store::readable(&op.payload)?;
    if op.error.is_none() {
        if held_for(&op).is_none() {
            return Err("Email sudah mulai dikirim dan tidak bisa dibatalkan".into());
        }
        st.set_op_error(id, "Pengiriman dibatalkan")?;
    }
    let mut message = op.payload;
    if message["draftHtml"].is_string() {
        message["html"] = message["draftHtml"].take();
    }
    Ok(message)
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

/// Catatan bahwa item baru sedang atau pernah dikirim: isinya, menurut id sementaranya. Tetap ada bila hasilnya tidak
/// diketahui, jadi hapusan sesudahnya tahu bahwa itemnya mungkin sudah ada di server.
pub(crate) fn making_key(temp: &str) -> String {
    format!("making.{temp}")
}

/// Id sementara bila `op` membuat item baru.
pub(crate) fn creates(op: &Op) -> Option<&str> {
    let filled = |k: &str| op.payload[k].as_str().filter(|v| !v.is_empty());
    filled("tempId").filter(|_| matches!(op.kind.as_str(), "contact_save" | "event_save") && filled("id").is_none())
}

pub(crate) fn making(store: &Db, op: &Op) -> Result<(), Error> {
    Ok(match creates(op) {
        Some(temp) => db(store).set_meta(&making_key(temp), &op.payload.to_string())?,
        None => (),
    })
}

/// Dipanggil setelah pengiriman. Catatannya dibuang kalau hasilnya jelas.
pub(crate) fn made<T>(store: &Db, op: &Op, result: &Result<T, Error>) -> Result<(), Error> {
    Ok(match creates(op) {
        Some(temp) if matches!(result, Ok(_) | Err(Error::Rejected(_))) => db(store).remove_meta(&making_key(temp))?,
        _ => (),
    })
}

/// Isian hapusan untuk item baru yang mungkin sudah telanjur dibuat. None: belum pernah dikirim.
pub(crate) fn unmake(st: &Store, save_kind: &str, temp: &str) -> Result<Option<Value>, String> {
    let Some(sent) = st.meta(&making_key(temp))?.and_then(|v| serde_json::from_str::<Value>(&v).ok()) else { return Ok(None) };
    Ok(Some(json!({ "id": temp, "made": sent, "notify": save_kind == "event_save" && invited(&sent) })))
}

/// Undangannya terkirim bersama pembuatannya, jadi pembatalannya juga.
fn invited(sent: &Value) -> bool {
    serde_json::from_value::<crate::calendar::EventInput>(sent.clone()).is_ok_and(|i| crate::calendar::notify(&i) != crate::calendar::Notify::None)
}

pub async fn execute(s: &Session, store: &Db, op: &Op) -> Result<(), Error> {
    making(store, op)?;
    let result = run(s, store, op).await;
    made(store, op, &result)?;
    result
}

/// Id di server untuk item yang dihapus. None: pembuatannya ternyata tidak pernah sampai.
async fn to_delete(s: &Session, account: &str, kind: &str, op: &Op) -> Result<Option<String>, Error> {
    let id = op.payload["id"].as_str().unwrap_or_default();
    if !op.payload["made"].is_object() {
        return Ok(Some(id.to_string()));
    }
    crate::jmap::id_by_uid(s, kind, account, &crate::dav::uid_for(account, id)).await
}

async fn run(s: &Session, store: &Db, op: &Op) -> Result<(), Error> {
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
            // Email yang juga ada di folder lain cukup dikeluarkan dari Sampah atau Junk.
            let boxes = before(op).map(|m| m.mailbox_ids).unwrap_or_default();
            if boxes.len() > 1 {
                let bins: Vec<String> = db(store).mailboxes()?.into_iter().filter(|b| matches!(b.role.as_deref(), Some("trash" | "junk")) && boxes.contains(&b.id)).map(|b| b.id).collect();
                if !bins.is_empty() && bins.len() < boxes.len() {
                    let patch: serde_json::Map<String, Value> = bins.iter().map(|b| (format!("mailboxIds/{b}"), Value::Null)).collect();
                    let r = s.call("Email/set", json!({ "update": { id: patch } })).await?;
                    return rejected(&r, "notUpdated", id);
                }
            }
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
        "contact_save" => {
            let input: crate::contacts::ContactInput = serde_json::from_value(op.payload.clone()).map_err(|e| Error::Rejected(e.to_string()))?;
            let account = s.account_for(crate::jmap::CONTACTS).unwrap_or(&s.account_id).to_string();
            let before = serde_json::from_value::<crate::contacts::Contact>(op.payload["before"].clone()).ok();
            let uid = crate::dav::uid_for(&account, &temp_of(&op.payload));
            let saved = crate::contacts::save(s, store, &account, &input, before.as_ref(), &uid).await?;
            after_create(store, op, &saved.id)
        }
        "contact_delete" => {
            let account = s.account_for(crate::jmap::CONTACTS).unwrap_or(&s.account_id).to_string();
            match to_delete(s, &account, "ContactCard", op).await? {
                Some(id) => crate::contacts::delete(s, store, &account, &id).await,
                None => Ok(()),
            }
        }
        "event_save" => {
            let input: crate::calendar::EventInput = serde_json::from_value(op.payload.clone()).map_err(|e| Error::Rejected(e.to_string()))?;
            let account = s.account_for(crate::jmap::CALENDARS).unwrap_or(&s.account_id).to_string();
            if crate::occurrence::split(id).is_some() {
                return crate::occurrence::save(s, store, &account, &op.payload).await;
            }
            let uid = crate::dav::uid_for(&account, &temp_of(&op.payload));
            let saved = crate::calendar::save_as(s, store, &account, &input, &uid).await?;
            after_create(store, op, &saved.id)
        }
        "event_delete" => {
            let account = s.account_for(crate::jmap::CALENDARS).unwrap_or(&s.account_id).to_string();
            let tell = op.payload["notify"].as_bool().unwrap_or(false);
            if crate::occurrence::split(id).is_some() {
                return crate::occurrence::delete(s, store, &account, id, tell).await;
            }
            match to_delete(s, &account, "CalendarEvent", op).await? {
                Some(id) => crate::calendar::delete(s, store, &account, &id, tell).await,
                None => Ok(()),
            }
        }
        other => Err(Error::Rejected(format!("Aksi tidak dikenal: {other}"))),
    }
}

/// Id sementara item baru. Tanpa itu (tidak pernah dari antrean sungguhan) uid-nya acak.
fn temp_of(p: &Value) -> String {
    p["tempId"].as_str().filter(|t| !t.is_empty()).map_or_else(crate::auth::pkce::random_token, str::to_string)
}

/// Setelah item baru dibuat di server sebagai `id`: baris sementara di cache dibuang, dan suntingan atau hapusan yang
/// datang selama pengiriman antre lagi sebagai perubahan atas item itu.
pub(crate) fn after_create(store: &Db, op: &Op, id: &str) -> Result<(), Error> {
    let sent = &op.payload;
    let Some(temp) = sent["tempId"].as_str().filter(|t| !t.is_empty()) else { return Ok(()) };
    if sent["id"].as_str().is_some_and(|i| !i.is_empty()) {
        return Ok(());
    }
    let mut st = db(store);
    st.delete_contacts(&[temp.to_string()])?;
    st.delete_events(&[temp.to_string()])?;
    let event = op.kind == "event_save";
    let read = |p: &Value| serde_json::from_value::<crate::calendar::EventInput>(p.clone()).map_err(|e| e.to_string());
    let (kind, p) = match st.ops()?.into_iter().find(|o| o.id == op.id).map(|o| o.payload) {
        Some(p) if p == *sent => return Ok(()),
        Some(p) if event => {
            let now = crate::calendar::local_event(&read(sent)?, id, None);
            ("event_save", serde_json::to_value(crate::calendar::as_edit(&read(&p)?, &now)).map_err(|e| e.to_string())?)
        }
        Some(mut p) => {
            let input: crate::contacts::ContactInput = serde_json::from_value(sent.clone()).map_err(|e| Error::Rejected(e.to_string()))?;
            p["id"] = json!(id);
            p["tempId"] = Value::Null;
            p["before"] = serde_json::to_value(crate::contacts::parse_contact(&crate::contacts::build_create(&input, ""))).unwrap_or_default();
            ("contact_save", p)
        }
        None => (if event { "event_delete" } else { "contact_delete" }, json!({ "id": id, "notify": event && invited(sent) })),
    };
    // Hapusannya sudah antre dengan id sementara: cukup diarahkan ke id aslinya.
    if let Some(o) = st.ops()?.into_iter().find(|o| o.kind == kind && o.payload["made"].is_object() && o.payload["id"] == json!(temp)) {
        apply_local(&mut st, kind, &p)?;
        return Ok(st.set_op_payload(o.id, &p)?);
    }
    apply_local(&mut st, kind, &p)?;
    st.push_op(kind, &p)?;
    Ok(())
}

/// Aksi email yang lewat antrean (selain kirim).
pub(crate) const EMAIL_KINDS: [&str; 6] = ["flag", "seen", "move", "destroy", "label", "junk"];

/// Aksi dengan kunci yang sama atas email yang sama: cukup yang terakhir yang dikirim.
fn coalesce_key(op: &Op) -> Option<String> {
    let id = op.payload["id"].as_str()?;
    match op.kind.as_str() {
        "flag" | "seen" | "move" | "junk" => Some(format!("{}:{id}", op.kind)),
        "label" => Some(format!("label:{}:{id}", op.payload["label"].as_str().unwrap_or_default())),
        _ => None,
    }
}

/// Aksi yang tidak perlu dikirim lagi: tertimpa aksi sejenis yang lebih baru
/// (tandai dibaca lalu belum dibaca, pindah dua kali), atau emailnya dihapus sesudahnya.
pub fn redundant(ops: &[Op]) -> Vec<i64> {
    let mut out = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        if !EMAIL_KINDS.contains(&op.kind.as_str()) || op.kind == "destroy" {
            continue;
        }
        if ops[i + 1..].iter().any(|o| replaces(o, op)) {
            out.push(op.id);
        }
    }
    out
}

/// `new` membuat `old` tidak perlu dikirim atau dikembalikan lagi.
fn replaces(new: &Op, old: &Op) -> bool {
    let key = coalesce_key(old);
    (key.is_some() && coalesce_key(new) == key) || (new.kind == "destroy" && new.payload["id"].as_str() == Some(old.payload["id"].as_str().unwrap_or_default()))
}

/// Kembalikan email di cache ke keadaan sebelum aksi yang ditolak server. `false`: keadaan sebelumnya
/// tidak diketahui (antrean dari versi lama), jadi foldernya harus disinkron ulang.
pub(crate) fn undo_local(st: &mut Store, op: &Op) -> Result<bool, String> {
    if let Some(mut next) = st.ops()?.into_iter().find(|o| o.id > op.id && replaces(o, op)) {
        // Sudah diubah lagi oleh pengguna: aksi itu yang mewarisi keadaan awalnya.
        next.payload["before"] = op.payload["before"].clone();
        st.set_op_payload(next.id, &next.payload)?;
        return Ok(true);
    }
    let Some(old) = before(op) else { return Ok(false) };
    if op.kind == "destroy" {
        st.upsert_emails(&[old])?;
        return Ok(true);
    }
    // Sinkron sudah lebih dulu membuangnya: emailnya memang tidak ada lagi di server.
    let Some(mut m) = st.email(&old.id)? else { return Ok(true) };
    let had = |key: &str| old.keywords.iter().any(|k| k == key);
    match op.kind.as_str() {
        "flag" => m.flagged = old.flagged,
        "seen" => m.unread = old.unread,
        "move" => m.mailbox_ids = old.mailbox_ids.clone(),
        "label" => {
            let key = format!("$label-{}", op.payload["label"].as_str().unwrap_or_default());
            return st.set_keyword(&old.id, &key, had(&key)).map(|_| true);
        }
        "junk" => {
            for key in ["$junk", "$notjunk"] {
                st.set_keyword(&old.id, key, had(key))?;
            }
            return Ok(true);
        }
        _ => return Ok(false),
    }
    st.upsert_emails(&[m])?;
    Ok(true)
}

/// Email yang dihapus di server sejak sync terakhir, tanpa mengubah cache.
/// `None` kalau tidak bisa dipastikan: antrean lalu dikirim seperti biasa.
async fn destroyed_on_server(s: &Session, store: &Db) -> Option<std::collections::HashSet<String>> {
    let mut since = db(store).meta(crate::sync::EMAIL_STATE).ok()??;
    let mut out = std::collections::HashSet::new();
    for _ in 0..20 {
        let r = s.call("Email/changes", json!({ "sinceState": since, "maxChanges": 500 })).await.ok()?;
        out.extend(r["destroyed"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).map(str::to_string));
        if r["hasMoreChanges"] != json!(true) {
            return Some(out);
        }
        since = r["newState"].as_str()?.to_string();
    }
    Some(out)
}

/// Subjek email dari cache, untuk pesan ke pengguna.
pub(crate) fn subject_of(store: &Db, id: &str) -> String {
    let subject = db(store).email(id).ok().flatten().map(|m| m.subject).unwrap_or_default();
    if subject.trim().is_empty() { "-".into() } else { subject }
}

/// Menjalankan antrean berurutan. Sebelum itu antrean diringkas, dan aksi atas email
/// yang sudah dihapus di server dibuang. Aksi yang ditolak dibatalkan. Mengembalikan pesan untuk pengguna.
pub async fn flush(s: &Session, store: &Db) -> Result<Vec<String>, Error> {
    let queued = ready(&db(store))?;
    if queued.is_empty() {
        return Ok(Vec::new());
    }
    let gone = if queued.iter().any(|o| EMAIL_KINDS.contains(&o.kind.as_str())) {
        destroyed_on_server(s, store).await.unwrap_or_default()
    } else {
        Default::default()
    };
    let mut problems = Vec::new();
    // Satu email cukup satu pesan, walau ada beberapa aksi atasnya.
    let mut reported = std::collections::HashSet::new();
    for op in queued {
        let id = op.payload["id"].as_str().unwrap_or_default();
        if EMAIL_KINDS.contains(&op.kind.as_str()) && gone.contains(id) {
            // Menghapus email yang sudah tidak ada berarti tujuannya sudah tercapai.
            if op.kind != "destroy" && reported.insert(id.to_string()) {
                problems.push(format!("Email \"{}\" sudah dihapus di server, perubahan dibatalkan", subject_of(store, id)));
            }
            db(store).delete_op(op.id)?;
            continue;
        }
        match execute(s, store, &op).await {
            Ok(()) => db(store).delete_op(op.id)?,
            Err(Error::Rejected(m)) => {
                let shown = if EMAIL_KINDS.contains(&op.kind.as_str()) {
                    format!("Perubahan pada \"{}\" ditolak server: {m}", subject_of(store, id))
                } else {
                    m.clone()
                };
                problems.push(shown);
                let st = db(store);
                st.delete_op(op.id)?;
                // Perubahan lokal dibatalkan dengan sync ulang penuh.
                st.remove_meta(state_key(&op.kind))?;
            }
            Err(other) => return Err(other),
        }
    }
    Ok(problems)
}

/// Satu pesan untuk status bar: pesan pertama, plus jumlah sisanya.
pub fn summary(problems: &[String]) -> Option<String> {
    let first = problems.first()?;
    Some(if problems.len() > 1 { format!("{first} (dan {} lainnya)", problems.len() - 1) } else { first.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(id: i64, kind: &str, payload: Value) -> Op {
        Op { id, kind: kind.into(), payload, error: None }
    }

    #[test]
    fn identitas_yang_sudah_dihapus_tidak_diganti_diam_diam() {
        let list = [json!({ "id": "a", "email": "utama@x.test" }), json!({ "id": "b", "email": "tim@x.test" })];
        assert_eq!(super::pick_identity(&list, "b").unwrap()["email"], "tim@x.test");
        assert_eq!(super::pick_identity(&list, "").unwrap()["email"], "utama@x.test");
        assert!(matches!(super::pick_identity(&list, "hilang"), Err(crate::jmap::Error::Rejected(_))));
        assert!(super::pick_identity(&[], "").is_err());
    }

    #[test]
    fn antrean_diringkas() {
        let ops = vec![
            op(1, "seen", json!({ "id": "a", "value": true })),
            op(2, "move", json!({ "id": "a", "mailbox": "arsip" })),
            op(3, "seen", json!({ "id": "a", "value": false })),
            op(4, "move", json!({ "id": "a", "mailbox": "proyek" })),
            op(5, "label", json!({ "id": "a", "label": "x", "value": true })),
            op(6, "label", json!({ "id": "a", "label": "y", "value": true })),
            op(7, "flag", json!({ "id": "b", "value": true })),
            op(8, "destroy", json!({ "id": "b" })),
            op(9, "send", json!({ "subject": "s" })),
            op(10, "flag", json!({ "id": "c", "value": true })),
        ];
        assert_eq!(redundant(&ops), vec![1, 2, 7]);
    }

    fn mail_store() -> Store {
        let mut st = Store::memory().unwrap();
        st.upsert_emails(&[Email { id: "a".into(), received_at: "2026-12-01T00:00:00Z".into(), mailbox_ids: vec!["inbox".into()], unread: true, keywords: vec!["$label-x".into()], ..Default::default() }]).unwrap();
        st
    }
    fn move_to(st: &mut Store, folder: &str, hold: bool) {
        queue_email(st, "move", json!({ "id": "a", "mailbox": folder }), hold).unwrap();
    }

    #[test]
    fn pemindahan_ditahan_sampai_tidak_bisa_diurungkan() {
        let mut st = mail_store();
        move_to(&mut st, "arsip", true);
        queue_email(&mut st, "seen", json!({ "id": "a", "value": true }), true).unwrap();
        assert_eq!(st.email("a").unwrap().unwrap().mailbox_ids, ["arsip"], "layar langsung berubah");
        let kinds = |st: &Store| ready(st).unwrap().into_iter().map(|o| o.kind).collect::<Vec<_>>();
        assert_eq!(kinds(&st), ["seen"], "aksi lain tidak ikut menunggu");
        assert!(moving(&st).unwrap());
        release_moves(&st).unwrap();
        assert_eq!(kinds(&st), ["move", "seen"]);
        // Jam komputer mundur jauh.
        let mut op = st.ops().unwrap().remove(0);
        op.payload["sendAfter"] = json!("2999-01-01T00:00:00Z");
        st.set_op_payload(op.id, &op.payload).unwrap();
        assert_eq!(kinds(&st), ["move", "seen"]);
    }

    #[test]
    fn pemindahan_yang_diurungkan_tidak_dikirim() {
        let mut st = mail_store();
        move_to(&mut st, "arsip", true);
        assert!(ready(&st).unwrap().is_empty());
        move_to(&mut st, "inbox", true);
        assert!(ready(&st).unwrap().is_empty());
        assert!(st.ops().unwrap().is_empty());
        assert_eq!(st.email("a").unwrap().unwrap().mailbox_ids, ["inbox"]);
        // Tanpa penahanan (JMAP), pemindahan pertama bisa saja sudah sampai, jadi kebalikannya tetap dikirim.
        move_to(&mut st, "arsip", false);
        move_to(&mut st, "inbox", false);
        assert_eq!(ready(&st).unwrap().len(), 1);
    }

    #[test]
    fn dihapus_selama_ditahan_hanya_mengirim_penghapusan() {
        let mut st = mail_store();
        move_to(&mut st, "sampah", true);
        queue_email(&mut st, "destroy", json!({ "id": "a" }), false).unwrap();
        let left = ready(&st).unwrap();
        assert_eq!(left.iter().map(|o| o.kind.as_str()).collect::<Vec<_>>(), ["destroy"]);
        assert_eq!(st.ops().unwrap().len(), 1);
        // Penghapusan ditolak: kembali ke folder asalnya, bukan ke Sampah.
        assert!(undo_local(&mut st, &left[0]).unwrap());
        assert_eq!(st.email("a").unwrap().unwrap().mailbox_ids, ["inbox"]);
    }

    #[test]
    fn aksi_yang_ditolak_dikembalikan() {
        let mut st = mail_store();
        let start = st.email("a").unwrap().unwrap();
        for (kind, p) in [
            ("flag", json!({ "id": "a", "value": true })),
            ("seen", json!({ "id": "a", "value": true })),
            ("move", json!({ "id": "a", "mailbox": "arsip" })),
            ("label", json!({ "id": "a", "label": "x", "value": false })),
            ("junk", json!({ "id": "a", "value": true })),
            ("destroy", json!({ "id": "a" })),
        ] {
            queue_email(&mut st, kind, p, false).unwrap();
            assert_ne!(st.email("a").unwrap(), Some(start.clone()), "{kind}");
            let op = ready(&st).unwrap().remove(0);
            assert!(undo_local(&mut st, &op).unwrap(), "{kind}");
            assert_eq!(st.email("a").unwrap(), Some(start.clone()), "{kind}");
            st.delete_op(op.id).unwrap();
        }
        // Yang dikembalikan adalah keadaan sebelum aksi pertama yang diringkas.
        move_to(&mut st, "arsip", false);
        move_to(&mut st, "proyek", false);
        let op = ready(&st).unwrap().remove(0);
        assert!(undo_local(&mut st, &op).unwrap());
        assert_eq!(st.email("a").unwrap(), Some(start));
    }

    #[test]
    fn penolakan_tidak_menimpa_aksi_yang_lebih_baru() {
        let mut st = mail_store();
        move_to(&mut st, "arsip", false);
        let first = ready(&st).unwrap().remove(0);
        // Pengguna memindahkan lagi selama yang pertama dikirim.
        move_to(&mut st, "proyek", false);
        assert!(undo_local(&mut st, &first).unwrap());
        assert_eq!(st.email("a").unwrap().unwrap().mailbox_ids, ["proyek"]);
        st.delete_op(first.id).unwrap();
        let second = ready(&st).unwrap().remove(0);
        assert!(undo_local(&mut st, &second).unwrap());
        assert_eq!(st.email("a").unwrap().unwrap().mailbox_ids, ["inbox"]);
        // Antrean dari versi lama tidak menyimpan keadaan sebelumnya.
        assert!(!undo_local(&mut st, &op(99, "move", json!({ "id": "a", "mailbox": "arsip" }))).unwrap());
    }

    #[test]
    fn ringkasan_pesan() {
        assert_eq!(summary(&[]), None);
        assert_eq!(summary(&["a".into()]).unwrap(), "a");
        assert_eq!(summary(&["a".into(), "b".into(), "c".into()]).unwrap(), "a (dan 2 lainnya)");
    }

    #[test]
    fn tunda_dan_urungkan_kirim() {
        let st = Store::memory().unwrap();
        let mail = |subject: &str, hold: u32| Outgoing { to: "budi@x.test".into(), subject: subject.into(), html: "<p>Isi</p><div data-signature>Uji</div>".into(), hold_seconds: hold, ..Default::default() };
        let a = queue_send(&st, "uji@x.test", mail("A", 10)).unwrap();
        let b = queue_send(&st, "uji@x.test", mail("B", 10)).unwrap();
        let c = queue_send(&st, "uji@x.test", mail("C", 0)).unwrap();
        let ids = || crate::outbox::due(&st).unwrap().iter().map(|o| o.id).collect::<Vec<_>>();
        assert_eq!(ids(), [c], "yang ditunda belum boleh dikirim");

        // Yang batal hanya yang ditunjuk, isinya utuh, dan tetap tersimpan sampai dibuang.
        let back = cancel_send(&st, a).unwrap();
        assert_eq!((back["subject"].as_str(), back["html"].as_str()), (Some("A"), Some("<p>Isi</p><div data-signature>Uji</div>")));
        assert_eq!(st.ops().unwrap().len(), 3);
        assert_eq!(cancel_send(&st, a).unwrap()["subject"], "A");

        // Waktunya habis: B dikirim dan tidak bisa dibatalkan lagi, A tidak ikut.
        for op in st.ops().unwrap() {
            let mut p = op.payload.clone();
            p["sendAfter"] = json!("2020-01-01T00:00:00Z");
            st.set_op_payload(op.id, &p).unwrap();
        }
        assert_eq!(ids(), [b, c]);
        assert!(cancel_send(&st, b).unwrap_err().contains("mulai dikirim"));
        st.delete_op(b).unwrap();
        assert!(cancel_send(&st, b).unwrap_err().contains("sudah terkirim"));
    }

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

    #[test]
    fn kontak_baru_dan_ubah_di_cache_lewat_id_sementara() {
        let mut st = Store::memory().unwrap();
        st.set_meta("defaultAddressBook", "b").unwrap();
        let p = json!({ "id": null, "tempId": "local-1", "name": "Budi", "emails": [{ "value": "budi@x.test" }], "phones": [], "organization": "" });
        let back: crate::contacts::ContactInput = serde_json::from_value(p.clone()).unwrap();
        assert_eq!(back.name, "Budi");
        assert_eq!(local_id(&p), "local-1");
        apply_local(&mut st, "contact_save", &p).unwrap();
        let c = st.contacts(None).unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].id, "local-1");
        assert_eq!(c[0].address_book_id, "b");
        assert_eq!(c[0].emails[0].value, "budi@x.test");

        let mut ubah = p.clone();
        ubah["name"] = json!("Budi S");
        apply_local(&mut st, "contact_save", &ubah).unwrap();
        let c = st.contacts(None).unwrap();
        assert_eq!((c.len(), c[0].name.as_str()), (1, "Budi S"));

        apply_local(&mut st, "contact_delete", &json!({ "id": "local-1" })).unwrap();
        assert!(st.contacts(None).unwrap().is_empty());
    }

    #[test]
    fn ubah_kontak_server_mempertahankan_uid() {
        let mut st = Store::memory().unwrap();
        st.upsert_contacts(&[crate::contacts::Contact { id: "k1".into(), uid: "u1".into(), name: "Lama".into(), address_book_id: "b".into(), kind: "individual".into(), ..Default::default() }]).unwrap();
        apply_local(&mut st, "contact_save", &json!({ "id": "k1", "name": "Baru" })).unwrap();
        let c = st.contacts(None).unwrap();
        assert_eq!((c[0].uid.as_str(), c[0].name.as_str(), c[0].address_book_id.as_str()), ("u1", "Baru", "b"));
    }

    #[test]
    fn acara_baru_ubah_dan_hapus_di_cache() {
        let mut st = Store::memory().unwrap();
        let p = json!({ "id": null, "tempId": "local-9", "calendarId": "c", "title": "Rapat", "start": "2026-12-10T09:00:00",
            "timeZone": "Asia/Jakarta", "duration": "PT1H", "allDay": false, "repeat": "weekly", "repeatCount": 2, "alertMinutes": 10 });
        let back: crate::calendar::EventInput = serde_json::from_value(p.clone()).unwrap();
        assert_eq!(back.alert_minutes, Some(10));
        apply_local(&mut st, "event_save", &p).unwrap();
        let e = st.event("local-9").unwrap().unwrap();
        assert_eq!(e.title, "Rapat");
        assert_eq!(e.calendar_id, "c");
        assert_eq!(e.rules.len(), 1);
        assert_eq!(e.alerts[0].offset_seconds, -600);
        apply_local(&mut st, "event_delete", &json!({ "id": "local-9" })).unwrap();
        assert!(st.event("local-9").unwrap().is_none());
    }

    #[test]
    fn ubah_acara_tanpa_peserta_mempertahankan_peserta_lama() {
        let mut st = Store::memory().unwrap();
        let mut lama = crate::calendar::parse_event(&json!({ "id": "e1", "uid": "u", "calendarIds": { "c": true }, "title": "A", "start": "2026-12-10T09:00:00", "duration": "PT1H",
            "participants": { "p1": { "email": "budi@x.test", "roles": { "owner": true } } } }));
        lama.organizer_email = "budi@x.test".into();
        st.upsert_events(&[lama]).unwrap();
        apply_local(&mut st, "event_save", &json!({ "id": "e1", "calendarId": "c", "title": "B", "start": "2026-12-10T09:00:00", "duration": "PT1H", "allDay": false, "repeat": "none" })).unwrap();
        let e = st.event("e1").unwrap().unwrap();
        assert_eq!((e.title.as_str(), e.uid.as_str(), e.participants.len(), e.organizer_email.as_str()), ("B", "u", 1, "budi@x.test"));
    }

    #[test]
    fn kunci_state_per_jenis_dan_antrean_campuran_tetap_urut() {
        assert_eq!(state_key("contact_save"), "contactState");
        assert_eq!(state_key("event_delete"), "eventState");
        assert_eq!(state_key("flag"), "emailState");
        let st = Store::memory().unwrap();
        for k in ["flag", "contact_save", "send", "event_save", "contact_delete"] {
            st.push_op(k, &json!({ "id": k })).unwrap();
        }
        let kinds: Vec<String> = st.ops().unwrap().into_iter().map(|o| o.kind).collect();
        assert_eq!(kinds, ["flag", "contact_save", "send", "event_save", "contact_delete"]);
        let op = st.ops().unwrap()[1].clone();
        st.set_op_payload(op.id, &json!({ "id": null, "tempId": "local-2", "name": "X" })).unwrap();
        assert_eq!(st.ops().unwrap()[1].payload["tempId"], "local-2");
    }
}
