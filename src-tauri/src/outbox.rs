//! Email keluar: kapan antrean perlu dibangunkan, dan penjaga supaya tidak terkirim dua kali.
use crate::account::Active;
use crate::jmap::Error;
use crate::store::{Op, Store};
use crate::sync::Db;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;

/// Jam komputer dicek paling lama sesering ini. Tidak tidur langsung sampai waktunya:
/// jam `sleep` berhenti selama komputer tidur, dan jam sistem bisa diubah.
const TICK: Duration = Duration::from_secs(20);
/// Jeda mencoba lagi email yang sudah waktunya tetapi belum bisa terkirim (misalnya tanpa koneksi).
const RETRY_SECS: i64 = 60;

/// Waktu kirim pilihan pengguna, dalam UTC. Waktu yang sudah lewat ditolak.
pub fn send_time(text: &str, now: DateTime<Utc>) -> Result<DateTime<Utc>, String> {
    let Ok(at) = DateTime::parse_from_rfc3339(text) else {
        return Err("Waktu kirim tidak dikenal".into());
    };
    if at.to_utc() <= now {
        return Err("Waktu kirim sudah lewat. Pilih waktu lain.".into());
    }
    Ok(at.to_utc())
}

/// Mencatat email yang sudah dicoba, supaya antrean dibangunkan tepat waktu dan tidak terus-menerus.
#[derive(Default)]
pub struct Watch {
    tried: HashMap<i64, DateTime<Utc>>,
}

impl Watch {
    /// (ada yang harus dikirim sekarang, lama tidur sampai pengecekan berikutnya)
    pub fn check(&mut self, pending: &[(i64, DateTime<Utc>)], now: DateTime<Utc>) -> (bool, Duration) {
        self.tried.retain(|id, _| pending.iter().any(|(s, _)| s == id));
        let mut go = false;
        let mut wait = TICK;
        let mut ready = Vec::new();
        for (id, at) in pending {
            if let Ok(left) = (*at - now).to_std() {
                if !left.is_zero() {
                    wait = wait.min(left + Duration::from_millis(100));
                    continue;
                }
            }
            ready.push(*id);
            go |= self.tried.get(id).is_none_or(|t| (now - *t).num_seconds() >= RETRY_SECS);
        }
        if go {
            // Satu putaran mencoba semuanya, jadi jeda berikutnya dihitung bersama.
            self.tried.extend(ready.into_iter().map(|id| (id, now)));
        }
        (go, wait)
    }
}

/// Kirim email terjadwal sekarang juga.
pub fn send_now(st: &Store, id: i64) -> Result<(), String> {
    let Some(op) = st.ops()?.into_iter().find(|o| o.id == id && o.kind == "send") else {
        return Err("Email ini sudah tidak ada di Kotak Keluar".into());
    };
    if op.error.is_none() && crate::ops::held_for(&op).is_none() {
        // Sudah waktunya, jadi mungkin sedang dikirim.
        return Ok(());
    }
    let mut payload = op.payload;
    if let Some(o) = payload.as_object_mut() {
        o.remove("sendAt");
        o.remove("sendAfter");
    }
    st.set_op_payload(id, &payload)?;
    st.clear_op_error(id)
}

pub fn is_scheduled(op: &Op) -> bool {
    op.payload["sendAt"].is_string()
}

/// Hasil satu email. Yang terjadwal dan yang gagal diberitahukan lewat notifikasi.
pub struct Outcome {
    pub scheduled: bool,
    pub to: String,
    pub subject: String,
    pub error: Option<String>,
}

/// Judul dan isi notifikasi untuk email terjadwal, dan email biasa yang ditolak server.
pub fn notice(list: &[Outcome]) -> Option<(String, String)> {
    use crate::lang::tr;
    let list: Vec<&Outcome> = list.iter().filter(|o| o.scheduled || o.error.is_some()).collect();
    let plain = list.iter().any(|o| !o.scheduled);
    let title = |failed: bool| match failed {
        true if plain => tr("Email gagal terkirim", "Email was not sent"),
        true => tr("Email terjadwal gagal terkirim", "Scheduled email was not sent"),
        false => tr("Email terjadwal terkirim", "Scheduled email sent"),
    };
    let failed = list.iter().filter(|o| o.error.is_some()).count();
    match list[..] {
        [] => None,
        [o] => {
            let subject = if o.subject.trim().is_empty() { tr("(tanpa subjek)", "(no subject)") } else { &o.subject };
            Some((title(failed > 0).into(), format!("{subject}\n{} {}", tr("Kepada:", "To:"), o.to)))
        }
        _ => Some((title(failed > 0).into(), if failed > 0 { if crate::lang::is_english() { format!("{failed} of {} emails", list.len()) } else { format!("{failed} dari {} email", list.len()) } } else { if crate::lang::is_english() { format!("{} emails", list.len()) } else { format!("{} email", list.len()) } })),
    }
}

