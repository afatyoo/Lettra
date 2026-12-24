use super::*;
use crate::store::Mailbox;

const LATER: &str = "2026-12-25T01:00:00Z";

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().to_utc()
}

fn now() -> DateTime<Utc> {
    at("2026-12-24T03:00:00Z")
}

fn mail(id: &str, thread: &str, day: u32) -> Email {
    Email { id: id.into(), thread_id: thread.into(), mailbox_ids: vec!["in".into()], received_at: format!("2026-12-{day:02}T02:00:00Z"), from_email: "budi@x.test".into(), subject: format!("Subjek {day}"), ..Default::default() }
}

fn store(list: &[Email]) -> Store {
    let mut st = Store::memory().unwrap();
    let folder = |id: &str, role: &str| Mailbox { id: id.into(), name: id.into(), role: Some(role.into()), unread: 5, total: 9, ..Default::default() };
    st.replace_mailboxes(&[folder("in", "inbox"), folder("ar", "archive")]).unwrap();
    st.upsert_emails(list).unwrap();
    st
}

fn snooze(st: &Store, ids: &[&str]) -> Vec<Before> {
    let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
    set(st, &ids, Some(LATER), now()).unwrap()
}

fn names(list: &[Email]) -> Vec<&str> {
    list.iter().map(|m| m.id.as_str()).collect()
}

fn shown(st: &Store) -> Vec<String> {
    inbox_list(st, "in", 500).unwrap().into_iter().map(|m| m.id).collect()
}

#[test]
fn ditunda_hilang_dari_kotak_masuk_dan_hitungan_tapi_tetap_di_cache() {
    let st = store(&[Email { unread: true, ..mail("a", "ta", 20) }, mail("b", "tb", 21)]);
    snooze(&st, &["a"]);
    assert_eq!(shown(&st), ["b"]);
    assert_eq!(names(&waiting(&st).unwrap()), ["a"]);
    assert_eq!(unread(&st).unwrap(), 4);
    assert_eq!(mailboxes(&st).unwrap().iter().find(|m| m.id == "in").unwrap().total, 8);
    assert_eq!(st.mailboxes().unwrap().iter().find(|m| m.id == "in").unwrap().unread, 5, "angka untuk sinkron tidak berubah");
    assert_eq!(st.recent(10).unwrap().len(), 2, "pencarian tetap menemukannya");
}

#[test]
fn seluruh_percakapan_di_kotak_masuk_ikut_dan_bisa_diurungkan() {
    let mut sent = mail("kirim", "t", 20);
    sent.mailbox_ids = vec!["ar".into()];
    let st = store(&[mail("a", "t", 19), sent, mail("b", "t", 21), mail("c", "lain", 22)]);
    let before = snooze(&st, &["b"]);
    assert_eq!(before.len(), 2);
    assert_eq!(shown(&st), ["c"]);
    restore(&st, &before).unwrap();
    assert_eq!(shown(&st), ["c", "b", "a"]);
    // Urungkan "kembalikan sekarang" memasang lagi waktu yang lama.
    snooze(&st, &["b"]);
    let before = set(&st, &["b".into()], None, now()).unwrap();
    assert_eq!(shown(&st).len(), 3);
    restore(&st, &before).unwrap();
    assert_eq!(visible(&st).unwrap(), [Snoozed { id: "a".into(), until: LATER.into(), returned: false }, Snoozed { id: "b".into(), until: LATER.into(), returned: false }]);
}

#[test]
fn waktu_dan_folder_diperiksa() {
    let mut other = mail("x", "tx", 20);
    other.mailbox_ids = vec!["ar".into()];
    let st = store(&[mail("a", "ta", 20), other]);
    let run = |id: &str, until: &str| set(&st, &[id.to_string()], Some(until), now()).map(|_| ());
    assert_eq!(run("a", "2026-12-24T02:59:00Z").unwrap_err(), "Pilih waktu yang belum lewat");
    assert_eq!(run("a", "besok").unwrap_err(), "Waktu tunda tidak valid");
    assert_eq!(run("x", LATER).unwrap_err(), "Hanya email di Kotak Masuk yang bisa ditunda");
    run("a", "2026-12-25T08:00:00+07:00").unwrap();
    assert_eq!(st.snooze_rows().unwrap()[0].until, LATER, "disimpan sebagai UTC");
}

