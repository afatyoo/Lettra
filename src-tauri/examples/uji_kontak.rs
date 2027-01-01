//! Uji fase L ke Stalwart lokal: grup, impor dan ekspor vCard, gabung duplikat, antrean offline.
//! Jalankan: set -a; . ../dev/secrets.local; set +a; cargo run --example uji_kontak
use base64::{engine::general_purpose::STANDARD, Engine};
use lettra_lib::{calendar, contact_tools as tools, contacts, jmap::Session, ops, store::Store};
use serde_json::json;
use std::sync::Mutex;

struct Hasil { lulus: usize, gagal: Vec<String> }
impl Hasil {
    fn cek(&mut self, nama: &str, ok: bool, info: impl std::fmt::Display) {
        if ok { self.lulus += 1; println!("  LULUS  {nama}"); } else { self.gagal.push(format!("{nama}: {info}")); println!("  GAGAL  {nama}  ({info})"); }
    }
}

fn cari(db: &Mutex<Store>, email: &str) -> Option<contacts::Contact> {
    db.lock().unwrap().contacts(None).unwrap().into_iter().find(|c| c.emails.iter().any(|e| e.value.eq_ignore_ascii_case(email)))
}

#[tokio::main]
async fn main() {
    let user = std::env::var("TEST_USER").expect("TEST_USER");
    let pass = std::env::var("TEST_PASSWORD").expect("TEST_PASSWORD");
    let server = url::Url::parse("http://127.0.0.1:8080").unwrap();
    let s = Session::connect(&server, format!("Basic {}", STANDARD.encode(format!("{user}:{pass}")))).await.expect("sesi");
    let db = Mutex::new(Store::memory().unwrap());
    let mut h = Hasil { lulus: 0, gagal: vec![] };
    let acc = s.account_for("urn:ietf:params:jmap:contacts").unwrap_or(&s.account_id).to_string();
    contacts::sync(&s, &db).await.expect("sync kontak");
    calendar::sync(&s, &db).await.expect("sync kalender");
    let t = chrono::Utc::now().timestamp();
    let mut buang: Vec<String> = Vec::new();

    println!("== Impor vCard");
    let vcf = format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Rina Impor {t}\r\nN:Impor;Rina;;;\r\nEMAIL;TYPE=WORK:rina.{t}@contoh.test\r\nTEL;TYPE=CELL:+62 811 {t}\r\nORG:PT Impor\r\nEND:VCARD\r\n\
BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Rina Ganda {t}\r\nEMAIL:RINA.{t}@contoh.test\r\nEND:VCARD\r\n\
BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Joko Impor {t}\r\nEMAIL:joko.{t}@contoh.test\r\nEND:VCARD\r\n"
    );
    let r = tools::import_vcf(&s, &db, &acc, vcf.into_bytes()).await;
    h.cek("impor: 2 dibuat, 1 email ganda dilewati", matches!(&r, Ok(x) if x.created == 2 && x.skipped == 1), format!("{r:?}"));
    let rina = cari(&db, &format!("rina.{t}@contoh.test"));
    h.cek("kontak impor lengkap (nama, telepon, organisasi)", rina.as_ref().map(|c| c.name == format!("Rina Impor {t}") && c.phones.len() == 1 && c.organization == "PT Impor").unwrap_or(false), format!("{rina:?}"));
    let joko = cari(&db, &format!("joko.{t}@contoh.test"));
    buang.extend(rina.iter().chain(joko.iter()).map(|c| c.id.clone()));

    println!("== Ekspor vCard lalu impor lagi");
    let list = db.lock().unwrap().contacts(None).unwrap();
    let ids: Vec<String> = buang.clone();
    let teks = tools::export(&list, Some(&ids));
    h.cek("ekspor dua kartu vCard 3.0", teks.matches("BEGIN:VCARD").count() == 2 && teks.contains("VERSION:3.0\r\n"), &teks);
    let ulang = tools::import_vcf(&s, &db, &acc, teks.into_bytes()).await;
    h.cek("hasil ekspor terbaca server dan semuanya dilewati (sudah ada)", matches!(&ulang, Ok(x) if x.created == 0 && x.skipped == 2), format!("{ulang:?}"));
    h.cek("berkas > 2 MB ditolak", tools::import_vcf(&s, &db, &acc, vec![b'x'; 2 * 1024 * 1024 + 1]).await.is_err(), "lolos");

    println!("== Grup");
    let anggota: Vec<String> = [&rina, &joko].iter().filter_map(|c| c.as_ref().map(|c| c.uid.clone())).collect();
    let g = contacts::save(&s, &db, &acc, &contacts::ContactInput { name: format!("Tim Uji {t}"), kind: "group".into(), members: anggota.clone(), ..Default::default() }, None, &format!("grup-{t}")).await;
    h.cek("buat grup dengan 2 anggota", g.as_ref().map(|c| c.kind == "group" && c.members.len() == 2).unwrap_or(false), format!("{g:?}"));
    if let Ok(g) = &g {
        buang.push(g.id.clone());
        let ubah = contacts::save(&s, &db, &acc, &contacts::ContactInput { id: Some(g.id.clone()), name: format!("Tim Uji Ubah {t}"), kind: "group".into(), members: anggota[..1].to_vec(), ..Default::default() }, Some(g), "").await;
        h.cek("ubah grup: nama dan anggota", ubah.as_ref().map(|c| c.members.len() == 1 && c.name.starts_with("Tim Uji Ubah")).unwrap_or(false), format!("{ubah:?}"));
        h.cek("ekspor melewati grup", !tools::export(&db.lock().unwrap().contacts(None).unwrap(), Some(std::slice::from_ref(&g.id))).contains("BEGIN"), "grup ikut");
    }

    println!("== Gabung duplikat");
    let dup = contacts::save(&s, &db, &acc, &contacts::ContactInput {
        name: format!("rina impor {t}"), emails: vec![contacts::Labeled { value: format!("rina.lain.{t}@contoh.test"), label: None }],
        phones: vec![contacts::Labeled { value: format!("+62811{t}"), label: None }], ..Default::default()
    }, None, &format!("ganda-{t}")).await.expect("kontak ganda");
    let grup_dup = tools::find_duplicates(&db.lock().unwrap().contacts(None).unwrap());
    let rina_id = rina.as_ref().map(|c| c.id.clone()).unwrap_or_default();
    h.cek("duplikat ditemukan lewat nama sama", grup_dup.iter().any(|g| g.contains(&rina_id) && g.contains(&dup.id)), format!("{grup_dup:?}"));
    let m = tools::merge_remote(&s, &db, &acc, &rina_id, std::slice::from_ref(&dup.id)).await;
    h.cek("gabung: email disatukan, telepon tidak ganda", m.as_ref().map(|c| c.emails.len() == 2 && c.phones.len() == 1).unwrap_or(false), format!("{m:?}"));
    let masih = s.call("ContactCard/get", json!({ "accountId": acc, "ids": [dup.id] })).await.unwrap();
    h.cek("kontak lain terhapus di server", masih["notFound"].as_array().map(|a| a.len() == 1).unwrap_or(false), &masih);

    println!("== Antrean offline");
    let temp = format!("local-{t}");
    let payload = json!({ "id": null, "tempId": temp, "name": format!("Antre {t}"), "emails": [{ "value": format!("antre.{t}@contoh.test") }] });
    {
        let mut st = db.lock().unwrap();
        ops::apply_local(&mut st, "contact_save", &payload).unwrap();
        st.push_op("contact_save", &payload).unwrap();
    }
    h.cek("sebelum kirim: kontak sementara ada di cache", db.lock().unwrap().contacts(None).unwrap().iter().any(|c| c.id == temp), "tidak ada");
    let ev_temp = format!("local-ev-{t}");
    let ev = json!({ "id": null, "tempId": ev_temp, "calendarId": calendar::default_calendar(&db).unwrap(), "title": format!("Antre acara {t}"),
        "start": "2026-12-18T10:00:00", "timeZone": "Asia/Jakarta", "duration": "PT30M", "allDay": false, "repeat": "none", "alertMinutes": 5 });
    {
        let mut st = db.lock().unwrap();
        ops::apply_local(&mut st, "event_save", &ev).unwrap();
        st.push_op("event_save", &ev).unwrap();
        // Aksi yang pasti ditolak: hapus kontak yang tidak ada.
        st.push_op("contact_delete", &json!({ "id": "tidak-ada-xyz" })).unwrap();
    }
    let f = ops::flush(&s, &db).await;
    h.cek("flush: satu penolakan dilaporkan", matches!(&f, Ok(p) if p.len() == 1), format!("{f:?}"));
    h.cek("antrean kosong setelah flush", db.lock().unwrap().ops().unwrap().is_empty(), "masih ada");
    let antre = cari(&db, &format!("antre.{t}@contoh.test"));
    h.cek("kontak antrean dapat id server, baris sementara hilang", antre.as_ref().map(|c| !c.id.starts_with("local-")).unwrap_or(false) && !db.lock().unwrap().contacts(None).unwrap().iter().any(|c| c.id == temp), format!("{antre:?}"));
    let evs = db.lock().unwrap().events().unwrap();
    let real = evs.iter().find(|e| e.title == format!("Antre acara {t}"));
    h.cek("acara antrean tersimpan di server dengan pengingat", real.map(|e| !e.id.starts_with("local-") && e.alerts.len() == 1).unwrap_or(false) && !evs.iter().any(|e| e.id == ev_temp), format!("{real:?}"));
    h.cek("penolakan menghapus contactState agar sync ulang penuh", db.lock().unwrap().meta("contactState").unwrap().is_none(), "masih ada");
    contacts::sync(&s, &db).await.expect("sync ulang");
    h.cek("sync ulang penuh tetap memuat kontak antrean", cari(&db, &format!("antre.{t}@contoh.test")).is_some(), "hilang");
    buang.extend(antre.map(|c| c.id));
    let ev_id = real.map(|e| e.id.clone());

    println!("== Bersih-bersih");
    for id in &buang {
        let _ = contacts::delete(&s, &db, &acc, id).await;
    }
    if let Some(id) = ev_id {
        let cacc = s.account_for("urn:ietf:params:jmap:calendars").unwrap_or(&s.account_id).to_string();
        let _ = calendar::delete(&s, &db, &cacc, &id, false).await;
    }
    contacts::sync(&s, &db).await.ok();
    let sisa = db.lock().unwrap().contacts(None).unwrap().into_iter().filter(|c| c.name.contains(&t.to_string())).count();
    h.cek("kontak uji terhapus", sisa == 0, sisa);

    println!("\n{} lulus, {} gagal", h.lulus, h.gagal.len());
    for g in &h.gagal { println!("  - {g}"); }
    if !h.gagal.is_empty() { std::process::exit(1); }
}
