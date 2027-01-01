//! Uji perintah server ke Stalwart lokal: folder, tandai dibaca, kosongkan Sampah, balasan
//! otomatis, dan penjaga berhenti berlangganan.
//! Jalankan: set -a; . ../dev/secrets.local; set +a; cargo run --example uji_server
use base64::{engine::general_purpose::STANDARD, Engine};
use lettra_lib::{jmap::Session, mail_remote as m, ops, outbox, store::Store, sync, vacation::Vacation};
use serde_json::json;
use std::sync::Mutex;

struct Hasil { lulus: usize, gagal: Vec<String> }
impl Hasil {
    fn cek(&mut self, nama: &str, ok: bool, info: impl std::fmt::Display) {
        if ok { self.lulus += 1; println!("  LULUS  {nama}"); } else { self.gagal.push(format!("{nama}: {info}")); println!("  GAGAL  {nama}  ({info})"); }
    }
}

async fn folder_ids(s: &Session, filter: serde_json::Value) -> Result<Vec<String>, String> {
    let r = s.call("Email/query", json!({ "filter": filter, "limit": 500 })).await.map_err(|e| e.to_string())?;
    Ok(r["ids"].as_array().into_iter().flatten().filter_map(|i| i.as_str().map(String::from)).collect())
}

async fn kirim(s: &Session, db: &Mutex<Store>, user: &str, judul: &str) {
    let out = ops::Outgoing {
        to: user.into(), subject: judul.into(), html: "<p>uji</p>".into(), text: "uji".into(),
        message_id: format!("{}-{}@lettra.test", judul.replace(' ', "-"), chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()),
        ..Default::default()
    };
    db.lock().unwrap().push_op("send", &serde_json::to_value(&out).unwrap()).unwrap();
    assert!(outbox::run_due(db, |op| async move { ops::execute(s, db, &op).await }).await.1.is_none());
}

async fn ids_judul(s: &Session, judul: &str) -> Vec<String> {
    folder_ids(s, json!({ "subject": judul })).await.unwrap()
}

