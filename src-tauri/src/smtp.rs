//! Mengirim email untuk akun IMAP/POP3: susun MIME, kirim lewat SMTP (465 atau 587),
//! lalu simpan salinan di folder Terkirim lewat IMAP APPEND.
use crate::jmap::Error;
use crate::mailconf::{ImapSession, MailConf};
use crate::ops::Outgoing;
use crate::store::{Op, Store};
use crate::sync::Db;
use lettre::message::header::{Bcc, ContentType, HeaderName, HeaderValue, Headers};
use lettre::message::{Attachment, Mailbox, Mailboxes, MultiPart, SinglePart};
use lettre::Message;

fn db(d: &Db) -> std::sync::MutexGuard<'_, Store> {
    d.lock().unwrap_or_else(|p| p.into_inner())
}

fn mailboxes(list: &str) -> Result<Option<Mailboxes>, Error> {
    let list = list.trim().trim_end_matches([',', ';']);
    if list.is_empty() {
        return Ok(None);
    }
    let mut out = Mailboxes::new();
    for item in list.split([',', ';']).map(str::trim).filter(|s| !s.is_empty()) {
        let wrong = |_| Error::Rejected(format!("Alamat tidak valid: {item}"));
        // Nama dipisah sendiri: nama seperti "Budi (IT) @ Kantor" ditolak pembaca header, padahal alamatnya benar.
        out.push(match item.rsplit_once('<') {
            Some((name, email)) => {
                let name = name.trim().trim_matches('"').trim();
                Mailbox::new(Some(name.to_string()).filter(|n| !n.is_empty()), email.trim().trim_end_matches('>').trim().parse().map_err(wrong)?)
            }
            None => Mailbox::new(None, item.parse().map_err(wrong)?),
        });
    }
    Ok(Some(out))
}

fn raw_header(name: &'static str, value: String) -> HeaderValue {
    HeaderValue::new(HeaderName::new_from_ascii_str(name), value)
}

fn content_type(mime: &str) -> ContentType {
    ContentType::parse(mime).unwrap_or(ContentType::parse("application/octet-stream").expect("mime tetap"))
}

/// Nama pengirim untuk akun IMAP disimpan di setelan lokal `displayName`.
pub fn sender(store: &Db, email: &str) -> Result<Mailbox, Error> {
    let name = db(store).meta("setting.displayName")?.unwrap_or_default();
    let addr = email.parse().map_err(|_| Error::Rejected(format!("Alamat tidak valid: {email}")))?;
    Ok(Mailbox::new(Some(name.trim().to_string()).filter(|n| !n.is_empty()), addr))
}

/// Susun email MIME. Lampiran dari email lain (`blob_id`) diambil dulu oleh pemanggil.
pub fn build(from: Mailbox, o: &Outgoing, files: &[(String, String, Vec<u8>, Option<String>)]) -> Result<Message, Error> {
    let mut b = Message::builder().from(from.clone()).subject(o.subject.clone()).message_id(Some(format!("<{}>", o.message_id)));
    let mut any = false;
    for (list, kind) in [(&o.to, 0), (&o.cc, 1), (&o.bcc, 2)] {
        if let Some(ms) = mailboxes(list)? {
            for m in ms {
                any = true;
                b = match kind {
                    0 => b.to(m),
                    1 => b.cc(m),
                    _ => b.bcc(m),
                };
            }
        }
    }
    if !any {
        return Err(Error::Rejected("Isi dulu penerimanya".into()));
    }
    if let Some(ms) = mailboxes(&o.reply_to)? {
        for m in ms {
            b = b.reply_to(m);
        }
    }
    if let Some(r) = o.in_reply_to.as_ref().map(|r| r.trim().trim_matches(['<', '>'])).filter(|r| !r.is_empty()) {
        b = b.in_reply_to(format!("<{r}>")).references(format!("<{r}>"));
    }
    if o.request_receipt {
        b = b.raw_header(raw_header("Disposition-Notification-To", from.email.to_string()));
    }
    match o.priority.as_str() {
        "high" => b = b.raw_header(raw_header("X-Priority", "1".into())),
        "low" => b = b.raw_header(raw_header("X-Priority", "5".into())),
        _ => {}
    }
    if !o.calendar.is_empty() {
        // RFC 6047: jenis balasannya juga ditulis di Content-Type.
        let reply = SinglePart::builder().header(content_type("text/calendar; method=REPLY; charset=UTF-8")).body(o.calendar.clone());
        let body = MultiPart::alternative().singlepart(SinglePart::plain(o.text.clone())).singlepart(reply);
        return b.multipart(body).map_err(|e| Error::Rejected(format!("Email gagal disusun: {e}")));
    }
    let (inline, attached): (Vec<_>, Vec<_>) = files.iter().partition(|f| f.3.is_some());
    let mut html_part = MultiPart::related().singlepart(SinglePart::html(o.html.clone()));
    for (_, mime, data, cid) in &inline {
        html_part = html_part.singlepart(Attachment::new_inline(cid.clone().unwrap_or_default()).body(data.clone(), content_type(mime)));
    }
    let alternative = MultiPart::alternative().singlepart(SinglePart::plain(o.text.clone())).multipart(html_part);
    let body = if attached.is_empty() {
        alternative
    } else {
        let mut mixed = MultiPart::mixed().multipart(alternative);
        for (name, mime, data, _) in attached {
            mixed = mixed.singlepart(Attachment::new(name.clone()).body(data.clone(), content_type(mime)));
        }
        mixed
    };
    b.multipart(body).map_err(|e| Error::Rejected(format!("Email gagal disusun: {e}")))
}

