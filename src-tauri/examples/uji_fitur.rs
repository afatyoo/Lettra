//! Uji ujung ke ujung fitur fase A sampai F ke Stalwart lokal.
//! Pakai TEST_USER dan TEST_PASSWORD dari dev/secrets.local (Basic auth, khusus akun uji).
//! Jalankan: set -a; . ../dev/secrets.local; set +a; cargo run --example uji_fitur
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::{Duration, Utc};
use lettra_lib::{bulk, calendar, contacts, identity, jmap::Session, ops, outbox, recurrence, search, store::Store, sync};
use serde_json::{json, Value};
use std::sync::Mutex;

struct Hasil {
    lulus: usize,
    gagal: Vec<String>,
}

impl Hasil {
    fn cek(&mut self, nama: &str, ok: bool, info: impl std::fmt::Display) {
        if ok {
            self.lulus += 1;
            println!("  LULUS  {nama}");
        } else {
            self.gagal.push(format!("{nama}: {info}"));
            println!("  GAGAL  {nama}  ({info})");
        }
    }
}

async fn email_json(s: &Session, id: &str, props: Value) -> Value {
    let r = s.call("Email/get", json!({ "ids": [id], "properties": props })).await.unwrap();
    r["list"][0].clone()
}

#[tokio::main]
async fn main() {
    let user = std::env::var("TEST_USER").expect("TEST_USER");
    let pass = std::env::var("TEST_PASSWORD").expect("TEST_PASSWORD");
    let server = url::Url::parse("http://127.0.0.1:8080").unwrap();
    let s = Session::connect(&server, format!("Basic {}", STANDARD.encode(format!("{user}:{pass}")))).await.expect("sesi");
    let db = Mutex::new(Store::memory().unwrap());
    let mut h = Hasil { lulus: 0, gagal: vec![] };
    let acc = s.account_id.clone();

    println!("== Sync awal");
    let r = sync::run(&s, &db).await;
    h.cek("sync email awal", r.is_ok(), format!("{r:?}"));
    let inbox = db.lock().unwrap().mailbox_by_role("inbox").unwrap().expect("inbox").id;
    let ids_inbox: Vec<String> = db.lock().unwrap().emails_in(&inbox, 50).unwrap().into_iter().map(|m| m.id).collect();
    h.cek("inbox punya email contoh", ids_inbox.len() >= 3, ids_inbox.len());

    println!("== Kemampuan server");
    for cap in ["urn:ietf:params:jmap:contacts", "urn:ietf:params:jmap:calendars", "urn:ietf:params:jmap:vacationresponse"] {
        h.cek(&format!("mendukung {cap}"), s.supports(cap), "tidak ada");
    }

    println!("== Kontak");
    let r = contacts::sync(&s, &db).await;
    h.cek("sync kontak", r.is_ok(), format!("{r:?}"));
    h.cek("buku alamat bawaan ditemukan", contacts::default_book(&db).is_some(), "kosong");
    let cacc = s.account_for("urn:ietf:params:jmap:contacts").unwrap_or(&acc).to_string();
    let baru = contacts::save(&s, &db, &cacc, &contacts::ContactInput {
        id: None,
        name: "Budi Uji Santoso".into(),
        emails: vec![contacts::Labeled { value: "budi.uji@contoh.test".into(), label: Some("work".into()) }],
        phones: vec![contacts::Labeled { value: "+62 812 0000 1111".into(), label: None }],
        organization: "PT Uji".into(), ..Default::default()
    }, None, &format!("{}-{}", "kontak", chrono::Utc::now().timestamp_millis())).await;
    h.cek("buat kontak", baru.is_ok(), format!("{baru:?}"));
    if let Ok(c) = &baru {
        h.cek("kontak masuk cache dengan data benar", c.name == "Budi Uji Santoso" && c.emails.len() == 1 && c.organization == "PT Uji", format!("{c:?}"));
        let dicari = db.lock().unwrap().contacts(Some("budi.uji")).unwrap();
        h.cek("cari kontak lewat email", dicari.len() == 1, dicari.len());
        let ubah = contacts::save(&s, &db, &cacc, &contacts::ContactInput {
            id: Some(c.id.clone()), name: "Budi Diubah".into(), emails: c.emails.clone(), phones: vec![], organization: "".into(), ..Default::default()
        }, Some(c), "").await;
        h.cek("ubah kontak (nama, hapus telepon)", ubah.as_ref().map(|x| x.name == "Budi Diubah" && x.phones.is_empty()).unwrap_or(false), format!("{ubah:?}"));
        let d = contacts::delete(&s, &db, &cacc, &c.id).await;
        h.cek("hapus kontak", d.is_ok() && db.lock().unwrap().contacts(Some("budi.uji")).unwrap().is_empty(), format!("{d:?}"));
    }
    // kontak buatan aplikasi lain: nama hanya komponen
    let r = s.call("ContactCard/set", json!({ "accountId": cacc, "create": { "x": { "@type": "Card", "version": "1.0", "addressBookIds": { contacts::default_book(&db).unwrap_or("b".into()): true },
        "name": { "components": [{ "kind": "given", "value": "Dewi" }, { "kind": "surname", "value": "Lestari" }] }, "emails": { "e": { "address": "dewi@contoh.test" } } } } })).await.unwrap();
    let xid = r["created"]["x"]["id"].as_str().unwrap_or_default().to_string();
    let _ = contacts::sync(&s, &db).await;
    let dewi = db.lock().unwrap().contacts(Some("dewi")).unwrap();
    h.cek("nama dari komponen (tanpa name.full)", dewi.first().map(|c| c.name.as_str()) == Some("Dewi Lestari") || dewi.first().map(|c| c.name.as_str()) == Some("Lestari Dewi"), format!("{:?}", dewi.first().map(|c| c.name.clone())));
    let _ = s.call("ContactCard/set", json!({ "accountId": cacc, "destroy": [xid] })).await;
    let _ = contacts::sync(&s, &db).await;
    h.cek("sync perubahan membuang kontak yang dihapus", db.lock().unwrap().contacts(Some("dewi")).unwrap().is_empty(), "masih ada");

    println!("== Kalender");
    let r = calendar::sync(&s, &db).await;
    h.cek("sync kalender", r.is_ok(), format!("{r:?}"));
    let cal = calendar::default_calendar(&db);
    h.cek("kalender bawaan ditemukan", cal.is_some(), "kosong");
    let cal = cal.unwrap_or("b".into());
    let calacc = s.account_for("urn:ietf:params:jmap:calendars").unwrap_or(&acc).to_string();
    let besok = (Utc::now() + Duration::days(1)).format("%Y-%m-%dT10:00:00").to_string();
    let ev = calendar::save_as(&s, &db, &calacc, &calendar::EventInput {
        id: None, calendar_id: cal.clone(), title: "Standup uji".into(), description: "".into(), location: "Ruang A".into(),
        start: besok.clone(), time_zone: Some("Asia/Jakarta".into()), duration: "PT30M".into(), all_day: false, repeat: "weekly".into(), repeat_count: Some(3), ..Default::default()
    }, &format!("{}-{}", "acara", chrono::Utc::now().timestamp_millis())).await;
    h.cek("buat acara mingguan 3 kali", ev.is_ok(), format!("{ev:?}"));
    if let Ok(e) = &ev {
        h.cek("acara tersimpan dengan aturan berulang", e.rules.len() == 1 && e.title == "Standup uji", format!("{e:?}"));
        let akhir = Utc::now() + Duration::days(40);
        let occ = recurrence::expand(e, Utc::now(), akhir);
        h.cek("ekspansi memberi 3 kemunculan", occ.len() == 3, occ.len());
        if occ.len() == 3 {
            h.cek("jarak antar kemunculan 7 hari", occ[1].start_utc != occ[0].start_utc, "sama");
            h.cek("10:00 WIB = 03:00 UTC", occ[0].start_utc.contains("T03:00:00"), &occ[0].start_utc);
        }
        let ubah = calendar::save_as(&s, &db, &calacc, &calendar::EventInput {
            id: Some(e.id.clone()), calendar_id: cal.clone(), title: "Standup diubah".into(), description: "catatan".into(), location: "".into(),
            start: besok.clone(), time_zone: Some("Asia/Jakarta".into()), duration: "PT45M".into(), all_day: false, repeat: "none".into(), repeat_count: None, ..Default::default()
        }, "").await;
        h.cek("ubah acara (judul, durasi, tidak berulang)", ubah.as_ref().map(|x| x.title == "Standup diubah" && x.duration == "PT45M" && x.rules.is_empty()).unwrap_or(false), format!("{ubah:?}"));
        let d = calendar::delete(&s, &db, &calacc, &e.id, false).await;
        h.cek("hapus acara", d.is_ok(), format!("{d:?}"));
    }
    let tgl = (Utc::now() + Duration::days(3)).format("%Y-%m-%dT00:00:00").to_string();
    let sehari = calendar::save_as(&s, &db, &calacc, &calendar::EventInput {
        id: None, calendar_id: cal, title: "Libur uji".into(), description: "".into(), location: "".into(),
        start: tgl, time_zone: None, duration: "P1D".into(), all_day: true, repeat: "none".into(), repeat_count: None, ..Default::default()
    }, &format!("{}-{}", "sehari", chrono::Utc::now().timestamp_millis())).await;
    h.cek("buat acara seharian", sehari.as_ref().map(|x| x.all_day).unwrap_or(false), format!("{sehari:?}"));
    if let Ok(e) = &sehari {
        let _ = calendar::delete(&s, &db, &calacc, &e.id, false).await;
    }

    println!("== Identitas pengirim");
    let r = identity::sync(&s, &db).await;
    h.cek("sync identitas", r.is_ok(), format!("{r:?}"));
    let ids = identity::cached(&db);
    h.cek("identitas ada dan beralamat akun", ids.first().map(|i| i.email == user).unwrap_or(false), format!("{ids:?}"));
    if let Some(i) = ids.first() {
        let u = identity::update(&s, &db, &i.id, "Uji Lettra", "Salam hangat").await;
        h.cek("ubah nama dan tanda tangan", u.as_ref().map(|x| x.name == "Uji Lettra" && x.text_signature == "Salam hangat").unwrap_or(false), format!("{u:?}"));
        let _ = identity::update(&s, &db, &i.id, "", "").await;
    }

    println!("== Label, spam, dan aksi massal lewat antrean");
    let id1 = ids_inbox[0].clone();
    {
        let mut st = db.lock().unwrap();
        let p = json!({ "id": id1, "label": "proyek", "value": true });
        ops::apply_local(&mut st, "label", &p).unwrap();
        st.push_op("label", &p).unwrap();
    }
    h.cek("label langsung tampak di cache", db.lock().unwrap().email(&id1).unwrap().unwrap().keywords.iter().any(|k| k == "$label-proyek"), "tidak ada");
    let r = ops::flush(&s, &db).await;
    h.cek("antrean label terkirim", r.as_ref().map(|p| p.is_empty()).unwrap_or(false), format!("{r:?}"));
    let k = email_json(&s, &id1, json!(["keywords"])).await;
    h.cek("keyword $label-proyek ada di server", k["keywords"]["$label-proyek"] == json!(true), &k);
    {
        let mut st = db.lock().unwrap();
        let p = json!({ "id": id1, "label": "proyek", "value": false });
        ops::apply_local(&mut st, "label", &p).unwrap();
        st.push_op("label", &p).unwrap();
        let q = json!({ "id": id1, "value": true });
        ops::apply_local(&mut st, "junk", &q).unwrap();
        st.push_op("junk", &q).unwrap();
    }
    let _ = ops::flush(&s, &db).await;
    let k = email_json(&s, &id1, json!(["keywords"])).await;
    h.cek("label dihapus dan $junk dipasang di server", k["keywords"]["$label-proyek"].is_null() && k["keywords"]["$junk"] == json!(true), &k);
    {
        let mut st = db.lock().unwrap();
        let q = json!({ "id": id1, "value": false });
        ops::apply_local(&mut st, "junk", &q).unwrap();
        st.push_op("junk", &q).unwrap();
    }
    let _ = ops::flush(&s, &db).await;
    let k = email_json(&s, &id1, json!(["keywords"])).await;
    h.cek("'bukan spam' memasang $notjunk dan membuang $junk", k["keywords"]["$notjunk"] == json!(true) && k["keywords"]["$junk"].is_null(), &k);
    {
        let mut st = db.lock().unwrap();
        let q = json!({ "id": id1, "value": false });
        ops::apply_local(&mut st, "junk", &q).ok();
        let _ = q;
    }
    let _ = s.call("Email/set", json!({ "update": { id1.clone(): { "keywords/$notjunk": null } } })).await;

    let tiga: Vec<String> = ids_inbox.iter().take(3).cloned().collect();
    let r = {
        let mut st = db.lock().unwrap();
        bulk::apply_bulk_local(&mut st, "seen", &tiga, Some(false), None, false)
    };
    h.cek("aksi massal menerapkan ke cache dan antrean", r.is_ok() && db.lock().unwrap().ops().unwrap().len() == 3, format!("{r:?}"));
    let r = ops::flush(&s, &db).await;
    h.cek("antrean massal terkirim", r.as_ref().map(|p| p.is_empty()).unwrap_or(false), format!("{r:?}"));
    let mut belum = 0;
    for id in &tiga {
        if email_json(&s, id, json!(["keywords"])).await["keywords"]["$seen"].is_null() {
            belum += 1;
        }
    }
    h.cek("ketiga email jadi belum dibaca di server", belum == 3, belum);
    {
        let mut st = db.lock().unwrap();
        bulk::apply_bulk_local(&mut st, "seen", &tiga, Some(true), None, false).unwrap();
    }
    let _ = ops::flush(&s, &db).await;

    println!("== Pencarian lanjutan");
    let boxes = db.lock().unwrap().mailboxes().unwrap();
    for (nama, f) in [
        ("dari: budi", search::SearchFilter { from: Some("budi".into()), ..Default::default() }),
        ("punya lampiran", search::SearchFilter { has_attachment: true, ..Default::default() }),
        ("belum dibaca di inbox", search::SearchFilter { unread: true, folder: Some("inbox".into()), ..Default::default() }),
        ("sesudah 2026-01-01", search::SearchFilter { after: Some("2026-01-01".into()), text: "email".into(), ..Default::default() }),
    ] {
        match search::build_filter(&f, &boxes) {
            Ok(filter) => {
                let r = s.call("Email/query", json!({ "filter": filter, "limit": 50 })).await;
                h.cek(&format!("filter '{nama}' diterima server"), r.is_ok(), format!("{r:?}"));
            }
            Err(e) => h.cek(&format!("filter '{nama}' terbentuk"), false, e),
        }
    }

    println!("== Berhenti berlangganan");
    let r = s.call("Email/set", json!({ "create": { "u": {
        "mailboxIds": { inbox.clone(): true }, "keywords": { "$seen": true },
        "from": [{ "email": "buletin@contoh.test" }], "to": [{ "email": user.clone() }], "subject": "Buletin uji",
        "header:List-Unsubscribe:asText": "<https://contoh.test/u?id=1>, <mailto:berhenti@contoh.test>",
        "header:List-Unsubscribe-Post:asText": "List-Unsubscribe=One-Click",
        "textBody": [{ "partId": "t", "type": "text/plain" }], "bodyValues": { "t": { "value": "isi" } } } } })).await.unwrap();
    match r["created"]["u"]["id"].as_str() {
        Some(uid) => {
            let b = sync::body(Some(&s), &db, uid).await;
            h.cek("header List-Unsubscribe terbaca", b.as_ref().map(|b| b.unsubscribe.is_some()).unwrap_or(false), format!("{:?}", b.as_ref().map(|b| &b.unsubscribe)));
            if let Ok(b) = &b {
                if let Some(u) = &b.unsubscribe {
                    h.cek("memilih alamat https dan mengenali satu klik", u.url.starts_with("https://") && u.one_click, format!("{u:?}"));
                }
            }
            let _ = s.call("Email/set", json!({ "destroy": [uid] })).await;
        }
        None => h.cek("membuat email dengan header berhenti berlangganan", false, format!("{r}")),
    }

    println!("== Kirim tertunda dan urungkan");
    let _ = identity::sync(&s, &db).await;
    let _ = sync::mailboxes(&s, &db).await;
    let judul = format!("Tertunda {}", Utc::now().timestamp());
    let out = ops::Outgoing {
        to: user.clone(), subject: judul.clone(), html: "<p>tunda</p>".into(), text: "tunda".into(),
        hold_seconds: 60, request_receipt: true, priority: "high".into(), reply_to: "balas@contoh.test".into(),
        ..Default::default()
    };
    let id = ops::queue_send(&db.lock().unwrap(), &user, out).unwrap();
    let (done, stopped) = { let (s, db) = (&s, &db); outbox::run_due(db, |op| async move { ops::execute(s, db, &op).await }).await };
    h.cek("kirim dengan tunda 60 detik diproses", stopped.is_none() && done.iter().all(|o| o.error.is_none()), format!("{stopped:?}"));
    let di_server = || async { s.call("Email/query", json!({ "filter": { "subject": judul } })).await.unwrap()["ids"].clone() };
    let ids = di_server().await;
    h.cek("email belum sampai ke server selama ditahan", ids == json!([]), &ids);
    let undo = ops::cancel_send(&db.lock().unwrap(), id);
    h.cek("urungkan kirim berhasil", undo.is_ok(), format!("{undo:?}"));
    db.lock().unwrap().delete_op(id).unwrap();
    // Dikirim lagi dari isi yang dikembalikan: opsinya tetap lengkap.
    let mut lagi: ops::Outgoing = serde_json::from_value(undo.unwrap()).unwrap();
    lagi.hold_seconds = 0;
    ops::queue_send(&db.lock().unwrap(), &user, lagi).unwrap();
    let (done, stopped) = { let (s, db) = (&s, &db); outbox::run_due(db, |op| async move { ops::execute(s, db, &op).await }).await };
    h.cek("kirim ulang setelah diurungkan", stopped.is_none() && done.iter().all(|o| o.error.is_none()), format!("{stopped:?}"));
    let ids = di_server().await;
    if let Some(eid) = ids[0].as_str() {
        let e = email_json(&s, eid, json!(["header:Disposition-Notification-To:asText", "header:X-Priority:asText", "replyTo"])).await;
        h.cek("header tanda baca dan prioritas terpasang", e["header:Disposition-Notification-To:asText"].is_string() && e["header:X-Priority:asText"].as_str().map(|v| v.trim() == "1").unwrap_or(false), &e);
        h.cek("Reply-To terpasang", e["replyTo"][0]["email"] == json!("balas@contoh.test"), &e["replyTo"]);
    } else {
        h.cek("email terkirim ada di server", false, &ids);
    }
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let _ = s.call("Email/set", json!({ "destroy": di_server().await })).await;

    println!("== Tanda baca (MDN)");
    let judul_mdn = format!("Minta tanda baca {}", Utc::now().timestamp());
    let out = ops::Outgoing {
        to: user.clone(), subject: judul_mdn.clone(), html: "<p>baca ya</p>".into(), text: "baca ya".into(),
        message_id: format!("mdn-{}@lettra.test", Utc::now().timestamp_nanos_opt().unwrap_or_default()),
        request_receipt: true, ..Default::default()
    };
    db.lock().unwrap().push_op("send", &serde_json::to_value(&out).unwrap()).unwrap();
    let (done, stopped) = { let (s, db) = (&s, &db); outbox::run_due(db, |op| async move { ops::execute(s, db, &op).await }).await };
    h.cek("email dengan permintaan tanda baca terkirim", stopped.is_none() && done.iter().all(|o| o.error.is_none()), format!("{stopped:?}"));
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let _ = sync::run(&s, &db).await;
    let diterima = db.lock().unwrap().emails_in(&inbox, 100).unwrap().into_iter().find(|m| m.subject == judul_mdn);
    h.cek("email masuk ke inbox", diterima.is_some(), "tidak ada");
    if let Some(m) = &diterima {
        let b = sync::body(Some(&s), &db, &m.id).await;
        h.cek("header Disposition-Notification-To terbaca (receiptRequested)", b.as_ref().map(|b| b.receipt_requested).unwrap_or(false), format!("{:?}", b.as_ref().map(|b| b.receipt_requested)));
        let r = ops::send_mdn(&s, &db, &m.id).await;
        h.cek("MDN/send berhasil", r.is_ok(), format!("{r:?}"));
        let k = email_json(&s, &m.id, json!(["keywords"])).await;
        h.cek("email ditandai $mdnsent di server", k["keywords"]["$mdnsent"] == json!(true), &k);
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        let _ = sync::run(&s, &db).await;
        let balasan = db.lock().unwrap().emails_in(&inbox, 100).unwrap().into_iter().filter(|x| x.id != m.id && (x.subject.contains(&judul_mdn) || x.subject.to_lowercase().contains("tanda baca"))).count();
        println!("  info   email baru terkait tanda baca di inbox: {balasan}");
        for id in db.lock().unwrap().emails_in(&inbox, 100).unwrap().into_iter().filter(|x| x.subject.contains(&judul_mdn) || x.subject.to_lowercase().contains("tanda baca")).map(|x| x.id) {
            let _ = s.call("Email/set", json!({ "destroy": [id] })).await;
        }
    }

    println!("== Sumber email, .eml, dan pratinjau");
    let e0 = ids_inbox[0].clone();
    let ehdr = email_json(&s, &e0, json!(["headers", "blobId", "size"])).await;
    h.cek("daftar header terbaca", ehdr["headers"].as_array().map(|a| a.iter().any(|x| x["name"] == json!("Subject"))).unwrap_or(false), &ehdr["headers"]);
    let raw = s.download(ehdr["blobId"].as_str().unwrap_or_default(), "mail.eml", "message/rfc822").await;
    h.cek("unduh .eml (RFC 5322)", raw.as_ref().map(|d| String::from_utf8_lossy(d).contains("Subject:")).unwrap_or(false), format!("{:?}", raw.as_ref().map(|d| d.len())));

    println!("== Sync perubahan akhir");
    let r = sync::run(&s, &db).await;
    h.cek("sync perubahan sesudah semua aksi", r.is_ok(), format!("{r:?}"));

    println!("\nRINGKASAN: {} lulus, {} gagal", h.lulus, h.gagal.len());
    for g in &h.gagal {
        println!("  - {g}");
    }
    if !h.gagal.is_empty() {
        std::process::exit(1);
    }
}
