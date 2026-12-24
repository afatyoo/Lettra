//! Akun POP3: hanya Kotak Masuk. Email diunduh utuh ke cache (header dan isi),
//! dan status baca, bintang, atau pindah folder hanya disimpan di perangkat ini.
//! Email terkirim disimpan di folder Terkirim lokal.
use crate::jmap::Error;
use crate::mailconf::{MailConf, Pop3Session};
use crate::store::{Body, Email, Mailbox, Store};
use crate::sync::Db;
use std::collections::{HashMap, HashSet};

pub const INBOX: &str = "INBOX";
pub const SENT: &str = "local-sent";
/// Email yang diunduh per putaran; sisanya menyusul di putaran berikutnya agar daftar cepat tampil.
const BATCH: usize = 25;
/// Unduhan pertama dibatasi ke email terbaru sebanyak ini.
const FIRST_LIMIT: usize = 500;
/// Batas ukuran satu email yang diunduh.
const MAX_SIZE: usize = 50_000_000;

fn db(d: &Db) -> std::sync::MutexGuard<'_, Store> {
    d.lock().unwrap_or_else(|p| p.into_inner())
}

pub fn email_id(uidl: &str) -> String {
    format!("p.{uidl}")
}

pub async fn connect(conf: &MailConf, password: &str) -> Result<Pop3Session, Error> {
    crate::mailconf::pop3_connect(&conf.incoming, password).await.map_err(|e| if e.auth { Error::Unauthorized } else { Error::Offline(e.message) })
}

/// Baris `UIDL`: nomor pesan dan id unik. UIDL hanya boleh berisi karakter cetak.
pub fn parse_uidl(raw: &[u8]) -> Vec<(u32, String)> {
    String::from_utf8_lossy(raw)
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let n = it.next()?.parse().ok()?;
            let uid = it.next()?;
            (uid.chars().all(|c| c.is_ascii_graphic()) && uid.len() <= 70).then(|| (n, uid.to_string()))
        })
        .collect()
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Tanggal email dari header Date, atau waktu unduh bila tidak ada.
fn received(raw: &[u8]) -> String {
    mail_parser::MessageParser::default()
        .parse_headers(raw)
        .and_then(|m| m.date().map(|d| d.to_rfc3339()))
        .and_then(|d| chrono::DateTime::parse_from_rfc3339(&d).ok())
        .map(|d| d.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_else(now)
}

fn mailboxes(store: &Store) -> Result<Vec<Mailbox>, String> {
    let count = |id: &str| -> Result<(u64, u64), String> {
        let list = store.emails_in(id, 1_000_000)?;
        Ok((list.iter().filter(|m| m.unread).count() as u64, list.len() as u64))
    };
    let (iu, it) = count(INBOX)?;
    let (su, st) = count(SENT)?;
    Ok(vec![
        Mailbox { id: INBOX.into(), name: "Kotak Masuk".into(), role: Some("inbox".into()), unread: iu, total: it, sort: 0, ..Default::default() },
        Mailbox { id: SENT.into(), name: "Terkirim".into(), role: Some("sent".into()), unread: su, total: st, sort: 1, ..Default::default() },
    ])
}

/// Unduh email baru. Kalau salinan disimpan di server, email yang hilang dari server ikut dibuang
/// dari Kotak Masuk lokal; kalau email dihapus dari server setelah diunduh, cache yang menyimpannya.
pub async fn sync(p: &mut Pop3Session, store: &Db, conf: &MailConf) -> Result<(Vec<Email>, bool), Error> {
    let list = parse_uidl(&p.multiline("UIDL", 10_000_000).await.map_err(Error::Offline)?);
    let on_server: HashMap<String, u32> = list.iter().map(|(n, u)| (email_id(u), *n)).collect();
    let local: HashSet<String> = db(store).emails_in(INBOX, 1_000_000)?.into_iter().map(|m| m.id).collect();
    let first_sync = local.is_empty() && db(store).meta("pop.synced")?.is_none();
    if !conf.pop_delete {
        let gone: Vec<String> = local.iter().filter(|id| !on_server.contains_key(*id)).cloned().collect();
        db(store).delete_emails(&gone)?;
    }
    // Terbaru dulu: nomor pesan yang lebih besar lebih baru.
    let mut fresh: Vec<&(u32, String)> = list.iter().filter(|(_, u)| !local.contains(&email_id(u))).collect();
    fresh.sort_by(|a, b| b.0.cmp(&a.0));
    // Email lama di luar batas unduhan pertama tidak diambil (nomor kecil = lebih lama).
    let newest_floor = list.iter().map(|(n, _)| *n).max().unwrap_or(0).saturating_sub(FIRST_LIMIT as u32);
    fresh.retain(|(n, _)| *n > newest_floor);
    let more = fresh.len() > BATCH;
    fresh.truncate(BATCH);
    let mut added = Vec::new();
    for (n, uidl) in fresh {
        let raw = match p.multiline(&format!("RETR {n}"), MAX_SIZE).await {
            Ok(r) => r,
            // Satu email yang rusak atau terlalu besar tidak menghentikan yang lain.
            Err(e) if e == "Email terlalu besar" => continue,
            Err(e) => return Err(Error::Offline(e)),
        };
        let id = email_id(uidl);
        let mut m = crate::mime::email_from(&raw, &id, INBOX, &received(&raw), raw.len() as u64, Vec::new());
        m.unread = true;
        let body = crate::mime::body_from(&raw, &format!("pop:{id}:")).unwrap_or_default();
        {
            let mut st = db(store);
            st.upsert_emails(std::slice::from_ref(&m))?;
            st.set_body(&id, &body)?;
            keep_raw(&st, &id, &raw)?;
        }
        if conf.pop_delete {
            p.cmd(&format!("DELE {n}")).await.map_err(Error::Rejected)?;
        }
        added.push(m);
    }
    let mut st = db(store);
    st.set_meta("pop.synced", "1")?;
    let boxes = mailboxes(&st)?;
    st.replace_mailboxes(&boxes)?;
    // Unduhan pertama bukan "email masuk" untuk notifikasi.
    Ok((if first_sync { Vec::new() } else { added }, more))
}

/// Antrean untuk POP3: aksi sudah diterapkan di cache, hanya hapus yang perlu sampai ke server.
async fn flush(p: &mut Pop3Session, store: &Db, conf: &MailConf, password: &str, email: &str, uidl: &HashMap<String, u32>) -> Result<Vec<String>, Error> {
    let queued = crate::ops::ready(&db(store))?;
    let mut problems = Vec::new();
    for op in queued {
        match op.kind.as_str() {
            "send" => {
                match send_queued(store, conf, password, email, &op).await {
                    Ok(()) => db(store).delete_op(op.id)?,
                    Err(Error::Rejected(m)) => {
                        problems.push(m.clone());
                        db(store).set_op_error(op.id, &m)?;
                    }
                    Err(e) => return Err(e),
                }
            }
            "destroy" => {
                let id = op.payload["id"].as_str().unwrap_or_default();
                if let Some(n) = uidl.get(id) {
                    p.cmd(&format!("DELE {n}")).await.map_err(Error::Rejected)?;
                }
                db(store).delete_op(op.id)?;
            }
            // Baca, bintang, label, pindah: hanya di perangkat ini.
            _ => db(store).delete_op(op.id)?,
        }
    }
    Ok(problems)
}

/// Kirim satu email dari antrean lewat SMTP. Tidak butuh koneksi POP3.
pub async fn send_queued(store: &Db, conf: &MailConf, password: &str, email: &str, op: &crate::store::Op) -> Result<(), Error> {
    let o: crate::ops::Outgoing = serde_json::from_value(op.payload.clone()).map_err(|e| Error::Rejected(e.to_string()))?;
    let files = crate::smtp::local_files(&o)?;
    if let Some(message) = crate::smtp::deliver_queued(store, conf, password, email, op, &o, &files).await? {
        save_sent(store, email, &message.formatted());
    }
    Ok(())
}

/// Salinan email terkirim di folder Terkirim lokal.
fn save_sent(store: &Db, email: &str, raw: &[u8]) {
    let id = format!("s.{}", crate::auth::pkce::random_token());
    let mut m = crate::mime::email_from(raw, &id, SENT, &now(), raw.len() as u64, vec!["$seen".into()]);
    if m.from_email.is_empty() {
        m.from_email = email.to_string();
    }
    let body = crate::mime::body_from(raw, &format!("pop:{id}:")).unwrap_or_default();
    let mut st = db(store);
    let _ = st.upsert_emails(&[m]);
    let _ = st.set_body(&id, &body);
    let _ = keep_raw(&st, &id, raw);
}

/// Email mentah disimpan di cache: POP3 tidak bisa mengambilnya lagi bila sudah dihapus dari server.
fn keep_raw(st: &Store, id: &str, raw: &[u8]) -> Result<(), String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    st.set_meta(&format!("pop.raw.{id}"), &STANDARD.encode(raw))
}

