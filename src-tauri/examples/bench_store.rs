//! Ukur query cache dengan banyak email. Jalankan: cargo run --release --example bench_store
use lettra_lib::store::{Email, Store};
use std::time::Instant;

fn main() {
    let n = 20_000;
    let mut st = Store::memory().unwrap();
    let list: Vec<Email> = (0..n)
        .map(|i| Email {
            id: format!("e{i}"),
            thread_id: format!("t{}", i / 3),
            from_name: format!("Orang {}", i % 500),
            from_email: format!("orang{}@contoh.test", i % 500),
            to: "saya@contoh.test".into(),
            subject: format!("Subjek nomor {i}"),
            preview: "Pratinjau isi email yang agak panjang untuk meniru data asli ".repeat(3),
            received_at: format!("2026-{:02}-{:02}T{:02}:00:00Z", 1 + i % 12, 1 + i % 28, i % 24),
            unread: i % 4 == 0,
            flagged: i % 50 == 0,
            mailbox_ids: vec![if i % 5 == 0 { "arsip".into() } else { "inbox".into() }],
            keywords: if i % 40 == 0 { vec!["$label-proyek".into()] } else { vec![] },
            ..Default::default()
        })
        .collect();
    let t = Instant::now();
    st.upsert_emails(&list).unwrap();
    println!("isi {n} email: {:?}", t.elapsed());
    let time = |name: &str, f: &mut dyn FnMut() -> usize| {
        let t = Instant::now();
        let mut k = 0;
        for _ in 0..5 { k = f(); }
        println!("{name:<28} {:>8.1} ms  ({k})", t.elapsed().as_secs_f64() * 1000.0 / 5.0);
    };
    time("emails_in inbox 500", &mut || st.emails_in("inbox", 500).unwrap().len());
    time("flagged 500", &mut || st.flagged(500).unwrap().len());
    time("emails_with_keyword", &mut || st.emails_with_keyword("proyek", 500).unwrap().len());
    time("emails_in_thread", &mut || st.emails_in_thread("t4000").unwrap().len());
    time("addresses", &mut || st.addresses().unwrap().len());
    time("count_in", &mut || st.count_in("inbox").unwrap());
}
