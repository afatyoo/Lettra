//! Tugas, catatan, kalender, dan sinkron IMAP ke server email sungguhan. Cara termudah: dev/live-tests.sh, yang membuat
//! server sekali pakai (sama dengan CI). Ke server uji lokal yang sudah ada (dev/docker-compose.yml):
//! LETTRA_LIVE_USER=.. LETTRA_LIVE_PASS=.. LETTRA_LIVE_CERT=<DER base64, untuk IMAP> cargo test --lib pim_live -- --ignored --test-threads=1
// Carbonio dan Zimbra: tambahkan LETTRA_LIVE_GUEST_IMAP=1 dan LETTRA_LIVE_NO_LABELS=1, dengan dua akun kosong.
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

fn port(k: &str, default: u16) -> u16 {
    std::env::var(k).ok().map_or(default, |v| v.parse().expect("port"))
}

fn http() -> String {
    format!("http://127.0.0.1:{}", port("LETTRA_LIVE_HTTP_PORT", 8080))
}

fn jmap(dir: &std::path::Path) -> Arc<Active> {
    let account = Account { email: var("LETTRA_LIVE_USER"), server: http().parse().unwrap(), mail: None };
    for_test(dir, account, &var("LETTRA_LIVE_PASS"))
}

pub fn imap(dir: &std::path::Path) -> Arc<Active> {
    imap_on(dir, port("LETTRA_LIVE_IMAPS_PORT", 1993))
}

pub fn imap_on(dir: &std::path::Path, incoming: u16) -> Arc<Active> {
    // Server uji memakai sertifikat buatan sendiri: dipercaya lewat pin, seperti pilihan pengguna di aplikasi.
    let pin = std::env::var("LETTRA_LIVE_CERT").ok();
    let server = |port| ServerConf { host: "127.0.0.1".into(), port, security: Security::Tls, username: var("LETTRA_LIVE_USER"), pinned_cert: pin.clone() };
    let mail = MailConf { protocol: Protocol::Imap, incoming: server(incoming), smtp: server(port("LETTRA_LIVE_SMTPS_PORT", 1465)), pop_delete: false, ews_url: None };
    let account = Account { email: var("LETTRA_LIVE_USER"), server: http().parse().unwrap(), mail: Some(mail) };
    for_test(dir, account, &var("LETTRA_LIVE_PASS"))
}

fn pop3(dir: &std::path::Path) -> Arc<Active> {
    let a = imap(dir);
    let mut account = a.account.clone();
    let mail = account.mail.as_mut().unwrap();
    mail.protocol = Protocol::Pop3;
    mail.incoming.port = port("LETTRA_LIVE_POP3S_PORT", 1995);
    drop(a);
    for_test(dir, account, &var("LETTRA_LIVE_PASS"))
}

/// Akun POP3 yang tidak pernah tersambung ke mana pun, untuk tes biasa.
pub fn offline_pop3(dir: &std::path::Path) -> Arc<Active> {
    let server = ServerConf { host: "127.0.0.1".into(), port: 1, security: Security::Tls, username: "lokal@lettra.test".into(), pinned_cert: None };
    let mail = MailConf { protocol: Protocol::Pop3, incoming: server.clone(), smtp: server, pop_delete: false, ews_url: None };
    for_test(dir, Account { email: "lokal@lettra.test".into(), server: "pop://127.0.0.1".parse().unwrap(), mail: Some(mail) }, "rahasia")
}

/// Exchange. Stalwart juga melayani EWS setelah `Exchange.enable` dinyalakan.
fn ews(dir: &std::path::Path) -> Arc<Active> {
    let server = ServerConf { host: "127.0.0.1".into(), port: port("LETTRA_LIVE_HTTP_PORT", 8080), security: Security::None, username: var("LETTRA_LIVE_USER"), pinned_cert: None };
    let mail = MailConf { protocol: Protocol::Ews, incoming: server.clone(), smtp: server, pop_delete: false, ews_url: Some(format!("{}/EWS/Exchange.asmx", http())) };
    let account = Account { email: var("LETTRA_LIVE_USER"), server: http().parse().unwrap(), mail: Some(mail) };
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
    // Server tanpa JMAP diuji dengan akun yang masih kosong.
    if std::env::var("LETTRA_LIVE_GUEST_IMAP").is_ok() {
        return;
    }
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
    // Tanggalnya relatif, karena kemunculan yang sudah lewat dilompati.
    let yesterday = chrono::Utc::now().date_naive() - chrono::Duration::days(1);
    let next_week = (yesterday + chrono::Duration::days(7)).to_string();
    let rule = crate::calendar::Rule { frequency: "weekly".into(), interval: 1, ..Default::default() };
    let r = pim_sync::task_save(&b, Task { title: format!("Berulang {stamp}"), due: Some(yesterday.to_string()), rule: Some(rule), ..Default::default() }).unwrap();
    pim_sync::task_toggle(&b, &r.uid, true).unwrap();
    sync(&b).await;
    sync(&a).await;
    let mine: Vec<Task> = pim_sync::tasks(&a).unwrap().into_iter().filter(|x| x.title == r.title).collect();
    assert_eq!(mine.len(), 2);
    assert!(mine.iter().any(|x| x.status == "done") && mine.iter().any(|x| x.due.as_deref() == Some(next_week.as_str()) && x.status == "todo"));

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

/// Satu kejadian dari seri yang dipindah, diganti judulnya, dan ditambah dari aplikasi lain, tampil apa adanya.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_kejadian_khusus() {
    use crate::calendar::{self, EventInput};
    let dir = tempfile::tempdir().unwrap();
    let a = jmap(dir.path());
    let s = a.session().await.unwrap();
    calendar::sync(&s, &a.db).await.unwrap();
    let cal = a.db.lock().unwrap().calendars().unwrap()[0].id.clone();
    let title = format!("Uji seri {}", chrono::Utc::now().timestamp_millis());
    let base = serde_json::json!({ "calendarId": cal, "title": title, "start": "2027-01-04T09:00:00", "timeZone": "Asia/Jakarta", "duration": "PT1H", "allDay": false, "repeat": "daily", "repeatCount": 4 });
    let account = s.account_for("urn:ietf:params:jmap:calendars").unwrap().to_string();
    let input: EventInput = serde_json::from_value(base.clone()).unwrap();
    let id = calendar::save(&s, &a.db, &account, &input).await.unwrap().id;
    let over = serde_json::json!({
        "2027-01-05T09:00:00": { "start": "2027-01-05T15:00:00", "duration": "PT30M", "title": "Pindah" },
        "2027-01-06T09:00:00": { "excluded": true },
        "2027-01-10T10:00:00": { "title": "Tambahan" },
    });
    let r = s.call("CalendarEvent/set", serde_json::json!({ "accountId": account, "update": { &id: { "recurrenceOverrides": over } } })).await.unwrap();
    assert!(r["notUpdated"].as_object().is_none_or(|m| m.is_empty()), "{r}");
    let seen = || {
        let e = a.db.lock().unwrap().event(&id).unwrap().unwrap();
        crate::recurrence::expand(&e, "2027-01-01T00:00:00Z".parse().unwrap(), "2027-02-01T00:00:00Z".parse().unwrap())
            .into_iter()
            .map(|o| (o.title.replace(&title, "Seri"), o.start_utc, o.end_utc))
            .collect::<Vec<_>>()
    };
    let row = |t: &str, s: &str, e: &str| (t.to_string(), format!("2027-01-{s}:00Z"), format!("2027-01-{e}:00Z"));
    let want = [
        row("Seri", "04T02:00", "04T03:00"),
        row("Pindah", "05T08:00", "05T08:30"),
        row("Seri", "07T02:00", "07T03:00"),
        row("Tambahan", "10T03:00", "10T04:00"),
    ];
    calendar::sync(&s, &a.db).await.unwrap();
    assert_eq!(seen(), want);
    // Mengganti judul seri dari Lettra tidak menghapus perubahan per kejadian.
    let mut again = base;
    again.as_object_mut().unwrap().extend(serde_json::json!({ "id": id, "title": format!("{title} ubah"), "recurrence": "keep" }).as_object().unwrap().clone());
    calendar::save(&s, &a.db, &account, &serde_json::from_value(again).unwrap()).await.unwrap();
    let got = seen();
    assert_eq!(got.iter().map(|o| o.0.as_str()).collect::<Vec<_>>(), ["Seri ubah", "Pindah", "Seri ubah", "Tambahan"]);
    s.call("CalendarEvent/set", serde_json::json!({ "accountId": account, "destroy": [id] })).await.unwrap();
}

/// Satu kejadian diubah dan dihapus dari Lettra (JMAP), tanpa menimpa perubahan dari perangkat lain.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_satu_kejadian_jmap() {
    use crate::calendar::{self, EventInput};
    use crate::commands::{queue_delete, queue_save};
    let dir = tempfile::tempdir().unwrap();
    let a = jmap(dir.path());
    let s = a.session().await.unwrap();
    calendar::sync(&s, &a.db).await.unwrap();
    let cal = a.db.lock().unwrap().calendars().unwrap()[0].id.clone();
    let account = s.account_for("urn:ietf:params:jmap:calendars").unwrap().to_string();
    let title = format!("Uji satu {}", chrono::Utc::now().timestamp_millis());
    let base = serde_json::json!({ "calendarId": cal, "title": title, "description": "Isi", "location": "Ruang 1", "start": "2027-02-01T09:00:00", "timeZone": "Asia/Jakarta", "duration": "PT1H", "allDay": false, "repeat": "daily", "repeatCount": 4 });
    let id = calendar::save(&s, &a.db, &account, &serde_json::from_value::<EventInput>(base.clone()).unwrap()).await.unwrap().id;
    let part = |day: &str| format!("{id}#2027-02-{day}T09:00:00");
    let get = |id: &str| crate::occurrence::find(&a.db.lock().unwrap(), id).unwrap();
    let edit = |day: &str, extra: serde_json::Value| {
        let e = get(&part(day)).unwrap();
        let mut v = serde_json::json!({ "id": e.id, "calendarId": cal, "title": e.title, "description": e.description, "location": e.location, "start": e.start, "timeZone": e.time_zone, "duration": e.duration, "allDay": e.all_day, "repeat": "none", "alertChanged": false });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        queue_save(&a, "event_save", v).unwrap();
    };
    let send = || async {
        let problems = crate::ops::flush(&s, &a.db).await.unwrap();
        assert!(problems.is_empty(), "ditolak server: {}", problems.len());
        calendar::sync(&s, &a.db).await.unwrap();
    };
    let seen = || {
        let e = get(&id).unwrap();
        crate::recurrence::expand(&e, "2027-01-01T00:00:00Z".parse().unwrap(), "2027-04-01T00:00:00Z".parse().unwrap()).into_iter().map(|o| (o.title.replace(&title, "Seri"), o.start_utc[8..16].to_string())).collect::<Vec<_>>()
    };
    let row = |t: &str, s: &str| (t.to_string(), s.to_string());

    // Perangkat lain mengganti judul tanggal 3 setelah Lettra terakhir sinkron.
    let r = s.call("CalendarEvent/set", serde_json::json!({ "accountId": account, "update": { &id: { "recurrenceOverrides": { "2027-02-03T09:00:00": { "title": "Dari ponsel" } } } } })).await.unwrap();
    assert!(r["notUpdated"].as_object().is_none_or(|m| m.is_empty()), "{r}");
    edit("02", serde_json::json!({ "title": "Khusus", "start": "2027-02-02T13:00:00", "duration": "PT30M", "timeChanged": true, "location": "Ruang 9", "locationChanged": true, "description": "Baru", "descriptionChanged": true, "alertMinutes": 10, "alertChanged": true }));
    send().await;
    let want = [row("Seri", "01T02:00"), row("Khusus", "02T06:00"), row("Dari ponsel", "03T02:00"), row("Seri", "04T02:00")];
    assert_eq!(seen(), want);
    let one = get(&part("02")).unwrap();
    assert_eq!((one.location.as_str(), one.description.as_str(), one.duration.as_str(), one.alerts.iter().map(|a| a.offset_seconds).collect::<Vec<_>>()), ("Ruang 9", "Baru", "PT30M", vec![-600]));
    let other = get(&part("04")).unwrap();
    assert_eq!((other.location.as_str(), other.description.as_str(), other.alerts.len()), ("Ruang 1", "Isi", 0));

    // Dikembalikan ke jam asli dan tanpa tempat; bagian lain tetap.
    edit("02", serde_json::json!({ "start": "2027-02-02T09:00:00", "timeChanged": true, "location": "", "locationChanged": true }));
    send().await;
    let one = get(&part("02")).unwrap();
    assert_eq!((one.title.as_str(), one.start.as_str(), one.location.as_str(), one.description.as_str()), ("Khusus", "2027-02-02T09:00:00", "", "Baru"));

    // Judul seri diganti: kejadian yang punya judul sendiri tidak ikut.
    let mut again = base.clone();
    again.as_object_mut().unwrap().extend(serde_json::json!({ "id": id, "title": format!("{title} ubah"), "recurrence": "keep" }).as_object().unwrap().clone());
    queue_save(&a, "event_save", again).unwrap();
    send().await;
    assert_eq!(seen().into_iter().map(|r| r.0).collect::<Vec<_>>(), ["Seri ubah", "Khusus", "Dari ponsel", "Seri ubah"]);

    // Dihapus satu per satu; yang terakhir membuang serinya.
    let remove = |day: &str| queue_delete(&a, "event_save", "event_delete", serde_json::json!({ "id": part(day), "notify": false })).unwrap();
    remove("03");
    assert_eq!(seen().len(), 3, "langsung hilang sebelum terkirim");
    send().await;
    assert_eq!(seen().into_iter().map(|r| r.1).collect::<Vec<_>>(), ["01T02:00", "02T02:00", "04T02:00"]);
    // Sinkron dari nol memberi hasil yang sama.
    a.db.lock().unwrap().remove_meta("eventState").unwrap();
    calendar::sync(&s, &a.db).await.unwrap();
    assert_eq!(seen().len(), 3);
    for day in ["01", "02", "04"] {
        remove(day);
    }
    send().await;
    assert!(get(&id).is_none());
    let r = s.call("CalendarEvent/get", serde_json::json!({ "accountId": account, "ids": [id] })).await.unwrap();
    assert_eq!(r["notFound"][0], id.as_str(), "{r}");
}

/// Exchange: seluruh seri diubah dan dihapus lewat salah satu kejadiannya.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_seluruh_seri_ews() {
    let dir = tempfile::tempdir().unwrap();
    let a = ews(dir.path());
    let title = format!("Uji seri {}", chrono::Utc::now().timestamp_millis());
    let day = (chrono::Utc::now() + chrono::Duration::days(7)).format("%Y-%m-%d");
    let refresh = || async {
        let (problems, _, _) = crate::ews::refresh(&a.db, a.mail().unwrap(), &a.password().unwrap()).await.unwrap();
        assert!(problems.is_empty(), "{problems:?}");
    };
    let mine = || {
        let mut l: Vec<_> = a.db.lock().unwrap().events().unwrap().into_iter().filter(|e| e.title.contains(&title)).collect();
        l.sort_by(|x, y| x.start.cmp(&y.start));
        l
    };
    let base = serde_json::json!({ "calendarId": "x", "title": title, "description": "Isi", "location": "Ruang 1", "start": format!("{day}T09:00:00"), "timeZone": "Asia/Jakarta", "duration": "PT1H", "allDay": false, "repeat": "daily", "repeatCount": 3 });
    crate::commands::queue_save(&a, "event_save", base.clone()).unwrap();
    refresh().await;
    let list = mine();
    eprintln!("kejadian: {:?}", list.iter().map(|e| (&e.start, e.series_part, &e.uid)).collect::<Vec<_>>());
    assert_eq!(list.len(), 3);
    assert!(list.iter().all(|e| e.series_part && e.uid == list[0].uid));
    let mut v = base;
    v.as_object_mut().unwrap().extend(serde_json::json!({ "id": list[1].id, "wholeSeries": true, "title": format!("Baru {title}"), "titleChanged": true, "location": "Ruang 2", "locationChanged": true, "alertChanged": false, "repeat": "none" }).as_object().unwrap().clone());
    crate::commands::queue_save(&a, "event_save", v).unwrap();
    assert!(mine().iter().all(|e| e.title.starts_with("Baru") && e.location == "Ruang 2"), "langsung terlihat");
    refresh().await;
    let now = mine();
    assert!(now.len() == 3 && now.iter().all(|e| e.title.starts_with("Baru") && e.location == "Ruang 2" && e.description == "Isi"), "{now:?}");
    assert_eq!(now.iter().map(|e| &e.start).collect::<Vec<_>>(), list.iter().map(|e| &e.start).collect::<Vec<_>>());
    // Satu kejadian dihapus: dua lainnya tetap.
    let remove = |id: &str, series: bool| crate::commands::queue_delete(&a, "event_save", "event_delete", serde_json::json!({ "id": id, "notify": false, "series": series })).unwrap();
    remove(&now[0].id, false);
    refresh().await;
    assert_eq!(mine().len(), 2);
    remove(&mine()[1].id, true);
    assert!(mine().is_empty(), "langsung hilang");
    refresh().await;
    assert!(mine().is_empty(), "{:?}", mine());
}

/// Sinkron email IMAP berulang saat isi folder berubah. Di beta.6 sampai beta.10 sinkron kedua macet
/// selamanya, jadi jalannya di thread sendiri: kunci yang macet menahan thread dan batas waktu tokio tidak pernah tiba.
#[test]
#[ignore = "butuh server uji lokal"]
fn pim_live_imap_folder_berubah() {
    let (done, wait) = std::sync::mpsc::channel();
    let work = std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(folder_berubah());
        let _ = done.send(());
    });
    match wait.recv_timeout(std::time::Duration::from_secs(30)) {
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("sinkron IMAP macet"),
        _ => work.join().unwrap(),
    }
}