/// Email yang boleh dikirim sekarang. Yang masih ditahan, dibatalkan, atau ditolak menunggu.
pub(crate) fn due(st: &Store) -> Result<Vec<Op>, String> {
    Ok(st.ops()?.into_iter().filter(|o| o.kind == "send" && o.error.is_none() && crate::ops::held_for(o).is_none()).collect())
}

/// Kirim email yang sudah waktunya, tanpa menunggu sinkron yang sedang berjalan. Satu-satunya pengirim email.
pub async fn send_due(a: &Active) -> (Vec<Outcome>, Option<Error>) {
    let _one = a.sending.lock().await;
    run_due(&a.db, |op| send_one(a, op)).await
}

/// Server SMTP menolak email ini untuk sementara (4xx). 421 berarti servernya sendiri sedang tutup.
fn refused_for_now(e: &Error) -> bool {
    matches!(e, Error::Offline(m) if m.contains("transient error") && !m.contains("transient error (421)"))
}

/// Galat koneksi menghentikan putaran ini; sisanya dicoba lagi oleh `outbox_loop`.
/// Email yang ditolak sementara dilewati, supaya tidak menahan email sesudahnya.
pub async fn run_due<F: Future<Output = Result<(), Error>>>(store: &Db, send: impl Fn(Op) -> F) -> (Vec<Outcome>, Option<Error>) {
    let mut out = Vec::new();
    let mut later = None;
    let run = async {
        let ids: Vec<i64> = due(&db(store))?.iter().map(|o| o.id).collect();
        for id in ids {
            // Bisa sudah dibuang selama email sebelumnya dikirim.
            let Some(op) = due(&db(store))?.into_iter().find(|o| o.id == id) else { continue };
            let result = send(op.clone()).await;
            let error = match result {
                Ok(()) => {
                    db(store).delete_op(op.id)?;
                    None
                }
                Err(Error::Rejected(m)) => {
                    db(store).set_op_error(op.id, &m)?;
                    Some(m)
                }
                Err(other) if refused_for_now(&other) => {
                    later.get_or_insert(other);
                    continue;
                }
                Err(other) => return Err(other),
            };
            let text = |k: &str| op.payload[k].as_str().unwrap_or_default().to_string();
            out.push(Outcome { scheduled: is_scheduled(&op), to: text("to"), subject: text("subject"), error });
        }
        Ok(())
    };
    let stopped = run.await.err();
    (out, stopped.or(later))
}

async fn send_one(a: &Active, op: Op) -> Result<(), Error> {
    let op = &op;
    let Some(conf) = a.mail() else { return crate::ops::execute(&a.session().await?, &a.db, op).await };
    if a.is_ews() {
        return crate::ews::send_queued(&a.ews()?, &a.db, op).await;
    }
    let password = a.password()?;
    if a.is_pop3() {
        return crate::pop3::send_queued(&a.db, conf, &password, &a.account.email, op).await;
    }
    let mut s = a.imap().await?;
    crate::smtp::send_queued(&mut s, &a.db, conf, &password, op).await
}

/// Simpan isi lampiran yang diteruskan di antrean, supaya email tetap utuh walau email asalnya dihapus sebelum waktunya.
pub async fn secure(a: &Active, id: i64) -> Result<(), String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let Some(op) = db(&a.db).ops()?.into_iter().find(|o| o.id == id) else { return Ok(()) };
    let mut got: HashMap<String, String> = HashMap::new();
    for f in op.payload["attachments"].as_array().into_iter().flatten().filter(|f| lacks_data(f)) {
        let blob = f["blobId"].as_str().unwrap_or_default();
        if !got.contains_key(blob) {
            let data = crate::commands::download_blob(a, blob, f["name"].as_str().unwrap_or_default(), f["mime"].as_str().unwrap_or_default()).await?;
            got.insert(blob.to_string(), STANDARD.encode(data));
        }
    }
    // Baca lagi: selama mengunduh, email bisa dibatalkan, dibuang, atau mulai dikirim.
    let st = db(&a.db);
    let Some(mut now) = st.ops()?.into_iter().find(|o| o.id == id) else { return Ok(()) };
    fill(&mut now.payload, &got);
    st.set_op_payload(id, &now.payload)
}

