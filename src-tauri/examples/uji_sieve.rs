//! Uji aturan Sieve dan kuota ke Stalwart lokal: simpan aturan, skrip aktif, email benar-benar terfilter.
//! Jalankan: set -a; . ../dev/secrets.local; set +a; cargo run --example uji_sieve
use base64::{engine::general_purpose::STANDARD, Engine};
use lettra_lib::{jmap::Session, ops, outbox, quota, sieve, sieve_remote, store::Store, sync};
use serde_json::{json, Value};
use std::sync::Mutex;

struct Hasil { lulus: usize, gagal: Vec<String> }
impl Hasil {
    fn cek(&mut self, nama: &str, ok: bool, info: impl std::fmt::Display) {
        if ok { self.lulus += 1; println!("  LULUS  {nama}"); } else { self.gagal.push(format!("{nama}: {info}")); println!("  GAGAL  {nama}  ({info})"); }
    }
}

fn aturan(id: &str, nama: &str, syarat: Vec<sieve::Condition>, aksi: Vec<sieve::Action>) -> sieve::Rule {
    sieve::Rule { id: id.into(), name: nama.into(), enabled: true, match_all: true, conditions: syarat, actions: aksi, stop: false }
}

async fn kirim(s: &Session, db: &Mutex<Store>, user: &str, judul: &str) {
    let out = ops::Outgoing {
        to: user.into(), subject: judul.into(), html: "<p>uji</p>".into(), text: "uji".into(),
        message_id: format!("{judul}-{}@lettra.test", chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()).replace(' ', "-"),
        ..Default::default()
    };
    db.lock().unwrap().push_op("send", &serde_json::to_value(&out).unwrap()).unwrap();
    assert!(outbox::run_due(db, |op| async move { ops::execute(s, db, &op).await }).await.1.is_none());
}

async fn blokir(s: &Session, email: &str, folders: &[String], junk: &str) -> Result<(), String> {
    let mut rules = sieve_remote::load(s).await?.rules;
    if !sieve::sudah_diblokir(&rules, email, Some(junk)) {
        rules.push(sieve::block_rule(email, Some(junk)));
    }
    sieve_remote::save(s, &rules, folders, false).await
}

async fn cari(s: &Session, mailbox: &str, judul: &str) -> Vec<Value> {
    let q = s.call("Email/query", json!({ "filter": { "operator": "AND", "conditions": [{ "inMailbox": mailbox }, { "subject": judul }] } })).await.unwrap();
    let ids = q["ids"].clone();
    if ids.as_array().map(|a| a.is_empty()).unwrap_or(true) { return vec![]; }
    s.call("Email/get", json!({ "ids": ids, "properties": ["subject", "keywords", "mailboxIds"] })).await.unwrap()["list"].as_array().cloned().unwrap_or_default()
}