pub fn raw(store: &Db, id: &str) -> Result<Vec<u8>, Error> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let enc = db(store).meta(&format!("pop.raw.{id}"))?.ok_or_else(|| Error::Rejected("Email tidak ditemukan".into()))?;
    STANDARD.decode(enc).map_err(|_| Error::Rejected("Email tidak ditemukan".into()))
}

/// Satu putaran: kirim antrean, unduh email baru. QUIT di akhir menjalankan DELE.
pub async fn refresh(store: &Db, conf: &MailConf, password: &str, email: &str) -> Result<(Vec<String>, Vec<Email>, bool), Error> {
    let mut p = connect(conf, password).await?;
    let list = parse_uidl(&p.multiline("UIDL", 10_000_000).await.map_err(Error::Offline)?);
    let uidl: HashMap<String, u32> = list.into_iter().map(|(n, u)| (email_id(&u), n)).collect();
    let problems = flush(&mut p, store, conf, password, email, &uidl).await?;
    let (fresh, more) = sync(&mut p, store, conf).await?;
    p.quit().await;
    Ok((problems, fresh, more))
}

/// Isi email POP3 selalu sudah ada di cache sejak diunduh.
pub fn body(store: &Db, id: &str) -> Result<Body, Error> {
    db(store).body(id)?.ok_or_else(|| Error::Rejected("Isi email tidak ada di perangkat ini".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uidl_diurai_dan_id_aneh_dibuang() {
        let l = parse_uidl(b"1 abc123\r\n2 def-456\r\n3\r\nx yy\r\n4 \x01bad\r\n");
        assert_eq!(l, vec![(1, "abc123".to_string()), (2, "def-456".to_string())]);
    }

    #[test]
    fn tanggal_dari_header_atau_waktu_unduh() {
        assert_eq!(received(b"Date: Tue, 1 Dec 2026 10:00:00 +0700\r\n\r\n"), "2026-12-01T03:00:00Z");
        assert!(received(b"Subject: x\r\n\r\n").ends_with('Z'));
    }
}
