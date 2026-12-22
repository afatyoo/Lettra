//! Tugas dan catatan ke server email sungguhan. Hanya untuk server uji lokal (dev/docker-compose.yml):
//! LETTRA_LIVE_USER=.. LETTRA_LIVE_PASS=.. LETTRA_LIVE_CERT=<DER base64, untuk IMAP> cargo test --lib pim_live -- --ignored --test-threads=1
use crate::account::{for_test, Account, Active};
use crate::mailconf::{MailConf, Protocol, Security, ServerConf};
use crate::notes::{NoteFile, NoteInput};
use crate::pim_folder::{self, Kind};
use crate::pim_sync;
use crate::tasks::Task;
use std::sync::Arc;

fn var(k: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| panic!("{k} belum diisi"))
}

fn jmap(dir: &std::path::Path) -> Arc<Active> {
    let account = Account { email: var("LETTRA_LIVE_USER"), server: "http://127.0.0.1:8080".parse().unwrap(), mail: None };
    for_test(dir, account, &var("LETTRA_LIVE_PASS"))
}

fn imap(dir: &std::path::Path) -> Arc<Active> {
    // Server uji memakai sertifikat buatan sendiri: dipercaya lewat pin, seperti pilihan pengguna di aplikasi.
    let pin = std::env::var("LETTRA_LIVE_CERT").ok();
    let server = |port| ServerConf { host: "127.0.0.1".into(), port, security: Security::Tls, username: var("LETTRA_LIVE_USER"), pinned_cert: pin.clone() };
    let mail = MailConf { protocol: Protocol::Imap, incoming: server(1993), smtp: server(1465), pop_delete: false, ews_url: None };
    let account = Account { email: var("LETTRA_LIVE_USER"), server: "http://127.0.0.1:8080".parse().unwrap(), mail: Some(mail) };
    for_test(dir, account, &var("LETTRA_LIVE_PASS"))
}

/// Exchange. Stalwart juga melayani EWS setelah `Exchange.enable` dinyalakan.
fn ews(dir: &std::path::Path) -> Arc<Active> {
    let server = ServerConf { host: "127.0.0.1".into(), port: 8080, security: Security::None, username: var("LETTRA_LIVE_USER"), pinned_cert: None };
    let mail = MailConf { protocol: Protocol::Ews, incoming: server.clone(), smtp: server, pop_delete: false, ews_url: Some("http://127.0.0.1:8080/EWS/Exchange.asmx".into()) };
    let account = Account { email: var("LETTRA_LIVE_USER"), server: "http://127.0.0.1:8080".parse().unwrap(), mail: Some(mail) };
    for_test(dir, account, &var("LETTRA_LIVE_PASS"))
}

/// Urutannya sama dengan `commands::refresh`: daftar folder dan email dulu, baru tugas dan catatan.
async fn sync(a: &Active) {
    if a.is_ews() {
        crate::ews::refresh(&a.db, a.mail().unwrap(), &a.password().unwrap()).await.unwrap();
    } else if a.mail().is_some() {
        let mut s = a.imap().await.unwrap();
        crate::imap::sync(&mut s, &a.db).await.unwrap();
    } else {
        crate::sync::run(&a.session().await.unwrap(), &a.db).await.unwrap();
    }
    let problem = pim_sync::refresh(a).await;
    assert_eq!(problem, None, "sinkron gagal");
}

async fn on_server(a: &Active, kind: Kind) -> Vec<String> {
    let folder = pim_folder::find(a, kind).await.unwrap().expect("folder ada");
    pim_folder::list(a, &folder).await.unwrap()
}

/// Jumlah salinan di server untuk satu uid.
async fn copies(a: &Active, kind: Kind, uid: &str) -> usize {
    let folder = pim_folder::find(a, kind).await.unwrap().expect("folder ada");
    let ids = pim_folder::list(a, &folder).await.unwrap();
    let mut n = 0;
    for chunk in ids.chunks(20) {
        for (_, raw) in pim_folder::fetch(a, &folder, chunk).await.unwrap() {
            let found = match kind {
                Kind::Tasks => crate::tasks::parse_message(&raw, "").map(|t| t.uid),
                Kind::Notes => crate::notes::parse_message(&raw, "", false).map(|n| n.uid),
            };
            n += usize::from(found.as_deref() == Some(uid));
        }
    }
    n
}

