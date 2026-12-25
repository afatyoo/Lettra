//! Tes ujung ke ujung store, sync, aksi, dan kirim ke Stalwart lokal.
//! Pakai TEST_USER dan TEST_PASSWORD dari dev/secrets.local (Basic auth, khusus tes).
use base64::{Engine, engine::general_purpose::STANDARD};
use lettra_lib::{jmap::Session, ops, outbox, store::Store, sync};
use serde_json::json;
use std::sync::Mutex;

#[tokio::main]
async fn main() -> Result<(), String> {
    let user = std::env::var("TEST_USER").expect("TEST_USER");
    let pass = std::env::var("TEST_PASSWORD").expect("TEST_PASSWORD");
    let server = url::Url::parse("http://127.0.0.1:8080").unwrap();
    let auth = format!("Basic {}", STANDARD.encode(format!("{user}:{pass}")));
    let s = Session::connect(&server, auth).await?;
    let db = Mutex::new(Store::memory()?);

    sync::run(&s, &db).await?;
    let inbox = db.lock().unwrap().mailbox_by_role("inbox")?.ok_or("tanpa inbox")?.id;
    let before = db.lock().unwrap().emails_in(&inbox, 100)?;
    println!("sync awal: {} email di inbox", before.len());

    let first = before.first().ok_or("inbox kosong, jalankan dev/seed.py")?.clone();
    let body = sync::body(Some(&s), &db, &first.id).await?;
    println!("isi: {} byte html, {} lampiran", body.html.len(), body.attachments.len());

    for (kind, p) in [("flag", json!({"id": first.id, "value": true})), ("seen", json!({"id": first.id, "value": true}))] {
        let mut st = db.lock().unwrap();
        ops::apply_local(&mut st, kind, &p)?;
        st.push_op(kind, &p)?;
    }
    let subject = format!("Tes kirim {}", chrono::Utc::now().timestamp());
    let out = ops::Outgoing {
        to: user.clone(),
        subject: subject.clone(),
        html: "<p>Halo <b>dari Lettra</b></p>".into(),
        text: "Halo dari Lettra".into(),
        attachments: vec![ops::Upload { name: "catatan.txt".into(), mime: "text/plain".into(), data: STANDARD.encode("isi lampiran"), blob_id: None, cid: None }],
        message_id: format!("{}@lettra.test", chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()),
        ..Default::default()
    };
    db.lock().unwrap().push_op("send", &serde_json::to_value(&out).unwrap())?;
    let (done, stopped) = { let (s, db) = (&s, &db); outbox::run_due(db, |op| async move { ops::execute(s, db, &op).await }).await };
    println!("flush: sisa antrean {}, ditolak {}, terputus {stopped:?}", db.lock().unwrap().ops()?.len(), done.iter().filter(|o| o.error.is_some()).count());

    // Kirim ulang pesan yang sama tidak boleh menggandakan.
    db.lock().unwrap().push_op("send", &serde_json::to_value(&out).unwrap())?;
    { let (s, db) = (&s, &db); outbox::run_due(db, |op| async move { ops::execute(s, db, &op).await }).await };

    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let fresh = sync::run(&s, &db).await?;
    println!("sync perubahan: {} email baru", fresh.len());
    let found = {
        let q = s.call("Email/query", json!({ "filter": { "text": "Tes kirim" }, "limit": 100 })).await?;
        let ids: Vec<String> = q["ids"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect();
        sync::fetch_ids(&s, &db, &ids).await?
    };
    let same = found.iter().filter(|m| m.subject == subject).count();
    println!("cari: {same} salinan dengan subjek tes (harap 2: terkirim dan masuk)");
    let m = db.lock().unwrap().email(&first.id)?.unwrap();
    println!("tanda di server: flagged={} unread={}", m.flagged, m.unread);
    let received = db.lock().unwrap().emails_in(&inbox, 100)?.into_iter().find(|m| m.subject == subject).ok_or("tidak sampai di inbox")?;
    let b = sync::body(Some(&s), &db, &received.id).await?;
    let a = b.attachments.first().ok_or("lampiran hilang")?;
    let data = s.download(&a.blob_id, &a.name, &a.mime).await?;
    println!("lampiran diunduh: {}", String::from_utf8_lossy(&data));
    println!("push: {}", if s.events().await.is_ok() { "tersambung" } else { "gagal" });
    Ok(())
}
