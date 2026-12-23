use super::*;
use crate::account::{for_test, Account};
use crate::calendar::Calendar;
use crate::mailconf::{MailConf, Protocol, Security, ServerConf};
use crate::store::Body;
use std::sync::Arc;

const BLOB: &str = "imap:i1.5.INBOX:0";

fn ics_text(extra: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:u/1\r\nDTSTART;TZID=Asia/Jakarta:20270105T090000\r\nDTEND;TZID=Asia/Jakarta:20270105T100000\r\nSUMMARY:Rapat\\nBcc: x@jahat.test\r\nLOCATION:Ruang 1\r\nORGANIZER;CN=Budi:mailto:budi@lain.test\r\nATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:Tamu@Uji.test\r\n{extra}END:VEVENT\r\nEND:VCALENDAR\r\n")
}

/// Akun IMAP tanpa jaringan: isi undangan sudah ada di cache. `schedule` None: tidak ada kalender.
fn account(dir: &std::path::Path, text: &str, schedule: Option<bool>) -> Arc<Active> {
    let server = ServerConf { host: "127.0.0.1".into(), port: 1, security: Security::Tls, username: "tamu".into(), pinned_cert: None };
    let mail = MailConf { protocol: Protocol::Imap, incoming: server.clone(), smtp: server, pop_delete: false, ews_url: None };
    let a = for_test(dir, Account { email: "tamu@uji.test".into(), server: "https://uji.test".parse().unwrap(), mail: Some(mail) }, "x");
    {
        let mut st = db(&a);
        st.set_body("i1.5.INBOX", &Body { calendars: [(BLOB.to_string(), text.to_string())].into(), ..Default::default() }).unwrap();
        if let Some(on) = schedule {
            st.replace_calendars(&[Calendar { id: "/cal/".into(), name: "Kalender".into(), color: None, is_default: true, is_visible: true, can_write: true }]).unwrap();
            st.set_meta("dav.schedule", if on { "1" } else { "0" }).unwrap();
        }
    }
    a
}

async fn shown(a: &Active) -> InvitationInfo {
    let att = Attachment { blob_id: BLOB.into(), name: "meeting.ics".into(), mime: "text/calendar".into(), size: 10, cid: None };
    let twin = Attachment { name: "invite.ics".into(), mime: "application/ics".into(), ..att.clone() };
    let mut list = cards(a, &[&att, &twin]).await;
    assert_eq!(list.len(), 1, "undangan yang sama cukup satu kartu");
    list.remove(0)
}

fn queue(a: &Active) -> Vec<(String, Value)> {
    db(a).ops().unwrap().into_iter().map(|o| (o.kind, o.payload)).collect()
}

fn calendar_copy(a: &Active, text: &str) {
    db(a).upsert_events(&ical::parse(text, "/cal/a.ics", "/cal/", "1", ical::machine_zone())).unwrap();
}

#[tokio::test]
async fn server_yang_mengirim_balasan_cukup_lewat_kalender() {
    let dir = tempfile::tempdir().unwrap();
    let a = account(dir.path(), &ics_text(""), Some(true));
    let c = shown(&a).await;
    assert_eq!((c.start_local.as_str(), c.time_zone.as_deref(), c.duration.as_str(), c.location.as_str()), ("2027-01-05T09:00:00", Some("Asia/Jakarta"), "PT60M", "Ruang 1"));
    assert_eq!((c.organizer.as_str(), c.method.as_str(), c.my_status.as_deref(), c.already_in_calendar), ("budi@lain.test", "request", Some("needs-action"), false));

    respond(&a, BLOB, "accepted").await.unwrap();
    let c = shown(&a).await;
    assert_eq!((c.my_status.as_deref(), c.already_in_calendar), (Some("accepted"), true));
    // Berubah pikiran sebelum terkirim: tetap satu aksi, tanpa email.
    respond(&a, BLOB, "declined").await.unwrap();
    assert_eq!(shown(&a).await.my_status.as_deref(), Some("declined"));
    let q = queue(&a);
    assert_eq!(q.iter().map(|(k, p)| (k.as_str(), p["status"].as_str().unwrap())).collect::<Vec<_>>(), [("event_answer", "declined")]);
    assert!(q[0].1["invite"].as_str().unwrap().contains("PARTSTAT=DECLINED"));
    let events = db(&a).events().unwrap();
    assert_eq!((events.len(), events[0].participants[0].status.as_str()), (1, "declined"));
}