async fn pindah(s: &Session, ids: &[String], ke: &str) {
    let mut up = serde_json::Map::new();
    for id in ids { up.insert(id.clone(), json!({ "mailboxIds": { ke: true } })); }
    s.call("Email/set", json!({ "update": up })).await.unwrap();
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
    let trash = boxes.iter().find(|b| b.role.as_deref() == Some("trash")).expect("trash").id.clone();
    let tanda = chrono::Utc::now().timestamp();

    println!("== Folder");
    h.cek("nama kosong ditolak sebelum ke server", m::folder_create(&s, "  ").await.is_err(), "lolos");
    let nama = format!("Uji Folder {tanda}");
    let f = m::folder_create(&s, &nama).await;
    h.cek("membuat folder", f.is_ok(), format!("{f:?}"));
    let fid = f.unwrap_or_default();
    let ganda = m::folder_create(&s, &nama).await;
    h.cek("nama ganda ditolak dengan pesan, bukan diam-diam", ganda.is_err(), format!("{ganda:?}"));
    if let Ok(id) = &ganda { let _ = m::folder_delete(&s, id).await; }
    let baru = format!("Uji Diganti {tanda}");
    let r = m::folder_rename(&s, &fid, &baru).await;
    let nama_server = s.call("Mailbox/get", json!({ "ids": [fid] })).await.unwrap()["list"][0]["name"].clone();
    h.cek("mengganti nama folder", r.is_ok() && nama_server == json!(baru), format!("{r:?} {nama_server}"));

    println!("== Tandai folder dibaca");
    let judul = format!("UJISERVER {tanda}");
    kirim(&s, &db, &user, &judul).await;
    kirim(&s, &db, &user, &judul).await;
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let ids = ids_judul(&s, &judul).await;
    h.cek("dua email uji tiba (Inbox + salinan Terkirim = 4)", ids.len() == 4, ids.len());
    pindah(&s, &ids, &fid).await;
    let n = m::mark_folder_read(&s, &fid, &Default::default()).await;
    h.cek("jumlah yang ditandai = 2", n.as_ref().map(|x| *x == 2).unwrap_or(false), format!("{n:?}"));
    let belum = folder_ids(&s, json!({ "operator": "AND", "conditions": [{ "inMailbox": fid }, { "notKeyword": "$seen" }] })).await.unwrap();
    h.cek("tidak ada yang belum dibaca di folder itu", belum.is_empty(), belum.len());
    let lagi = m::mark_folder_read(&s, &fid, &Default::default()).await;
    h.cek("menandai ulang folder yang sudah dibaca = 0", lagi.as_ref().map(|x| *x == 0).unwrap_or(false), format!("{lagi:?}"));

    println!("== Hapus folder");
    let isi = m::folder_delete(&s, &fid).await;
    h.cek("folder berisi email ditolak dengan pesan jelas", isi.as_ref().err().map(|e| e.contains("masih berisi email")).unwrap_or(false), format!("{isi:?}"));

    println!("== Kosongkan Sampah");
    let sebelum = folder_ids(&s, json!({ "inMailbox": trash })).await.unwrap().len();
    pindah(&s, &ids, &trash).await;
    let k = m::empty_folder(&s, &trash).await;
    h.cek("jumlah terhapus = isi Sampah sebelumnya + email uji", k.as_ref().map(|x| *x as usize == sebelum + ids.len()).unwrap_or(false), format!("{k:?}, sebelumnya {sebelum}"));
    let sisa = folder_ids(&s, json!({ "inMailbox": trash })).await.unwrap();
    h.cek("Sampah kosong", sisa.is_empty(), sisa.len());
    let kosong = m::empty_folder(&s, &trash).await;
    h.cek("mengosongkan Sampah yang sudah kosong = 0", kosong.as_ref().map(|x| *x == 0).unwrap_or(false), format!("{kosong:?}"));
    let d = m::folder_delete(&s, &fid).await;
    h.cek("folder kosong bisa dihapus", d.is_ok(), format!("{d:?}"));
    let hilang = s.call("Mailbox/get", json!({ "ids": [fid] })).await.unwrap()["notFound"].clone();
    h.cek("folder benar-benar hilang di server", hilang == json!([fid]), hilang);

    println!("== Balasan otomatis");
    let awal = m::vacation_get(&s).await;
    h.cek("membaca balasan otomatis", awal.is_ok(), format!("{awal:?}"));
    let awal = awal.unwrap_or_default();
    let v = Vacation { enabled: true, subject: "Sedang cuti".into(), text_body: "Saya kembali 5 Januari.".into(), from_date: Some("2026-12-20T00:00:00Z".into()), to_date: Some("2027-01-05T00:00:00Z".into()) };
    let r = m::vacation_set(&s, &v).await;
    let balik = m::vacation_get(&s).await.unwrap_or_default();
    h.cek("menyimpan lalu membaca ulang sama persis", r.is_ok() && balik == v, format!("{r:?} {balik:?}"));
    let salah = Vacation { to_date: Some("2026-12-01T00:00:00Z".into()), ..v.clone() };
    h.cek("tanggal selesai sebelum mulai ditolak", m::vacation_set(&s, &salah).await.is_err(), "lolos");
    let r = m::vacation_set(&s, &awal).await;
    h.cek("dikembalikan ke keadaan awal", r.is_ok() && m::vacation_get(&s).await.unwrap_or_default() == awal, format!("{r:?}"));

    println!("== Penjaga berhenti berlangganan (tanpa koneksi keluar)");
    for (url, nama) in [
        ("http://contoh.test/u", "http biasa"),
        ("https://localhost/u", "localhost"),
        ("https://127.0.0.1/u", "IP loopback"),
        ("https://192.168.1.1/u", "IP jaringan lokal"),
        ("https://contoh.test:8443/u", "port bukan bawaan"),
        ("mailto:keluar@contoh.test", "mailto"),
    ] {
        let r = m::unsubscribe(url, true).await;
        h.cek(&format!("ditolak: {nama}"), r.is_err(), format!("{r:?}"));
    }
    let r = m::unsubscribe("https://contoh.test/u", false).await;
    h.cek("ditolak: https tanpa One-Click (harus dibuka di browser)", r.as_ref().err().map(|e| e.contains("browser")).unwrap_or(false), format!("{r:?}"));

    println!("\nRINGKASAN: {} lulus, {} gagal", h.lulus, h.gagal.len());
    for g in &h.gagal { println!("  - {g}"); }
    if !h.gagal.is_empty() { std::process::exit(1); }
}