/// Buang folder tugas dan catatan dari tes sebelumnya. Hanya untuk akun uji di server lokal.
async fn wipe(a: &Active) {
    let s = a.session().await.unwrap();
    let r = s.call("Mailbox/get", serde_json::json!({})).await.unwrap();
    let ids: Vec<&str> = r["list"].as_array().unwrap().iter().filter(|m| matches!(m["name"].as_str(), Some("Tasks" | "Notes" | "Lettra Tasks" | "Lettra Notes"))).filter_map(|m| m["id"].as_str()).collect();
    if !ids.is_empty() {
        let r = s.call("Mailbox/set", serde_json::json!({ "destroy": ids, "onDestroyRemoveEmails": true })).await.unwrap();
        assert!(r["notDestroyed"].as_object().is_none_or(|m| m.is_empty()), "{r}");
    }
}

async fn scenario(make: fn(&std::path::Path) -> Arc<Active>) {
    let clean = tempfile::tempdir().unwrap();
    wipe(&jmap(clean.path())).await;
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, b) = (make(da.path()), make(db.path()));
    let stamp = chrono::Utc::now().timestamp_millis();

    // Tugas baru, lalu diubah dua kali sebelum dan sesudah terkirim.
    let t = pim_sync::task_save(&a, Task { title: format!("Uji tugas {stamp}"), due: Some("2026-12-24".into()), ..Default::default() }).unwrap();
    let t = pim_sync::task_save(&a, Task { notes: "sebelum terkirim".into(), ..t }).unwrap();
    sync(&a).await;
    assert_eq!(copies(&a, Kind::Tasks, &t.uid).await, 1);
    let t = pim_sync::task_save(&a, Task { title: format!("Uji tugas {stamp} ubah"), ..t }).unwrap();
    sync(&a).await;
    assert_eq!(copies(&a, Kind::Tasks, &t.uid).await, 1, "salinan lama harus terhapus");

    // Perangkat kedua melihat perubahannya.
    sync(&b).await;
    let seen = pim_sync::tasks(&b).unwrap().into_iter().find(|x| x.uid == t.uid).expect("tugas sampai di perangkat B");
    assert_eq!((seen.title.as_str(), seen.notes.as_str()), (t.title.as_str(), "sebelum terkirim"));

    // Folder tugas tidak tampil sebagai folder email.
    let folder = pim_folder::find(&a, Kind::Tasks).await.unwrap().unwrap();
    assert!(!a.db.lock().unwrap().mailboxes().unwrap().iter().any(|m| m.id == folder));

    // Tugas berulang: selesai di B membuat tugas berikutnya, A melihat keduanya.
    let rule = crate::calendar::Rule { frequency: "weekly".into(), interval: 1, ..Default::default() };
    let r = pim_sync::task_save(&b, Task { title: format!("Berulang {stamp}"), due: Some("2026-12-21".into()), rule: Some(rule), ..Default::default() }).unwrap();
    pim_sync::task_toggle(&b, &r.uid, true).unwrap();
    sync(&b).await;
    sync(&a).await;
    let mine: Vec<Task> = pim_sync::tasks(&a).unwrap().into_iter().filter(|x| x.title == r.title).collect();
    assert_eq!(mine.len(), 2);
    assert!(mine.iter().any(|x| x.status == "done") && mine.iter().any(|x| x.due.as_deref() == Some("2026-12-28") && x.status == "todo"));

    // Catatan dengan gambar dan lampiran sampai utuh di perangkat lain.
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let files = vec![
        NoteFile { name: "titik.png".into(), mime: "image/png".into(), size: 70, cid: Some("g1@lettra".into()), data: Some(png.into()) },
        NoteFile { name: "daftar.txt".into(), mime: "text/plain".into(), size: 3, cid: None, data: Some("YWJj".into()) },
    ];
    let html = format!("<div>Uji catatan {stamp}</div><ul class=\"checklist\"><li data-checked=\"true\">satu</li></ul><img data-cid=\"g1@lettra\">");
    let n = pim_sync::note_save(&a, NoteInput { html, labels: vec!["Kerja".into(), "Idé".into()], pinned: true, files, ..Default::default() }).unwrap();
    sync(&a).await;
    sync(&b).await;
    let got = pim_sync::note(&b, &n.uid).unwrap();
    assert_eq!((got.title.as_str(), got.pinned, got.labels.clone()), (n.title.as_str(), true, vec!["Kerja".to_string(), "Idé".to_string()]));
    assert!(got.html.contains("data-checked=\"true\"") && got.html.contains("data-cid=\"g1@lettra\""));
    let data: Vec<Option<String>> = got.files.iter().map(|f| f.data.clone()).collect();
    assert!(data.contains(&Some(png.to_string())) && data.contains(&Some("YWJj".to_string())));

    // Dua perangkat mengubah catatan yang sama sebelum sempat sinkron: tidak ada ketikan yang hilang.
    let full = |a: &Active| pim_sync::note(a, &n.uid).unwrap();
    let edit = |a: &Active, text: &str| {
        let f = full(a);
        pim_sync::note_save(a, NoteInput { uid: Some(n.uid.clone()), html: format!("<div>Uji catatan {stamp}</div><p>{text}</p>"), labels: f.labels, pinned: f.pinned, files: f.files, base: Some(f.updated) }).unwrap();
    };
    edit(&a, "dari A");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    edit(&b, "dari B");
    sync(&a).await;
    sync(&b).await;
    sync(&a).await;
    let texts = |a: &Active| {
        let mut v: Vec<String> = pim_sync::notes(a).unwrap().into_iter().filter(|x| x.text.contains(&stamp.to_string())).map(|x| x.text).collect();
        v.sort();
        v
    };
    let (ta, tb) = (texts(&a), texts(&b));
    println!("catatan A: {ta:?}\ncatatan B: {tb:?}");
    assert_eq!(ta, tb, "kedua perangkat harus sama");
    assert!(ta.iter().any(|t| t.contains("dari A")) && ta.iter().any(|t| t.contains("dari B")), "ketikan A dan B dua-duanya ada");

    // Hapus di B, hilang di A dan di server.
    pim_sync::task_delete(&b, &t.uid).unwrap();
    sync(&b).await;
    sync(&a).await;
    assert!(!pim_sync::tasks(&a).unwrap().iter().any(|x| x.uid == t.uid));
    assert_eq!(copies(&a, Kind::Tasks, &t.uid).await, 0);

    // Sinkron berulang tanpa perubahan tidak mengunggah apa pun.
    let before = on_server(&a, Kind::Notes).await;
    sync(&a).await;
    sync(&b).await;
    let mut after = on_server(&a, Kind::Notes).await;
    let mut before = before;
    before.sort();
    after.sort();
    assert_eq!(before, after, "tidak boleh ada unggahan tanpa perubahan");
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_jmap() {
    scenario(jmap).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_imap() {
    scenario(imap).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_ews() {
    scenario(ews).await;
}

/// Kalender Exchange: jam, deskripsi, pengingat, dan peserta bertahan saat isian lain diubah.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_kalender_ews() {
    use crate::calendar::EventInput;
    let dir = tempfile::tempdir().unwrap();
    let a = ews(dir.path());
    let title = format!("Uji EWS {}", chrono::Utc::now().timestamp_millis());
    let day = (chrono::Utc::now() + chrono::Duration::days(7)).format("%Y-%m-%d").to_string();
    let start = format!("{day}T09:00:00");
    let base = serde_json::json!({ "calendarId": "x", "title": title, "description": "Isi rapat", "start": start, "timeZone": "Asia/Jakarta", "duration": "PT1H", "allDay": false, "repeat": "none", "attendees": ["budi@lettra.test"], "alertMinutes": 30 });
    let save = |extra: serde_json::Value| {
        let mut v = base.clone();
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let input: EventInput = serde_json::from_value(v).unwrap();
        a.db.lock().unwrap().push_op("event_save", &serde_json::to_value(&input).unwrap()).unwrap();
    };
    let round = || async {
        a.db.lock().unwrap().set_meta("ews.pim.dirty", "1").unwrap();
        let (problems, _, _) = crate::ews::refresh(&a.db, a.mail().unwrap(), &a.password().unwrap()).await.unwrap();
        assert!(problems.is_empty(), "{problems:?}");
    };
    let find = || a.db.lock().unwrap().events().unwrap().into_iter().find(|e| e.title.starts_with(&title)).expect("acara ada");
    let people = |e: &crate::calendar::Event| e.participants.iter().filter(|p| p.role != "owner").map(|p| p.email.clone()).collect::<Vec<_>>();
    let utc = |e: &crate::calendar::Event| crate::recurrence::local_to_utc(e.time_zone.as_deref().and_then(|z| z.parse().ok()), crate::recurrence::parse_local(&e.start).unwrap()).to_rfc3339();
    save(serde_json::json!({}));
    round().await;
    let e = find();
    assert_eq!(utc(&e), format!("{day}T02:00:00+00:00"));
    assert_eq!((e.description.as_str(), people(&e), e.alerts[0].offset_seconds), ("Isi rapat", vec!["budi@lettra.test".to_string()], -1800));

    // Hanya judul: sisanya tidak berubah.
    let before = serde_json::json!([{ "email": "budi@lettra.test" }]);
    save(serde_json::json!({ "id": e.id, "title": format!("{title} ubah"), "attendeesBefore": before, "alertChanged": false, "alertMinutes": null, "descriptionLoaded": true }));
    round().await;
    let e = find();
    assert!(e.title.ends_with("ubah"));
    assert_eq!((utc(&e), e.description.as_str(), people(&e), e.alerts[0].offset_seconds), (format!("{day}T02:00:00+00:00"), "Isi rapat", vec!["budi@lettra.test".to_string()], -1800));

    // Tambah peserta dan ganti pengingat.
    save(serde_json::json!({ "id": e.id, "attendees": ["budi@lettra.test", "sari@lettra.test"], "attendeesBefore": before, "alertChanged": true, "alertMinutes": 10 }));
    round().await;
    let e = find();
    assert_eq!((people(&e), e.alerts[0].offset_seconds), (vec!["budi@lettra.test".to_string(), "sari@lettra.test".to_string()], -600));

    // Buang satu peserta dan pengingatnya.
    let before = serde_json::json!([{ "email": "budi@lettra.test" }, { "email": "sari@lettra.test" }]);
    save(serde_json::json!({ "id": e.id, "attendees": ["sari@lettra.test"], "attendeesBefore": before, "alertChanged": true, "alertMinutes": null }));
    round().await;
    let e = find();
    assert_eq!((people(&e), e.alerts.len()), (vec!["sari@lettra.test".to_string()], 0));

    // Impor melihat acara yang sudah ada, dengan saat mulai yang sama.
    let listed = crate::ews_pim::existing_events(&a.ews().unwrap()).await.unwrap();
    assert!(listed.iter().any(|x| x.title == e.title && utc(x) == utc(&e)));
    a.db.lock().unwrap().push_op("event_delete", &serde_json::json!({ "id": e.id })).unwrap();
    round().await;
}

/// Kalender JMAP: peserta dan pengingat yang tidak diubah tetap utuh, dan bisa dibuang semuanya.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_kalender() {
    use crate::calendar::{self, EventInput};
    let dir = tempfile::tempdir().unwrap();
    let a = jmap(dir.path());
    let s = a.session().await.unwrap();
    calendar::sync(&s, &a.db).await.unwrap();
    let cal = a.db.lock().unwrap().calendars().unwrap()[0].id.clone();
    let title = format!("Uji acara {}", chrono::Utc::now().timestamp_millis());
    let me = var("LETTRA_LIVE_USER");
    let base = serde_json::json!({ "calendarId": cal, "title": title, "start": "2026-12-24T00:00:00", "duration": "P1D", "allDay": true, "repeat": "none", "organizerEmail": me, "attendees": ["budi@lettra.test"], "alertMinutes": 30 });
    let save = |extra: serde_json::Value| {
        let mut v = base.clone();
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let input: EventInput = serde_json::from_value(v).unwrap();
        calendar::validate(&input).unwrap();
        a.db.lock().unwrap().push_op("event_save", &serde_json::to_value(&input).unwrap()).unwrap();
    };
    let latest = || a.db.lock().unwrap().events().unwrap().into_iter().find(|e| e.title.starts_with(&title)).unwrap();
    let flush = || async {
        let problems = crate::ops::flush(&s, &a.db).await.unwrap();
        assert!(problems.is_empty(), "ditolak server");
        calendar::sync(&s, &a.db).await.unwrap();
    };
    save(serde_json::json!({}));
    flush().await;
    let e = latest();
    assert_eq!((e.all_day, e.time_zone.clone(), e.alerts.len()), (true, None, 1));
    assert!(e.participants.iter().any(|p| p.email == "budi@lettra.test"), "{:?}", e.participants);
    let day = crate::recurrence::expand(&e, "2026-12-01T00:00:00Z".parse().unwrap(), "2027-01-01T00:00:00Z".parse().unwrap()).remove(0);
    let local: chrono::DateTime<chrono::Utc> = day.start_utc.parse().unwrap();
    assert_eq!(local.with_timezone(&chrono::Local).naive_local().to_string(), "2026-12-24 00:00:00");

    let before = serde_json::json!([{ "email": "budi@lettra.test" }]);
    save(serde_json::json!({ "id": e.id, "title": format!("{title} ubah"), "attendeesBefore": before, "alertMinutes": null, "alertChanged": false }));
    flush().await;
    let e2 = latest();
    assert!(e2.title.ends_with("ubah"));
    assert_eq!((&e2.participants, &e2.alerts), (&e.participants, &e.alerts));

    save(serde_json::json!({ "id": e.id, "attendees": [], "attendeesBefore": before, "alertMinutes": null, "alertChanged": true }));
    flush().await;
    let e3 = latest();
    assert!(!e3.participants.iter().any(|p| p.email == "budi@lettra.test"), "{:?}", e3.participants);
    assert!(e3.alerts.is_empty());
    a.db.lock().unwrap().push_op("event_delete", &serde_json::json!({ "id": e.id })).unwrap();
    flush().await;
}
