//! Uji antrean offline ke Stalwart lokal: peringkasan, email yang dihapus di server, pesan konflik.
//! Jalankan: set -a; . ../dev/secrets.local; set +a; cargo run --example uji_antrean
use base64::{engine::general_purpose::STANDARD, Engine};
use lettra_lib::{jmap::Session, ops, store::Store, sync};
use serde_json::{json, Value};
use std::sync::Mutex;

async fn buat_email(s: &Session, mailbox: &str, subjek: &str) -> String {
    let r = s
        .call("Email/set", json!({ "create": { "x": {
            "mailboxIds": { mailbox: true },
            "from": [{ "email": "uji@lettra.test" }],
            "subject": subjek,
            "bodyValues": { "b": { "value": "isi uji antrean" } },
            "textBody": [{ "partId": "b", "type": "text/plain" }],
        }}}))
        .await
        .unwrap();
    r["created"]["x"]["id"].as_str().expect("email dibuat").to_string()
}

async fn folder_email(s: &Session, id: &str) -> Value {
    let r = s.call("Email/get", json!({ "ids": [id], "properties": ["mailboxIds", "keywords"] })).await.unwrap();
    r["list"][0].clone()
}

#[tokio::main]
async fn main() {
    let user = std::env::var("TEST_USER").expect("TEST_USER");
    let pass = std::env::var("TEST_PASSWORD").expect("TEST_PASSWORD");
    let server = url::Url::parse("http://127.0.0.1:8080").unwrap();
    let s = Session::connect(&server, format!("Basic {}", STANDARD.encode(format!("{user}:{pass}")))).await.expect("sesi");
    let db = Mutex::new(Store::memory().unwrap());
    let mut gagal = 0;
    let mut cek = |nama: &str, ok: bool, info: String| {
        println!("  {}  {nama}{}", if ok { "LULUS" } else { "GAGAL" }, if ok { String::new() } else { format!("  ({info})") });
        if !ok {
            gagal += 1;
        }
    };

    sync::run(&s, &db).await.unwrap();
    let (inbox, arsip) = {
        let st = db.lock().unwrap();
        (st.mailbox_by_role("inbox").unwrap().unwrap().id, st.mailbox_by_role("archive").unwrap().unwrap().id)
    };
    let a = buat_email(&s, &inbox, "Uji antrean A").await;
    let b = buat_email(&s, &inbox, "Uji antrean B").await;
    sync::run(&s, &db).await.unwrap();

    // "Offline": aksi masuk antrean dan cache, server belum tahu.
    {
        let mut st = db.lock().unwrap();
        for (kind, p) in [
            ("seen", json!({ "id": a, "value": true })),
            ("move", json!({ "id": a, "mailbox": arsip })),
            ("seen", json!({ "id": b, "value": true })),
            ("seen", json!({ "id": b, "value": false })),
            ("move", json!({ "id": b, "mailbox": arsip })),
            ("move", json!({ "id": b, "mailbox": inbox })),
            ("move", json!({ "id": b, "mailbox": arsip })),
        ] {
            ops::apply_local(&mut st, kind, &p).unwrap();
            st.push_op(kind, &p).unwrap();
        }
    }
    // Sementara itu klien lain menghapus email A.
    s.call("Email/set", json!({ "destroy": [a] })).await.unwrap();

    let problems = ops::flush(&s, &db).await.expect("flush");
    println!("  pesan: {problems:?}");
    cek("satu pesan untuk email yang sudah dihapus", problems.len() == 1 && problems[0].contains("Uji antrean A") && problems[0].contains("sudah dihapus"), format!("{problems:?}"));
    cek("antrean kosong setelah flush", db.lock().unwrap().ops().unwrap().is_empty(), "masih ada".into());
    let mb = folder_email(&s, &b).await;
    cek("email B berakhir di Arsip", mb["mailboxIds"].get(&arsip).is_some() && mb["mailboxIds"].get(&inbox).is_none(), mb.to_string());
    cek("email B belum dibaca (aksi terakhir)", mb["keywords"].get("$seen").is_none(), mb.to_string());

    let problems = ops::flush(&s, &db).await.expect("flush kedua");
    cek("flush kedua tanpa pesan (tidak berulang)", problems.is_empty(), format!("{problems:?}"));
    sync::run(&s, &db).await.unwrap();
    cek("email A hilang dari cache setelah sync", db.lock().unwrap().email(&a).unwrap().is_none(), "masih ada".into());

    s.call("Email/set", json!({ "destroy": [b] })).await.unwrap();
    println!("{}", if gagal == 0 { "SEMUA LULUS" } else { "ADA YANG GAGAL" });
    std::process::exit(if gagal == 0 { 0 } else { 1 });
}