#[tokio::test]
async fn acara_yang_sudah_di_kalender_tidak_dibalikkan_sinkron() {
    let dir = tempfile::tempdir().unwrap();
    let a = account(dir.path(), &ics_text(""), Some(true));
    calendar_copy(&a, &ics_text(""));
    respond(&a, BLOB, "tentative").await.unwrap();
    assert_eq!(queue(&a)[0].1["id"], "/cal/a.ics");
    // Sinkron yang datang sebelum jawabannya terkirim.
    crate::dav_events::store(&mut db(&a), "/cal/", true, &["/cal/a.ics".into()], &[("/cal/a.ics".into(), "2".into(), ics_text(""))]).unwrap();
    assert_eq!((shown(&a).await.my_status.as_deref(), db(&a).events().unwrap()[0].participants[0].status.as_str()), (Some("tentative"), "tentative"));
}

#[tokio::test]
async fn tanpa_kalender_dibalas_lewat_email() {
    for schedule in [None, Some(false)] {
        let dir = tempfile::tempdir().unwrap();
        let a = account(dir.path(), &ics_text("SEQUENCE:2\r\n"), schedule);
        respond(&a, BLOB, "accepted").await.unwrap();
        respond(&a, BLOB, "declined").await.unwrap();
        assert_eq!(shown(&a).await.my_status.as_deref(), Some("declined"));
        let q = queue(&a);
        let mails: Vec<&Value> = q.iter().filter(|(k, _)| k == "send").map(|(_, p)| p).collect();
        assert_eq!((mails.len(), q.len()), (1, if schedule.is_some() { 2 } else { 1 }), "{q:?}");
        assert_eq!((mails[0]["to"].as_str(), mails[0]["account"].as_str()), (Some("budi@lain.test"), Some("tamu@uji.test")));

        let o: Outgoing = serde_json::from_value(mails[0].clone()).unwrap();
        let raw = crate::smtp::build("tamu@uji.test".parse().unwrap(), &o, &[]).unwrap().formatted();
        let m = mail_parser::MessageParser::default().parse(&raw).unwrap();
        assert_eq!(m.subject().unwrap().split(": ").skip(1).collect::<Vec<_>>(), ["Rapat Bcc", "x@jahat.test"], "judul tetap satu baris");
        assert!(m.bcc().is_none());
        let text = String::from_utf8_lossy(&raw).to_string();
        assert!(text.contains("multipart/alternative") && text.contains("text/calendar; method=REPLY; charset=utf-8"), "{text}");
        let reply = m.parts.iter().filter_map(|p| p.text_contents()).find(|t| t.starts_with("BEGIN:VCALENDAR")).unwrap();
        for want in ["METHOD:REPLY", "UID:u/1", "SEQUENCE:2", "ATTENDEE;PARTSTAT=DECLINED:mailto:tamu@uji.test"] {
            assert!(reply.contains(want), "{want}: {reply}");
        }
        assert_eq!(reply.matches("ATTENDEE").count(), 1);
    }
}