async fn folder_berubah() {
    use crate::store::Op;
    let (da, db) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, other) = (imap(da.path()), imap(db.path()));
    let folder = format!("Uji-sinkron-{}", chrono::Utc::now().timestamp_millis());
    let mut o = other.imap().await.unwrap();
    crate::imap::create_child(&mut o, None, &folder).await.unwrap();
    let mail = |n: u32| format!("From: Budi <budi@lettra.test>\r\nTo: uji@lettra.test\r\nSubject: Email {n}\r\nMessage-ID: <{n}.{folder}@lettra.test>\r\nDate: Tue, 22 Dec 2026 09:00:00 +0700\r\n\r\nIsi {n}\r\n").into_bytes();
    let sync = || async {
        let mut s = a.imap().await.unwrap();
        crate::imap::sync(&mut s, &a.db).await.unwrap()
    };
    let subjects = || {
        let mut v: Vec<(String, bool)> = a.db.lock().unwrap().emails_in(&folder, 100).unwrap().into_iter().map(|m| (m.subject, m.unread)).collect();
        v.sort();
        v
    };
    let row = |n: u32, unread| (format!("Email {n}"), unread);

    o.append(&folder, None, None, mail(1)).await.unwrap();
    sync().await;
    assert_eq!(subjects(), [row(1, true)]);

    // Email masuk setelah sinkron pertama: dilaporkan sebagai email baru.
    o.append(&folder, None, None, mail(2)).await.unwrap();
    let fresh = sync().await;
    assert_eq!(fresh.iter().map(|m| m.subject.as_str()).collect::<Vec<_>>(), ["Email 2"]);
    assert_eq!(subjects(), [row(1, true), row(2, true)]);

    // Dibaca, lalu dihapus dari perangkat lain.
    let id = a.db.lock().unwrap().emails_in(&folder, 100).unwrap().into_iter().find(|m| m.subject == "Email 1").unwrap().id;
    let caps = crate::imap::caps(&mut o).await;
    let op = |kind: &str| Op { id: 0, kind: kind.into(), payload: serde_json::json!({ "id": id, "value": true }), error: None };
    crate::imap::execute(&mut o, &std::sync::Mutex::new(crate::store::Store::memory().unwrap()), &caps, &op("seen")).await.unwrap();
    let fresh = sync().await;
    assert!(fresh.is_empty(), "perubahan flag bukan email baru: {:?}", fresh.iter().map(|m| (&m.id, &m.subject)).collect::<Vec<_>>());
    assert_eq!(subjects(), [row(1, false), row(2, true)]);
    crate::imap::execute(&mut o, &std::sync::Mutex::new(crate::store::Store::memory().unwrap()), &caps, &op("destroy")).await.unwrap();
    sync().await;
    assert_eq!(subjects(), [row(2, true)]);

    // Folder dikosongkan: email berikutnya tetap email baru, bukan sinkron pertama.
    let id = a.db.lock().unwrap().emails_in(&folder, 100).unwrap()[0].id.clone();
    let op = Op { id: 0, kind: "destroy".into(), payload: serde_json::json!({ "id": id, "value": true }), error: None };
    crate::imap::execute(&mut o, &std::sync::Mutex::new(crate::store::Store::memory().unwrap()), &caps, &op).await.unwrap();
    assert!(sync().await.is_empty());
    assert!(subjects().is_empty());
    o.append(&folder, None, None, mail(3)).await.unwrap();
    let fresh = sync().await;
    assert_eq!(fresh.iter().map(|m| m.subject.as_str()).collect::<Vec<_>>(), ["Email 3"]);
    assert!(sync().await.is_empty(), "tidak diberitahukan dua kali");

    // Folder dihapus di server: email lokalnya ikut hilang.
    crate::imap::folder_op(&mut o, &other.db, "delete", &folder, "").await.unwrap();
    // Carbonio memutus koneksi yang sedang membuka folder itu; percobaan berikutnya harus pulih sendiri.
    {
        let mut s = a.imap().await.unwrap();
        match crate::imap::sync(&mut s, &a.db).await {
            Ok(_) | Err(crate::jmap::Error::Offline(_)) => {}
            Err(e) => panic!("{e:?}"),
        }
    }
    sync().await;
    assert!(subjects().is_empty());
}