/// Pesan untuk pengguna tentang email yang sudah terkirim. Bukan galat: emailnya tidak boleh dikirim ulang.
pub fn leave_note(store: &Db, message: &str) {
    let _ = db(store).set_meta("send.note", message);
}

pub fn take_note(store: &Db) -> Option<String> {
    let st = db(store);
    let note = st.meta("send.note").ok()??;
    let _ = st.remove_meta("send.note");
    Some(note)
}

fn lacks_data(f: &Value) -> bool {
    f["blobId"].as_str().is_some_and(|b| !b.is_empty()) && f["data"].as_str().unwrap_or_default().is_empty()
}

fn fill(payload: &mut Value, got: &HashMap<String, String>) {
    for f in payload["attachments"].as_array_mut().into_iter().flatten().filter(|f| lacks_data(f)) {
        if let Some(data) = f["blobId"].as_str().and_then(|b| got.get(b)).filter(|d| !d.is_empty()).cloned() {
            f["data"] = json!(data);
            f["blobId"] = Value::Null;
        }
    }
}

fn db(d: &Db) -> std::sync::MutexGuard<'_, Store> {
    d.lock().unwrap_or_else(|p| p.into_inner())
}

/// Dipanggil tepat sebelum email diserahkan ke server SMTP atau Exchange, yang tidak bisa mengenali kiriman ulang.
/// Email terjadwal terkirim tanpa ditunggui, jadi percobaan yang hasilnya tidak diketahui (aplikasi tertutup,
/// koneksi putus) tidak diulang sendiri: pengguna yang memutuskan. `false`: emailnya sudah dibuang.
pub fn begin(store: &Db, op: &Op) -> Result<bool, Error> {
    if !is_scheduled(op) {
        return Ok(true);
    }
    let st = store.lock().unwrap_or_else(|p| p.into_inner());
    let Some(mut now) = st.ops()?.into_iter().find(|o| o.id == op.id) else { return Ok(false) };
    let before = now.payload["sending"] == json!(true);
    now.payload["sending"] = if before { Value::Null } else { json!(true) };
    st.set_op_payload(op.id, &now.payload)?;
    if before {
        return Err(Error::Rejected("Pengiriman email ini terputus sebelum selesai. Periksa folder Terkirim, lalu pilih Coba lagi kalau emailnya belum ada.".into()));
    }
    Ok(true)
}