#[tokio::test]
async fn yang_tidak_bisa_dijawab() {
    let base = ics_text("");
    for (text, method, error) in [
        (base.replace("REQUEST", "CANCEL"), "cancel", "Acara ini sudah dibatalkan"),
        (base.replace("REQUEST", "REPLY"), "reply", "Undangan ini tidak perlu dijawab"),
        (base.replace("budi@lain.test", "TAMU@uji.test"), "publish", "Undangan ini tidak perlu dijawab"),
        (base.replace("METHOD:REQUEST\r\n", "").replace("Tamu@Uji", "orang@uji"), "publish", "Undangan ini tidak perlu dijawab"),
        (base.replace("Tamu@Uji.test", "orang@uji.test"), "request", "Anda tidak tercantum sebagai peserta."),
        (base.replace("mailto:budi@lain.test", "mailto:budi@lain.test,x@jahat.test"), "request", "Alamat penyelenggara tidak valid"),
        (base.replace("mailto:budi@lain.test", "https://jahat.test/"), "request", "Alamat penyelenggara tidak valid"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let a = account(dir.path(), &text, None);
        assert_eq!(shown(&a).await.method, method);
        assert_eq!(respond(&a, BLOB, "accepted").await.unwrap_err(), error);
        assert!(queue(&a).is_empty());
    }
}

#[tokio::test]
async fn undangan_lama_dan_baru_terhadap_kalender() {
    let dir = tempfile::tempdir().unwrap();
    let a = account(dir.path(), &ics_text("SEQUENCE:1\r\n"), Some(true));
    let at = |seq: u8, status: &str| ics_text(&format!("SEQUENCE:{seq}\r\n")).replace("T090000", "T130000").replace("T100000", "T140000").replace("NEEDS-ACTION", status);
    // Kalender sudah pindah jam: undangan lama tidak bisa dijawab lagi.
    calendar_copy(&a, &at(2, "ACCEPTED"));
    assert_eq!(respond(&a, BLOB, "accepted").await.unwrap_err(), "Undangan ini sudah diganti dengan yang lebih baru");
    assert!(queue(&a).is_empty());
    // Undangan lebih baru: jawaban untuk jam lama tidak berlaku.
    calendar_copy(&a, &at(0, "ACCEPTED"));
    assert_eq!(shown(&a).await.my_status.as_deref(), Some("needs-action"));
    respond(&a, BLOB, "accepted").await.unwrap();
    assert_eq!(shown(&a).await.my_status.as_deref(), Some("accepted"));
}

#[tokio::test]
async fn jawaban_satu_kejadian_tidak_mengubah_serinya() {
    let dir = tempfile::tempdir().unwrap();
    let a = account(dir.path(), &ics_text("RECURRENCE-ID:20270105T020000Z\r\n"), Some(true));
    calendar_copy(&a, &ics_text("RRULE:FREQ=DAILY;COUNT=3\r\n").replace("NEEDS-ACTION", "TENTATIVE"));
    assert_eq!(shown(&a).await.my_status.as_deref(), Some("needs-action"));
    respond(&a, BLOB, "declined").await.unwrap();
    assert_eq!(shown(&a).await.my_status.as_deref(), Some("declined"));
    let e = db(&a).events().unwrap();
    assert_eq!((e.len(), e[0].participants[0].status.as_str()), (1, "tentative"));
    assert_eq!(base_of(queue(&a)[0].1["id"].as_str().unwrap()), "/cal/a.ics");
}

#[tokio::test]
async fn alias_dari_server_dan_berkas_rusak() {
    let dir = tempfile::tempdir().unwrap();
    let a = account(dir.path(), &ics_text("").replace("Tamu@Uji.test", "Panggilan@Uji.test"), Some(true));
    db(&a).set_meta(MINE, r#"["panggilan@uji.test","jahat\r\nX@uji.test"]"#).unwrap();
    assert_eq!(addresses(&a), ["tamu@uji.test", "panggilan@uji.test"]);
    respond(&a, BLOB, "accepted").await.unwrap();
    assert!(queue(&a)[0].1["invite"].as_str().unwrap().contains("PARTSTAT=ACCEPTED:mailto:Panggilan@Uji.test"));

    let a = account(tempfile::tempdir().unwrap().path(), "rusak", Some(true));
    assert_eq!(shown_error(&a, 10).await, UNREADABLE);
    assert_eq!(shown_error(&a, MAX_ICS_BYTES as u64 + 1).await, "Berkas paling besar 2 MB");
}

async fn shown_error(a: &Active, size: u64) -> String {
    let att = Attachment { blob_id: BLOB.into(), name: "a.ics".into(), mime: "text/calendar".into(), size, cid: None };
    cards(a, &[&att]).await.remove(0).error.unwrap()
}

#[test]
fn undangan_sebagai_isi_alternatif_terbaca_sebagai_lampiran() {
    let raw = b"Subject: Rapat\r\nMIME-Version: 1.0\r\nContent-Type: multipart/alternative; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nHalo\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>Halo</p>\r\n--b\r\nContent-Type: text/calendar; charset=utf-8; method=REQUEST; name=meeting.ics\r\n\r\nBEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n--b--\r\n";
    let b = crate::mime::body_from(raw, "imap:x:").unwrap();
    assert_eq!(b.attachments.iter().map(|a| (a.blob_id.as_str(), a.name.as_str(), a.mime.as_str())).collect::<Vec<_>>(), [("imap:x:0", "meeting.ics", "text/calendar")]);
}