async fn files(s: &mut ImapSession, o: &Outgoing) -> Result<Vec<(String, String, Vec<u8>, Option<String>)>, Error> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut out = Vec::new();
    for a in &o.attachments {
        let data = if a.has_data() {
            STANDARD.decode(a.data.as_bytes()).map_err(|_| Error::Rejected(format!("Lampiran rusak: {}", a.name)))?
        } else if let Some(blob) = a.blob_id.as_deref().filter(|b| b.starts_with("imap:")) {
            crate::imap::attachment(s, blob).await?.2
        } else {
            return Err(Error::Rejected(format!("Lampiran tidak ditemukan: {}", a.name)));
        };
        out.push((a.name.clone(), a.mime.clone(), data, a.cid.clone()));
    }
    Ok(out)
}

/// Apakah email dengan Message-ID ini sudah ada di folder (percobaan sebelumnya berhasil).
async fn already_in(s: &mut ImapSession, folder: &str, message_id: &str) -> bool {
    if s.examine(folder).await.is_err() {
        return false;
    }
    let q = format!("HEADER Message-ID {}", crate::imap::quote(message_id));
    s.uid_search(q).await.map(|r| !r.is_empty()).unwrap_or(false)
}

pub async fn append(s: &mut ImapSession, folder: &str, flags: &str, raw: &[u8]) -> Result<(), Error> {
    s.append(folder, Some(flags), None, raw).await.map_err(|e| Error::Rejected(e.to_string()))
}

pub fn send_error(e: crate::mailconf::SmtpFail) -> Error {
    if e.permanent && e.message.starts_with("Login SMTP ditolak") {
        Error::Rejected(e.message)
    } else if e.permanent {
        Error::Rejected(format!("Server SMTP menolak: {}", e.message))
    } else {
        Error::Offline(format!("SMTP: {}", e.message))
    }
}

/// Akar percakapan email yang dibalas, dari cache: penerima dan folder Terkirim menyambungkan utas lewat References.
fn thread_root(store: &Store, o: &Outgoing) -> Option<String> {
    let parent = o.in_reply_to.as_deref()?.trim().trim_matches(['<', '>']);
    let root = store.email_by_message_id(parent, &[]).ok()??.thread_id.strip_prefix("t:")?.to_string();
    (root != parent && root.contains('@') && !root.contains(|c: char| c.is_whitespace() || c.is_control() || "<>".contains(c))).then(|| format!("<{root}> <{parent}>"))
}

