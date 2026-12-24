//! Kirim terjadwal: kapan antrean perlu dibangunkan, dan penjaga supaya tidak terkirim dua kali.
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

/// Mencatat email terjadwal yang sudah dicoba, supaya antrean dibangunkan tepat waktu dan tidak terus-menerus.
#[derive(Default)]
pub struct Watch {
    tried: HashMap<i64, DateTime<Utc>>,
}

impl Watch {
    /// (ada yang harus dikirim sekarang, lama tidur sampai pengecekan berikutnya)
    pub fn check(&mut self, scheduled: &[(i64, DateTime<Utc>)], now: DateTime<Utc>) -> (bool, Duration) {
        self.tried.retain(|id, _| scheduled.iter().any(|(s, _)| s == id));
        let mut go = false;
        let mut wait = TICK;
        for (id, at) in scheduled {
            if let Ok(left) = (*at - now).to_std() {
                if !left.is_zero() {
                    wait = wait.min(left + Duration::from_millis(100));
                    continue;
                }
            }
            if self.tried.get(id).is_none_or(|t| (now - *t).num_seconds() >= RETRY_SECS) {
                self.tried.insert(*id, now);
                go = true;
            }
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
    st.set_op_payload(op.id, &op.payload)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::{cancel_send, queue_send, ready, Outgoing};
    use std::sync::Mutex;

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
        ready(st).unwrap().iter().map(|o| o.id).collect()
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
        assert_eq!(st.scheduled_sends().unwrap().iter().map(|s| s.0).collect::<Vec<_>>(), [a]);
        // Aplikasi tertutup saat waktunya lewat: langsung boleh dikirim.
        expire(&st, a);
        assert_eq!(ids(&st), [a, b]);
        assert!(Watch::default().check(&st.scheduled_sends().unwrap(), Utc::now()).0);
    }

    #[test]
    fn kembali_jadi_draft_membawa_jadwalnya_dan_tidak_terkirim() {
        let st = Store::memory().unwrap();
        let id = queue_send(&st, "uji@x.test", mail("A", later())).unwrap();
        let back = cancel_send(&st, id).unwrap();
        assert!(back["sendAt"].is_string());
        expire(&st, id);
        assert!(ids(&st).is_empty());
        assert!(st.scheduled_sends().unwrap().is_empty());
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