/// Tunda kirim: yang dibatalkan tidak pernah sampai, sisanya terkirim sekali walau aplikasi ditutup di antaranya.
async fn urungkan_kirim(make: fn(&std::path::Path) -> Arc<Active>) {
    async fn flush(a: &Active) {
        let _syncing = a.busy.lock().await;
        let (done, stopped) = tokio::time::timeout(std::time::Duration::from_secs(20), crate::outbox::send_due(a)).await.expect("tidak menunggu sinkron");
        assert!(stopped.is_none() && done.iter().all(|o| o.error.is_none()), "{stopped:?}");
    }
    let guest = Guest::new("urungkan");
    let arrived = || async {
        let mut list = guest_mail(&guest.account).await;
        list.retain(|s| s.contains(&guest.tag));
        list
    };
    let dir = tempfile::tempdir().unwrap();
    let a = make(dir.path());
    if a.mail().is_some_and(|m| m.protocol == Protocol::Pop3) {
        flush(&a).await;
    } else {
        sync(&a).await;
    }
    let queue = |name: &str| {
        let m = crate::ops::Outgoing { to: var("LETTRA_LIVE_GUEST"), subject: format!("{} {name}", guest.tag), html: "<p>Isi</p>".into(), text: "Isi".into(), hold_seconds: 4, ..Default::default() };
        crate::ops::queue_send(&a.db.lock().unwrap(), &a.account.email, m).unwrap()
    };
    let batal = queue("batal");
    let kirim = queue("kirim");
    flush(&a).await;
    assert_eq!(a.db.lock().unwrap().ops().unwrap().len(), 2, "masih ditahan");
    let back = crate::ops::cancel_send(&a.db.lock().unwrap(), batal).unwrap();
    assert_eq!(back["subject"], format!("{} batal", guest.tag));
    drop(a);

    let a = make(dir.path());
    tokio::time::sleep(std::time::Duration::from_millis(4100)).await;
    assert!(crate::ops::cancel_send(&a.db.lock().unwrap(), kirim).is_err(), "waktunya sudah habis");
    flush(&a).await;
    flush(&a).await;
    let left: Vec<i64> = a.db.lock().unwrap().ops().unwrap().iter().map(|o| o.id).collect();
    assert_eq!(left, [batal], "yang batal tetap di Kotak Keluar sampai dibuka lagi");
    // Server uji di CI kadang lama mengantar; berhenti menunggu begitu emailnya sampai.
    for _ in 0..90 {
        if !arrived().await.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert_eq!(arrived().await, [format!("{} kirim", guest.tag)]);
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_urungkan_kirim_jmap() {
    urungkan_kirim(jmap).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_urungkan_kirim_ews() {
    urungkan_kirim(ews).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_urungkan_kirim_imap() {
    urungkan_kirim(imap).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_urungkan_kirim_pop3() {
    urungkan_kirim(pop3).await;
}

/// Isi kotak masuk peserta: subjek tiap email, terlama dulu.
async fn guest_mail(g: &Active) -> Vec<String> {
    if std::env::var("LETTRA_LIVE_GUEST_IMAP").is_ok() {
        return guest_mail_imap().await;
    }
    let s = g.session().await.unwrap();
    let ids = s.call("Email/query", serde_json::json!({ "sort": [{ "property": "receivedAt", "isAscending": true }] })).await.unwrap()["ids"].clone();
    let r = s.call("Email/get", serde_json::json!({ "ids": ids, "properties": ["subject"] })).await.unwrap();
    r["list"].as_array().unwrap().iter().map(|m| m["subject"].as_str().unwrap_or_default().to_string()).collect()
}

/// Sama, untuk server tanpa JMAP. Carbonio tidak menulis jenis undangan di subjek, jadi dibaca dari berkas ICS.
async fn guest_mail_imap() -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let list = inbox_ics(&guest_imap(dir.path())).await;
    list.iter().map(|(subject, ics)| {
        let kind = if ics.contains("METHOD:CANCEL") { "Cancelled" } else if ics.contains("SEQUENCE:0") { "Invitation" } else { "Updated" };
        format!("{kind}: {subject}")
    }).collect()
}

fn guest_imap(dir: &std::path::Path) -> Arc<Active> {
    let server = ServerConf { host: "127.0.0.1".into(), port: port("LETTRA_LIVE_IMAPS_PORT", 1993), security: Security::Tls, username: var("LETTRA_LIVE_GUEST"), pinned_cert: std::env::var("LETTRA_LIVE_CERT").ok() };
    let smtp = ServerConf { port: port("LETTRA_LIVE_SMTPS_PORT", 1465), ..server.clone() };
    let mail = MailConf { protocol: Protocol::Imap, incoming: server, smtp, pop_delete: false, ews_url: None };
    for_test(dir, Account { email: var("LETTRA_LIVE_GUEST"), server: http().parse().unwrap(), mail: Some(mail) }, &var("LETTRA_LIVE_PASS"))
}

/// Subjek dan isi .ics tiap email undangan di kotak masuk, terlama dulu.
async fn inbox_ics(a: &Active) -> Vec<(String, String)> {
    use futures_util::TryStreamExt;
    let mut s = a.imap().await.unwrap();
    if s.examine("INBOX").await.unwrap().exists == 0 {
        return Vec::new();
    }
    let list: Vec<_> = s.uid_fetch("1:*", "(UID BODY.PEEK[])").await.unwrap().try_collect().await.unwrap();
    list.iter().filter_map(|f| {
        let m = mail_parser::MessageParser::default().parse(f.body()?)?;
        let ics = m.parts.iter().filter_map(|p| p.text_contents()).find(|t| t.starts_with("BEGIN:VCALENDAR"))?;
        Some((m.subject().unwrap_or_default().to_string(), ics.replace("\r\n ", "")))
    }).collect()
}

/// Undangan yang benar-benar sampai ke peserta. Judul acara selalu diawali `tag`.
struct Guest {
    account: Arc<Active>,
    tag: String,
    _dir: tempfile::TempDir,
}

impl Guest {
    fn new(kind: &str) -> Guest {
        let dir = tempfile::tempdir().unwrap();
        let account = Account { email: var("LETTRA_LIVE_GUEST"), server: http().parse().unwrap(), mail: None };
        let tag = format!("{kind}{}", chrono::Utc::now().timestamp_millis());
        Guest { account: for_test(dir.path(), account, &var("LETTRA_LIVE_PASS")), tag, _dir: dir }
    }

    /// Tunggu sampai ada `n` email, lalu sebentar lagi untuk menangkap kiriman yang tidak seharusnya ada.
    async fn expect(&self, n: usize, last: &str, step: &str) {
        let mut got: Vec<String>;
        for i in 0..40 {
            got = guest_mail(&self.account).await.into_iter().filter(|m| m.contains(&self.tag)).collect::<Vec<_>>();
            if got.len() >= n {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            assert!(i < 39, "{step}: baru {got:?}");
        }
        tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
        got = guest_mail(&self.account).await.into_iter().filter(|m| m.contains(&self.tag)).collect();
        assert_eq!(got.len(), n, "{step}: {got:?}");
        assert!(got[n - 1].starts_with(last), "{step}: {got:?}");
    }

    fn input(&self, extra: serde_json::Value) -> crate::calendar::EventInput {
        let day = (chrono::Utc::now() + chrono::Duration::days(7)).format("%Y-%m-%d");
        let mut v = serde_json::json!({ "calendarId": "x", "title": self.tag, "start": format!("{day}T09:00:00"), "timeZone": "Asia/Jakarta", "duration": "PT1H", "allDay": false, "repeat": "none", "attendees": [var("LETTRA_LIVE_GUEST")], "organizerEmail": var("LETTRA_LIVE_USER") });
        if extra.get("id").is_some() {
            v["attendeesBefore"] = serde_json::json!([{ "email": var("LETTRA_LIVE_GUEST") }]);
            v["alertChanged"] = false.into();
        }
        if extra["timeChanged"] == true {
            v["start"] = format!("{day}T13:00:00").into();
        }
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    }
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_undangan_ews() {
    let g = Guest::new("EWS");
    let dir = tempfile::tempdir().unwrap();
    let a = ews(dir.path());
    let save = |extra: serde_json::Value| {
        let input = g.input(extra);
        let a = a.clone();
        async move {
            a.db.lock().unwrap().push_op("event_save", &serde_json::to_value(&input).unwrap()).unwrap();
            let (problems, _, _) = crate::ews::refresh(&a.db, a.mail().unwrap(), &a.password().unwrap()).await.unwrap();
            assert!(problems.is_empty(), "{problems:?}");
        }
    };
    save(serde_json::json!({})).await;
    g.expect(1, "Invitation", "acara baru").await;
    a.db.lock().unwrap().set_meta("ews.pim.dirty", "1").unwrap();
    crate::ews::refresh(&a.db, a.mail().unwrap(), &a.password().unwrap()).await.unwrap();
    let id = a.db.lock().unwrap().events().unwrap().into_iter().find(|e| e.title == g.tag).unwrap().id;
    save(serde_json::json!({ "id": id, "title": format!("{} judul", g.tag) })).await;
    g.expect(1, "Invitation", "judul saja").await;
    save(serde_json::json!({ "id": id, "timeChanged": true })).await;
    g.expect(2, "Updated", "jam").await;
    save(serde_json::json!({ "id": id, "timeChanged": true, "location": "Ruang 3", "locationChanged": true })).await;
    g.expect(3, "Updated", "tempat").await;
    let id = a.db.lock().unwrap().events().unwrap().into_iter().find(|e| e.title == g.tag).unwrap().id;
    a.db.lock().unwrap().push_op("event_delete", &serde_json::json!({ "id": id, "notify": true })).unwrap();
    let (problems, _, _) = crate::ews::refresh(&a.db, a.mail().unwrap(), &a.password().unwrap()).await.unwrap();
    assert!(problems.is_empty(), "{problems:?}");
    g.expect(4, "Cancelled", "rapat dihapus").await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_undangan_jmap() {
    let g = Guest::new("JMAP");
    let dir = tempfile::tempdir().unwrap();
    let a = jmap(dir.path());
    let s = a.session().await.unwrap();
    let r = s.call("Calendar/get", serde_json::json!({})).await.unwrap();
    let (account, calendar) = (r["accountId"].as_str().unwrap().to_string(), r["list"][0]["id"].clone());
    let save = |extra: serde_json::Value| {
        let mut input = g.input(extra);
        input.calendar_id = calendar.as_str().unwrap().into();
        let (s, a, account) = (&s, &a, &account);
        async move { crate::calendar::save(s, &a.db, account, &input).await.unwrap() }
    };
    let id = save(serde_json::json!({})).await.id;
    g.expect(1, "Invitation", "acara baru").await;
    save(serde_json::json!({ "id": id, "title": format!("{} judul", g.tag) })).await;
    g.expect(1, "Invitation", "judul saja").await;
    save(serde_json::json!({ "id": id, "timeChanged": true })).await;
    g.expect(2, "Updated", "jam").await;
    save(serde_json::json!({ "id": id, "timeChanged": true, "location": "Ruang 3", "locationChanged": true })).await;
    g.expect(3, "Updated", "tempat").await;
    save(serde_json::json!({ "id": id, "timeChanged": true, "location": "Ruang 3", "attendees": [] })).await;
    g.expect(4, "Cancelled", "peserta dibuang").await;

    // Rapat dihapus: dengan dan tanpa pembatalan.
    for (kind, tell) in [("HAPUS", true), ("DIAM", false)] {
        let g = Guest::new(kind);
        let mut input = g.input(serde_json::json!({}));
        input.calendar_id = calendar.as_str().unwrap().into();
        let id = crate::calendar::save(&s, &a.db, &account, &input).await.unwrap().id;
        g.expect(1, "Invitation", "acara baru").await;
        crate::calendar::delete(&s, &a.db, &account, &id, tell).await.unwrap();
        g.expect(if tell { 2 } else { 1 }, if tell { "Cancelled" } else { "Invitation" }, kind).await;
    }

    // Satu kejadian dari rapat berulang: peserta dikabari bila jamnya berubah atau dibatalkan, tidak untuk judul.
    let g = Guest::new("SATU");
    let mut input = g.input(serde_json::json!({ "repeat": "daily", "repeatCount": 3 }));
    input.calendar_id = calendar.as_str().unwrap().into();
    let made = crate::calendar::save(&s, &a.db, &account, &input).await.unwrap();
    g.expect(1, "Invitation", "rapat berulang").await;
    let part = |n: i64| format!("{}#{}", made.id, crate::recurrence::format_local(crate::recurrence::parse_local(&made.start).unwrap() + chrono::Duration::days(n)));
    let change = |extra: serde_json::Value| {
        let e = crate::occurrence::find(&a.db.lock().unwrap(), &part(1)).unwrap().unwrap();
        let mut v = serde_json::json!({ "id": e.id, "calendarId": e.calendar_id, "title": e.title, "description": "", "location": "", "start": e.start, "timeZone": e.time_zone, "duration": e.duration, "allDay": false, "repeat": "none", "alertChanged": false, "organizerEmail": var("LETTRA_LIVE_USER") });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        crate::commands::queue_save(&a, "event_save", v).unwrap();
    };
    change(serde_json::json!({ "title": format!("{} judul", g.tag) }));
    assert!(crate::ops::flush(&s, &a.db).await.unwrap().is_empty());
    g.expect(1, "Invitation", "judul satu kejadian").await;
    change(serde_json::json!({ "start": part(1).split_once('#').unwrap().1.replace("T09", "T15"), "timeChanged": true }));
    assert!(crate::ops::flush(&s, &a.db).await.unwrap().is_empty());
    g.expect(2, "Updated", "jam satu kejadian").await;
    crate::commands::queue_delete(&a, "event_save", "event_delete", serde_json::json!({ "id": part(2), "notify": true })).unwrap();
    assert!(crate::ops::flush(&s, &a.db).await.unwrap().is_empty());
    g.expect(3, "", "satu kejadian dibatalkan").await;

    // Acara buatan beta.11 ke bawah: pesertanya belum pernah diundang, baru tahu saat jamnya berubah.
    let old = Guest::new("LAMA");
    let mail = |e: String| serde_json::json!({ "imip": format!("mailto:{e}") });
    let ev = serde_json::json!({ "@type": "Event", "uid": format!("{}@lettra", old.tag), "title": old.tag, "calendarIds": { calendar.as_str().unwrap(): true }, "start": "2027-01-05T09:00:00", "timeZone": "Asia/Jakarta", "duration": "PT1H", "replyTo": mail(var("LETTRA_LIVE_USER")), "participants": {
        "p1": { "@type": "Participant", "email": var("LETTRA_LIVE_USER"), "roles": { "owner": true, "attendee": true }, "sendTo": mail(var("LETTRA_LIVE_USER")), "participationStatus": "accepted" },
        "p2": { "@type": "Participant", "email": var("LETTRA_LIVE_GUEST"), "roles": { "attendee": true }, "sendTo": mail(var("LETTRA_LIVE_GUEST")), "participationStatus": "needs-action" } } });
    let r = s.call("CalendarEvent/set", serde_json::json!({ "accountId": account, "create": { "e": ev } })).await.unwrap();
    let mut input = old.input(serde_json::json!({ "id": r["created"]["e"]["id"], "timeChanged": true }));
    input.calendar_id = calendar.as_str().unwrap().into();
    crate::calendar::save(&s, &a.db, &account, &input).await.unwrap();
    old.expect(1, "", "acara lama").await;
}

/// Carbonio dan Zimbra membuang label alamat email.
fn label(name: &str) -> Option<&str> {
    std::env::var("LETTRA_LIVE_NO_LABELS").is_err().then_some(name)
}

/// Kalender dan kontak akun IMAP lewat CalDAV dan CardDAV.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_dav() {
    let d = tempfile::tempdir().unwrap();
    let a = imap(d.path());
    let (user, pass) = (var("LETTRA_LIVE_USER"), var("LETTRA_LIVE_PASS"));
    let web = reqwest::Client::new();
    let send = async |method: &str, path: &str, body: String, kind: &str| {
        let r = web.request(method.parse().unwrap(), format!("{}{path}", http())).basic_auth(&user, Some(&pass)).header("Content-Type", kind).body(body).send().await.unwrap();
        // Kalender di Nextcloud boleh menolak tugas (VTODO).
        assert!(r.status().is_success() || path.contains("/tugas-"), "{method} {path}: {}", r.status());
    };
    // Alamat http ke loopback harus diisi sendiri; pencarian otomatis hanya memakai https.
    crate::dav::configure(&a, &http(), "", None).unwrap();
    let st = crate::dav::restart(&a).await.unwrap();
    assert!(st.calendar.is_some() && st.contacts.is_some() && st.ask.is_none() && !st.refused, "{st:?}");
    let cals = a.db.lock().unwrap().calendars().unwrap();
    assert!(cals.iter().any(|c| c.is_default && c.can_write));

    let stamp = chrono::Utc::now().timestamp_millis();
    let (cal, card) = (cals.iter().find(|c| c.is_default).unwrap().id.clone(), a.db.lock().unwrap().meta("defaultAddressBook").unwrap().unwrap());
    let ics = |uid: &str, body: &str| format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//uji//ID\r\n{}END:VCALENDAR\r\n", body.replace("UID", &format!("UID:{uid}-{stamp}")).replace('\n', "\r\n"));
    let seri = |title: &str| ics("seri", &format!("BEGIN:VEVENT\nUID\nDTSTAMP:20261222T000000Z\nDTSTART;TZID=Asia/Jakarta:20270104T090000\nDURATION:PT1H\nSUMMARY:{title}\nRRULE:FREQ=DAILY;COUNT=3\nEND:VEVENT\nBEGIN:VEVENT\nUID\nDTSTAMP:20261222T000000Z\nRECURRENCE-ID;TZID=Asia/Jakarta:20270105T090000\nDTSTART;TZID=Asia/Jakarta:20270105T150000\nDURATION:PT1H\nSUMMARY:{title} pindah\nEND:VEVENT\n"));
    let path = |n: &str| format!("{cal}{n}-{stamp}.ics");
    send("PUT", &path("seri"), seri("Seri & <uji>"), "text/calendar").await;
    send("PUT", &path("tugas"), ics("tugas", "BEGIN:VTODO\nUID\nDTSTAMP:20261222T000000Z\nSUMMARY:Bukan acara\nEND:VTODO\n"), "text/calendar").await;
    // Lebih dari satu bagian permintaan.
    for n in 0..60 {
        send("PUT", &path(&format!("b{n}")), ics(&format!("b{n}"), &format!("BEGIN:VEVENT\nUID\nDTSTAMP:20261222T000000Z\nDTSTART:20270201T020000Z\nDURATION:PT30M\nSUMMARY:Banyak {n}\nEND:VEVENT\n")), "text/calendar").await;
    }
    let vcf = format!("{card}k-{stamp}.vcf");
    send("PUT", &vcf, format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:k-{stamp}\r\nFN:Budi Uji\r\nN:Uji;Budi;;;\r\nEMAIL;TYPE=WORK:budi{stamp}@contoh.test\r\nEND:VCARD\r\n"), "text/vcard").await;

    let titles = || {
        let mut v: Vec<String> = a.db.lock().unwrap().events().unwrap().into_iter().filter(|e| e.uid.ends_with(&stamp.to_string())).map(|e| e.title).collect();
        v.sort();
        v
    };
    crate::dav::sync(&a, &st).await.unwrap();
    let got = titles();
    assert_eq!(got.len(), 62, "{got:?}");
    assert_eq!(got[60..], ["Seri & <uji>", "Seri & <uji> pindah"]);
    let contact = || a.db.lock().unwrap().contacts(None).unwrap().into_iter().find(|c| c.uid == format!("k-{stamp}"));
    let c = contact().expect("kontak masuk");
    assert_eq!((c.name.as_str(), c.emails[0].value.clone(), c.emails[0].label.as_deref()), ("Budi Uji", format!("budi{stamp}@contoh.test"), label("work")));

    // Diubah dan dihapus dari aplikasi lain; kejadian yang dipindah tidak lagi ada di versi baru.
    let single = ics("seri", "BEGIN:VEVENT\nUID\nDTSTAMP:20261222T000000Z\nDTSTART;TZID=Asia/Jakarta:20270104T090000\nDURATION:PT1H\nSUMMARY:Seri baru\nEND:VEVENT\n");
    send("PUT", &path("seri"), single, "text/calendar").await;
    for n in 0..60 {
        send("DELETE", &path(&format!("b{n}")), String::new(), "text/calendar").await;
    }
    send("DELETE", &vcf, String::new(), "text/vcard").await;
    crate::dav::sync(&a, &st).await.unwrap();
    assert_eq!(titles(), ["Seri baru"]);
    assert!(contact().is_none());
    send("DELETE", &path("seri"), String::new(), "text/calendar").await;
    send("DELETE", &path("tugas"), String::new(), "text/calendar").await;
    crate::dav::sync(&a, &st).await.unwrap();
    assert!(titles().is_empty());
}

/// Kontak akun IMAP lewat antrean: buat, ubah dari dua tempat, gabung, impor, grup, dan hapus.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_dav_kontak() {
    use crate::commands::{import_vcards, merge_queued, queue_delete, queue_save};
    use crate::contacts::Contact;
    let (d1, d2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, other) = (imap(d1.path()), imap(d2.path()));
    for x in [&a, &other] {
        crate::dav::configure(x, &http(), "", None).unwrap();
        crate::dav::restart(x).await.unwrap();
        assert!(crate::dav::contacts_writable(x));
    }
    let stamp = chrono::Utc::now().timestamp_millis();
    let mail = |n: &str| format!("{n}.{stamp}@contoh.test");
    let list = |x: &Active| -> Vec<Contact> {
        let mut v: Vec<Contact> = x.db.lock().unwrap().contacts(None).unwrap().into_iter().filter(|c| c.name.ends_with(&stamp.to_string())).collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    };
    let get = |x: &Active, n: &str| list(x).into_iter().find(|c| c.name.starts_with(n)).unwrap_or_else(|| panic!("{n} tidak ada: {:?}", list(x)));
    let round = async |x: &Active| {
        x.db.lock().unwrap().set_meta("dav.round", "0").unwrap();
        crate::dav::refresh(x).await
    };
    let ok = async |x: &Active| assert_eq!(round(x).await, Vec::<String>::new());
    let save = |x: &Active, v: serde_json::Value| queue_save(x, "contact_save", v).unwrap();
    let edited = |c: &Contact, extra: serde_json::Value| {
        let mut v = serde_json::json!({ "id": c.id, "name": c.name, "emails": c.emails, "phones": c.phones, "organization": c.organization, "kind": c.kind, "members": c.members });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    let values = |c: &Contact| c.emails.iter().map(|e| e.value.split('.').next().unwrap().to_string()).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(" ");

    // Baru, lalu disunting lagi sebelum sempat terkirim.
    let temp = save(&a, serde_json::json!({ "name": format!("Budi {stamp}"), "emails": [{ "value": mail("b1"), "label": "work" }] }));
    save(&a, serde_json::json!({ "id": temp, "name": format!("Budi {stamp}"), "emails": [{ "value": mail("b1"), "label": "work" }], "phones": [{ "value": "+62 811", "label": "private" }], "organization": "PT Contoh; Jaya" }));
    ok(&a).await;
    ok(&other).await;
    let c = get(&other, "Budi");
    assert_eq!((c.organization.as_str(), c.phones[0].value.as_str(), c.emails[0].label.as_deref(), c.read_only), ("PT Contoh; Jaya", "+62 811", label("work"), false));
    assert_eq!((list(&a).len(), get(&a, "Budi").id), (1, c.id.clone()));

    // Dua perangkat mengubah bagian berbeda dari kontak yang sama.
    save(&other, edited(&c, serde_json::json!({ "emails": [{ "value": mail("b1"), "label": "work" }, { "value": mail("b2"), "label": "private" }] })));
    ok(&other).await;
    save(&a, edited(&get(&a, "Budi"), serde_json::json!({ "organization": "PT Baru", "emails": [{ "value": mail("b1"), "label": "work" }, { "value": mail("b3"), "label": null }] })));
    ok(&a).await;
    let c = get(&a, "Budi");
    assert_eq!((c.organization.as_str(), values(&c).as_str()), ("PT Baru", "b1 b2 b3"));

    // Bagian yang sama diubah berbeda: isi server menang dan pengguna diberi tahu.
    ok(&other).await;
    save(&other, edited(&get(&other, "Budi"), serde_json::json!({ "organization": "PT Dari Sana" })));
    ok(&other).await;
    save(&a, edited(&c, serde_json::json!({ "organization": "PT Dari Sini" })));
    let told = round(&a).await;
    assert!(told.len() == 1 && told[0].contains("tempat lain"), "{told:?}");
    assert_eq!(get(&a, "Budi").organization, "PT Dari Sana");

    // Impor membawa bagian yang tidak ditampilkan, dan menyunting tidak menghilangkannya.
    let vcf = format!("BEGIN:VCARD\r\nVERSION:3.0\r\nN:{stamp};Sari;;;\r\nFN:Sari {stamp}\r\nEMAIL;TYPE=WORK:{}\r\nNOTE:Catatan rahasia\r\nX-UJI-LAIN:tetap\r\nEND:VCARD\r\n", mail("s1"));
    let r = import_vcards(&a, vcf.as_bytes()).unwrap();
    assert_eq!((r.created, r.skipped), (1, 0));
    ok(&a).await;
    assert_eq!(import_vcards(&a, vcf.as_bytes()).unwrap().skipped, 1);
    save(&a, edited(&get(&a, "Sari"), serde_json::json!({ "organization": "PT Sari" })));
    ok(&a).await;
    let sari = get(&a, "Sari");
    let raw = reqwest::Client::new().get(format!("{}{}", http(), sari.id)).basic_auth(var("LETTRA_LIVE_USER"), Some(var("LETTRA_LIVE_PASS"))).send().await.unwrap().text().await.unwrap();
    assert!(raw.contains("Catatan rahasia") && raw.to_uppercase().contains("X-UJI-LAIN") && raw.contains("PT Sari"), "{raw}");

    // Berkas versi 2.1 diterima server setelah ditulis ulang.
    let old = format!("BEGIN:VCARD\r\nVERSION:2.1\r\nN;ENCODING=QUOTED-PRINTABLE;CHARSET=UTF-8:{stamp};Jos=C3=A9;;;\r\nTEL;CELL:0811\r\nEMAIL;INTERNET;WORK:{}\r\nEND:VCARD\r\n", mail("j1"));
    assert_eq!(import_vcards(&a, old.as_bytes()).unwrap().created, 1);
    ok(&a).await;
    ok(&other).await;
    let jose = get(&other, "José");
    assert_eq!((jose.phones[0].value.as_str(), jose.emails[0].label.as_deref()), ("0811", label("work")));
    queue_delete(&a, "contact_save", "contact_delete", serde_json::json!({ "id": jose.id })).unwrap();
    ok(&a).await;

    // Grup.
    save(&a, serde_json::json!({ "name": format!("Tim {stamp}"), "kind": "group", "members": [get(&a, "Budi").uid] }));
    ok(&a).await;
    save(&a, edited(&get(&a, "Tim"), serde_json::json!({ "members": [sari.uid] })));
    ok(&a).await;
    ok(&other).await;
    let g = get(&other, "Tim");
    assert_eq!((g.kind.as_str(), g.members), ("group", vec![sari.uid.clone()]));

    // Gabung, lalu hapus. Yang sudah dihapus di tempat lain tidak menjadi masalah.
    merge_queued(&a, &sari.id, &[get(&a, "Budi").id]).unwrap();
    assert_eq!(list(&a).len(), 2);
    ok(&a).await;
    ok(&other).await;
    assert_eq!((list(&other).len(), values(&get(&other, "Sari")).as_str()), (2, "b1 b2 b3 s1"));
    let gone = get(&other, "Sari");
    for x in [&a, &other] {
        for c in list(x) {
            queue_delete(x, "contact_save", "contact_delete", serde_json::json!({ "id": c.id })).unwrap();
        }
    }
    ok(&a).await;
    ok(&other).await;
    assert!(list(&a).is_empty() && list(&other).is_empty());
    // Menyunting kontak yang sudah tidak ada: ditolak dengan jelas dan tidak muncul lagi.
    other.db.lock().unwrap().upsert_contacts(std::slice::from_ref(&gone)).unwrap();
    save(&other, edited(&gone, serde_json::json!({ "organization": "x" })));
    let told = round(&other).await;
    assert!(told.len() == 1 && told[0].contains("sudah dihapus"), "{told:?}");
    assert!(list(&other).is_empty() && other.db.lock().unwrap().ops().unwrap().is_empty());
}

/// Acara akun IMAP lewat antrean: buat, ubah dari dua tempat, seri, satu kejadian, pindah kalender, impor, hapus.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_dav_acara() {
    use crate::calendar::Event;
    use crate::commands::{queue_delete, queue_save};
    use serde_json::{json, Value};
    let (d1, d2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, other) = (imap(d1.path()), imap(d2.path()));
    let stamp = chrono::Utc::now().timestamp_millis();
    let web = reqwest::Client::new();
    let call = async |method: &str, path: &str, body: &str| {
        let r = web.request(method.parse().unwrap(), format!("{}{path}", http())).basic_auth(var("LETTRA_LIVE_USER"), Some(var("LETTRA_LIVE_PASS"))).body(body.to_string()).send().await.unwrap();
        (r.status(), r.text().await.unwrap())
    };
    for x in [&a, &other] {
        crate::dav::configure(x, &http(), "", None).unwrap();
        crate::dav::restart(x).await.unwrap();
        assert!(crate::dav_events::writable(x));
    }
    let cal = a.db.lock().unwrap().calendars().unwrap().into_iter().find(|c| c.is_default).unwrap().id;
    // Kalender kedua, untuk pindah.
    let second = format!("{}/uji-{stamp}/", cal.trim_end_matches('/').rsplit_once('/').unwrap().0);
    let (made, text) = call("MKCALENDAR", &second, "").await;
    assert!(made.is_success(), "{made} {text}");

    let list = |x: &Active| -> Vec<Event> {
        let mut v: Vec<Event> = x.db.lock().unwrap().events().unwrap().into_iter().filter(|e| e.title.ends_with(&stamp.to_string())).collect();
        v.sort_by(|a, b| (&a.title, &a.id).cmp(&(&b.title, &b.id)));
        v
    };
    let get = |x: &Active, n: &str| list(x).into_iter().find(|e| e.title.starts_with(n)).unwrap_or_else(|| panic!("{n} tidak ada: {:?}", list(x)));
    let round = async |x: &Active| {
        x.db.lock().unwrap().set_meta("dav.round", "0").unwrap();
        crate::dav::refresh(x).await
    };
    let ok = async |x: &Active| assert_eq!(round(x).await, Vec::<String>::new());
    let base = |title: &str| json!({ "calendarId": cal, "title": format!("{title} {stamp}"), "description": "Isi, satu\ndua", "location": "Ruang 1", "start": "2027-01-05T09:00:00", "timeZone": "Asia/Jakarta", "duration": "PT1H", "allDay": false, "repeat": "none", "alertMinutes": 15 });
    let edited = |e: &Event, extra: Value| {
        let mut v = json!({ "id": e.id, "calendarId": e.calendar_id, "title": e.title, "description": e.description, "location": e.location, "start": e.start, "timeZone": e.time_zone, "duration": e.duration, "allDay": e.all_day, "repeat": "none", "recurrence": "keep", "rules": e.rules, "excluded": e.excluded, "alertChanged": false });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    let save = |x: &Active, v: Value| queue_save(x, "event_save", v).unwrap();
    let delete = |x: &Active, id: &str| queue_delete(x, "event_save", "event_delete", json!({ "id": id, "notify": false })).unwrap();
    let starts = |x: &Active| {
        let at = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&chrono::Utc);
        let mut v: Vec<String> = list(x).iter().flat_map(|e| crate::recurrence::expand(e, at("2027-01-01T00:00:00Z"), at("2027-03-01T00:00:00Z"))).map(|o| format!("{} {}", o.start_utc, o.title.split(' ').next().unwrap())).collect();
        v.sort();
        v
    };

    // Baru, disunting sebelum terkirim.
    let temp = save(&a, base("Rapat"));
    let mut again = base("Rapat");
    (again["id"], again["duration"]) = (json!(temp), json!("PT90M"));
    save(&a, again);
    ok(&a).await;
    ok(&other).await;
    let e = get(&other, "Rapat");
    assert_eq!((e.start.as_str(), e.duration.as_str(), e.time_zone.as_deref(), e.description.as_str(), e.location.as_str(), e.alerts.len()), ("2027-01-05T09:00:00", "PT90M", Some("Asia/Jakarta"), "Isi, satu\ndua", "Ruang 1", 1));
    assert_eq!((list(&a).len(), get(&a, "Rapat").id), (1, e.id.clone()));

    // Aplikasi lain menambah data yang tidak dikenal; dua perangkat mengubah bagian berbeda.
    let raw = call("GET", &e.id, "").await.1;
    let (st, _) = call("PUT", &e.id, &raw.replacen("END:VEVENT", "X-UJI-LAIN:tetap\r\nCATEGORIES:KERJA\r\nEND:VEVENT", 1)).await;
    assert!(st.is_success());
    save(&other, edited(&e, json!({ "location": "Ruang 2" })));
    ok(&other).await;
    save(&a, edited(&get(&a, "Rapat"), json!({ "start": "2027-01-06T10:00:00", "alertChanged": true, "alertMinutes": 60 })));
    ok(&a).await;
    let e = get(&a, "Rapat");
    assert_eq!((e.location.as_str(), e.start.as_str(), e.alerts[0].offset_seconds), ("Ruang 2", "2027-01-06T10:00:00", -3600));
    let raw = call("GET", &e.id, "").await.1;
    assert!(raw.contains("X-UJI-LAIN:tetap") && raw.contains("KERJA"), "{raw}");

    // Bagian yang sama: isi server menang dan pengguna diberi tahu.
    save(&other, edited(&get(&other, "Rapat"), json!({ "location": "Sana" })));
    ok(&other).await;
    save(&a, edited(&e, json!({ "location": "Sini" })));
    let told = round(&a).await;
    assert!(told.len() == 1 && told[0].contains("tempat lain"), "{told:?}");
    assert_eq!(get(&a, "Rapat").location, "Sana");

    // Pindah kalender, lalu disunting lagi sebelum pindahnya terkirim.
    save(&a, edited(&get(&a, "Rapat"), json!({ "calendarId": second })));
    save(&a, edited(&get(&a, "Rapat"), json!({ "title": format!("Pindahan {stamp}") })));
    ok(&a).await;
    ok(&other).await;
    for x in [&a, &other] {
        let e = get(x, "Pindahan");
        assert!(e.calendar_id == second && e.id.starts_with(&second) && list(x).len() == 1, "{e:?}");
    }
    delete(&a, &get(&a, "Pindahan").id);
    assert!(list(&a).is_empty());
    ok(&a).await;
    ok(&other).await;
    assert!(list(&other).is_empty());

    // Seri dengan satu kejadian yang dipindah aplikasi lain.
    let mut v = base("Seri");
    (v["repeat"], v["repeatCount"]) = (json!("daily"), json!(4));
    save(&a, v);
    ok(&a).await;
    let e = get(&a, "Seri");
    let raw = call("GET", &e.id, "").await.1;
    let part = format!("BEGIN:VEVENT\r\nUID:{}\r\nDTSTAMP:20261222T000000Z\r\nRECURRENCE-ID;TZID=Asia/Jakarta:20270106T090000\r\nDTSTART;TZID=Asia/Jakarta:20270106T150000\r\nDURATION:PT1H\r\nSUMMARY:Geser {stamp}\r\nEND:VEVENT\r\nEND:VCALENDAR", e.uid);
    assert!(call("PUT", &e.id, &raw.replacen("END:VCALENDAR", &part, 1)).await.0.is_success());
    ok(&a).await;
    assert_eq!(starts(&a), ["2027-01-05T02:00:00Z Seri", "2027-01-06T08:00:00Z Geser", "2027-01-07T02:00:00Z Seri", "2027-01-08T02:00:00Z Seri"]);
    save(&a, edited(&get(&a, "Seri"), json!({ "start": "2027-01-05T11:00:00", "recurrence": "adjust" })));
    ok(&a).await;
    ok(&other).await;
    let want = ["2027-01-05T04:00:00Z Seri", "2027-01-06T08:00:00Z Geser", "2027-01-07T04:00:00Z Seri", "2027-01-08T04:00:00Z Seri"];
    assert_eq!((starts(&a), starts(&other)), (want.map(String::from).to_vec(), want.map(String::from).to_vec()));
    save(&a, edited(&get(&a, "Geser"), json!({ "start": "2027-01-06T16:00:00" })));
    ok(&a).await;
    ok(&other).await;
    assert_eq!(starts(&other)[1], "2027-01-06T09:00:00Z Geser");
    delete(&a, &get(&a, "Geser").id);
    ok(&a).await;
    ok(&other).await;
    let want = ["2027-01-05T04:00:00Z Seri", "2027-01-07T04:00:00Z Seri", "2027-01-08T04:00:00Z Seri"];
    assert_eq!((starts(&a), starts(&other)), (want.map(String::from).to_vec(), want.map(String::from).to_vec()));

    // Kejadian yang belum pernah dipisah: satu diubah dan satu dihapus sebelum ada yang terkirim.
    let series = get(&a, "Seri");
    let part = |key: &str, extra: Value| {
        let mut v = edited(&series, extra);
        (v["id"], v["rules"], v["excluded"]) = (json!(format!("{}#{key}", series.id)), json!([]), json!([]));
        if v["start"] == json!(series.start) { v["start"] = json!(key); }
        v
    };
    save(&a, part("2027-01-07T11:00:00", json!({ "title": format!("Sendiri {stamp}"), "start": "2027-01-07T15:00:00" })));
    delete(&a, &format!("{}#2027-01-08T11:00:00", series.id));
    let want = ["2027-01-05T04:00:00Z Seri", "2027-01-07T08:00:00Z Sendiri"];
    assert_eq!(starts(&a), want, "langsung terlihat sebelum terkirim");
    ok(&a).await;
    ok(&other).await;
    assert_eq!((starts(&a), starts(&other)), (want.map(String::from).to_vec(), want.map(String::from).to_vec()));
    assert!(get(&other, "Sendiri").series_part && get(&other, "Seri").rules.len() == 1);
    // Sudah dihapus di perangkat lain sebelum suntingannya sampai.
    delete(&other, &get(&other, "Sendiri").id);
    ok(&other).await;
    save(&a, edited(&get(&a, "Sendiri"), json!({ "location": "x" })));
    let told = round(&a).await;
    assert!(told.len() == 1 && told[0].contains("sudah tidak ada"), "{told:?}");
    ok(&a).await;
    assert_eq!(starts(&a), want[..1]);

    // Seharian dan zona dengan jam musim panas.
    let mut v = base("Libur");
    (v["allDay"], v["start"], v["duration"]) = (json!(true), json!("2027-02-10T00:00:00"), json!("P2D"));
    save(&a, v);
    let mut v = base("Paris");
    (v["timeZone"], v["start"]) = (json!("Europe/Paris"), json!("2027-07-05T09:00:00"));
    save(&a, v);
    ok(&a).await;
    ok(&other).await;
    let (day, paris) = (get(&other, "Libur"), get(&other, "Paris"));
    assert_eq!((day.all_day, day.start.as_str(), day.duration.as_str()), (true, "2027-02-10T00:00:00", "P2D"));
    assert_eq!((paris.time_zone.as_deref(), paris.start.as_str()), (Some("Europe/Paris"), "2027-07-05T09:00:00"));

    // Impor, dan impor ulang yang dikenali.
    let ics = format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//x//y\r\nMETHOD:PUBLISH\r\nBEGIN:VEVENT\r\nUID:i1-{stamp}\r\nDTSTAMP:20261222T000000Z\r\nDTSTART:20270201T020000Z\r\nSUMMARY:Impor {stamp}\r\nX-UJI-LAIN:tetap\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:i2-{stamp}\r\nDTSTAMP:20261222T000000Z\r\nDTSTART:20270202T020000Z\r\nSUMMARY:Kedua {stamp}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n");
    assert_eq!(crate::dav_events::import(&a, ics.as_bytes()).unwrap(), 2);
    let e = get(&a, "Impor");
    save(&a, edited(&e, json!({ "location": "Aula" })));
    ok(&a).await;
    assert_eq!(crate::dav_events::import(&a, ics.as_bytes()).unwrap(), 0);
    ok(&other).await;
    let e = get(&other, "Impor");
    assert_eq!(e.location, "Aula");
    assert!(call("GET", &e.id, "").await.1.contains("X-UJI-LAIN:tetap"));

    // Sudah dihapus di tempat lain: suntingan ditolak dengan jelas, hapus tidak menjadi masalah.
    delete(&other, &e.id);
    ok(&other).await;
    save(&a, edited(&get(&a, "Impor"), json!({ "location": "x" })));
    let told = round(&a).await;
    assert!(told.len() == 1 && told[0].contains("sudah dihapus"), "{told:?}");
    let twice = get(&other, "Kedua").id;
    delete(&a, &twice);
    delete(&other, &twice);
    ok(&a).await;
    ok(&other).await;
    for e in list(&a) {
        delete(&a, &e.id);
    }
    ok(&a).await;
    ok(&other).await;
    assert!(list(&a).is_empty() && list(&other).is_empty());
    assert!(a.db.lock().unwrap().ops().unwrap().is_empty());
    call("DELETE", &second, "").await;
}

/// Undangan yang dikirim server CalDAV, dan hapus tanpa mengabari.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_undangan_dav() {
    use crate::commands::{queue_delete, queue_save};
    let dir = tempfile::tempdir().unwrap();
    let a = imap(dir.path());
    crate::dav::configure(&a, &http(), "", None).unwrap();
    crate::dav::restart(&a).await.unwrap();
    assert!(crate::dav_events::invites(&a));
    let cal = a.db.lock().unwrap().calendars().unwrap().into_iter().find(|c| c.is_default).unwrap().id;
    let round = async || {
        a.db.lock().unwrap().set_meta("dav.round", "0").unwrap();
        assert_eq!(crate::dav::refresh(&a).await, Vec::<String>::new());
    };
    for (kind, tell) in [("DAVHAPUS", true), ("DAVDIAM", false)] {
        let g = Guest::new(kind);
        let save = async |extra: serde_json::Value| {
            let mut v = serde_json::to_value(g.input(extra)).unwrap();
            v["calendarId"] = cal.clone().into();
            queue_save(&a, "event_save", v).unwrap();
            round().await;
            a.db.lock().unwrap().events().unwrap().into_iter().find(|e| e.title.starts_with(&g.tag)).unwrap()
        };
        let e = save(serde_json::json!({})).await;
        // Carbonio tidak menulis penyelenggara sebagai peserta.
        assert!(e.participants.iter().any(|p| p.email == var("LETTRA_LIVE_GUEST")), "{:?}", e.participants);
        g.expect(1, "Invitation", "acara baru").await;
        save(serde_json::json!({ "id": e.id, "timeChanged": true })).await;
        g.expect(2, "Updated", "jam").await;
        queue_delete(&a, "event_save", "event_delete", serde_json::json!({ "id": e.id, "notify": tell })).unwrap();
        round().await;
        g.expect(if tell { 3 } else { 2 }, if tell { "Cancelled" } else { "Updated" }, kind).await;
    }
}

/// Peserta memakai akun IMAP dan menjawab undangan dari emailnya. Penyelenggara dikabari sekali tiap jawaban.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_undangan_dijawab_imap() {
    use crate::commands::{queue_delete, queue_save};
    let (d1, d2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, guest) = (imap(d1.path()), guest_imap(d2.path()));
    for x in [&a, &guest] {
        crate::dav::configure(x, &http(), "", None).unwrap();
        crate::dav::restart(x).await.unwrap();
        assert!(crate::dav_events::invites(x));
        println!("alamat menurut server: {:?}", x.db.lock().unwrap().meta(crate::imap_invite::MINE).unwrap());
    }
    let round = async |x: &Active| {
        x.db.lock().unwrap().set_meta("dav.round", "0").unwrap();
        assert_eq!(crate::dav::refresh(x).await, Vec::<String>::new());
    };
    let cal = a.db.lock().unwrap().calendars().unwrap().into_iter().find(|c| c.is_default).unwrap().id;
    // Undangan sudah ditaruh server di kalender, sudah dihapus dari sana, dan satu kejadian dari seri yang dipindah.
    for kind in ["JAWAB", "HILANG", "SERI"] {
        let g = Guest::new(kind);
        let save = async |extra: serde_json::Value| {
            let mut v = serde_json::to_value(g.input(extra)).unwrap();
            v["calendarId"] = cal.clone().into();
            queue_save(&a, "event_save", v).unwrap();
            round(&a).await;
            a.db.lock().unwrap().events().unwrap().into_iter().find(|e| e.title == g.tag).unwrap()
        };
        let rule = serde_json::json!({ "rules": [{ "frequency": "daily", "interval": 1, "count": 3 }], "recurrence": "replace" });
        let made = save(if kind == "SERI" { rule } else { serde_json::json!({}) }).await;
        let uid = made.uid.clone();
        // Email undangan terbaru di kotak masuk peserta, dibuka seperti di aplikasi.
        let open = async |n: usize| {
            for _ in 0..60 {
                let mut s = guest.imap().await.unwrap();
                crate::imap::sync(&mut s, &guest.db).await.unwrap();
                let inbox = guest.db.lock().unwrap().mailbox_by_role("inbox").unwrap().unwrap().id;
                let list: Vec<_> = guest.db.lock().unwrap().emails_in(&inbox, 500).unwrap().into_iter().filter(|m| m.subject.contains(&g.tag)).collect();
                if list.len() >= n {
                    let id = list.into_iter().max_by_key(|m| crate::imap::parse_id(&m.id).unwrap().1).unwrap().id;
                    let body = crate::imap::body(&guest, &id).await.unwrap();
                    drop(s);
                    let mut cards = crate::imap_invite::cards(&guest, &body.attachments.iter().collect::<Vec<_>>()).await;
                    assert_eq!(cards.len(), 1, "{:?}", body.attachments);
                    return cards.remove(0);
                }
                drop(s);
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
            panic!("{kind}: undangan ke-{n} tidak sampai");
        };
        let mut card = open(1).await;
        if kind == "SERI" {
            let day = made.start.split('T').next().unwrap().parse::<chrono::NaiveDate>().unwrap() + chrono::Duration::days(1);
            // Satu kejadian ditulis langsung ke server, seperti dari aplikasi kalender lain.
            let url = format!("{}{}", http(), made.id);
            let web = reqwest::Client::new();
            let auth = |r: reqwest::RequestBuilder| r.basic_auth(var("LETTRA_LIVE_USER"), Some(var("LETTRA_LIVE_PASS")));
            let text = auth(web.get(&url)).send().await.unwrap().text().await.unwrap();
            let (from, to) = (text.find("BEGIN:VEVENT").unwrap(), text.rfind("END:VCALENDAR").unwrap());
            let d = day.format("%Y%m%d");
            let part: String = text[from..to].split_inclusive('\n').filter(|l| !["RRULE", "DTSTART", "DTEND", "DURATION", "SEQUENCE"].iter().any(|n| l.starts_with(n))).collect::<String>()
                .replacen("BEGIN:VEVENT\r\n", &format!("BEGIN:VEVENT\r\nRECURRENCE-ID;TZID=Asia/Jakarta:{d}T090000\r\nDTSTART;TZID=Asia/Jakarta:{d}T150000\r\nDTEND;TZID=Asia/Jakarta:{d}T160000\r\nSEQUENCE:1\r\n"), 1);
            let r = auth(web.put(&url)).header("Content-Type", "text/calendar; charset=utf-8").body(format!("{}{part}{}", &text[..to], &text[to..])).send().await.unwrap();
            assert!(r.status().is_success(), "{} {}", r.status(), r.text().await.unwrap());
            card = open(2).await;
            assert_eq!(card.start_local, format!("{day}T15:00:00"));
        } else {
            assert_eq!(card.start_local, made.start);
        }
        assert_eq!((card.title.as_str(), card.method.as_str(), card.my_status.as_deref(), card.error.as_deref()), (g.tag.as_str(), "request", Some("needs-action"), None));
        assert_eq!(card.organizer, var("LETTRA_LIVE_USER"));
        round(&guest).await;
        let mine = || guest.db.lock().unwrap().events().unwrap().into_iter().filter(|e| e.uid == uid).collect::<Vec<_>>();
        println!("{kind}: di kalender peserta sebelum dijawab: {}", mine().len());
        if kind == "HILANG" {
            for e in mine() {
                queue_delete(&guest, "event_save", "event_delete", serde_json::json!({ "id": e.id, "notify": false })).unwrap();
            }
            round(&guest).await;
            assert!(mine().is_empty());
        }
        let replies = async || inbox_ics(&a).await.into_iter().filter(|(_, t)| t.contains("METHOD:REPLY") && t.contains(&uid)).count();
        let part = kind == "SERI";
        for (n, status) in ["accepted", "declined"].into_iter().enumerate() {
            let e = crate::imap_invite::respond(&guest, &card.blob_id, status).await.unwrap();
            assert_eq!(e.title, g.tag);
            round(&guest).await;
            round(&guest).await;
            assert!(guest.db.lock().unwrap().ops().unwrap().is_empty());
            let now = open(if part { 2 } else { 1 }).await;
            assert_eq!(now.my_status.as_deref(), Some(status), "{kind}");
            assert_eq!(mine().len(), if part { 2 } else { 1 }, "{kind}: {:?}", mine());
            // Penyelenggara melihat jawabannya.
            let mut seen = String::new();
            for _ in 0..40 {
                round(&a).await;
                let e = a.db.lock().unwrap().events().unwrap().into_iter().find(|e| e.uid == uid && e.series_part == part).unwrap();
                seen = e.participants.iter().find(|p| p.email == var("LETTRA_LIVE_GUEST")).map(|p| p.status.clone()).unwrap_or_default();
                if seen == status && replies().await > n {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
            assert_eq!(seen, status, "{kind}: jawaban di kalender penyelenggara");
            tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
            assert_eq!(replies().await, n + 1, "{kind}: satu kabar tiap jawaban");
        }
        queue_delete(&a, "event_save", "event_delete", serde_json::json!({ "id": made.id, "notify": false })).unwrap();
        round(&a).await;
    }
}

/// Pencarian IMAP menemukan email lama yang belum ada di cache, tanpa mengacaukan sinkron sesudahnya.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_imap_cari_di_server() {
    use crate::search::SearchFilter;
    const BOX: &str = "Uji cari";
    let dir = tempfile::tempdir().unwrap();
    let a = imap(dir.path());
    let mail = |n: u32, body: &str| format!("From: Budi <budi@contoh.test>\r\nTo: ani@contoh.test\r\nSubject: Laporan {n}\r\nMessage-ID: <cari{n}@contoh.test>\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n");
    {
        let mut s = a.imap().await.unwrap();
        let _ = s.delete(BOX).await;
        s.create(BOX).await.unwrap();
        s.append(BOX, None, Some("\"01-Feb-2020 10:00:00 +0000\""), mail(1, "kata kunci zamrud dan idé kedua")).await.unwrap();
        s.append(BOX, None, Some("\"02-Feb-2020 10:00:00 +0000\""), mail(2, "zamrud yang akan dihapus")).await.unwrap();
        for n in 3..=260 {
            s.append(BOX, Some("(\\Seen)"), None, mail(n, &format!("isi biasa{}", ".".repeat(n as usize % 20)))).await.unwrap();
        }
    }
    let run = || async {
        let mut s = a.imap().await.unwrap();
        crate::imap::sync(&mut s, &a.db).await.unwrap()
    };
    let subjects = |v: &[crate::store::Email]| v.iter().map(|m| m.subject.clone()).collect::<Vec<_>>();
    let count = || a.db.lock().unwrap().emails_in(BOX, 10_000).unwrap().len();
    let cari = |f: SearchFilter| {
        let a = a.clone();
        async move { crate::commands::search_remote(&a, &f).await.unwrap() }
    };
    let text = |t: &str| SearchFilter { text: t.into(), ..Default::default() };
    run().await;
    assert_eq!(count(), 200, "cache hanya memuat email terbaru");

    // Kata yang hanya ada di isi email lama, urutan kata bebas, dan huruf di luar ASCII.
    assert_eq!(subjects(&cari(text("zamrud")).await), ["Laporan 2", "Laporan 1"]);
    assert_eq!(subjects(&cari(text("kunci kata zamrud")).await), ["Laporan 1"]);
    assert_eq!(subjects(&cari(text("idé")).await), ["Laporan 1"]);
    let f = SearchFilter { from: Some("budi".into()), to: Some("ani".into()), subject: Some("Laporan".into()), before: Some("2020-02-02".into()), folder: Some(BOX.into()), unread: true, ..Default::default() };
    let hit = cari(f).await;
    assert_eq!(subjects(&hit), ["Laporan 1"]);
    assert!(cari(SearchFilter { folder: Some("inbox".into()), ..text("zamrud") }).await.is_empty());
    // Hasilnya bisa dibuka dan lampiran tidak salah dikenali.
    assert!(!crate::imap::raw(&mut a.imap().await.unwrap(), &hit[0].id).await.unwrap().is_empty());
    assert!(cari(SearchFilter { has_attachment: true, folder: Some(BOX.into()), ..Default::default() }).await.is_empty());

    // Email yang dihapus di sini tapi belum terkirim ke server tidak muncul lagi.
    let gone = cari(text("dihapus")).await.remove(0).id;
    {
        let mut db = a.db.lock().unwrap();
        crate::ops::apply_local(&mut db, "destroy", &serde_json::json!({ "id": gone })).unwrap();
        db.push_op("destroy", &serde_json::json!({ "id": gone })).unwrap();
    }
    assert_eq!(subjects(&cari(text("zamrud")).await), ["Laporan 1"]);

    // Email baru yang ditemukan pencarian lebih dulu tetap diberitahukan, sekali saja; email lama tidak.
    a.imap().await.unwrap().append(BOX, None, None, mail(300, "zamrud terbaru")).await.unwrap();
    // Server mengindeks isi email sesaat setelah email masuk.
    let mut hit = Vec::new();
    for _ in 0..50 {
        hit = cari(text("terbaru")).await;
        if !hit.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(subjects(&hit), ["Laporan 300"]);
    assert_eq!(subjects(&run().await), ["Laporan 300"]);
    assert_eq!(count(), 202, "celah di bawah rentang sinkron tidak ikut diunduh");
    a.imap().await.unwrap().append(BOX, None, None, mail(301, "biasa")).await.unwrap();
    assert_eq!(subjects(&run().await), ["Laporan 301"]);

    // Muat lebih lama mengisi celahnya, bukan melompat ke bawah email hasil pencarian.
    crate::imap::older(&mut a.imap().await.unwrap(), &a.db, BOX).await.unwrap();
    assert!(count() >= 261, "{}", count());

    // Pencarian yang sudah diganti kata lain berhenti, yang terakhir tetap menjawab.
    let (lama, baru) = tokio::join!(cari(text("isi")), cari(text("terbaru")));
    assert_eq!((lama.len(), subjects(&baru)), (0, vec!["Laporan 300".to_string()]));
    a.imap().await.unwrap().delete(BOX).await.unwrap();
}

/// Pencarian Exchange menemukan email yang belum disinkron, tanpa mengacaukan sinkron sesudahnya.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_ews_cari_di_server() {
    use crate::search::SearchFilter;
    const BOX: &str = "Uji cari Exchange";
    let (dir, dir2, dir3) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, i) = (ews(dir.path()), imap(dir2.path()));
    let e = a.ews().unwrap();
    let mail = |n: u32, body: &str| format!("From: Budi Santoso <budi@contoh.test>\r\nTo: Ani <ani@contoh.test>\r\nCc: cici@contoh.test\r\nSubject: Arsip {n}\r\nMessage-ID: <cariews{n}@contoh.test>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n--b\r\nContent-Type: application/pdf; name=a.pdf\r\nContent-Disposition: attachment; filename=a.pdf\r\n\r\nlampiran {n}\r\n--b--\r\n");
    let mut s = i.imap().await.unwrap();
    let _ = s.delete(BOX).await;
    s.create(BOX).await.unwrap();
    s.append(BOX, None, None, mail(1, "biasa")).await.unwrap();
    let run = |a: Arc<Active>| async move { crate::ews::refresh(&a.db, a.mail().unwrap(), &a.password().unwrap()).await.unwrap().1 };
    let subjects = |v: &[crate::store::Email]| v.iter().map(|m| m.subject.clone()).collect::<Vec<_>>();
    let cari = |f: SearchFilter| {
        let a = a.clone();
        async move { crate::commands::search_remote(&a, &f).await.unwrap() }
    };
    let text = |t: &str| SearchFilter { text: t.into(), ..Default::default() };
    run(a.clone()).await;
    let folder = a.db.lock().unwrap().mailboxes().unwrap().into_iter().find(|b| b.name == BOX).unwrap().id;
    let cached = || {
        let mut v = subjects(&a.db.lock().unwrap().emails_in(&folder, 1000).unwrap());
        v.sort();
        v
    };
    let recorded = || a.db.lock().unwrap().meta(&format!("ews.found.{folder}")).unwrap();
    assert_eq!(cached(), ["Arsip 1"]);

    // Masuk di server setelah sinkron terakhir: belum ada di cache.
    s.append(BOX, Some("(\\Seen)"), Some("\"01-Feb-2020 10:00:00 +0000\""), mail(2, "kata kunci zamrud dan idé kedua")).await.unwrap();
    s.append(BOX, None, Some("\"02-Feb-2020 10:00:00 +0000\""), mail(3, "zamrud yang akan hilang")).await.unwrap();
    s.append(BOX, Some("(\\Flagged)"), Some("\"03-Feb-2020 10:00:00 +0000\""), mail(4, "zamrud terbaru")).await.unwrap();
    let mut hit = Vec::new();
    // Server mengindeks isi email sesaat setelah email masuk.
    for _ in 0..50 {
        hit = cari(text("zamrud")).await;
        if hit.len() == 3 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(subjects(&hit), ["Arsip 4", "Arsip 3", "Arsip 2"]);
    assert_eq!(subjects(&cari(text("kunci kata BUDI zamrud")).await), ["Arsip 2"]);
    assert_eq!(subjects(&cari(text("idé")).await), ["Arsip 2"]);
    let here = |f: SearchFilter| cari(SearchFilter { folder: Some(BOX.into()), ..f });
    let old = || SearchFilter { before: Some("2020-02-03".into()), ..Default::default() };
    assert_eq!(subjects(&here(old()).await), ["Arsip 3", "Arsip 2"]);
    assert_eq!(subjects(&here(SearchFilter { after: Some("2020-02-02".into()), ..old() }).await), ["Arsip 3"]);
    assert_eq!(subjects(&here(SearchFilter { unread: true, ..old() }).await), ["Arsip 3"]);
    assert_eq!(subjects(&here(SearchFilter { flagged: true, ..Default::default() }).await), ["Arsip 4"]);
    let f = SearchFilter { from: Some("budi".into()), to: Some("cici".into()), subject: Some("arsip 2".into()), has_attachment: true, ..text("zamrud") };
    assert_eq!(subjects(&here(f).await), ["Arsip 2"]);
    assert!(here(SearchFilter { from: Some("dedi".into()), ..Default::default() }).await.is_empty());
    assert!(here(SearchFilter { min_size_kb: Some(1000), ..Default::default() }).await.is_empty());
    assert!(cari(SearchFilter { folder: Some("inbox".into()), ..text("zamrud") }).await.is_empty());

    // Hasilnya bisa dibuka beserta lampirannya.
    let id = |n: usize| hit[4 - n].id.clone();
    assert!(crate::ews::body(&e, &a.db, &id(2)).await.unwrap().text.contains("zamrud"));
    assert_eq!(crate::ews::attachment(&e, &format!("ews:{}:0", id(2))).await.unwrap().2, b"lampiran 2");

    // Dihapus di server sebelum sinkron mengenalnya: tidak tertinggal di cache. Email baru tetap diberitahukan, sekali saja.
    assert!(recorded().is_some());
    crate::ews::delete_items(&e, &[id(3)]).await.unwrap();
    assert_eq!(subjects(&run(a.clone()).await), ["Arsip 4"]);
    assert_eq!(cached(), ["Arsip 1", "Arsip 2", "Arsip 4"]);
    assert_eq!(recorded(), None);
    assert!(run(a.clone()).await.is_empty());

    // Datang lalu hilang lagi: jumlah isi folder sama, tetapi foldernya tetap diperiksa.
    s.append(BOX, Some("(\\Seen)"), None, mail(5, "biasa")).await.unwrap();
    let gone = here(SearchFilter { subject: Some("arsip 5".into()), ..Default::default() }).await;
    crate::ews::delete_items(&e, &[gone[0].id.clone()]).await.unwrap();
    assert_eq!(cached().len(), 4);
    run(a.clone()).await;
    assert_eq!(cached(), ["Arsip 1", "Arsip 2", "Arsip 4"]);

    // Sudah tercakup sinkron: penghapusan berikutnya dikabarkan seperti biasa.
    crate::ews::delete_items(&e, &[id(2)]).await.unwrap();
    run(a.clone()).await;
    assert_eq!(cached(), ["Arsip 1", "Arsip 4"]);

    // Dihapus di sini tapi belum terkirim ke server: tidak muncul lagi.
    {
        let mut db = a.db.lock().unwrap();
        crate::ops::apply_local(&mut db, "destroy", &serde_json::json!({ "id": id(4) })).unwrap();
        db.push_op("destroy", &serde_json::json!({ "id": id(4) })).unwrap();
    }
    assert!(cari(text("zamrud")).await.is_empty());

    // Dicari sebelum sinkron pertama folder: email lama tidak dianggap email baru.
    let b = ews(dir3.path());
    let boxes = crate::ews::folders(&e).await.unwrap();
    b.db.lock().unwrap().replace_mailboxes(&boxes).unwrap();
    assert_eq!(subjects(&crate::commands::search_remote(&b, &text("zamrud")).await.unwrap()), ["Arsip 4"]);
    assert!(run(b.clone()).await.is_empty());
    assert_eq!(b.db.lock().unwrap().emails_in(&folder, 1000).unwrap().len(), 2);

    // Pencarian yang sudah diganti kata lain berhenti, yang terakhir tetap menjawab.
    let (lama, baru) = tokio::join!(cari(text("biasa")), cari(text("arsip")));
    assert_eq!((lama.len(), subjects(&baru)), (0, vec!["Arsip 1".to_string()]));
    run(a.clone()).await;
    s.delete(BOX).await.unwrap();
}

/// Email Exchange yang berubah di server tetap berlabel dan tidak dianggap email masuk.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_ews_label_tetap() {
    let (de, di) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, other) = (ews(de.path()), imap(di.path()));
    let tag = format!("Berlabel {}", chrono::Utc::now().timestamp_millis());
    let run = || async { crate::ews::sync(&a.ews().unwrap(), &a.db).await.unwrap().0 };
    let mine = |list: Vec<crate::store::Email>| list.into_iter().filter(|m| m.subject == tag).count();
    run().await;
    let mut s = other.imap().await.unwrap();
    s.append("INBOX", None, None, format!("From: a@lettra.test\r\nSubject: {tag}\r\nMessage-ID: <{}@lettra.test>\r\n\r\nisi\r\n", tag.replace(' ', "")).into_bytes()).await.unwrap();
    assert_eq!(mine(run().await), 1, "email masuk diberitahukan");
    let get = || a.db.lock().unwrap().recent(500).unwrap().into_iter().find(|m| m.subject == tag).unwrap();
    let id = get().id;
    a.db.lock().unwrap().set_keyword(&id, "$label-proyek", true).unwrap();
    crate::ews::set_flags(&a.ews().unwrap(), std::slice::from_ref(&id), "flag", true).await.unwrap();
    // Bintang tidak mengubah jumlah email, jadi foldernya disinkron langsung.
    let folder = get().mailbox_ids[0].clone();
    let (fresh, _) = crate::ews::sync_folder(&a.ews().unwrap(), &a.db, &folder).await.unwrap();
    assert_eq!(mine(fresh), 0, "perubahan bukan email masuk");
    let m = get();
    assert!(m.keywords.iter().any(|k| k == "$flagged") && m.keywords.iter().any(|k| k == "$label-proyek"), "{:?}", m.keywords);
}

/// Tanpa kalender di server, jawaban undangan dikirim lewat SMTP. Jawaban yang diganti sebelum terkirim tidak ikut berangkat.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_undangan_dijawab_lewat_email() {
    let (d1, d2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, guest) = (imap(d1.path()), guest_imap(d2.path()));
    crate::dav::configure(&a, &http(), "", None).unwrap();
    crate::dav::restart(&a).await.unwrap();
    let round = async || {
        a.db.lock().unwrap().set_meta("dav.round", "0").unwrap();
        assert_eq!(crate::dav::refresh(&a).await, Vec::<String>::new());
    };
    let g = Guest::new("SURAT");
    let mut v = serde_json::to_value(g.input(serde_json::json!({}))).unwrap();
    v["calendarId"] = a.db.lock().unwrap().calendars().unwrap().into_iter().find(|c| c.is_default).unwrap().id.into();
    crate::commands::queue_save(&a, "event_save", v).unwrap();
    round().await;
    g.expect(1, "Invitation", "acara baru").await;

    let mut s = guest.imap().await.unwrap();
    crate::imap::sync(&mut s, &guest.db).await.unwrap();
    let id = guest.db.lock().unwrap().recent(500).unwrap().into_iter().find(|m| m.subject.contains(&g.tag)).unwrap().id;
    let body = crate::imap::body(&guest, &id).await.unwrap();
    let files: Vec<_> = body.attachments.iter().collect();
    let card = crate::imap_invite::cards(&guest, &files).await.remove(0);
    let send = async || {
        let (done, stopped) = crate::outbox::send_due(&guest).await;
        assert!(stopped.is_none() && done.iter().all(|o| o.error.is_none()));
        assert!(guest.db.lock().unwrap().ops().unwrap().is_empty());
    };
    let mut sent = 0;
    for list in [vec!["accepted"], vec!["tentative", "declined"]] {
        for status in &list {
            crate::imap_invite::respond(&guest, &card.blob_id, status).await.unwrap();
        }
        send().await;
        sent += 1;
        let want = list.last().unwrap();
        let mut seen = (0, String::new());
        for _ in 0..40 {
            let replies: Vec<_> = inbox_ics(&a).await.into_iter().filter(|(_, t)| t.contains("METHOD:REPLY") && t.contains(&card.uid)).collect();
            round().await;
            let e = a.db.lock().unwrap().events().unwrap().into_iter().find(|e| e.uid == card.uid).unwrap();
            seen = (replies.len(), e.participants.iter().find(|p| p.email == var("LETTRA_LIVE_GUEST")).unwrap().status.clone());
            if seen == (sent, want.to_string()) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        assert_eq!(seen, (sent, want.to_string()), "email balasan dan jawaban di kalender penyelenggara");
        assert_eq!(crate::imap_invite::cards(&guest, &files).await[0].my_status.as_deref(), Some(*want));
    }
}

// ---------- aturan, balasan cuti, kuota, tanda baca ----------

/// Tamu mengirim email dengan nama tampilan, seperti pengirim sungguhan.
async fn guest_sends(g: &Active, subject: &str, receipt: bool) {
    g.db.lock().unwrap().set_meta("setting.displayName", "Tamu Uji").unwrap();
    let o = crate::ops::Outgoing { to: var("LETTRA_LIVE_USER"), subject: subject.into(), html: "<p>Isi</p>".into(), text: "Isi".into(), request_receipt: receipt, message_id: format!("{}@lettra.test", crate::auth::pkce::random_token()), ..Default::default() };
    crate::smtp::deliver(&g.db, g.mail().unwrap(), &g.password().unwrap(), &g.account.email, None, &o, &[]).await.unwrap();
}

/// Satu putaran seperti `commands::refresh`: antrean, sinkron, lalu aturan lokal.
async fn round(a: &Active) {
    if a.is_pop3() {
        crate::pop3::refresh(&a.db, a.mail().unwrap(), &a.password().unwrap()).await.unwrap();
    } else {
        if a.is_ews() {
            crate::ews::flush(&a.ews().unwrap(), &a.db).await.unwrap();
        } else if a.is_imap() {
            let mut s = a.imap().await.unwrap();
            crate::imap::flush(&mut s, &a.db).await.unwrap();
        }
        sync(a).await;
    }
    crate::rules::apply(a, Vec::new());
}

fn role_of(a: &Active, subject: &str) -> Option<(String, String)> {
    let db = a.db.lock().unwrap();
    for m in db.mailboxes().unwrap() {
        if let Some(e) = db.emails_in(&m.id, 10_000).unwrap().into_iter().find(|e| e.subject == subject) {
            return Some((m.role.unwrap_or_default(), e.id));
        }
    }
    None
}

async fn wait_for(a: &Active, subject: &str) -> (String, String) {
    for _ in 0..40 {
        round(a).await;
        if let Some(found) = role_of(a, subject) {
            return found;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    panic!("{subject} tidak pernah sampai");
}

/// Pengirim diblokir: emailnya masuk Junk, atau hilang di akun POP3 yang tidak punya Junk.
async fn blokir(make: fn(&std::path::Path) -> Arc<Active>, local: bool) {
    let (dir, gdir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, g) = (make(dir.path()), guest_imap(gdir.path()));
    round(&a).await;
    let tag = crate::auth::pkce::random_token();
    crate::rules::block(&a, &var("LETTRA_LIVE_GUEST")).await.unwrap();
    crate::rules::block(&a, &var("LETTRA_LIVE_GUEST")).await.unwrap();
    let state = crate::rules::get(&a).await.unwrap();
    assert_eq!((state.rules.len(), state.local), (1, local));
    guest_sends(&g, &tag, false).await;
    let role = if a.is_pop3() {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        round(&a).await;
        round(&a).await;
        assert!(role_of(&a, &tag).is_none());
        "junk".to_string()
    } else {
        if local {
            wait_for(&a, &tag).await;
        }
        // Dari server lagi, dengan cache kosong: pindahnya benar-benar terjadi di sana.
        round(&a).await;
        let clean = tempfile::tempdir().unwrap();
        wait_for(&make(clean.path()), &tag).await.0
    };
    crate::rules::save(&a, &[], false).await.unwrap();
    assert_eq!(role, "junk");
    // Aturan dihapus: email berikutnya kembali masuk seperti biasa.
    guest_sends(&g, &format!("{tag} dua"), false).await;
    assert_eq!(wait_for(&a, &format!("{tag} dua")).await.0, "inbox");
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_blokir_jmap() {
    blokir(jmap, false).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_blokir_imap() {
    // Carbonio tidak menyediakan ManageSieve: aturannya dijalankan Lettra.
    blokir(imap, std::env::var("LETTRA_LIVE_GUEST_IMAP").is_ok()).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_blokir_ews() {
    blokir(ews, true).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_blokir_pop3() {
    blokir(pop3, true).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_cuti_imap() {
    let (dir, gdir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, g) = (imap(dir.path()), guest_imap(gdir.path()));
    round(&a).await;
    crate::rules::probe(&a).await;
    assert!(crate::rules::has_vacation(&a));
    let tag = crate::auth::pkce::random_token();
    let day = |n: i64| Some((chrono::Utc::now() + chrono::Duration::days(n)).format("%Y-%m-%dT00:00:00Z").to_string());
    crate::rules::block(&a, "lain@lettra.test").await.unwrap();
    let on = crate::vacation::Vacation { enabled: true, from_date: day(-1), to_date: day(1), subject: format!("Cuti {tag}"), text_body: "Saya \"cuti\"".into() };
    crate::rules::vacation_set(&a, &on).await.unwrap();
    assert_eq!(crate::rules::vacation_get(&a).await.unwrap(), on);
    // Menyimpan aturan tidak menghapus balasan cuti.
    crate::rules::save(&a, &[], false).await.unwrap();
    assert_eq!(crate::rules::vacation_get(&a).await.unwrap(), on);
    guest_sends(&g, &tag, false).await;
    let reply = wait_for(&g, &format!("Cuti {tag}")).await.1;
    let body = crate::imap::body(&g, &reply).await.unwrap();
    crate::rules::vacation_set(&a, &crate::vacation::Vacation { enabled: false, ..on }).await.unwrap();
    assert_eq!(body.text.trim(), "Saya \"cuti\"");
}

/// Folder bertingkat dengan nama bertanda: skrip di server memakai jalur lengkapnya.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_aturan_folder_imap() {
    let (dir, gdir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, g) = (imap(dir.path()), guest_imap(gdir.path()));
    {
        let mut s = a.imap().await.unwrap();
        let top = crate::imap::create_child(&mut s, None, "Induk").await.unwrap();
        crate::imap::create_child(&mut s, Some(&top), "Pajak & Biaya é").await.unwrap();
    }
    round(&a).await;
    let tag = crate::auth::pkce::random_token();
    let rule = crate::sieve::Rule { id: "r1".into(), name: "Pajak".into(), enabled: true, match_all: true, stop: false,
        conditions: vec![crate::sieve::Condition::Subject { op: "contains".into(), value: tag.clone() }],
        actions: vec![crate::sieve::Action::MoveTo { folder: "Pajak & Biaya é".into() }, crate::sieve::Action::Flag] };
    crate::rules::save(&a, std::slice::from_ref(&rule), false).await.unwrap();
    assert_eq!(crate::rules::get(&a).await.unwrap().rules, [rule]);
    guest_sends(&g, &tag, false).await;
    let id = wait_for(&a, &tag).await.1;
    crate::rules::save(&a, &[], false).await.unwrap();
    assert_eq!(utf7_imap::decode_utf7_imap(crate::imap::parse_id(&id).unwrap().2.to_string()), "Induk/Pajak & Biaya é");
    assert!(a.db.lock().unwrap().email(&id).unwrap().unwrap().flagged);
}

/// Tanda baca sampai ke pengirim sekali saja dan menyebut email aslinya.
async fn tanda_baca(make: fn(&std::path::Path) -> Arc<Active>) {
    let (dir, gdir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, g) = (make(dir.path()), guest_imap(gdir.path()));
    round(&a).await;
    round(&g).await;
    let count = |g: &Active| {
        let db = g.db.lock().unwrap();
        db.mailboxes().unwrap().iter().filter(|m| m.role.as_deref() == Some("inbox")).flat_map(|m| db.emails_in(&m.id, 10_000).unwrap()).filter(|e| e.subject == "Tanda baca").count()
    };
    let before = count(&g);
    let tag = crate::auth::pkce::random_token();
    guest_sends(&g, &tag, true).await;
    let id = wait_for(&a, &tag).await.1;
    crate::receipt::send(&a, &id).await.unwrap();
    crate::receipt::send(&a, &id).await.unwrap();
    round(&a).await;
    assert!(crate::receipt::already_sent(&a.db.lock().unwrap().email(&id).unwrap().unwrap().keywords), "tetap ditandai setelah sinkron");
    for _ in 0..40 {
        round(&g).await;
        if count(&g) > before {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    round(&g).await;
    assert_eq!(count(&g), before + 1);
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_tanda_baca_imap() {
    tanda_baca(imap).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_tanda_baca_ews() {
    tanda_baca(ews).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_tanda_baca_pop3() {
    tanda_baca(pop3).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_kuota() {
    let dir = tempfile::tempdir().unwrap();
    let a = imap(dir.path());
    let q = crate::imap::quota(&mut a.imap().await.unwrap()).await.unwrap();
    // Carbonio mengaku mendukung QUOTA, tetapi tidak memberi angkanya.
    if std::env::var("LETTRA_LIVE_GUEST_IMAP").is_ok() {
        assert!(q.is_empty(), "{q:?}");
        return;
    }
    assert_eq!(q.len(), 1, "{q:?}");
    assert_eq!(q[0].limit, Some(50 * 1024 * 1024));
    let dir = tempfile::tempdir().unwrap();
    println!("ews {:?}", crate::ews::quota(&ews(dir.path()).ews().unwrap()).await.unwrap());
}

/// Hapus label membersihkan semua email berlabel, lebih banyak dari satu halaman dan dari yang ada di cache.
async fn hapus_label(make: fn(&std::path::Path) -> Arc<Active>, n: usize) {
    let (dir, di) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, raw) = (make(dir.path()), imap(di.path()));
    let slug = format!("uji{}", chrono::Utc::now().timestamp_millis());
    let key = crate::label_clear::keyword(&slug);
    let mut s = raw.imap().await.unwrap();
    for i in 0..n {
        let mail = format!("From: a@lettra.test\r\nSubject: Label {i}\r\nMessage-ID: <{slug}.{i}@lettra.test>\r\n\r\nisi\r\n");
        s.append("INBOX", Some(&format!("({key})")), None, mail.into_bytes()).await.unwrap();
    }
    s.examine("INBOX").await.unwrap();
    assert_eq!(s.uid_search(format!("KEYWORD {key}")).await.unwrap().len(), n);
    sync(&a).await;
    crate::commands::write_labels(&a, &[crate::labels::LabelDef { id: slug.clone(), name: "Uji".into(), color: "#4f6bed".into() }]).unwrap();
    crate::label_clear::delete(&a, &slug).await.unwrap();
    if a.is_imap() {
        round(&a).await;
    }
    s.examine("INBOX").await.unwrap();
    let left = s.uid_search(format!("KEYWORD {key}")).await.unwrap();
    let mut gone: Vec<u32> = s.uid_search(format!("HEADER Message-ID {slug}")).await.unwrap().into_iter().collect();
    gone.sort_unstable();
    s.select("INBOX").await.unwrap();
    if !gone.is_empty() {
        use futures_util::TryStreamExt;
        let _: Vec<_> = s.uid_store(crate::imap::uid_set(&gone), "+FLAGS.SILENT (\\Deleted)").await.unwrap().try_collect().await.unwrap();
        let _: Vec<_> = s.expunge().await.unwrap().try_collect().await.unwrap();
    }
    assert!(left.is_empty(), "{} email masih berlabel", left.len());
    assert!(a.db.lock().unwrap().emails_with_keyword(&slug, 10).unwrap().is_empty());
    assert!(crate::commands::labels_of(&a).is_empty());
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_hapus_label_jmap() {
    hapus_label(jmap, 1100).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_hapus_label_imap() {
    // Lebih dari satu batch sinkron, jadi sebagian emailnya tidak ada di cache.
    hapus_label(imap, 260).await;
}

/// Label yang dihapus hilang dari aturan di server, tanpa menyentuh balasan cuti dan skrip lain yang aktif.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_label_di_aturan() {
    use crate::sieve::{Action, Condition, Rule};
    let label = |slug: &str| Action::Label { slug: slug.into() };
    let rule = |id: &str, actions| Rule { id: id.into(), name: id.into(), enabled: true, match_all: true, stop: false, conditions: vec![Condition::Subject { op: "contains".into(), value: "tidak-pernah-cocok".into() }], actions };
    for (make, manage) in [(jmap as fn(&std::path::Path) -> Arc<Active>, false), (imap, true)] {
        let dir = tempfile::tempdir().unwrap();
        let a = make(dir.path());
        round(&a).await;
        crate::rules::save(&a, &[rule("dua", vec![label("proyek"), Action::Flag]), rule("satu", vec![label("proyek")])], true).await.unwrap();
        let away = crate::vacation::Vacation { enabled: false, subject: "Cuti".into(), text_body: "Libur".into(), ..Default::default() };
        if manage {
            crate::rules::vacation_set(&a, &away).await.unwrap();
        }
        // Skrip lain dibuat aktif: isinya dan statusnya harus tetap.
        let conf = a.mail().cloned().unwrap_or_else(|| imap(tempfile::tempdir().unwrap().path()).mail().cloned().unwrap());
        let mut m = crate::managesieve::ManageSieve::connect(&conf.incoming, &var("LETTRA_LIVE_PASS")).await.unwrap();
        m.put("buatan-lain", "keep;\r\n").await.unwrap();
        m.activate("buatan-lain").await.unwrap();

        let found = crate::label_rules::uses(&a, "proyek").await.unwrap();
        assert_eq!((found.rules.len(), found.off.clone(), found.foreign), (2, vec!["satu".to_string()], false));
        assert_eq!(crate::label_clear::delete(&a, "proyek").await.unwrap(), found);
        let state = crate::rules::get(&a).await.unwrap();
        assert_eq!(state.other_active.as_deref(), Some("buatan-lain"));
        assert_eq!((state.rules[0].actions.as_slice(), state.rules[1].enabled, state.rules[1].actions.len()), (&[Action::Flag][..], false, 0));
        assert_eq!(m.get("buatan-lain").await.unwrap().trim(), "keep;");
        if manage {
            assert_eq!(crate::rules::vacation_get(&a).await.unwrap(), away);
        }
        // Bersihkan untuk tes berikutnya: skrip Lettra aktif lagi dan kosong.
        crate::rules::save(&a, &[], true).await.unwrap();
        m.quit().await;
    }
}

/// Email bertanda `tag` ditaruh di Kotak Masuk akun uji lewat IMAP, dibaca balik oleh akun `a`.
async fn put_mail(a: &Active, raw: &Active, subject: &str) -> crate::store::Email {
    let text = format!("From: a@lettra.test\r\nTo: uji@lettra.test\r\nSubject: {subject}\r\nMessage-ID: <{}@lettra.test>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nisi\r\n--b\r\nContent-Type: application/octet-stream; name=data.bin\r\nContent-Disposition: attachment; filename=data.bin\r\nContent-Transfer-Encoding: base64\r\n\r\naXNpIGxhbXBpcmFuIGFzbGk=\r\n--b--\r\n", subject.replace(' ', "."));
    raw.imap().await.unwrap().append("INBOX", None, None, text.into_bytes()).await.unwrap();
    pull(a).await;
    let db = a.db.lock().unwrap();
    let inbox = db.mailbox_by_role("inbox").unwrap().unwrap().id;
    let found = db.emails_in(&inbox, 10_000).unwrap().into_iter().find(|m| m.subject == subject);
    found.expect("email uji sampai")
}

async fn pull(a: &Active) {
    if a.is_pop3() {
        while crate::pop3::refresh(&a.db, a.mail().unwrap(), &a.password().unwrap()).await.unwrap().1 {}
    } else if a.is_ews() {
        while crate::ews::refresh(&a.db, a.mail().unwrap(), &a.password().unwrap()).await.unwrap().2 {}
    } else {
        if a.mail().is_some() {
            let problems = crate::imap::flush(&mut a.imap().await.unwrap(), &a.db).await.unwrap();
            assert!(problems.is_empty(), "{problems:?}");
        }
        sync(a).await;
    }
}

/// Email di Kotak Masuk server yang subjeknya memuat `tag`: (uid, subjek, sudah dibaca).
async fn tagged(s: &mut crate::mailconf::ImapSession, tag: &str) -> Vec<(u32, String, bool)> {
    use futures_util::TryStreamExt;
    if s.select("INBOX").await.unwrap().exists == 0 {
        return Vec::new();
    }
    let list: Vec<_> = s.uid_fetch("1:*", "(UID FLAGS BODY.PEEK[HEADER.FIELDS (SUBJECT)])").await.unwrap().try_collect().await.unwrap();
    let mut out: Vec<_> = list.iter().filter_map(|f| {
        let subject = String::from_utf8_lossy(f.header()?).trim().trim_start_matches("Subject:").trim().to_string();
        subject.contains(tag).then(|| (f.uid.unwrap(), subject, f.flags().any(|x| format!("{x:?}") == "Seen")))
    }).collect();
    out.sort();
    out
}

async fn erase(raw: &Active, tag: &str) {
    use futures_util::TryStreamExt;
    let mut s = raw.imap().await.unwrap();
    let uids: Vec<u32> = tagged(&mut s, tag).await.into_iter().map(|x| x.0).collect();
    assert!(!uids.is_empty(), "email uji ada di server");
    if !uids.is_empty() {
        let _: Vec<_> = s.uid_store(crate::imap::uid_set(&uids), "+FLAGS.SILENT (\\Deleted)").await.unwrap().try_collect().await.unwrap();
        let _: Vec<_> = s.expunge().await.unwrap().try_collect().await.unwrap();
    }
}

/// Email terjadwal terkirim selama sinkron masih berjalan, dan lampiran terusannya utuh walau email asalnya sudah dihapus.
async fn jadwal_kirim(make: fn(&std::path::Path) -> Arc<Active>) {
    let guest = Guest::new("jadwal");
    let (dir, di) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, raw) = (make(dir.path()), imap(di.path()));
    let mail = put_mail(&a, &raw, &format!("{} asal", guest.tag)).await;
    let body = if a.is_ews() {
        crate::ews::body(&a.ews().unwrap(), &a.db, &mail.id).await.unwrap()
    } else if a.is_pop3() {
        crate::pop3::body(&a.db, &mail.id).unwrap()
    } else if a.is_imap() {
        crate::imap::body(&a, &mail.id).await.unwrap()
    } else {
        crate::sync::body(Some(&a.session().await.unwrap()), &a.db, &mail.id).await.unwrap()
    };
    let file = body.attachments.iter().find(|f| f.name == "data.bin").expect("lampiran terbaca");
    let message = crate::ops::Outgoing {
        to: var("LETTRA_LIVE_GUEST"), subject: format!("{} terusan", guest.tag), html: "<p>Isi</p>".into(), text: "Isi".into(),
        send_at: Some((chrono::Utc::now() + chrono::Duration::seconds(6)).to_rfc3339()),
        attachments: vec![crate::ops::Upload { name: file.name.clone(), mime: file.mime.clone(), data: String::new(), blob_id: Some(file.blob_id.clone()), cid: None }],
        ..Default::default()
    };
    let id = crate::ops::queue_send(&a.db.lock().unwrap(), &a.account.email, message).unwrap();
    assert_eq!(a.db.lock().unwrap().unsecured_sends().unwrap(), [id]);
    crate::outbox::secure(&a, id).await.unwrap();
    assert!(a.db.lock().unwrap().unsecured_sends().unwrap().is_empty(), "lampiran tersimpan di antrean");
    erase(&raw, &guest.tag).await;

    let _syncing = a.busy.lock().await;
    assert!(crate::outbox::send_due(&a).await.0.is_empty(), "belum waktunya");
    tokio::time::sleep(std::time::Duration::from_secs(6)).await;
    // Dua pemicu bersamaan tetap satu kiriman.
    let (x, y) = tokio::time::timeout(std::time::Duration::from_secs(20), async { tokio::join!(crate::outbox::send_due(&a), crate::outbox::send_due(&a)) }).await.expect("tidak menunggu sinkron");
    assert!(x.1.is_none() && y.1.is_none(), "{:?} {:?}", x.1, y.1);
    let done: Vec<_> = x.0.into_iter().chain(y.0).collect();
    assert_eq!(done.iter().map(|o| o.error.clone()).collect::<Vec<_>>(), [None]);
    assert!(a.db.lock().unwrap().ops().unwrap().iter().all(|o| o.id != id));
    guest.expect(1, &format!("{} terusan", guest.tag), "terjadwal").await;

    let s = guest.account.session().await.unwrap();
    let ids = s.call("Email/query", serde_json::json!({ "sort": [{ "property": "receivedAt", "isAscending": false }], "limit": 5 })).await.unwrap()["ids"].clone();
    let r = s.call("Email/get", serde_json::json!({ "ids": ids, "properties": ["subject", "attachments"] })).await.unwrap();
    let got = r["list"].as_array().unwrap().iter().find(|m| m["subject"].as_str().unwrap_or_default().contains(&guest.tag)).unwrap().clone();
    let data = s.download(got["attachments"][0]["blobId"].as_str().unwrap(), "data.bin", "application/octet-stream").await.unwrap();
    assert_eq!(data, b"isi lampiran asli");
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_jadwal_kirim_jmap() {
    jadwal_kirim(jmap).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_jadwal_kirim_imap() {
    jadwal_kirim(imap).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_jadwal_kirim_ews() {
    jadwal_kirim(ews).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_jadwal_kirim_pop3() {
    jadwal_kirim(pop3).await;
}

/// "Tandai semua dibaca" melewati email yang sedang ditunda, dilihat dari server.
async fn tandai_kecuali_ditunda(make: fn(&std::path::Path) -> Arc<Active>) {
    let tag = format!("tandai{}", chrono::Utc::now().timestamp_millis());
    let (dir, di) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, raw) = (make(dir.path()), imap(di.path()));
    put_mail(&a, &raw, &format!("{tag} satu")).await;
    let hidden = put_mail(&a, &raw, &format!("{tag} dua")).await;
    put_mail(&a, &raw, &format!("{tag} tiga")).await;
    let now = chrono::Utc::now();
    crate::snooze::set(&a.db.lock().unwrap(), &[hidden.id.clone()], Some(&(now + chrono::Duration::hours(1)).to_rfc3339()), now).unwrap();
    let inbox = a.db.lock().unwrap().mailbox_by_role("inbox").unwrap().unwrap().id;
    crate::commands::mark_read(&a, &inbox).await.unwrap();
    let mut s = raw.imap().await.unwrap();
    let left: Vec<(String, bool)> = tagged(&mut s, &tag).await.into_iter().map(|x| (x.1.replace(&tag, "").trim().to_string(), x.2)).collect();
    drop(s);
    pull(&a).await;
    let unread = a.db.lock().unwrap().email(&hidden.id).unwrap().unwrap().unread;
    erase(&raw, &tag).await;
    assert_eq!(left, [("satu".to_string(), true), ("dua".to_string(), false), ("tiga".to_string(), true)]);
    assert!(unread);
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_tandai_kecuali_ditunda_jmap() {
    tandai_kecuali_ditunda(jmap).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_tandai_kecuali_ditunda_imap() {
    tandai_kecuali_ditunda(imap).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_tandai_kecuali_ditunda_ews() {
    tandai_kecuali_ditunda(ews).await;
}

// ---------- enkripsi ----------

/// Kunci OpenPGP dan sertifikat S/MIME untuk akun uji dan tamu, dalam satu penyimpanan.
fn crypt_keys() -> &'static crate::crypt::ring::Ring {
    use std::process::Command;
    static KEYS: std::sync::OnceLock<(tempfile::TempDir, &'static crate::crypt::ring::Ring)> = std::sync::OnceLock::new();
    KEYS.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap();
        let ring = crate::crypt::ring::Ring::global_for_test(dir.path());
        for email in [var("LETTRA_LIVE_USER"), var("LETTRA_LIVE_GUEST")] {
            ring.add_pgp_secret(&crate::crypt::pgp::generate("Uji", &email, false).unwrap()).unwrap();
            let at = |n: &str| dir.path().join(n).display().to_string();
            let ssl = |args: &[&str]| {
                let o = Command::new("openssl").args(args).output().unwrap();
                assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            };
            ssl(&["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "30", "-subj", &format!("/CN={email}"), "-addext", &format!("subjectAltName=email:{email}"), "-keyout", &at("k"), "-out", &at("c")]);
            ssl(&["pkcs12", "-export", "-inkey", &at("k"), "-in", &at("c"), "-passout", "pass:uji", "-out", &at("p")]);
            ring.import(&std::fs::read(at("p")).unwrap(), "uji").unwrap();
        }
        (dir, ring)
    })
    .1
}

/// Tunggu email dengan subjek ini sampai di kotak masuk.
async fn wait_inbox(a: &Active, subject: &str) -> String {
    for _ in 0..50 {
        round(a).await;
        let found = {
            let db = a.db.lock().unwrap();
            let inbox = db.mailbox_by_role("inbox").unwrap().unwrap().id;
            db.emails_in(&inbox, 10_000).unwrap().into_iter().find(|e| e.subject == subject).map(|e| e.id)
        };
        if let Some(id) = found {
            return id;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    panic!("{subject} tidak sampai");
}

/// Dua arah untuk tiap cara: terkirim tertutup lewat server, terbuka di penerima, lampirannya utuh.
async fn enkripsi(make: fn(&std::path::Path) -> Arc<Active>) {
    use crate::crypt::{open::Signature, ring::Method, seal::Protect};
    crypt_keys();
    // Dilihat dari daftar, sebelum emailnya dibuka.
    let listed = |to: &Active, id: &str| to.db.lock().unwrap().email(id).unwrap().map(|m| (m.encrypted, m.has_attachment)).unwrap();
    let guest = Guest::new("enkripsi");
    let dir = tempfile::tempdir().unwrap();
    let a = make(dir.path());
    round(&a).await;
    round(&guest.account).await;
    for method in [Method::Pgp, Method::Smime] {
        for encrypt in [true, false] {
            for (from, to) in [(&*a, &*guest.account), (&*guest.account, &*a)] {
                let subject = format!("{} {method:?} {encrypt} {}", guest.tag, from.account.email);
                let mut o = crate::ops::Outgoing {
                    to: to.account.email.clone(), subject: subject.clone(), html: "<p>Isi sangat rahasia</p>".into(), text: "Isi sangat rahasia".into(),
                    attachments: vec![crate::ops::Upload { name: "data.bin".into(), mime: "application/octet-stream".into(), data: "aXNpIGxhbXBpcmFuIGFzbGk=".into(), blob_id: None, cid: None }],
                    protect: Some(Protect { method, sign: true, encrypt }), ..Default::default()
                };
                if !encrypt {
                    // Bcc sampai ke orangnya tanpa tercantum di email.
                    o.bcc = std::mem::replace(&mut o.to, from.account.email.clone());
                }
                crate::ops::queue_send(&from.db.lock().unwrap(), &from.account.email, o).unwrap();
                let (done, stopped) = crate::outbox::send_due(from).await;
                assert!(stopped.is_none() && done.iter().all(|d| d.error.is_none()), "{subject}: {stopped:?} {:?}", done.iter().map(|d| &d.error).collect::<Vec<_>>());

                let id = wait_inbox(to, &subject).await;
                assert_eq!(listed(to, &id), (encrypt, !encrypt), "{subject}: tanda di daftar");
                let (body, opened) = crate::commands::view(to, &id).await.unwrap();
                let p = opened.unwrap_or_else(|| panic!("{subject}: tidak dikenali")).protection;
                assert_eq!((p.encrypted, p.opened, p.problem), (encrypt, encrypt, None), "{subject}");
                assert_eq!(p.signature, Signature::Valid, "{subject}");
                assert!(body.text.contains("Isi sangat rahasia"), "{subject}: {}", body.text);
                let f = body.attachments.iter().find(|f| f.name == "data.bin").unwrap_or_else(|| panic!("{subject}: lampiran hilang"));
                assert_eq!(crate::commands::download_blob(to, &f.blob_id, &f.name, &f.mime).await.unwrap(), b"isi lampiran asli", "{subject}");

                let raw = String::from_utf8_lossy(&crate::commands::sealed_source(to, &id).await.unwrap()).into_owned();
                assert!(!raw.to_ascii_lowercase().contains("\nbcc:"), "{subject}");
                if !encrypt {
                    // Hanya ditandatangani, tanpa lampiran: tidak ada ikon lampiran.
                    let subject = format!("{subject} polos");
                    let o = crate::ops::Outgoing { to: to.account.email.clone(), subject: subject.clone(), html: "<p>Isi</p>".into(), text: "Isi".into(), protect: Some(Protect { method, sign: true, encrypt: false }), ..Default::default() };
                    crate::ops::queue_send(&from.db.lock().unwrap(), &from.account.email, o).unwrap();
                    assert!(crate::outbox::send_due(from).await.0.iter().all(|d| d.error.is_none()), "{subject}");
                    let id = wait_inbox(to, &subject).await;
                    assert_eq!(listed(to, &id), (false, false), "{subject}: tanda di daftar");
                }
                if encrypt {
                    assert!(!raw.contains("rahasia"), "{subject}");
                    let cached = to.db.lock().unwrap().body(&id).unwrap().unwrap();
                    assert!(!cached.text.contains("rahasia") && !cached.html.contains("rahasia"), "{subject}: isi terbuka tersimpan");
                }
            }
        }
    }
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_enkripsi_jmap() {
    enkripsi(jmap).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_enkripsi_imap() {
    enkripsi(imap).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_enkripsi_ews() {
    enkripsi(ews).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_enkripsi_pop3() {
    enkripsi(pop3).await;
}

/// Folder tempat email bersubjek `tag` berada di server, dilihat lewat IMAP.
async fn places(raw: &Active, folders: &[&str], tag: &str) -> Vec<(String, u32)> {
    let mut s = raw.imap().await.unwrap();
    let mut out = Vec::new();
    for f in folders {
        s.examine(f).await.unwrap();
        let found = crate::imap::uid_search(&mut s, &format!("SUBJECT {}", crate::imap::quote(tag))).await.unwrap();
        out.extend(found.into_iter().map(|u| (f.to_string(), u)));
    }
    out
}

/// Pindah yang diurungkan tidak pernah sampai ke server, pindah yang jadi sampai tepat sekali,
/// dan folder yang masih berisi tidak dianggap kosong.
async fn urungkan_pindah(make: fn(&std::path::Path) -> Arc<Active>) {
    use crate::ops::{moving, queue_email, release_moves};
    let (d1, d2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, raw) = (make(d1.path()), imap(d2.path()));
    let tag = format!("pindah{}", chrono::Utc::now().timestamp_millis());
    let name = format!("Uji {tag}");
    let mail = put_mail(&a, &raw, &tag).await;
    let inbox = a.db.lock().unwrap().mailbox_by_role("inbox").unwrap().unwrap().id;
    let target = if a.is_ews() {
        crate::ews::folder_op(&a.ews().unwrap(), &a.db, "create", "", &name).await.unwrap()
    } else {
        crate::imap::folder_op(&mut a.imap().await.unwrap(), &a.db, "create", "", &name).await.unwrap()
    };
    let both = ["INBOX", name.as_str()];
    let start = places(&raw, &both, &tag).await;
    assert_eq!(start.len(), 1);
    let go = |to: &str, id: &str| queue_email(&mut a.db.lock().unwrap(), "move", serde_json::json!({ "id": id, "mailbox": to }), true).unwrap();
    let shown = |f: &str| a.db.lock().unwrap().emails_in(f, 1000).unwrap().into_iter().filter(|m| m.subject == tag).map(|m| m.id).collect::<Vec<_>>();

    go(&target, &mail.id);
    pull(&a).await;
    assert_eq!((shown(&inbox).len(), shown(&target).len()), (0, 1), "sinkron tidak mengembalikannya selama ditahan");
    assert_eq!(places(&raw, &both, &tag).await, start, "belum dikirim ke server");
    go(&inbox, &mail.id);
    release_moves(&a.db.lock().unwrap()).unwrap();
    pull(&a).await;
    assert!(!moving(&a.db.lock().unwrap()).unwrap());
    assert_eq!((shown(&inbox), shown(&target).len()), (vec![mail.id.clone()], 0), "kembali dengan id yang sama");
    assert_eq!(places(&raw, &both, &tag).await, start, "tidak pernah dipindah di server");

    go(&target, &mail.id);
    release_moves(&a.db.lock().unwrap()).unwrap();
    pull(&a).await;
    pull(&a).await;
    assert_eq!((shown(&inbox).len(), shown(&target).len()), (0, 1));
    let now = places(&raw, &both, &tag).await;
    assert_eq!((now.len(), now[0].0.as_str()), (1, name.as_str()));

    // Folder berisi, lalu dikosongkan dan dihapus.
    let filled = async || if a.is_ews() { !crate::ews::folder_state(&a.ews().unwrap(), &target).await.unwrap().0 } else { !crate::imap::folder_empty(&mut a.imap().await.unwrap(), &target).await.unwrap() };
    assert!(filled().await);
    let id = shown(&target)[0].clone();
    a.db.lock().unwrap().push_op("destroy", &serde_json::json!({ "id": id })).unwrap();
    pull(&a).await;
    assert!(places(&raw, &both, &tag).await.is_empty());
    assert!(!filled().await);
    if a.is_ews() {
        crate::ews::folder_op(&a.ews().unwrap(), &a.db, "delete", &target, "").await.unwrap();
    } else {
        crate::imap::folder_op(&mut a.imap().await.unwrap(), &a.db, "delete", &target, "").await.unwrap();
    }
    pull(&a).await;
    assert!(!a.db.lock().unwrap().mailboxes().unwrap().iter().any(|m| m.id == target && m.role.is_none() && m.name == name && m.depth == 0));
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_urungkan_pindah_imap() {
    urungkan_pindah(imap).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_urungkan_pindah_ews() {
    urungkan_pindah(ews).await;
}

/// JMAP: menyunting kontak mengirim yang berubah saja, dan gabungan tetap berada di grupnya.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_kontak_jmap_utuh() {
    use crate::commands::{merge_queued, queue_save};
    let dir = tempfile::tempdir().unwrap();
    let a = jmap(dir.path());
    let s = a.session().await.unwrap();
    crate::contacts::sync(&s, &a.db).await.unwrap();
    let account = s.account_for(crate::jmap::CONTACTS).unwrap().to_string();
    let book = crate::contacts::default_book(&a.db).unwrap();
    let stamp = chrono::Utc::now().timestamp_millis();
    let uid = |n: &str| format!("urn:uuid:{n}-{stamp}");
    let card = |n: &str| serde_json::json!({ "@type": "Card", "version": "1.0", "uid": uid(n), "addressBookIds": { &book: true }, "name": { "full": format!("{n} {stamp}") },
        "emails": { "x1": { "address": format!("{n}.{stamp}@contoh.test"), "contexts": { "work": true } } }, "notes": { "n1": { "note": "Catatan rahasia" } },
        "anniversaries": { "b": { "kind": "birth", "date": { "@type": "PartialDate", "year": 1990, "month": 5, "day": 2 } } } });
    let group = serde_json::json!({ "@type": "Card", "version": "1.0", "kind": "group", "uid": uid("grup"), "addressBookIds": { &book: true }, "name": { "full": format!("Tim {stamp}") }, "members": { uid("satu"): true, uid("dua"): true } });
    let r = s.call("ContactCard/set", serde_json::json!({ "accountId": account, "create": { "a": card("satu"), "b": card("dua"), "g": group } })).await.unwrap();
    let id = |k: &str| r["created"][k]["id"].as_str().unwrap_or_else(|| panic!("{r}")).to_string();
    let (one, two, team) = (id("a"), id("b"), id("g"));
    crate::contacts::sync(&s, &a.db).await.unwrap();
    let get = |id: &str| a.db.lock().unwrap().contacts(None).unwrap().into_iter().find(|c| c.id == id);
    let raw = async |id: &str| s.call("ContactCard/get", serde_json::json!({ "accountId": account, "ids": [id] })).await.unwrap()["list"][0].clone();
    let send = async || {
        assert_eq!(crate::ops::flush(&s, &a.db).await.unwrap(), Vec::<String>::new());
        crate::contacts::sync(&s, &a.db).await.unwrap();
    };

    let c = get(&one).unwrap();
    queue_save(&a, "contact_save", serde_json::json!({ "id": one, "name": c.name, "emails": c.emails, "phones": [{ "value": "+62 811", "label": "private" }], "organization": "PT Uji", "kind": c.kind, "members": [] })).unwrap();
    send().await;
    let v = raw(&one).await;
    assert!(v.to_string().contains("Catatan rahasia") && v.to_string().contains("1990"), "{v}");
    let c = get(&one).unwrap();
    assert_eq!((c.phones[0].value.as_str(), c.organization.as_str(), c.emails.len()), ("+62 811", "PT Uji", 1));

    merge_queued(&a, &one, std::slice::from_ref(&two)).unwrap();
    send().await;
    assert!(get(&two).is_none());
    assert_eq!(get(&one).unwrap().emails.len(), 2);
    assert_eq!(get(&team).unwrap().members, [uid("satu")]);
    let r = s.call("ContactCard/set", serde_json::json!({ "accountId": account, "destroy": [one, team] })).await.unwrap();
    assert!(r["notDestroyed"].as_object().is_none_or(|m| m.is_empty()), "{r}");
}

/// Exchange: kontak lama diubah di tempatnya. Id yang tetap membuktikan kontaknya tidak dibuat ulang.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_kontak_ews_utuh() {
    use crate::commands::queue_save;
    let dir = tempfile::tempdir().unwrap();
    let a = ews(dir.path());
    let stamp = chrono::Utc::now().timestamp_millis().to_string();
    let round = async || {
        a.db.lock().unwrap().set_meta("ews.pim.dirty", "1").unwrap();
        let (problems, _, _) = crate::ews::refresh(&a.db, a.mail().unwrap(), &a.password().unwrap()).await.unwrap();
        assert!(problems.is_empty(), "{problems:?}");
    };
    let list = || a.db.lock().unwrap().contacts(None).unwrap().into_iter().filter(|c| c.name.contains(&stamp)).collect::<Vec<_>>();
    let mail = |n: &str| format!("{n}.{stamp}@contoh.test");
    round().await;
    queue_save(&a, "contact_save", serde_json::json!({ "name": format!("Budi {stamp}"), "emails": [{ "value": mail("a") }, { "value": mail("b") }], "phones": [{ "value": "021", "label": "work" }, { "value": "0812", "label": null }], "organization": "PT Lama" })).unwrap();
    round().await;
    let c = list().pop().expect("kontak ada");
    queue_save(&a, "contact_save", serde_json::json!({ "id": c.id, "name": format!("Budi Baru {stamp}"), "emails": [{ "value": mail("b") }, { "value": mail("c") }], "phones": [{ "value": "022", "label": "work" }], "organization": "", "kind": c.kind, "members": [] })).unwrap();
    round().await;
    let now = list();
    assert_eq!(now.len(), 1, "{now:?}");
    let n = &now[0];
    let mut mails: Vec<_> = n.emails.iter().map(|e| e.value.clone()).collect();
    mails.sort();
    assert_eq!((n.id.as_str(), n.name.clone(), mails, n.phones.iter().map(|p| p.value.as_str()).collect::<Vec<_>>(), n.organization.as_str()), (c.id.as_str(), format!("Budi Baru {stamp}"), vec![mail("b"), mail("c")], vec!["022"], ""));
    crate::commands::queue_delete(&a, "contact_save", "contact_delete", serde_json::json!({ "id": n.id })).unwrap();
    round().await;
    assert!(list().is_empty());
}

/// Undangan untuk satu kejadian dijawab untuk kejadian itu saja; status serinya tetap.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_undangan_satu_kejadian_jmap() {
    let g = Guest::new("KEJADIAN");
    let dir = tempfile::tempdir().unwrap();
    let a = jmap(dir.path());
    let s = a.session().await.unwrap();
    crate::calendar::sync(&s, &a.db).await.unwrap();
    let account = s.account_for("urn:ietf:params:jmap:calendars").unwrap().to_string();
    let cal = a.db.lock().unwrap().calendars().unwrap()[0].id.clone();
    let (me, host) = (var("LETTRA_LIVE_USER"), var("LETTRA_LIVE_GUEST"));
    let who = |e: &str, owner: bool, status: &str| serde_json::json!({ "@type": "Participant", "email": e, "calendarAddress": format!("mailto:{e}"), "sendTo": { "imip": format!("mailto:{e}") }, "roles": if owner { serde_json::json!({ "owner": true, "attendee": true }) } else { serde_json::json!({ "attendee": true }) }, "participationStatus": status });
    let uid = format!("{}@contoh.test", g.tag);
    let ev = serde_json::json!({ "@type": "Event", "uid": uid, "title": g.tag, "calendarIds": { &cal: true }, "start": "2027-02-01T09:00:00", "timeZone": "Asia/Jakarta", "duration": "PT1H",
        "recurrenceRules": [{ "@type": "RecurrenceRule", "frequency": "daily", "count": 4 }], "replyTo": { "imip": format!("mailto:{host}") }, "organizerCalendarAddress": format!("mailto:{host}"),
        "participants": { "p1": who(&host, true, "accepted"), "p2": who(&me, false, "accepted") } });
    let r = s.call("CalendarEvent/set", serde_json::json!({ "accountId": account, "create": { "e": ev } })).await.unwrap();
    let id = r["created"]["e"]["id"].as_str().unwrap_or_else(|| panic!("{r}")).to_string();
    crate::calendar::sync(&s, &a.db).await.unwrap();

    let ics = format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//uji//ID\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20261231T000000Z\r\nSEQUENCE:1\r\nRECURRENCE-ID:20270202T020000Z\r\nDTSTART:20270202T060000Z\r\nDTEND:20270202T070000Z\r\nSUMMARY:{}\r\nORGANIZER:mailto:{host}\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:{host}\r\nATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{me}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n", g.tag);
    let blob = s.upload(ics.into_bytes(), "text/calendar").await.unwrap();
    crate::invitation::respond(&s, &a.db, &account, &blob, "declined", std::slice::from_ref(&me)).await.unwrap();
    let r = s.call("CalendarEvent/get", serde_json::json!({ "accountId": account, "ids": [id] })).await.unwrap();
    let e = crate::calendar::parse_event(&r["list"][0]);
    assert_eq!(e.participants.iter().find(|p| p.email == me).unwrap().status, "accepted", "serinya tetap: {r}");
    let one = r["list"][0]["recurrenceOverrides"]["2027-02-02T09:00:00"].to_string();
    assert!(one.contains("declined"), "{r}");
    assert_eq!(e.rules.len(), 1);
    g.expect(1, "Declined", "jawaban satu kejadian sampai ke penyelenggara").await;
    // Membuang satu kejadian dari rapat milik orang lain, dengan kabar ke penyelenggara.
    crate::occurrence::delete(&s, &a.db, &account, &format!("{id}#2027-02-03T09:00:00"), true).await.unwrap();
    let r = s.call("CalendarEvent/get", serde_json::json!({ "accountId": account, "ids": [id] })).await.unwrap();
    assert_eq!(r["list"][0]["recurrenceOverrides"]["2027-02-03T09:00:00"]["excluded"], true);
    g.expect(2, "Declined", "kejadian yang dibuang juga dikabarkan").await;
    crate::calendar::delete(&s, &a.db, &account, &id, false).await.unwrap();
}

/// Yang ditulis sampai apa adanya: subjek panjang, baris yang diawali titik, nama berkas dan isinya utuh.
/// Bcc tercatat di salinan Terkirim milik sendiri, tidak di email yang diterima siapa pun.
async fn kirim_utuh(make: fn(&std::path::Path) -> Arc<Active>) {
    use base64::Engine;
    let guest = Guest::new("utuh");
    let (dir, di) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, raw) = (make(dir.path()), imap(di.path()));
    let subject = format!("{} Ringkasan biaya: “naik” 10% — périodo ke dua 日本語 {}", guest.tag, "panjang sekali ".repeat(12).trim());
    let text = format!(".titik di awal\n..dua titik\nFrom tanda lama\nhalo é 日本 🙂\n{}", "x".repeat(1500));
    let bytes: Vec<u8> = (0..700_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
    let file = |name: &str, mime: &str, data: &[u8]| crate::ops::Upload { name: name.into(), mime: mime.into(), data: base64::engine::general_purpose::STANDARD.encode(data), blob_id: None, cid: None };
    let long = format!("Laporan akhir tahun “final” é {} (1).pdf", "sangat panjang ".repeat(6).trim());
    let message = crate::ops::Outgoing {
        to: a.account.email.clone(), bcc: var("LETTRA_LIVE_GUEST"), subject: subject.clone(), html: "<p>halo <b>é 日本 🙂</b></p>".into(), text: text.clone(),
        attachments: vec![file(&long, "application/pdf", &bytes), file("kosong.txt", "text/plain", b""), file("baris.txt", "text/plain", b"a\nb\r\n.\r\n..c\n")],
        ..Default::default()
    };
    pull(&a).await;
    crate::ops::queue_send(&a.db.lock().unwrap(), &a.account.email, message).unwrap();
    let (done, err) = crate::outbox::send_due(&a).await;
    assert!(err.is_none() && done.iter().all(|o| o.error.is_none()), "{err:?} {:?}", done.iter().map(|o| &o.error).collect::<Vec<_>>());
    guest.expect(1, &guest.tag, "terkirim").await;

    let s = guest.account.session().await.unwrap();
    let ids = s.call("Email/query", serde_json::json!({ "filter": { "subject": guest.tag } })).await.unwrap()["ids"].clone();
    let r = s.call("Email/get", serde_json::json!({ "ids": ids, "properties": ["subject", "attachments", "bcc", "blobId", "textBody", "bodyValues"], "fetchTextBodyValues": true })).await.unwrap();
    let m = &r["list"][0];
    assert_eq!(m["subject"].as_str().unwrap(), subject);
    assert!(m["bcc"].is_null(), "{}", m["bcc"]);
    let body = m["bodyValues"][m["textBody"][0]["partId"].as_str().unwrap()]["value"].as_str().unwrap().replace("\r\n", "\n");
    assert_eq!(body.trim_end(), text);
    let files = m["attachments"].as_array().unwrap();
    assert_eq!(files.iter().map(|f| f["name"].as_str().unwrap()).collect::<Vec<_>>(), [long.as_str(), "kosong.txt", "baris.txt"]);
    for (f, want) in files.iter().zip([bytes.as_slice(), b"", b"a\nb\r\n.\r\n..c\n"]) {
        let got = s.download(f["blobId"].as_str().unwrap(), "x", "application/octet-stream").await.unwrap();
        assert!(got == want, "{} berubah: {} dari {} byte", f["name"], got.len(), want.len());
    }

    // Salinan di kotak surat sendiri, mentah dari server.
    use futures_util::TryStreamExt;
    sync(&raw).await;
    let sent = raw.db.lock().unwrap().mailbox_by_role("sent").unwrap().unwrap().id;
    let mut imap = raw.imap().await.unwrap();
    for (folder, listed) in [("INBOX", false), (sent.as_str(), true)] {
        if listed && a.is_pop3() {
            continue;
        }
        imap.examine(folder).await.unwrap();
        let uids = crate::imap::uid_search(&mut imap, &format!("SUBJECT {}", crate::imap::quote(&guest.tag))).await.unwrap();
        assert_eq!(uids.len(), 1, "{folder}");
        let list: Vec<_> = imap.uid_fetch(uids.iter().next().unwrap().to_string(), "(UID BODY.PEEK[HEADER])").await.unwrap().try_collect().await.unwrap();
        let head = format!("\n{}", String::from_utf8_lossy(list[0].header().unwrap()).to_ascii_lowercase());
        assert_eq!(head.contains("\nbcc:"), listed, "{folder}: {head}");
    }
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_kirim_utuh_jmap() {
    kirim_utuh(jmap).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_kirim_utuh_imap() {
    kirim_utuh(imap).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_kirim_utuh_ews() {
    kirim_utuh(ews).await;
}

#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_kirim_utuh_pop3() {
    kirim_utuh(pop3).await;
}

/// Mengosongkan Sampah tidak menghapus email yang juga ada di folder lain, dan percakapan diambil dengan `Thread/get`.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_kosongkan_sampah_jmap() {
    let (d1, d2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, raw) = (jmap(d1.path()), imap(d2.path()));
    let tag = format!("sampah{}", chrono::Utc::now().timestamp_millis());
    let (both, only) = (put_mail(&a, &raw, &format!("{tag} dua")).await, put_mail(&a, &raw, &format!("{tag} satu")).await);
    let s = a.session().await.unwrap();
    let role = |r: &str| a.db.lock().unwrap().mailbox_by_role(r).unwrap().unwrap().id;
    let (inbox, trash) = (role("inbox"), role("trash"));
    let r = s.call("Email/set", serde_json::json!({ "update": { &both.id: { "mailboxIds": { &inbox: true, &trash: true } }, &only.id: { "mailboxIds": { &trash: true } } } })).await.unwrap();
    assert!(r["notUpdated"].as_object().is_none_or(|m| m.is_empty()), "{r}");
    crate::mail_remote::empty_folder(&s, &trash).await.unwrap();
    let r = s.call("Email/get", serde_json::json!({ "ids": [both.id, only.id], "properties": ["mailboxIds", "threadId"] })).await.unwrap();
    assert_eq!(r["notFound"], serde_json::json!([only.id]));
    assert_eq!(r["list"][0]["mailboxIds"], serde_json::json!({ inbox: true }));
    let t = crate::sync::thread(Some(&s), &a.db, r["list"][0]["threadId"].as_str().unwrap()).await.unwrap();
    assert!(t.iter().any(|m| m.id == both.id));
    erase(&raw, &tag).await;
}

/// Exchange memberi id baru saat email dipindah: aksi sesudahnya tetap kena email yang sama dan labelnya ikut.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_pindah_lalu_aksi_lain_ews() {
    use crate::ops::queue_email;
    let (d1, d2) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, raw) = (ews(d1.path()), imap(d2.path()));
    let tag = format!("beruntun{}", chrono::Utc::now().timestamp_millis());
    let mail = put_mail(&a, &raw, &tag).await;
    let trash = a.db.lock().unwrap().mailbox_by_role("trash").unwrap().unwrap();
    {
        let mut st = a.db.lock().unwrap();
        queue_email(&mut st, "label", serde_json::json!({ "id": mail.id, "label": "proyek", "value": true }), false).unwrap();
        queue_email(&mut st, "move", serde_json::json!({ "id": mail.id, "mailbox": trash.id }), false).unwrap();
        queue_email(&mut st, "flag", serde_json::json!({ "id": mail.id, "value": true }), false).unwrap();
    }
    pull(&a).await;
    pull(&a).await;
    let found: Vec<_> = a.db.lock().unwrap().emails_in(&trash.id, 1000).unwrap().into_iter().filter(|m| m.subject == tag).collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].flagged && found[0].keywords.iter().any(|k| k == "$label-proyek"), "{:?}", found[0]);
    a.db.lock().unwrap().push_op("destroy", &serde_json::json!({ "id": found[0].id })).unwrap();
    pull(&a).await;
    assert!(places(&raw, &["INBOX", &trash.name], &tag).await.is_empty());
}

/// Tanda milik Lettra diterima server Exchange, dan itemnya ditemukan lagi bila jawaban pembuatannya hilang.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_item_baru_tidak_ganda_ews() {
    let d = tempfile::tempdir().unwrap();
    let a = ews(d.path());
    let e = a.ews().unwrap();
    let tag = format!("ganda{}", chrono::Utc::now().timestamp_millis());
    let event = serde_json::json!({ "calendarId": "calendar", "title": tag, "description": "", "location": "", "start": "2027-03-01T09:00:00", "timeZone": "Asia/Jakarta", "duration": "PT1H", "allDay": false, "repeat": "none", "repeatCount": null });
    let contact = serde_json::json!({ "name": tag, "emails": (1..5).map(|i| serde_json::json!({ "value": format!("{tag}.{i}@lettra.test") })).collect::<Vec<_>>(), "phones": [], "organization": "" });
    for (kind, mut payload, folder, item) in [("event_save", event, "calendar", "CalendarItem"), ("contact_save", contact, "contacts", "Contact")] {
        payload["tempId"] = format!("local-{kind}-{tag}").into();
        let id = a.db.lock().unwrap().push_op(kind, &payload).unwrap();
        let op = a.db.lock().unwrap().ops().unwrap().into_iter().find(|o| o.id == id).unwrap();
        crate::ews_pim::execute(&e, &a.db, &op).await.unwrap();
        // Seolah-olah jawabannya tidak pernah sampai.
        a.db.lock().unwrap().set_meta(&format!("making.{}", op.payload["tempId"].as_str().unwrap()), &op.payload.to_string()).unwrap();
        crate::ews_pim::execute(&e, &a.db, &op).await.unwrap();
        a.db.lock().unwrap().delete_op(id).unwrap();
        let body = format!(r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>AllProperties</t:BaseShape></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="500" Offset="0" BasePoint="Beginning"/><m:ParentFolderIds><t:DistinguishedFolderId Id="{folder}"/></m:ParentFolderIds></m:FindItem>"#);
        let root = e.tree(&body).await.unwrap();
        let mut all = Vec::new();
        root.find_all(item, &mut all);
        let mine: Vec<_> = all.into_iter().filter(|n| [n.text_of("Subject"), n.text_of("DisplayName")].iter().any(|t| *t == tag)).collect();
        println!("{kind}: {} item", mine.len());
        for n in &mine {
            let id = n.find("ItemId").and_then(|i| i.attr("Id")).unwrap();
            let del = format!(r#"<m:DeleteItem DeleteType="HardDelete" SendMeetingCancellations="SendToNone"><m:ItemIds><t:ItemId Id="{}"/></m:ItemIds></m:DeleteItem>"#, crate::ews::esc(id));
            e.tree(&del).await.unwrap();
        }
        assert_eq!(mine.len(), 1, "{kind}");
    }
}

/// IMAP: email yang dipindah lalu ditandai tetap tertandai di folder barunya, dan yang dipindah lalu dihapus benar-benar hilang.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_pindah_lalu_aksi_lain_imap() {
    use crate::ops::queue_email;
    let d = tempfile::tempdir().unwrap();
    let a = imap(d.path());
    let tag = format!("beruntun{}", chrono::Utc::now().timestamp_millis());
    let mail = put_mail(&a, &a, &tag).await;
    let trash = a.db.lock().unwrap().mailbox_by_role("trash").unwrap().unwrap();
    {
        let mut st = a.db.lock().unwrap();
        queue_email(&mut st, "move", serde_json::json!({ "id": mail.id, "mailbox": trash.id }), false).unwrap();
        queue_email(&mut st, "flag", serde_json::json!({ "id": mail.id, "value": true }), false).unwrap();
        queue_email(&mut st, "label", serde_json::json!({ "id": mail.id, "label": "proyek", "value": true }), false).unwrap();
    }
    pull(&a).await;
    let found: Vec<_> = a.db.lock().unwrap().emails_in(&trash.id, 1000).unwrap().into_iter().filter(|m| m.subject == tag).collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].flagged && found[0].keywords.iter().any(|k| k == "$label-proyek"), "{:?}", found[0]);
    {
        let mut st = a.db.lock().unwrap();
        queue_email(&mut st, "move", serde_json::json!({ "id": found[0].id, "mailbox": "INBOX" }), false).unwrap();
        queue_email(&mut st, "destroy", serde_json::json!({ "id": found[0].id }), false).unwrap();
    }
    pull(&a).await;
    assert!(places(&a, &["INBOX", &trash.name], &tag).await.is_empty());
}

/// Email besar dengan susunan bertumpuk dalam tidak menjatuhkan aplikasi saat dibuka lewat IMAP.
#[tokio::test]
#[ignore = "butuh server uji lokal"]
async fn pim_live_susunan_dalam_imap() {
    let d = tempfile::tempdir().unwrap();
    let a = imap(d.path());
    let tag = format!("dalam{}", chrono::Utc::now().timestamp_millis());
    for (i, depth) in [50, 200, 1000, 5000].into_iter().enumerate() {
        for multi in [true, false] {
            let subject = format!("{tag} {i} {multi}");
            let head = format!("From: a@lettra.test\r\nTo: uji@lettra.test\r\nSubject: {subject}\r\nMIME-Version: 1.0\r\n");
            let nest: String = if multi {
                (0..depth).map(|i| format!("Content-Type: multipart/mixed; boundary=b{i}\r\n\r\n--b{i}\r\n")).collect()
            } else {
                "Content-Type: message/rfc822\r\n\r\n".repeat(depth)
            };
            let text = format!("{head}{nest}Content-Type: text/plain\r\n\r\n{}", "isi panjang\r\n".repeat(50_000));
            let mut s = a.imap().await.unwrap();
            if let Err(e) = s.append("INBOX", None, None, text.into_bytes()).await {
                println!("{depth} {multi}: ditolak server {e}");
                continue;
            }
            drop(s);
            pull(&a).await;
            let m = a.db.lock().unwrap().emails_in("INBOX", 10_000).unwrap().into_iter().find(|m| m.subject == subject).unwrap();
            println!("{depth} {multi}: membuka {} byte", m.size);
            let r = crate::imap::body(&a, &m.id).await;
            println!("{depth} {multi}: {:?}", r.as_ref().map(|b| (b.html.len(), b.attachments.len())));
            assert!(r.is_ok());
        }
    }
    erase(&a, &tag).await;
}