/// Salinan untuk pemiliknya (Terkirim, Draft) mencantumkan Bcc. Jangan pernah dipakai untuk email yang dikirim:
/// `formatted()` dari lettre sengaja tanpa Bcc. Email terenkripsi tidak pernah punya Bcc (lihat `seal::check`).
fn own_copy(raw: Vec<u8>, bcc: &str) -> Result<Vec<u8>, Error> {
    let Some(list) = mailboxes(bcc)? else { return Ok(raw) };
    let mut h = Headers::new();
    h.set(Bcc::from(list));
    Ok([h.to_string().into_bytes(), raw].concat())
}

/// Susun lalu kirim lewat SMTP. Mengembalikan email yang terkirim (untuk disalin ke Terkirim).
/// `None`: email dari antrean (`op`) sudah dibuang pengguna.
pub async fn deliver(store: &Db, conf: &MailConf, password: &str, email: &str, op: Option<&Op>, o: &Outgoing, files: &[(String, String, Vec<u8>, Option<String>)]) -> Result<Option<Vec<u8>>, Error> {
    let mut message = build(sender(store, email)?, o, files)?;
    if let Some(refs) = thread_root(&db(store), o) {
        message.headers_mut().insert_raw(raw_header("References", refs));
    }
    let raw = crate::crypt::seal::apply_global(message.formatted(), o, email)?;
    let copy = own_copy(raw.clone(), &o.bcc)?;
    // Server yang tidak terjangkau dikenali sebelum email dicatat sedang dikirim, jadi tetap dicoba lagi sendiri.
    let mut c = crate::mailconf::smtp_open(&conf.smtp, password).await.map_err(send_error)?;
    if let Some(op) = op {
        if !crate::outbox::begin(store, op)? {
            return Ok(None);
        }
    }
    let result = crate::mailconf::smtp_send(&mut c, message.envelope(), &raw).await.map_err(send_error);
    if let Some(op) = op {
        crate::outbox::end(store, op, &result)?;
    }
    result.map(|()| Some(copy))
}

/// Lampiran yang ikut di antrean (base64). Akun POP3 tidak bisa mengambil lampiran dari server.
pub fn local_files(o: &Outgoing) -> Result<Vec<(String, String, Vec<u8>, Option<String>)>, Error> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    o.attachments
        .iter()
        .map(|a| {
            if !a.has_data() {
                return Err(Error::Rejected(format!("Lampiran tidak ditemukan: {}", a.name)));
            }
            let data = STANDARD.decode(a.data.as_bytes()).map_err(|_| Error::Rejected(format!("Lampiran rusak: {}", a.name)))?;
            Ok((a.name.clone(), a.mime.clone(), data, a.cid.clone()))
        })
        .collect()
}

/// Kirim satu email dari antrean.
pub async fn send_queued(s: &mut ImapSession, store: &Db, conf: &MailConf, password: &str, op: &Op) -> Result<(), Error> {
    let o: Outgoing = serde_json::from_value(op.payload.clone()).map_err(|e| Error::Rejected(e.to_string()))?;
    let email = op.payload["account"].as_str().unwrap_or_default().to_string();
    let sent = db(store).mailbox_by_role("sent")?.map(|m| m.id);
    if let Some(sent) = &sent {
        if already_in(s, sent, &o.message_id).await {
            return Ok(());
        }
    }
    let files = files(s, &o).await?;
    let Some(raw) = deliver(store, conf, password, &email, Some(op), &o, &files).await? else { return Ok(()) };
    // Gagal menyimpan salinan tidak membatalkan email yang sudah terkirim.
    let problem = match sent {
        Some(sent) => append(s, &sent, "(\\Seen)", &raw).await.err().map(|e| {
            let m = if let Error::Rejected(m) = e { m } else { e.to_string() };
            format!("Email sudah terkirim, tetapi salinannya gagal disimpan di folder Terkirim: {m}")
        }),
        None => Some("Email sudah terkirim, tetapi salinannya tidak disimpan karena akun ini tidak punya folder Terkirim".into()),
    };
    if let Some(m) = problem {
        crate::outbox::leave_note(store, &m);
    }
    Ok(())
}

