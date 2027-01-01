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

/// Email di server yang terlalu besar untuk diunduh. Tidak dicoba terus dan tidak pernah dihapus dari server.
const SKIPPED: &str = "pop.skipped";
/// Email yang sudah diunduh dan diminta dihapus dari server, tetapi QUIT-nya belum dijawab.
const LEAVING: &str = "pop.leaving";
/// Ada bila email pernah dihapus dari server setelah diunduh.
const DELETING: &str = "pop.deleting";
/// Email yang satu-satunya salinannya ada di sini: tidak ada di server saat salinan mulai disimpan di sana.
const ONLY_HERE: &str = "pop.only";
/// Email lama yang tidak diambil oleh unduhan pertama.
const OLD: &str = "pop.old";

fn ids(st: &Store, key: &str) -> Result<HashSet<String>, String> {
    Ok(st.meta(key)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
}

fn set_ids(st: &Store, key: &str, ids: &HashSet<String>) -> Result<(), String> {
    st.set_meta(key, &serde_json::to_string(ids).map_err(|e| e.to_string())?)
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
/// Juga mengembalikan email yang ditolak server saat diminta dihapus.
async fn sync(p: &mut Pop3Session, store: &Db, conf: &MailConf) -> Result<(Vec<Email>, bool, HashSet<String>), Error> {
    let list = parse_uidl(&p.multiline("UIDL", 10_000_000).await.map_err(Error::Offline)?);
    let on_server: HashMap<String, u32> = list.iter().map(|(n, u)| (email_id(u), *n)).collect();
    let local: HashSet<String> = db(store).emails_in(INBOX, 1_000_000)?.into_iter().map(|m| m.id).collect();
    let first_sync = local.is_empty() && db(store).meta("pop.synced")?.is_none();
    let mut refused = HashSet::new();
    if conf.pop_delete {
        db(store).set_meta(DELETING, "1")?;
    } else {
        let mut st = db(store);
        let mut gone: HashSet<String> = local.iter().filter(|id| !on_server.contains_key(*id)).cloned().collect();
        let mut only = ids(&st, ONLY_HERE)?;
        if st.meta(DELETING)?.is_some() {
            only.extend(gone.iter().cloned());
            set_ids(&st, ONLY_HERE, &only)?;
            st.remove_meta(DELETING)?;
        }
        gone.retain(|id| !only.contains(id));
        st.delete_emails(&gone.into_iter().collect::<Vec<_>>())?;
    }
    let mut leaving = HashSet::new();
    if conf.pop_delete {
        // Sambungan sebelumnya putus sebelum QUIT, jadi servernya batal menghapus. Hanya yang tercatat dan masih tersimpan di sini.
        let before = ids(&db(store), LEAVING)?;
        for id in before {
            let kept = db(store).email(&id)?.is_some();
            if let Some(n) = on_server.get(&id).filter(|_| kept) {
                if !dele(p, *n).await? {
                    refused.insert(id.clone());
                }
                leaving.insert(id);
            }
        }
    }
    set_ids(&db(store), LEAVING, &leaving)?;
    let mut skipped = ids(&db(store), SKIPPED)?;
    skipped.retain(|id| on_server.contains_key(id));
    // Dihapus pengguna, tetapi servernya belum memastikan: jangan diunduh lagi.
    let doomed: HashSet<String> = db(store).ops()?.into_iter().filter(|o| o.kind == "destroy").filter_map(|o| o.payload["id"].as_str().map(str::to_string)).collect();
    // Terbaru dulu: nomor pesan yang lebih besar lebih baru.
    let mut fresh: Vec<&(u32, String)> = list
        .iter()
        .filter(|(_, u)| {
            let id = email_id(u);
            !local.contains(&id) && !skipped.contains(&id) && !doomed.contains(&id) && !leaving.contains(&id)
        })
        .collect();
    fresh.sort_by(|a, b| b.0.cmp(&a.0));
    if !conf.pop_delete {
        // Email lama di luar batas unduhan pertama tidak diambil (nomor kecil = lebih lama). Dicatat sekali:
        // email yang datang kemudian tetap diambil, sebanyak apa pun.
        let st = db(store);
        let old = if st.meta(OLD)?.is_some() {
            ids(&st, OLD)?
        } else {
            let newest_floor = list.iter().map(|(n, _)| *n).max().unwrap_or(0).saturating_sub(FIRST_LIMIT as u32);
            let old = list.iter().filter(|(n, _)| *n <= newest_floor).map(|(_, u)| email_id(u)).collect();
            set_ids(&st, OLD, &old)?;
            old
        };
        fresh.retain(|(_, u)| !old.contains(&email_id(u)));
    }
    let more = fresh.len() > BATCH;
    fresh.truncate(BATCH);
    // Ukuran diperiksa dulu supaya email raksasa tidak ikut diunduh. Tanpa jawaban LIST, batasnya dijaga saat mengunduh.
    let sizes: HashMap<u32, usize> = if fresh.is_empty() {
        HashMap::new()
    } else {
        let raw = p.multiline("LIST", 10_000_000).await.unwrap_or_default();
        parse_uidl(&raw).into_iter().filter_map(|(n, size)| Some((n, size.parse().ok()?))).collect()
    };
    let mut added = Vec::new();
    for (n, uidl) in fresh {
        if sizes.get(n).is_some_and(|size| *size > MAX_SIZE) {
            skipped.insert(email_id(uidl));
            continue;
        }
        let raw = match p.multiline(&format!("RETR {n}"), MAX_SIZE).await {
            Ok(r) => r,
            // Satu email yang rusak atau terlalu besar tidak menghentikan yang lain.
            Err(e) if e == "Email terlalu besar" => {
                skipped.insert(email_id(uidl));
                continue;
            }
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
            leaving.insert(id.clone());
            set_ids(&db(store), LEAVING, &leaving)?;
            if !dele(p, *n).await? {
                refused.insert(id);
            }
        }
        added.push(m);
    }
    let mut st = db(store);
    st.set_meta("pop.synced", "1")?;
    set_ids(&st, SKIPPED, &skipped)?;
    let boxes = mailboxes(&st)?;
    st.replace_mailboxes(&boxes)?;
    // Unduhan pertama bukan "email masuk" untuk notifikasi.
    Ok((if first_sync { Vec::new() } else { added }, more, refused))
}

/// Minta server menghapus satu email. `false`: ditolak, tetapi sambungannya masih baik, jadi sisanya tetap jalan.
async fn dele(p: &mut Pop3Session, n: u32) -> Result<bool, Error> {
    if p.cmd(&format!("DELE {n}")).await.is_ok() {
        return Ok(true);
    }
    p.cmd("NOOP").await.map(|_| false).map_err(Error::Offline)
}

/// Antrean untuk POP3: aksi sudah diterapkan di cache, hanya hapus yang perlu sampai ke server.
/// Mengembalikan antrean yang baru selesai setelah QUIT dijawab OK.
async fn flush(p: &mut Pop3Session, store: &Db, uidl: &HashMap<String, u32>) -> Result<Vec<i64>, Error> {
    let mut waiting = Vec::new();
    let queued = crate::ops::ready(&db(store))?;
    for op in queued {
        match op.kind.as_str() {
            "destroy" => {
                let id = op.payload["id"].as_str().unwrap_or_default();
                if let Some(n) = uidl.get(id) {
                    if dele(p, *n).await? {
                        waiting.push(op.id);
                    }
                } else {
                    db(store).delete_op(op.id)?;
                }
            }
            // Baca, bintang, label, pindah: hanya di perangkat ini.
            _ => db(store).delete_op(op.id)?,
        }
    }
    Ok(waiting)
}

/// Kirim satu email dari antrean lewat SMTP. Tidak butuh koneksi POP3.
pub async fn send_queued(store: &Db, conf: &MailConf, password: &str, email: &str, op: &crate::store::Op) -> Result<(), Error> {
    let o: crate::ops::Outgoing = serde_json::from_value(op.payload.clone()).map_err(|e| Error::Rejected(e.to_string()))?;
    let files = crate::smtp::local_files(&o)?;
    if let Some(raw) = crate::smtp::deliver_queued(store, conf, password, email, op, &o, &files).await? {
        save_sent(store, email, &raw);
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

/// Satu putaran: jalankan antrean, unduh email baru. QUIT di akhir menjalankan DELE.
pub async fn refresh(store: &Db, conf: &MailConf, password: &str) -> Result<(Vec<Email>, bool), Error> {
    let mut p = connect(conf, password).await?;
    round(&mut p, store, conf).await
}

async fn round(p: &mut Pop3Session, store: &Db, conf: &MailConf) -> Result<(Vec<Email>, bool), Error> {
    let list = parse_uidl(&p.multiline("UIDL", 10_000_000).await.map_err(Error::Offline)?);
    let uidl: HashMap<String, u32> = list.into_iter().map(|(n, u)| (email_id(&u), n)).collect();
    let waiting = flush(p, store, &uidl).await?;
    let (fresh, more, refused) = sync(p, store, conf).await?;
    if p.quit().await.is_ok() {
        let st = db(store);
        for id in waiting {
            st.delete_op(id)?;
        }
        set_ids(&st, LEAVING, &refused)?;
    }
    Ok((fresh, more))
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

    /// Satu sesi dengan server POP3 tiruan berisi `mails` (uidl, isi, ukuran menurut LIST). Mengembalikan perintah yang diterima.
    async fn session(d: &Db, delete: bool, quit: &'static str, mails: &[(&str, &str, usize)]) -> (Vec<Email>, Vec<String>) {
        use crate::mailconf::{Io, Pop3, Protocol, Security, ServerConf};
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let mails: Vec<(String, String, usize)> = mails.iter().map(|(u, r, n)| (u.to_string(), r.to_string(), *n)).collect();
        let (near, far) = tokio::io::duplex(1 << 16);
        let server = tokio::spawn(async move {
            let mut s = BufReader::new(far);
            let (mut log, mut gone, mut line) = (Vec::<String>::new(), Vec::<usize>::new(), String::new());
            while s.read_line(&mut line).await.unwrap_or(0) > 0 {
                let cmd = line.trim_end().to_string();
                let number = || cmd.split(' ').nth(1).unwrap().parse::<usize>().unwrap() - 1;
                let rows = |f: &dyn Fn(&(String, String, usize)) -> String| {
                    let list: String = mails.iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(i, m)| format!("{} {}\r\n", i + 1, f(m))).collect();
                    format!("+OK\r\n{list}.\r\n")
                };
                let answer = match cmd.split(' ').next().unwrap() {
                    "UIDL" => rows(&|m| m.0.clone()),
                    "LIST" => rows(&|m| m.2.to_string()),
                    "RETR" => format!("+OK\r\n{}\r\n.\r\n", mails[number()].1),
                    "DELE" if mails[number()].0 == "tolak" => "-ERR tidak boleh\r\n".into(),
                    "DELE" => {
                        gone.push(number());
                        "+OK\r\n".into()
                    }
                    "NOOP" => "+OK\r\n".into(),
                    "QUIT" => quit.to_string(),
                    other => panic!("{other}"),
                };
                log.push(cmd);
                s.write_all(answer.as_bytes()).await.unwrap();
                line.clear();
            }
            log
        });
        let conf = ServerConf { host: "x".into(), port: 1, security: Security::None, username: "u".into(), pinned_cert: None };
        let conf = MailConf { protocol: Protocol::Pop3, incoming: conf.clone(), smtp: conf, pop_delete: delete, ews_url: None };
        let mut p = Pop3::new(Box::new(near) as Box<dyn Io>);
        let (fresh, _) = round(&mut p, d, &conf).await.unwrap();
        drop(p);
        (fresh, server.await.unwrap())
    }

    fn memory() -> Db {
        let st = Store::memory().unwrap();
        st.set_meta("pop.synced", "1").unwrap();
        std::sync::Mutex::new(st)
    }

    fn dele(log: &[String]) -> Vec<&str> {
        log.iter().filter(|c| c.starts_with("DELE")).map(String::as_str).collect()
    }

    #[tokio::test]
    async fn email_terlalu_besar_dilewati_sekali_dan_tidak_dihapus() {
        let d = memory();
        let mails = [("kecil", "Subject: a\r\n\r\nx", 20), ("raksasa", "Subject: b\r\n\r\nx", MAX_SIZE + 1)];
        for turn in 0..2 {
            let (fresh, log) = session(&d, true, "-ERR sibuk\r\n", &mails).await;
            assert_eq!(fresh.len(), if turn == 0 { 1 } else { 0 });
            assert!(!log.iter().any(|c| c == "RETR 2") && dele(&log) == ["DELE 1"], "{log:?}");
        }
        assert!(ids(&db(&d), SKIPPED).unwrap().contains("p.raksasa"));
    }

    #[tokio::test]
    async fn isi_yang_melebihi_batas_dihabiskan_sampai_akhir() {
        use tokio::io::AsyncWriteExt;
        let (near, mut far) = tokio::io::duplex(1 << 16);
        far.write_all(b"+OK\r\nsatu dua tiga\r\nempat\r\n.\r\n+OK sehat\r\n").await.unwrap();
        let mut p = crate::mailconf::Pop3::new(Box::new(near) as Box<dyn crate::mailconf::Io>);
        assert_eq!(p.multiline("RETR 1", 5).await.unwrap_err(), "Email terlalu besar");
        assert_eq!(p.cmd("NOOP").await.unwrap(), "sehat");
        drop(far);
    }

    #[tokio::test]
    async fn hapus_diulang_sampai_server_memastikan() {
        let d = memory();
        let mails = [("a", "Subject: a\r\n\r\nx", 20), ("b", "Subject: b\r\n\r\nx", 20)];
        session(&d, false, "+OK\r\n", &mails).await;
        assert!(ids(&db(&d), LEAVING).unwrap().is_empty());
        // Pengguna menghapus email a, tetapi QUIT gagal.
        db(&d).delete_emails(&["p.a".to_string()]).unwrap();
        db(&d).push_op("destroy", &serde_json::json!({ "id": "p.a" })).unwrap();
        let (fresh, log) = session(&d, false, "-ERR gagal\r\n", &mails).await;
        assert!(fresh.is_empty() && dele(&log) == ["DELE 1"]);
        assert_eq!(db(&d).ops().unwrap().len(), 1);
        let (fresh, log) = session(&d, false, "+OK\r\n", &mails).await;
        assert!(fresh.is_empty() && dele(&log) == ["DELE 1"]);
        assert!(db(&d).ops().unwrap().is_empty());
        // Hapus dari server baru dinyalakan: email lama yang tidak pernah diminta dihapus tetap di server.
        let (_, log) = session(&d, true, "+OK\r\n", &mails[1..]).await;
        assert!(dele(&log).is_empty());
    }

    #[tokio::test]
    async fn email_yang_hanya_ada_di_sini_tetap_ada_setelah_hapus_dari_server_dimatikan() {
        let d = memory();
        session(&d, true, "+OK\r\n", &[("a", "Subject: a\r\n\r\nx", 20)]).await;
        // Akun dipasang lagi dengan "hapus dari server" mati: servernya sudah tidak punya email a.
        for _ in 0..2 {
            session(&d, false, "+OK\r\n", &[("b", "Subject: b\r\n\r\nx", 20)]).await;
            assert!(db(&d).email("p.a").unwrap().is_some());
        }
        // Yang salinannya memang di server tetap mengikuti server.
        session(&d, false, "+OK\r\n", &[]).await;
        assert!(db(&d).email("p.b").unwrap().is_none());
        assert!(db(&d).email("p.a").unwrap().is_some());
    }

    #[tokio::test]
    async fn lebih_dari_batas_pertama_yang_datang_kemudian_tetap_diambil() {
        let d: Db = std::sync::Mutex::new(Store::memory().unwrap());
        let names: Vec<String> = (0..FIRST_LIMIT + 600).map(|i| format!("m{i}")).collect();
        let list = |n: usize| names[..n].iter().map(|u| (u.as_str(), "Subject: a\r\n\r\nx", 20)).collect::<Vec<_>>();
        // Dua email lama di luar batas unduhan pertama.
        while !session(&d, false, "+OK\r\n", &list(FIRST_LIMIT + 2)).await.1.iter().all(|c| !c.starts_with("RETR")) {}
        assert_eq!(db(&d).emails_in(INBOX, 5000).unwrap().len(), FIRST_LIMIT);
        // 598 email masuk selama komputer mati.
        while !session(&d, false, "+OK\r\n", &list(FIRST_LIMIT + 600)).await.1.iter().all(|c| !c.starts_with("RETR")) {}
        assert_eq!(db(&d).emails_in(INBOX, 5000).unwrap().len(), FIRST_LIMIT + 598);
        assert!(db(&d).email("p.m0").unwrap().is_none());
    }

    #[tokio::test]
    async fn hapus_yang_ditolak_tidak_menahan_email_baru() {
        let d = memory();
        session(&d, false, "+OK\r\n", &[("tolak", "Subject: a\r\n\r\nx", 20)]).await;
        db(&d).delete_emails(&["p.tolak".to_string()]).unwrap();
        db(&d).push_op("destroy", &serde_json::json!({ "id": "p.tolak" })).unwrap();
        let (fresh, _) = session(&d, false, "+OK\r\n", &[("tolak", "Subject: a\r\n\r\nx", 20), ("b", "Subject: b\r\n\r\nx", 20)]).await;
        assert_eq!(fresh.len(), 1);
        assert!(db(&d).email("p.tolak").unwrap().is_none());
        assert_eq!(db(&d).ops().unwrap().len(), 1, "dicoba lagi nanti");
    }

    #[tokio::test]
    async fn isi_mentah_ikut_dihapus() {
        let d = memory();
        session(&d, false, "+OK\r\n", &[("a", "Subject: a\r\n\r\nrahasia", 20)]).await;
        assert!(raw(&d, "p.a").is_ok());
        crate::ops::queue_email(&mut db(&d), "destroy", serde_json::json!({ "id": "p.a" }), false).unwrap();
        assert!(raw(&d, "p.a").is_err());
    }

    #[test]
    fn tanggal_dari_header_atau_waktu_unduh() {
        assert_eq!(received(b"Date: Tue, 1 Dec 2026 10:00:00 +0700\r\n\r\n"), "2026-12-01T03:00:00Z");
        assert!(received(b"Subject: x\r\n\r\n").ends_with('Z'));
    }
}