/// Server jelas menolak: email belum terkirim dan boleh dicoba lagi.
pub fn end<T>(store: &Db, op: &Op, result: &Result<T, Error>) -> Result<(), Error> {
    let refused = match result {
        Ok(_) => false,
        // Jawaban 4xx dari server SMTP, menurut teks galat lettre.
        Err(Error::Offline(m)) => m.contains("transient error"),
        Err(_) => true,
    };
    if !refused || !is_scheduled(op) {
        return Ok(());
    }
    let st = store.lock().unwrap_or_else(|p| p.into_inner());
    // Dibaca lagi: lampirannya bisa baru saja disimpan oleh `secure`.
    if let Some(mut now) = st.ops()?.into_iter().find(|o| o.id == op.id) {
        now.payload["sending"] = Value::Null;
        st.set_op_payload(op.id, &now.payload)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::{cancel_send, queue_send, Outgoing};
    use std::sync::Mutex;

    #[tokio::test]
    async fn catatan_salinan_gagal_tidak_mengantrekan_ulang() {
        let st = Store::memory().unwrap();
        st.push_op("send", &json!({ "to": "budi@x.test" })).unwrap();
        let store: Db = Mutex::new(st);
        let store = &store;
        let (done, stopped) = run_due(store, |_| async move {
            leave_note(store, "Salinan gagal disimpan");
            Ok(())
        })
        .await;
        assert!(done.len() == 1 && done[0].error.is_none() && stopped.is_none());
        assert!(db(store).ops().unwrap().is_empty());
        assert_eq!(take_note(store).as_deref(), Some("Salinan gagal disimpan"));
        assert_eq!(take_note(store), None);
    }

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text).unwrap().to_utc()
    }
    fn mail(subject: &str, send_at: Option<String>) -> Outgoing {
        Outgoing { to: "budi@x.test".into(), subject: subject.into(), html: "<p>Isi</p>".into(), hold_seconds: 10, send_at, ..Default::default() }
    }
    fn later() -> Option<String> {
        Some((Utc::now() + chrono::Duration::days(3)).to_rfc3339())
    }
    /// Waktunya tiba.
    fn expire(st: &Store, id: i64) {
        let mut p = st.ops().unwrap().into_iter().find(|o| o.id == id).unwrap().payload;
        for k in ["sendAt", "sendAfter"] {
            p[k] = json!("2020-01-01T00:00:00.000Z");
        }
        st.set_op_payload(id, &p).unwrap();
    }
    fn ids(st: &Store) -> Vec<i64> {
        due(st).unwrap().iter().map(|o| o.id).collect()
    }

    #[test]
    fn waktu_lewat_atau_rusak_ditolak() {
        let now = at("2026-12-24T01:00:00Z");
        assert_eq!(send_time("2026-12-24T08:01:00+07:00", now).unwrap(), at("2026-12-24T01:01:00Z"));
        assert!(send_time("2026-12-24T08:00:00+07:00", now).unwrap_err().contains("sudah lewat"));
        assert!(send_time("besok", now).unwrap_err().contains("tidak dikenal"));
        let st = Store::memory().unwrap();
        assert!(queue_send(&st, "uji@x.test", mail("A", Some("2020-01-01T00:00:00Z".into()))).is_err());
        assert!(st.ops().unwrap().is_empty());
    }

    #[test]
    fn terjadwal_menunggu_tanpa_menahan_email_lain_dan_tetap_ada_setelah_dibuka_lagi() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        let (a, b) = {
            let st = Store::open(&path).unwrap();
            let a = queue_send(&st, "uji@x.test", mail("Nanti", later())).unwrap();
            let b = queue_send(&st, "uji@x.test", Outgoing { hold_seconds: 0, ..mail("Sekarang", None) }).unwrap();
            (a, b)
        };
        let st = Store::open(&path).unwrap();
        assert_eq!(ids(&st), [b]);
        assert_eq!(st.pending_sends().unwrap().iter().map(|s| s.0).collect::<Vec<_>>(), [a, b]);
        // Aplikasi tertutup saat waktunya lewat: langsung boleh dikirim.
        expire(&st, a);
        assert_eq!(ids(&st), [a, b]);
        assert!(crate::ops::ready(&st).unwrap().is_empty(), "email tidak lewat antrean sinkron");
        assert!(Watch::default().check(&st.pending_sends().unwrap(), Utc::now()).0);
    }

    #[test]
    fn kembali_jadi_draft_membawa_jadwalnya_dan_tidak_terkirim() {
        let st = Store::memory().unwrap();
        let id = queue_send(&st, "uji@x.test", mail("A", later())).unwrap();
        let back = cancel_send(&st, id).unwrap();
        assert!(back["sendAt"].is_string());
        expire(&st, id);
        assert!(ids(&st).is_empty());
        assert!(st.pending_sends().unwrap().is_empty());
    }

    #[test]
    fn lampiran_terusan_diisi_dan_dihitung() {
        let st = Store::memory().unwrap();
        let file = |blob: &str, data: &str| crate::ops::Upload { name: "a.pdf".into(), mime: "application/pdf".into(), data: data.into(), blob_id: Some(blob.into()).filter(|b: &String| !b.is_empty()), cid: None };
        let id = queue_send(&st, "uji@x.test", Outgoing { attachments: vec![file("b1", ""), file("", "eA=="), file("b2", "")], ..mail("A", later()) }).unwrap();
        queue_send(&st, "uji@x.test", Outgoing { attachments: vec![file("b1", "")], ..mail("B", None) }).unwrap();
        assert_eq!(st.unsecured_sends().unwrap(), [id]);
        assert_eq!(st.unsent().unwrap(), (2, 1));
        let mut p = st.ops().unwrap()[0].payload.clone();
        fill(&mut p, &HashMap::from([("b1".to_string(), "aGFp".to_string())]));
        st.set_op_payload(id, &p).unwrap();
        assert_eq!(st.unsecured_sends().unwrap(), [id], "b2 belum terambil");
        fill(&mut p, &HashMap::from([("b2".to_string(), "aGFp".to_string())]));
        st.set_op_payload(id, &p).unwrap();
        assert!(st.unsecured_sends().unwrap().is_empty());
        let o: Outgoing = serde_json::from_value(p).unwrap();
        assert_eq!(o.attachments.iter().map(|f| (f.data.as_str(), f.blob_id.is_none())).collect::<Vec<_>>(), [("aGFp", true), ("eA==", true), ("aGFp", true)]);
        cancel_send(&st, id).unwrap();
        assert_eq!(st.unsent().unwrap(), (2, 0));
    }

    #[test]
    fn isi_notifikasi() {
        let _g = crate::lang::TEST_LOCK.lock().unwrap();
        crate::lang::set("id");
        let o = |error: Option<&str>| Outcome { scheduled: true, to: "budi@x.test".into(), subject: "Laporan".into(), error: error.map(str::to_string) };
        assert!(notice(&[]).is_none());
        assert_eq!(notice(&[o(None)]).unwrap(), ("Email terjadwal terkirim".into(), "Laporan\nKepada: budi@x.test".into()));
        assert_eq!(notice(&[o(Some("x"))]).unwrap().0, "Email terjadwal gagal terkirim");
        assert_eq!(notice(&[o(None), o(Some("x"))]).unwrap().1, "1 dari 2 email");
        assert!(notice(&[Outcome { scheduled: false, ..o(None) }]).is_none(), "email biasa tanpa notifikasi");
        let plain = || Outcome { scheduled: false, ..o(Some("x")) };
        assert_eq!(notice(&[plain()]).unwrap(), ("Email gagal terkirim".into(), "Laporan\nKepada: budi@x.test".into()));
        assert_eq!(notice(&[plain(), Outcome { scheduled: false, ..o(None) }]).unwrap().1, "Laporan\nKepada: budi@x.test");
        assert_eq!(notice(&[o(None), plain()]).unwrap(), ("Email gagal terkirim".into(), "1 dari 2 email".into()));
    }

    #[tokio::test]
    async fn ditolak_ditandai_dan_putus_koneksi_menghentikan_putaran() {
        let db: Db = Mutex::new(Store::memory().unwrap());
        let ids: Vec<i64> = ["tolak", "ok", "putus", "sisa"].iter().map(|s| queue_send(&db.lock().unwrap(), "uji@x.test", Outgoing { hold_seconds: 0, ..mail(s, None) }).unwrap()).collect();
        let (done, stopped) = run_due(&db, |op| async move {
            match op.payload["subject"].as_str().unwrap() {
                "tolak" => Err(Error::Rejected("ditolak".into())),
                "ok" => Ok(()),
                "putus" => Err(Error::Offline("putus".into())),
                _ => panic!("tidak boleh dicoba setelah koneksi putus"),
            }
        }).await;
        assert!(matches!(stopped, Some(Error::Offline(_))));
        assert_eq!(done.iter().map(|o| o.error.is_some()).collect::<Vec<_>>(), [true, false]);
        let left: Vec<(i64, bool)> = db.lock().unwrap().ops().unwrap().iter().map(|o| (o.id, o.error.is_some())).collect();
        assert_eq!(left, [(ids[0], true), (ids[2], false), (ids[3], false)]);
    }

    #[tokio::test]
    async fn ditolak_sementara_tidak_menahan_email_sesudahnya() {
        let db: Db = Mutex::new(Store::memory().unwrap());
        let ids: Vec<i64> = ["nanti", "ok", "tutup", "sisa"].iter().map(|s| queue_send(&db.lock().unwrap(), "uji@x.test", Outgoing { hold_seconds: 0, ..mail(s, None) }).unwrap()).collect();
        let (done, stopped) = run_due(&db, |op| async move {
            match op.payload["subject"].as_str().unwrap() {
                "nanti" => Err(Error::Offline("SMTP: transient error (451): nanti".into())),
                "ok" => Ok(()),
                "tutup" => Err(Error::Offline("SMTP: transient error (421): tutup".into())),
                _ => panic!("server sedang tutup"),
            }
        }).await;
        assert!(matches!(stopped, Some(Error::Offline(m)) if m.contains("421")));
        assert_eq!(done.len(), 1);
        let left: Vec<(i64, bool)> = db.lock().unwrap().ops().unwrap().iter().map(|o| (o.id, o.error.is_some())).collect();
        assert_eq!(left, [(ids[0], false), (ids[2], false), (ids[3], false)], "yang ditolak sementara tetap menunggu");

        db.lock().unwrap().delete_op(ids[2]).unwrap();
        let (done, stopped) = run_due(&db, |op| async move {
            if op.payload["subject"] == "nanti" { Err(Error::Offline("SMTP: transient error (451): nanti".into())) } else { Ok(()) }
        }).await;
        assert_eq!(done.len(), 1);
        assert!(matches!(stopped, Some(Error::Offline(m)) if m.contains("451")), "alasannya tetap terlihat");
    }

    #[test]
    fn putaran_bersama_tidak_mengulang_tiap_email_sendiri_sendiri() {
        let mut w = Watch::default();
        let list = [(1, at("2026-12-24T01:00:00Z")), (2, at("2026-12-24T01:00:30Z"))];
        assert!(w.check(&list, at("2026-12-24T01:00:00Z")).0);
        assert!(w.check(&list, at("2026-12-24T01:00:30Z")).0, "email baru langsung dicoba");
        assert!(!w.check(&list, at("2026-12-24T01:01:00Z")).0, "email 1 ikut dicoba 30 detik lalu");
        assert!(w.check(&list, at("2026-12-24T01:01:30Z")).0);
    }

    #[test]
    fn kirim_sekarang() {
        let st = Store::memory().unwrap();
        let id = queue_send(&st, "uji@x.test", mail("A", later())).unwrap();
        send_now(&st, id).unwrap();
        assert_eq!(ids(&st), [id]);
        assert!(cancel_send(&st, id).unwrap_err().contains("mulai dikirim"));
        st.delete_op(id).unwrap();
        assert!(send_now(&st, id).unwrap_err().contains("tidak ada"));
    }

    #[test]
    fn dibangunkan_tepat_waktu_dan_diulang_tiap_menit() {
        let mut w = Watch::default();
        let list = [(1, at("2026-12-24T01:00:00Z"))];
        assert_eq!(w.check(&[], at("2026-12-24T00:00:00Z")), (false, TICK));
        assert_eq!(w.check(&list, at("2026-12-24T00:00:00Z")), (false, TICK));
        assert_eq!(w.check(&list, at("2026-12-24T00:59:55Z")), (false, Duration::from_millis(5100)));
        assert!(w.check(&list, at("2026-12-24T01:00:00Z")).0);
        assert!(!w.check(&list, at("2026-12-24T01:00:20Z")).0, "yang baru dicoba tidak diulang terus");
        assert!(w.check(&list, at("2026-12-24T01:01:00Z")).0);
        // Komputer baru bangun dari tidur panjang: email lain yang ikut lewat langsung dicoba.
        assert!(w.check(&[list[0], (2, at("2026-12-24T01:01:05Z"))], at("2026-12-24T01:01:10Z")).0);
    }

    #[test]
    fn hasil_yang_tidak_diketahui_tidak_dikirim_ulang_sendiri() {
        let db: Db = Mutex::new(Store::memory().unwrap());
        let id = queue_send(&db.lock().unwrap(), "uji@x.test", mail("A", later())).unwrap();
        let op = || db.lock().unwrap().ops().unwrap().into_iter().find(|o| o.id == id).unwrap();

        // Ditolak server: jelas belum terkirim, jadi percobaan berikutnya boleh jalan.
        assert_eq!(begin(&db, &op()), Ok(true));
        let first = Op { payload: { let mut p = op().payload; p.as_object_mut().unwrap().remove("sending"); p }, ..op() };
        end::<()>(&db, &first, &Err(Error::Rejected("tidak".into()))).unwrap();
        assert_eq!(begin(&db, &op()), Ok(true));
        end::<()>(&db, &first, &Err(Error::Offline("SMTP: transient error (451): nanti".into()))).unwrap();
        assert_eq!(begin(&db, &op()), Ok(true));

        // Putus di tengah jalan, atau aplikasi tertutup sebelum hasilnya dicatat.
        end::<()>(&db, &op(), &Err(Error::Offline("SMTP: timeout".into()))).unwrap();
        assert!(matches!(begin(&db, &op()), Err(Error::Rejected(m)) if m.contains("terputus")));
        // Pengguna memilih Coba lagi.
        assert_eq!(begin(&db, &op()), Ok(true));

        let gone = op();
        db.lock().unwrap().delete_op(id).unwrap();
        assert_eq!(begin(&db, &gone), Ok(false));
    }
}