/// Draft boleh tanpa penerima; MIME tetap butuh satu alamat, pakai alamat sendiri.
pub fn with_recipient(o: &Outgoing, email: &str) -> Outgoing {
    let mut draft = o.clone();
    if [&draft.to, &draft.cc, &draft.bcc].iter().all(|l| l.trim().is_empty()) {
        draft.to = email.to_string();
    }
    draft
}

/// Simpan draft ke folder Draft, ganti draft lama bila ada. Mengembalikan id `draft:<Message-ID>`
/// karena UID baru tidak selalu diketahui (tanpa UIDPLUS).
pub async fn save_draft(s: &mut ImapSession, store: &Db, email: &str, o: &Outgoing, replace: Option<&str>) -> Result<String, Error> {
    let drafts = db(store).mailbox_by_role("drafts")?.map(|m| m.id).ok_or_else(|| Error::Rejected("Folder Draft tidak ada".into()))?;
    let from = sender(store, email)?;
    let files = files(s, o).await?;
    let draft = with_recipient(o, email);
    let message = build(from, &draft, &files)?;
    append(s, &drafts, "(\\Seen \\Draft)", &own_copy(message.formatted(), &draft.bcc)?).await?;
    if let Some(old) = replace {
        // Draft barunya sudah tersimpan. Kalau ini dianggap gagal, setiap simpan otomatis menambah satu salinan lagi.
        let _ = destroy_draft(s, store, old).await;
    }
    Ok(format!("draft:{}", o.message_id))
}

