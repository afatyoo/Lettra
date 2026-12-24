//! Uji fase K ke Stalwart lokal: undangan (.ics), jawab RSVP, impor .ics, peserta, dan pengingat.
//! Jalankan: set -a; . ../dev/secrets.local; set +a; cargo run --example uji_kalender
use base64::{engine::general_purpose::STANDARD, Engine};
use lettra_lib::{calendar, invitation, jmap::Session, ops, outbox, store::Store, sync};
use std::sync::Mutex;

struct Hasil { lulus: usize, gagal: Vec<String> }
impl Hasil {
    fn cek(&mut self, nama: &str, ok: bool, info: impl std::fmt::Display) {
        if ok { self.lulus += 1; println!("  LULUS  {nama}"); } else { self.gagal.push(format!("{nama}: {info}")); println!("  GAGAL  {nama}  ({info})"); }
    }
}

fn ics(uid: &str, method: &str, user: &str, judul: &str, hari: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Uji//Lettra//ID\r\nMETHOD:{method}\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20261201T000000Z\r\n\
DTSTART;TZID=Asia/Jakarta:{hari}T090000\r\nDTEND;TZID=Asia/Jakarta:{hari}T100000\r\nSUMMARY:{judul}\r\nLOCATION:Ruang 3\r\n\
ORGANIZER;CN=Budi:mailto:budi@contoh.test\r\nATTENDEE;CN=Uji;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{user}\r\n\
ATTENDEE;CN=Budi;PARTSTAT=ACCEPTED:mailto:budi@contoh.test\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

fn status_saya(e: &calendar::Event, user: &str) -> String {
    e.participants.iter().find(|p| p.email.eq_ignore_ascii_case(user)).map(|p| p.status.clone()).unwrap_or_default()
}

#[tokio::main]
async fn main() {
    let user = std::env::var("TEST_USER").expect("TEST_USER");
    let pass = std::env::var("TEST_PASSWORD").expect("TEST_PASSWORD");
    let server = url::Url::parse("http://127.0.0.1:8080").unwrap();
    let s = Session::connect(&server, format!("Basic {}", STANDARD.encode(format!("{user}:{pass}")))).await.expect("sesi");
    let db = Mutex::new(Store::memory().unwrap());
    let mut h = Hasil { lulus: 0, gagal: vec![] };
    let acc = s.account_for("urn:ietf:params:jmap:calendars").unwrap_or(&s.account_id).to_string();
    calendar::sync(&s, &db).await.expect("sync kalender");
    let cal = calendar::default_calendar(&db).expect("kalender default");
    let tanda = chrono::Utc::now().timestamp();
    let mine = vec![user.clone()];
    let mut dibuat: Vec<String> = Vec::new();

    println!("== Undangan dari email");
    let uid = format!("undangan-{tanda}@contoh.test");
    let blob = s.upload(ics(&uid, "REQUEST", &user, "Rapat proyek uji", "20261210").into_bytes(), "text/calendar").await.expect("upload");
    let parsed = invitation::parse_blob(&s, &acc, &blob).await;
    h.cek("CalendarEvent/parse membaca undangan", parsed.is_ok(), format!("{parsed:?}"));
    let parsed = parsed.unwrap_or_default();
    if let Some(first) = parsed.first() {
        let info = invitation::map_invitation(&blob, first, &mine, None);
        h.cek("judul dan penyelenggara terbaca", info.title == "Rapat proyek uji" && info.organizer == "budi@contoh.test", format!("{info:?}"));
        h.cek("peserta saya dikenali", info.my_participant_id.is_some(), format!("{info:?}"));
        h.cek("status awal menunggu", info.my_status.as_deref() == Some("needs-action"), format!("{:?}", info.my_status));
        h.cek("metode request", info.method == "request", &info.method);
        h.cek("mulai lokal dan zona", info.start_local.starts_with("2026-12-10T09:00") && info.time_zone.as_deref() == Some("Asia/Jakarta"), format!("{} {:?}", info.start_local, info.time_zone));
    }

    let r = invitation::respond(&s, &db, &acc, &blob, "accepted", &mine).await;
    h.cek("terima undangan: diimpor lalu dijawab", r.as_ref().map(|e| status_saya(e, &user) == "accepted").unwrap_or(false), format!("{r:?}"));
    if let Ok(e) = &r {
        dibuat.push(e.id.clone());
        h.cek("acara masuk cache dengan uid undangan", invitation::cached_by_uid(&db, &uid).is_some(), "tidak ada");
        let srv = s.call("CalendarEvent/get", serde_json::json!({ "accountId": acc, "ids": [e.id] })).await.unwrap();
        h.cek("server menyimpan status accepted", srv.to_string().contains("\"accepted\""), "tidak");
        let info = invitation::map_invitation(&blob, &parsed[0], &mine, invitation::cached_by_uid(&db, &uid).as_ref());
        h.cek("kartu setelah dijawab: sudah di kalender, status dari cache", info.already_in_calendar && info.my_status.as_deref() == Some("accepted"), format!("{info:?}"));
    }
    let r2 = invitation::respond(&s, &db, &acc, &blob, "tentative", &mine).await;
    h.cek("jawab ulang Mungkin memakai acara yang sudah ada", r2.as_ref().map(|e| status_saya(e, &user) == "tentative" && Some(&e.id) == dibuat.first()).unwrap_or(false), format!("{r2:?}"));
    let salah = invitation::respond(&s, &db, &acc, &blob, "boleh", &mine).await;
    h.cek("status tidak dikenal ditolak", salah.is_err(), "lolos");

    let orang_lain = vec!["tidak@ada.test".to_string()];
    let uid2 = format!("bukan-saya-{tanda}@contoh.test");
    let blob2 = s.upload(ics(&uid2, "REQUEST", "orang@lain.test", "Bukan untuk saya", "20261211").into_bytes(), "text/calendar").await.unwrap();
    let r3 = invitation::respond(&s, &db, &acc, &blob2, "accepted", &orang_lain).await;
    h.cek("bukan peserta ditolak dengan pesan", matches!(&r3, Err(e) if e.to_string().contains("tidak tercantum")), format!("{r3:?}"));
    h.cek("acara orang lain tidak ikut diimpor", invitation::cached_by_uid(&db, &uid2).is_none(), "diimpor");

    let blob3 = s.upload(ics(&uid, "CANCEL", &user, "Rapat proyek uji", "20261210").into_bytes(), "text/calendar").await.unwrap();
    let batal = invitation::parse_blob(&s, &acc, &blob3).await.unwrap_or_default();
    let info = batal.first().map(|v| invitation::map_invitation(&blob3, v, &mine, None));
    h.cek("pembatalan terbaca sebagai cancel", info.as_ref().map(|i| i.method == "cancel").unwrap_or(false), format!("{info:?}"));

    println!("== Email sungguhan berlampiran .ics");
    sync::run(&s, &db).await.expect("sync folder");
    let judul = format!("Undangan email {tanda}");
    let out = ops::Outgoing {
        to: user.clone(), subject: judul.clone(), html: "<p>Undangan terlampir</p>".into(), text: "Undangan terlampir".into(),
        message_id: format!("undangan-{tanda}@lettra.test"),
        attachments: vec![ops::Upload { name: "invite.ics".into(), mime: "text/calendar; method=REQUEST".into(), data: STANDARD.encode(ics(&format!("mail-{tanda}@contoh.test"), "REQUEST", &user, "Dari email", "20261212")), blob_id: None, cid: None }],
        ..Default::default()
    };
    db.lock().unwrap().push_op("send", &serde_json::to_value(&out).unwrap()).unwrap();
    let (done, stopped) = { let (s, db) = (&s, &db); outbox::run_due(db, |op| async move { ops::execute(s, db, &op).await }).await };
    h.cek("kirim email berlampiran .ics", stopped.is_none() && done.iter().all(|o| o.error.is_none()), format!("{stopped:?}"));
    let mut ids: Vec<String> = Vec::new();
    for _ in 0..15 {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        ids = s.call("Email/query", serde_json::json!({ "filter": { "subject": judul } })).await.unwrap()["ids"]
            .as_array().cloned().unwrap_or_default().into_iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
        if !ids.is_empty() { break; }
    }
    sync::run(&s, &db).await.expect("sync email");
    let mut terdeteksi = false;
    for id in &ids {
        if let Ok(b) = sync::body(Some(&s), &db, id).await {
            for a in b.attachments.iter().filter(|a| invitation::is_calendar(&a.mime, &a.name)) {
                let p = invitation::parse_blob(&s, &acc, &a.blob_id).await;
                terdeteksi |= p.map(|l| l[0]["title"] == "Dari email").unwrap_or(false);
            }
        }
    }
    h.cek("lampiran .ics di email terdeteksi dan terbaca", terdeteksi, format!("{} email", ids.len()));
    if !ids.is_empty() {
        let _ = s.call("Email/set", serde_json::json!({ "destroy": ids })).await;
    }

    println!("== Impor .ics");
    let dua = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Uji//Lettra//ID\r\n\
BEGIN:VEVENT\r\nUID:impor-a-{tanda}\r\nDTSTAMP:20261201T000000Z\r\nDTSTART:20261215T020000Z\r\nDTEND:20261215T030000Z\r\nSUMMARY:Impor A\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:impor-b-{tanda}\r\nDTSTAMP:20261201T000000Z\r\nDTSTART;VALUE=DATE:20261216\r\nDTEND;VALUE=DATE:20261217\r\nSUMMARY:Impor B\r\nEND:VEVENT\r\n\
END:VCALENDAR\r\n"
    );
    let n = invitation::import_ics(&s, &db, &acc, dua.clone().into_bytes()).await;
    h.cek("impor dua acara", matches!(n, Ok(2)), format!("{n:?}"));
    let n2 = invitation::import_ics(&s, &db, &acc, dua.into_bytes()).await;
    h.cek("impor ulang melewati uid yang sudah ada", matches!(n2, Ok(0)), format!("{n2:?}"));
    for u in [format!("impor-a-{tanda}"), format!("impor-b-{tanda}")] {
        if let Some(e) = invitation::cached_by_uid(&db, &u) {
            if u.starts_with("impor-b") {
                h.cek("acara seharian dari .ics tetap seharian", e.all_day, format!("{e:?}"));
            }
            dibuat.push(e.id);
        }
    }
    let besar = invitation::import_ics(&s, &db, &acc, vec![b'x'; 2 * 1024 * 1024 + 1]).await;
    h.cek("berkas lebih dari 2 MB ditolak sebelum upload", besar.is_err(), "lolos");

    println!("== Peserta dan pengingat");
    let input = calendar::EventInput {
        calendar_id: cal.clone(), title: format!("Rapat dengan peserta {tanda}"), start: "2026-12-17T10:00:00".into(),
        time_zone: Some("Asia/Jakarta".into()), duration: "PT1H".into(), repeat: "none".into(),
        attendees: vec!["budi@contoh.test".into(), "sari@contoh.test".into()], organizer_email: user.clone(), alert_minutes: Some(15),
        ..Default::default()
    };
    let e = calendar::save(&s, &db, &acc, &input).await;
    h.cek("simpan acara dengan peserta dan pengingat", e.is_ok(), format!("{e:?}"));
    if let Ok(e) = &e {
        dibuat.push(e.id.clone());
        h.cek("server menyimpan 3 peserta (pemilik + 2)", e.participants.len() == 3, format!("{:?}", e.participants));
        h.cek("pemilik = saya, menerima", e.participants.iter().any(|p| p.role == "owner" && p.email.eq_ignore_ascii_case(&user) && p.status == "accepted"), format!("{:?}", e.participants));
        h.cek("peserta lain menunggu", e.participants.iter().filter(|p| p.role == "attendee").all(|p| p.status == "needs-action"), format!("{:?}", e.participants));
        h.cek("pengingat 15 menit sebelum mulai tersimpan", e.alerts.len() == 1 && e.alerts[0].offset_seconds == -900, format!("{:?}", e.alerts));
        let mut ubah = input.clone();
        ubah.id = Some(e.id.clone());
        ubah.title = "Judul diubah".into();
        ubah.attendees = vec![];
        ubah.alert_minutes = None;
        let u = calendar::save(&s, &db, &acc, &ubah).await;
        h.cek("ubah tanpa isian peserta tidak menghapus peserta", u.as_ref().map(|x| x.participants.len() == 3 && x.title == "Judul diubah").unwrap_or(false), format!("{u:?}"));
        h.cek("pengingat dihapus saat pilih Tidak ada", u.as_ref().map(|x| x.alerts.is_empty()).unwrap_or(false), format!("{u:?}"));
    }
    let mut ganda = input.clone();
    ganda.attendees = vec![user.clone()];
    h.cek("alamat sendiri sebagai peserta ditolak", calendar::save(&s, &db, &acc, &ganda).await.is_err(), "lolos");

    println!("== Bersih-bersih");
    for id in &dibuat {
        let _ = calendar::delete(&s, &db, &acc, id, false).await;
    }
    calendar::sync(&s, &db).await.ok();
    let sisa = db.lock().unwrap().events().unwrap().into_iter().filter(|e| dibuat.contains(&e.id)).count();
    h.cek("acara uji terhapus", sisa == 0, sisa);

    println!("\n{} lulus, {} gagal", h.lulus, h.gagal.len());
    for g in &h.gagal { println!("  - {g}"); }
    if !h.gagal.is_empty() { std::process::exit(1); }
}