#[test]
fn waktunya_tiba_kembali_belum_dibaca_sekali_saja() {
    let mut st = store(&[mail("a", "t", 1), mail("b", "t", 2), mail("c", "lain", 22)]);
    snooze(&st, &["a"]);
    assert!(wake(&mut st, at("2026-12-25T00:59:59Z"), true).unwrap().is_empty());
    // Aplikasi baru dibuka dua hari kemudian.
    let back = wake(&mut st, at("2026-12-27T00:00:00Z"), true).unwrap();
    assert_eq!(names(&back), ["b"], "satu kabar per percakapan");
    assert!(st.email("b").unwrap().unwrap().unread && !st.email("a").unwrap().unwrap().unread);
    let ops = st.ops().unwrap();
    assert_eq!((ops.len(), ops[0].kind.as_str(), &ops[0].payload["value"]), (1, "seen", &json!(false)));
    assert!(visible(&st).unwrap().iter().all(|s| s.returned));
    assert!(wake(&mut st, at("2026-12-27T00:01:00Z"), true).unwrap().is_empty());
    // Lebih tua dari batas tampilan pun tetap ikut.
    assert_eq!(names(&inbox_list(&st, "in", 1).unwrap()), ["c", "a", "b"]);
}

#[test]
fn balasan_baru_membawa_percakapan_kembali() {
    let mut st = store(&[mail("a", "t", 19), mail("b", "lain", 20)]);
    snooze(&st, &["a", "b"]);
    let reply = mail("r", "t", 24);
    st.upsert_emails(std::slice::from_ref(&reply)).unwrap();
    settle(&st, &[reply]).unwrap();
    assert_eq!(shown(&st), ["r", "a"]);
    assert_eq!(names(&waiting(&st).unwrap()), ["b"]);
    // Tanggal balasan dari pengirim yang jamnya salah: tetap dianggap baru.
    let late = mail("s", "lain", 3);
    st.upsert_emails(std::slice::from_ref(&late)).unwrap();
    settle(&st, &[late]).unwrap();
    assert!(waiting(&st).unwrap().is_empty());
}

#[test]
fn email_lama_percakapan_yang_baru_dimuat_ikut_menunggu() {
    let mut st = store(&[mail("a", "t", 19)]);
    snooze(&st, &["a"]);
    st.upsert_emails(&[mail("tua", "t", 2)]).unwrap();
    settle(&st, &[]).unwrap();
    assert!(shown(&st).is_empty());
}

#[test]
fn id_yang_berubah_tetap_ditunda() {
    let mut st = store(&[mail("1:7:INBOX", "t", 19)]);
    snooze(&st, &["1:7:INBOX"]);
    st.delete_emails(&["1:7:INBOX".into()]).unwrap();
    let again = mail("2:1:INBOX", "t", 19);
    st.upsert_emails(std::slice::from_ref(&again)).unwrap();
    // Setelah UIDVALIDITY berganti, sinkron menganggapnya email baru.
    settle(&st, &[again]).unwrap();
    assert!(shown(&st).is_empty());
    assert_eq!(st.snooze_rows().unwrap()[0].email_id, "2:1:INBOX");
}

#[test]
fn dipindah_atau_dihapus_di_tempat_lain_tidak_kembali() {
    let mut st = store(&[mail("a", "ta", 19), mail("b", "tb", 20)]);
    snooze(&st, &["a", "b"]);
    st.delete_emails(&["a".into()]).unwrap();
    let mut moved = mail("b", "tb", 20);
    moved.mailbox_ids = vec!["ar".into()];
    st.upsert_emails(&[moved]).unwrap();
    settle(&st, &[]).unwrap();
    assert!(waiting(&st).unwrap().is_empty() && visible(&st).unwrap().is_empty());
    let due = at("2026-12-26T00:00:00Z");
    assert!(wake(&mut st, due, false).unwrap().is_empty());
    assert_eq!(st.snooze_rows().unwrap().len(), 2, "selama sinkron belum dibuang");
    assert!(wake(&mut st, due, true).unwrap().is_empty());
    assert!(st.snooze_rows().unwrap().is_empty() && st.ops().unwrap().is_empty());
}

#[test]
fn dicek_tepat_saat_waktunya_habis() {
    let st = Store::memory().unwrap();
    let now = DateTime::parse_from_rfc3339("2026-12-24T01:00:00Z").unwrap().to_utc();
    let max = std::time::Duration::from_secs(30);
    assert_eq!(next_check(&st, now, max), max);
    let put = |id: &str, until: &str, returned| st.snooze_put(&Row { email_id: id.into(), print: id.into(), until: until.into(), returned }).unwrap();
    put("lewat", "2026-12-24T00:59:00Z", false);
    put("kembali", "2026-12-24T01:00:02Z", true);
    put("jauh", "2026-12-24T09:00:00Z", false);
    assert_eq!(next_check(&st, now, max), max, "yang sudah lewat atau kembali tidak membuat putaran tanpa jeda");
    put("dekat", "2026-12-24T01:00:07Z", false);
    assert_eq!(next_check(&st, now, max), std::time::Duration::from_millis(7050));
}