pub async fn destroy_draft(s: &mut ImapSession, store: &Db, id: &str) -> Result<(), Error> {
    if let Some(mid) = id.strip_prefix("draft:") {
        let Some(drafts) = db(store).mailbox_by_role("drafts")?.map(|m| m.id) else { return Ok(()) };
        s.select(&drafts).await.map_err(|e| Error::Rejected(e.to_string()))?;
        let found: Vec<u32> = crate::imap::uid_search(s, &format!("HEADER Message-ID {}", crate::imap::quote(mid))).await?.into_iter().collect();
        if found.is_empty() {
            return Ok(());
        }
        let caps = crate::imap::caps(s).await;
        return crate::imap::expunge_uids(s, &found, caps.uidplus).await;
    }
    let Some((uv, uid, folder)) = crate::imap::parse_id(id) else { return Ok(()) };
    let mbox = s.select(folder).await.map_err(|e| Error::Rejected(e.to_string()))?;
    if mbox.uid_validity.unwrap_or(0) != uv {
        return Ok(());
    }
    let caps = crate::imap::caps(s).await;
    crate::imap::expunge_uids(s, &[uid], caps.uidplus).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keluar() -> Outgoing {
        Outgoing {
            to: "Sari <sari@contoh.test>, ani@contoh.test".into(),
            bcc: "rahasia@contoh.test".into(),
            subject: "Rapat ç".into(),
            html: "<p>Halo <img src=\"cid:logo\"></p>".into(),
            text: "Halo".into(),
            in_reply_to: Some("<m1@contoh.test>".into()),
            message_id: "abc@contoh.test".into(),
            request_receipt: true,
            priority: "high".into(),
            ..Default::default()
        }
    }

    #[test]
    fn nama_dengan_tanda_baca_tetap_diterima() {
        let list = mailboxes("Budi (IT) @ Kantor <budi@contoh.test>; \"Tim. Uji\" <uji@contoh.test>, sari@contoh.test,").unwrap().unwrap();
        let got: Vec<_> = list.iter().map(|m| (m.name.clone().unwrap_or_default(), m.email.to_string())).collect();
        let want = [("Budi (IT) @ Kantor", "budi@contoh.test"), ("Tim. Uji", "uji@contoh.test"), ("", "sari@contoh.test")];
        assert_eq!(got, want.map(|(n, e)| (n.to_string(), e.to_string())));
        assert!(mailboxes("bukan-email").is_err() && mailboxes("Budi <budi@>").is_err());
        let mail = Message::builder().from("a@contoh.test".parse().unwrap()).mailbox(lettre::message::header::To::from(list)).body(String::new()).unwrap();
        let raw = mail.formatted();
        let back = crate::mime::email_from(&raw, "x", "INBOX", "", 0, vec![]);
        assert_eq!(back.to, "Budi (IT) @ Kantor <budi@contoh.test>, Tim. Uji <uji@contoh.test>, sari@contoh.test");
    }

    #[test]
    fn email_disusun_lengkap_dan_bcc_tidak_tampil() {
        let from = Mailbox::new(Some("Budi".into()), "budi@contoh.test".parse().unwrap());
        let files = vec![
            ("logo.png".to_string(), "image/png".to_string(), vec![1, 2, 3], Some("logo".to_string())),
            ("a.pdf".to_string(), "application/pdf".to_string(), b"Hai".to_vec(), None),
        ];
        let m = build(from, &keluar(), &files).unwrap();
        let raw = String::from_utf8(m.formatted()).unwrap();
        assert!(raw.contains("Message-ID: <abc@contoh.test>"));
        assert!(raw.contains("In-Reply-To: <m1@contoh.test>"));
        assert!(raw.contains("Disposition-Notification-To: budi@contoh.test"));
        assert!(raw.contains("X-Priority: 1"));
        assert!(raw.contains("multipart/mixed") && raw.contains("multipart/related") && raw.contains("multipart/alternative"));
        assert!(raw.contains("Content-ID: <logo>"));
        assert!(!raw.contains("rahasia@contoh.test"), "Bcc tidak boleh ada di header");
        let env = m.envelope();
        assert_eq!(env.to().len(), 3, "Bcc tetap ada di amplop");
        // Isinya terbaca lagi oleh parser kita sendiri.
        let parsed = crate::mime::body_from(raw.as_bytes(), "x:").unwrap();
        assert_eq!(parsed.attachments.iter().filter(|a| a.name == "a.pdf").count(), 1);
    }

    /// Server SMTP tiruan untuk satu email. Mengembalikan (alamat RCPT, isi DATA).
    async fn smtp_once() -> (crate::mailconf::ServerConf, tokio::task::JoinHandle<(Vec<String>, String)>) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let conf = crate::mailconf::ServerConf { host: "127.0.0.1".into(), port: l.local_addr().unwrap().port(), security: crate::mailconf::Security::None, username: "u".into(), pinned_cert: None };
        let run = tokio::spawn(async move {
            let mut s = BufReader::new(l.accept().await.unwrap().0);
            s.write_all(b"220 siap\r\n").await.unwrap();
            let (mut rcpt, mut data, mut in_data) = (Vec::new(), String::new(), false);
            let mut line = String::new();
            while s.read_line(&mut line).await.unwrap_or(0) > 0 {
                let answer: &str = match line.trim_end() {
                    "." if in_data => {
                        s.write_all(b"250 diterima\r\n").await.unwrap();
                        return (rcpt, data);
                    }
                    _ if in_data => {
                        data.push_str(&line);
                        ""
                    }
                    l if l.starts_with("EHLO") => "250-tiruan\r\n250 AUTH PLAIN\r\n",
                    l if l.starts_with("AUTH") => "235 masuk\r\n",
                    l if l.starts_with("RCPT") => {
                        rcpt.push(l.to_string());
                        "250 ya\r\n"
                    }
                    "DATA" => {
                        in_data = true;
                        "354 lanjut\r\n"
                    }
                    _ => "250 ya\r\n",
                };
                s.write_all(answer.as_bytes()).await.unwrap();
                line.clear();
            }
            (rcpt, data)
        });
        (conf, run)
    }

    #[tokio::test]
    async fn bcc_hanya_di_salinan_sendiri_dan_utas_tetap_tersambung() {
        let (smtp, server) = smtp_once().await;
        let conf = MailConf { protocol: crate::mailconf::Protocol::Imap, incoming: smtp.clone(), smtp, pop_delete: false, ews_url: None };
        let store: Db = std::sync::Mutex::new(Store::memory().unwrap());
        let parent = b"Message-ID: <m1@contoh.test>\r\nReferences: <akar@contoh.test>\r\nSubject: x\r\n\r\nisi";
        let m = crate::mime::email_from(parent, "i1.5.INBOX", "INBOX", "2026-01-01T00:00:00Z", 1, vec![]);
        db(&store).upsert_emails(std::slice::from_ref(&m)).unwrap();
        db(&store).set_body(&m.id, &crate::mime::body_from(parent, "x:").unwrap()).unwrap();

        let copy = deliver(&store, &conf, "p", "budi@contoh.test", None, &keluar(), &[]).await.unwrap().unwrap();
        let (rcpt, wire) = server.await.unwrap();
        assert_eq!(rcpt.iter().filter(|r| r.contains("rahasia@contoh.test")).count(), 1);
        assert!(wire.contains("Subject:") && !wire.contains("rahasia@contoh.test") && !wire.to_lowercase().contains("bcc:"), "BCC bocor: {wire}");
        let copy = String::from_utf8(copy).unwrap();
        assert!(copy.starts_with("Bcc: rahasia@contoh.test\r\n"), "{copy}");
        assert!(wire.contains("References: <akar@contoh.test> <m1@contoh.test>"), "{wire}");
        assert_eq!(wire.matches("References:").count(), 1);
        assert_eq!(crate::mime::email_from(copy.as_bytes(), "y", "Sent", "", 1, vec![]).thread_id, m.thread_id);
    }

    /// Server SMTP tiruan untuk banyak koneksi. `mode`: "putus" menutup koneksi tanpa menjawab isi email, "diam" tidak pernah menyapa.
    async fn smtp_server(mode: &'static str) -> (MailConf, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let smtp = crate::mailconf::ServerConf { host: "127.0.0.1".into(), port: l.local_addr().unwrap().port(), security: crate::mailconf::Security::None, username: "u".into(), pinned_cert: None };
        let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = got.clone();
        tokio::spawn(async move {
            while let Ok((c, _)) = l.accept().await {
                let seen = seen.clone();
                tokio::spawn(async move {
                    let mut s = BufReader::new(c);
                    if mode == "diam" {
                        return tokio::time::sleep(std::time::Duration::from_secs(600)).await;
                    }
                    let _ = s.write_all(b"220 siap\r\n").await;
                    let (mut data, mut in_data, mut line) = (String::new(), false, String::new());
                    while s.read_line(&mut line).await.unwrap_or(0) > 0 {
                        let l = line.trim_end();
                        let answer = if in_data && l == "." {
                            seen.lock().unwrap().push(std::mem::take(&mut data));
                            in_data = false;
                            if mode == "putus" {
                                return;
                            }
                            "250 diterima\r\n"
                        } else if in_data {
                            data.push_str(&line);
                            ""
                        } else if l.starts_with("EHLO") {
                            "250-tiruan\r\n250 AUTH PLAIN\r\n"
                        } else if l.starts_with("AUTH") {
                            "235 masuk\r\n"
                        } else if l == "DATA" {
                            in_data = true;
                            "354 lanjut\r\n"
                        } else {
                            "250 ya\r\n"
                        };
                        let _ = s.write_all(answer.as_bytes()).await;
                        line.clear();
                    }
                });
            }
        });
        (MailConf { protocol: crate::mailconf::Protocol::Pop3, incoming: smtp.clone(), smtp, pop_delete: false, ews_url: None }, got)
    }

    fn antre(store: &Db, to: &str) -> i64 {
        crate::ops::queue_send(&db(store), "budi@contoh.test", Outgoing { to: to.into(), subject: "Uji".into(), html: "<p>Halo</p>".into(), text: "Halo".into(), ..Default::default() }).unwrap()
    }

    async fn putaran(store: &Db, conf: &MailConf) -> Option<Error> {
        crate::outbox::run_due(store, |op| async move { crate::pop3::send_queued(store, conf, "p", "budi@contoh.test", &op).await }).await.1
    }

    #[tokio::test]
    async fn jawaban_hilang_setelah_isi_dikirim_tidak_mengirim_dua_kali() {
        let (conf, got) = smtp_server("putus").await;
        let store: Db = std::sync::Mutex::new(Store::memory().unwrap());
        let id = antre(&store, "sari@contoh.test");
        for _ in 0..3 {
            putaran(&store, &conf).await;
        }
        assert_eq!(got.lock().unwrap().len(), 1, "email yang sama sampai lebih dari sekali");
        let op = db(&store).ops().unwrap().into_iter().find(|o| o.id == id).unwrap();
        assert!(op.error.unwrap().contains("terputus"), "pengguna yang memutuskan");
    }

    #[tokio::test]
    async fn server_tidak_terjangkau_dicoba_lagi_sendiri() {
        let (mut conf, got) = smtp_server("").await;
        let store: Db = std::sync::Mutex::new(Store::memory().unwrap());
        antre(&store, "sari@contoh.test");
        let port = std::mem::replace(&mut conf.smtp.port, 1);
        for _ in 0..3 {
            assert!(matches!(putaran(&store, &conf).await, Some(Error::Offline(_))));
        }
        conf.smtp.port = port;
        assert_eq!(putaran(&store, &conf).await, None);
        assert_eq!(got.lock().unwrap().len(), 1);
        assert!(db(&store).ops().unwrap().is_empty());
    }

    #[tokio::test]
    async fn alamat_yang_tidak_didukung_server_tidak_menahan_email_lain() {
        let (conf, got) = smtp_server("").await;
        let store: Db = std::sync::Mutex::new(Store::memory().unwrap());
        antre(&store, "jürgen@contoh.test");
        antre(&store, "sari@contoh.test");
        putaran(&store, &conf).await;
        assert_eq!(got.lock().unwrap().len(), 1);
        let left = db(&store).ops().unwrap();
        assert!(left.len() == 1 && left[0].error.is_some(), "{left:?}");
    }

    #[tokio::test]
    async fn server_yang_diam_tidak_menahan_antrean_selamanya() {
        let (conf, _) = smtp_server("diam").await;
        let store: Db = std::sync::Mutex::new(Store::memory().unwrap());
        antre(&store, "sari@contoh.test");
        let r = tokio::time::timeout(std::time::Duration::from_secs(20), putaran(&store, &conf)).await;
        assert!(matches!(r, Ok(Some(Error::Offline(_)))), "{r:?}");
    }

    #[test]
    fn lampiran_teks_sampai_tanpa_berubah() {
        for data in [&b"a\nb\n"[..], b"a\r\nb", b"#!/bin/sh\necho halo\n", b"a\rb", b"satu \n"] {
            let files = vec![("a.txt".to_string(), "text/plain".to_string(), data.to_vec(), None), ("b.txt".to_string(), "text/plain".to_string(), data.to_vec(), Some("x".to_string()))];
            let raw = build("budi@contoh.test".parse().unwrap(), &keluar(), &files).unwrap().formatted();
            let bare = raw.iter().enumerate().any(|(i, b)| *b == b'\n' && (i == 0 || raw[i - 1] != b'\r'));
            assert!(!bare, "LF tanpa CR di email: {data:?}");
            let m = mail_parser::MessageParser::default().parse(&raw).unwrap();
            assert!(m.attachments().filter(|a| a.contents() == data).count() >= 1, "{data:?}");
        }
    }

    #[test]
    fn nama_dan_id_berisi_baris_baru_tidak_menambah_header() {
        let evil = "x\r\nBcc: jahat@contoh.test\r\nX-Sisip: 1";
        let o = Outgoing { in_reply_to: Some(evil.into()), subject: evil.into(), ..keluar() };
        let files = vec![(evil.to_string(), "text/plain".to_string(), b"a".to_vec(), None), ("b".to_string(), "image/png".to_string(), b"a".to_vec(), Some(evil.to_string()))];
        let raw = String::from_utf8(build("budi@contoh.test".parse().unwrap(), &o, &files).unwrap().formatted()).unwrap();
        assert!(!raw.contains("\nX-Sisip") && !raw.contains("\nBcc:"), "{raw}");
    }

    #[test]
    fn tanpa_penerima_atau_alamat_salah_ditolak() {
        let from = Mailbox::new(None, "budi@contoh.test".parse().unwrap());
        let mut o = keluar();
        o.to = "bukan alamat".into();
        assert!(build(from.clone(), &o, &[]).is_err());
        o.to.clear();
        o.bcc.clear();
        assert!(matches!(build(from, &o, &[]), Err(Error::Rejected(m)) if m == "Isi dulu penerimanya"));
    }

    /// Kirim lewat antrean ke server sungguhan, port 465 dan 587, lalu periksa kotak masuk penerima dan folder Terkirim.
    /// LETTRA_LIVE_HOST, LETTRA_LIVE_USER, LETTRA_LIVE_GUEST, LETTRA_LIVE_PASS, dan LETTRA_LIVE_CERT (IMAP) serta LETTRA_LIVE_SMTP_CERT.
    #[tokio::test]
    #[ignore = "butuh server sungguhan"]
    async fn live_kirim() {
        use crate::account::{for_test, Account};
        use crate::mailconf::{Protocol, Security, ServerConf};
        use base64::{engine::general_purpose::STANDARD, Engine};
        let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} belum diisi"));
        let (me, guest) = (var("LETTRA_LIVE_USER"), var("LETTRA_LIVE_GUEST"));
        let open = |dir: &std::path::Path, user: &str, port, security| {
            let server = |port, security, cert: &str| ServerConf { host: var("LETTRA_LIVE_HOST"), port, security, username: user.into(), pinned_cert: std::env::var(cert).ok() };
            let mail = MailConf { protocol: Protocol::Imap, incoming: server(993, Security::Tls, "LETTRA_LIVE_CERT"), smtp: server(port, security, "LETTRA_LIVE_SMTP_CERT"), pop_delete: false, ews_url: None };
            for_test(dir, Account { email: user.into(), server: "https://localhost".parse().unwrap(), mail: Some(mail) }, &var("LETTRA_LIVE_PASS"))
        };
        for (port, security) in [(465, Security::Tls), (587, Security::Starttls)] {
            let (d1, d2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let (a, b) = (open(d1.path(), &me, port, security.clone()), open(d2.path(), &guest, port, security.clone()));
            let id = format!("kirim-{port}-{}@lettra.test", chrono::Utc::now().timestamp_millis());
            let out = Outgoing { to: guest.clone(), bcc: me.clone(), subject: format!("Uji kirim é {id}"), html: "<p>Halo</p>".into(), text: "Halo".into(), message_id: id.clone(), attachments: vec![serde_json::from_value(serde_json::json!({ "name": "a.txt", "mime": "text/plain", "data": STANDARD.encode("isi lampiran") })).unwrap()], ..Default::default() };
            let mut payload = serde_json::to_value(&out).unwrap();
            payload["account"] = me.clone().into();
            let mut s = a.imap().await.unwrap();
            crate::imap::sync(&mut s, &a.db).await.unwrap();
            // Diantrekan dua kali, seperti pengiriman yang diulang setelah jawabannya hilang.
            for _ in 0..2 {
                a.db.lock().unwrap().push_op("send", &payload).unwrap();
                let (done, stopped) = crate::outbox::send_due(&a).await;
                assert!(stopped.is_none() && done.len() == 1 && done[0].error.is_none());
            }
            let sent = a.db.lock().unwrap().mailbox_by_role("sent").unwrap().unwrap().id;
            let count = async |s: &mut ImapSession, folder: &str| {
                s.examine(folder).await.unwrap();
                s.uid_search(format!("HEADER Message-ID {}", crate::imap::quote(&id))).await.unwrap().into_iter().collect::<Vec<_>>()
            };
            assert_eq!(count(&mut s, &sent).await.len(), 1, "salinan di Terkirim");
            let mut g = b.imap().await.unwrap();
            let mut got = Vec::new();
            for _ in 0..40 {
                got = count(&mut g, "INBOX").await;
                if !got.is_empty() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            assert_eq!(got.len(), 1, "sampai tepat satu kali");
            crate::imap::sync(&mut g, &b.db).await.unwrap();
            let mail = b.db.lock().unwrap().emails_in("INBOX", 50).unwrap().into_iter().find(|m| m.subject == out.subject).unwrap();
            let raw = String::from_utf8_lossy(&crate::imap::raw(&mut g, &mail.id).await.unwrap()).to_string();
            assert!(!raw.to_lowercase().contains("\nbcc:"), "BCC bocor");
            assert!(mail.has_attachment && raw.contains("a.txt"));
            println!("port {port}: terkirim dan sampai");
        }
    }
}