#[tokio::main]
async fn main() {
    let user = std::env::var("TEST_USER").expect("TEST_USER");
    let pass = std::env::var("TEST_PASSWORD").expect("TEST_PASSWORD");
    let server = url::Url::parse("http://127.0.0.1:8080").unwrap();
    let s = Session::connect(&server, format!("Basic {}", STANDARD.encode(format!("{user}:{pass}")))).await.expect("sesi");
    let db = Mutex::new(Store::memory().unwrap());
    let mut h = Hasil { lulus: 0, gagal: vec![] };
    sync::run(&s, &db).await.expect("sync");
    let boxes = db.lock().unwrap().mailboxes().unwrap();
    let nama_folder: Vec<String> = boxes.iter().map(|m| m.name.clone()).collect();
    let junk = boxes.iter().find(|m| m.role.as_deref() == Some("junk")).expect("junk");
    let inbox = boxes.iter().find(|m| m.role.as_deref() == Some("inbox")).expect("inbox");

    println!("== Kemampuan dan keadaan awal");
    h.cek("server mengumumkan sieve dan quota", s.supports("urn:ietf:params:jmap:sieve") && s.supports("urn:ietf:params:jmap:quota"), "tidak ada");
    let awal = sieve_remote::load(&s).await;
    h.cek("memuat keadaan awal (tanpa skrip Lettra) bisa disunting", awal.as_ref().map(|x| x.editable && x.rules.is_empty()).unwrap_or(false), format!("{awal:?}"));
    h.cek("skrip server 'managed' dikenali bukan sebagai skrip aktif lain", awal.as_ref().map(|x| x.other_active.is_none()).unwrap_or(false), format!("{awal:?}"));

    println!("== Simpan aturan dan aktifkan");
    let r1 = aturan("r1", "Tahan ke Junk", vec![sieve::Condition::Subject { op: "contains".into(), value: "FILTERUJI".into() }], vec![sieve::Action::MoveTo { folder: junk.name.clone() }]);
    let r2 = aturan("r2", "Tandai dibaca", vec![sieve::Condition::Subject { op: "contains".into(), value: "BACAUJI".into() }], vec![sieve::Action::MarkRead]);
    let r = sieve_remote::save(&s, &[r1.clone(), r2.clone()], &nama_folder, false).await;
    h.cek("menyimpan dua aturan", r.is_ok(), format!("{r:?}"));
    let dimuat = sieve_remote::load(&s).await;
    h.cek("aturan terbaca kembali dari server (dua aturan, bisa disunting)", dimuat.as_ref().map(|x| x.editable && x.rules.len() == 2 && x.rules[0].id == "r1").unwrap_or(false), format!("{:?}", dimuat.as_ref().map(|x| x.rules.len())));
    let daftar = s.call("SieveScript/get", json!({ "ids": null })).await.unwrap();
    let milik = daftar["list"].as_array().unwrap().iter().find(|x| x["name"] == json!("lettra-aturan")).cloned();
    h.cek("skrip lettra-aturan AKTIF di server", milik.as_ref().map(|x| x["isActive"] == json!(true)).unwrap_or(false), format!("{milik:?}"));
    h.cek("skrip 'managed' milik server tidak disentuh", daftar["list"].as_array().unwrap().iter().any(|x| x["name"] == json!("managed")), "hilang");

    println!("== Email benar-benar terfilter");
    let judul1 = format!("FILTERUJI {}", chrono::Utc::now().timestamp());
    kirim(&s, &db, &user, &judul1).await;
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let di_junk = cari(&s, &junk.id, &judul1).await;
    let di_inbox = cari(&s, &inbox.id, &judul1).await;
    h.cek("email ber-subjek FILTERUJI masuk ke Junk", !di_junk.is_empty(), format!("junk={} inbox={}", di_junk.len(), di_inbox.len()));
    h.cek("dan TIDAK masuk ke Inbox", di_inbox.is_empty(), di_inbox.len());
    let judul2 = format!("BACAUJI {}", chrono::Utc::now().timestamp());
    kirim(&s, &db, &user, &judul2).await;
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let terbaca = cari(&s, &inbox.id, &judul2).await;
    h.cek("email BACAUJI tiba di Inbox sudah ditandai dibaca", terbaca.first().map(|m| m["keywords"]["$seen"] == json!(true)).unwrap_or(false), format!("{terbaca:?}"));

    println!("== Blokir pengirim");
    let b = blokir(&s, "spam@contoh.test", &nama_folder, &junk.name).await;
    h.cek("blokir pengirim menambah satu aturan", b.is_ok(), format!("{b:?}"));
    let setelah = sieve_remote::load(&s).await.unwrap();
    h.cek("aturan blokir ada (3 aturan) dan menuju Junk", setelah.rules.len() == 3 && sieve::sudah_diblokir(&setelah.rules, "SPAM@contoh.test", Some(&junk.name)), format!("{}", setelah.rules.len()));
    let lagi = blokir(&s, "spam@contoh.test", &nama_folder, &junk.name).await;
    let sesudah = sieve_remote::load(&s).await.unwrap();
    h.cek("memblokir dua kali tidak menggandakan aturan", lagi.is_ok() && sesudah.rules.len() == 3, format!("{lagi:?} {}", sesudah.rules.len()));

    println!("== Skrip lain yang aktif");
    let bid = s.upload(b"# skrip lain\n".to_vec(), "application/sieve").await.unwrap();
    let lain = s.call("SieveScript/set", json!({ "create": { "x": { "name": "uji-lain", "blobId": bid } }, "onSuccessActivateScript": "#x" })).await.unwrap();
    let lain_id = lain["created"]["x"]["id"].as_str().unwrap_or_default().to_string();
    let ditolak = sieve_remote::save(&s, &setelah.rules, &nama_folder, false).await;
    h.cek("tanpa izin: ditolak dengan OTHER_ACTIVE:<nama>", ditolak.as_ref().err().map(|e| e == "OTHER_ACTIVE:uji-lain").unwrap_or(false), format!("{ditolak:?}"));
    let keadaan = sieve_remote::load(&s).await.unwrap();
    h.cek("keadaan melaporkan skrip lain yang aktif", keadaan.other_active.as_deref() == Some("uji-lain"), format!("{:?}", keadaan.other_active));
    let diizinkan = sieve_remote::save(&s, &setelah.rules, &nama_folder, true).await;
    h.cek("dengan izin: berhasil menggantikan skrip aktif", diizinkan.is_ok(), format!("{diizinkan:?}"));
    let daftar = s.call("SieveScript/get", json!({ "ids": null })).await.unwrap();
    let aktif: Vec<String> = daftar["list"].as_array().unwrap().iter().filter(|x| x["isActive"] == json!(true)).map(|x| x["name"].as_str().unwrap_or("").to_string()).collect();
    h.cek("tepat satu skrip aktif dan itu lettra-aturan", aktif == vec!["lettra-aturan".to_string()], format!("{aktif:?}"));

    println!("== Skrip buatan tempat lain");
    let bid2 = s.upload(b"require [\"fileinto\"];\nfileinto \"Junk Mail\";\n".to_vec(), "application/sieve").await.unwrap();
    let _ = s.call("SieveScript/set", json!({ "onSuccessDeactivateScript": true })).await;
    let _ = s.call("SieveScript/set", json!({ "destroy": [daftar["list"].as_array().unwrap().iter().find(|x| x["name"] == json!("lettra-aturan")).map(|x| x["id"].clone()).unwrap_or(json!(""))] })).await;
    let asing = s.call("SieveScript/set", json!({ "create": { "y": { "name": "lettra-aturan", "blobId": bid2 } }, "onSuccessActivateScript": "#y" })).await.unwrap();
    let asing_id = asing["created"]["y"]["id"].as_str().unwrap_or_default().to_string();
    let st = sieve_remote::load(&s).await.unwrap();
    h.cek("skrip tanpa penanda Lettra: tidak bisa disunting dan tampil mentah", !st.editable && st.raw.as_deref().map(|r| r.contains("fileinto")).unwrap_or(false), format!("{st:?}"));

    println!("== Kuota");
    let q = s.call("Quota/get", json!({ "ids": null })).await;
    h.cek("Quota/get dijawab server", q.is_ok(), format!("{q:?}"));
    if let Ok(q) = q { h.cek("akun tanpa batas: daftar kosong", quota::parse_quota(&q).is_empty(), format!("{:?}", quota::parse_quota(&q))); }

    println!("== Bersih-bersih");
    let _ = s.call("SieveScript/set", json!({ "onSuccessDeactivateScript": true })).await;
    let semua = s.call("SieveScript/get", json!({ "ids": null })).await.unwrap();
    for x in semua["list"].as_array().unwrap() {
        if x["name"] != json!("managed") { let _ = s.call("SieveScript/set", json!({ "destroy": [x["id"].clone()] })).await; }
    }
    let _ = (lain_id, asing_id);
    for jdl in [&judul1, &judul2] { for m in cari(&s, &junk.id, jdl).await.into_iter().chain(cari(&s, &inbox.id, jdl).await) { let _ = s.call("Email/set", json!({ "destroy": [m["id"].clone()] })).await; } }
    let sisa = s.call("SieveScript/get", json!({ "ids": null })).await.unwrap();
    h.cek("hanya skrip 'managed' yang tersisa", sisa["list"].as_array().map(|a| a.len() == 1).unwrap_or(false), format!("{}", sisa["list"]));

    println!("\nRINGKASAN: {} lulus, {} gagal", h.lulus, h.gagal.len());
    for g in &h.gagal { println!("  - {g}"); }
    if !h.gagal.is_empty() { std::process::exit(1); }
}
