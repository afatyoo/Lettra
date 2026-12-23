use super::*;

fn store(pop3: bool) -> Store {
    let mut st = Store::memory().unwrap();
    let mb = |id: &str, role: &str| Mailbox { id: id.into(), name: format!("F-{id}"), role: Some(role.into()), ..Default::default() };
    st.replace_mailboxes(&if pop3 { vec![mb("in", "inbox")] } else { vec![mb("in", "inbox"), mb("junk", "junk"), mb("trash", "trash")] }).unwrap();
    st
}

fn mail(id: &str, from: &str, at: &str) -> Email {
    Email { id: id.into(), from_email: from.into(), from_name: "Budi".into(), to: "Saya <saya@x.test>".into(), subject: format!("Subjek {id}"), received_at: at.into(), unread: true, size: 5000, mailbox_ids: vec!["in".into()], ..Default::default() }
}

fn rule(conditions: Vec<Condition>, actions: Vec<Action>) -> Rule {
    Rule { id: format!("r{}", conditions.len()), name: "x".into(), enabled: true, match_all: true, conditions, actions, stop: false }
}

fn from(op: &str, v: &str) -> Condition {
    Condition::From { op: op.into(), value: v.into() }
}

const FUTURE: &str = "2099-01-01T00:00:00Z";

#[test]
fn syarat_dicocokkan() {
    let m = mail("1", "budi@x.test", FUTURE);
    assert!(condition(&from("is", "BUDI@x.test"), &m) && condition(&from("contains", "budi"), &m) && condition(&from("endsWith", "@x.test"), &m));
    assert!(!condition(&from("is", "x.test"), &m) && !condition(&from("startsWith", "x"), &m));
    assert!(condition(&Condition::To { op: "is".into(), value: "saya@x.test".into() }, &m));
    assert!(condition(&Condition::SizeOver { value: "4".into() }, &m) && !condition(&Condition::SizeOver { value: "5".into() }, &m));
    let mut r = rule(vec![from("is", "budi@x.test"), Condition::HasAttachment], vec![]);
    assert!(!matches(&r, &m));
    r.match_all = false;
    assert!(matches(&r, &m));
    r.enabled = false;
    assert!(!matches(&r, &m));
}

#[test]
fn email_diblokir_pindah_sekali_dan_email_lama_dibiarkan() {
    let mut st = store(false);
    st.upsert_emails(&[mail("lama", "budi@x.test", "2020-01-01T00:00:00Z")]).unwrap();
    save_local(&mut st, &[sieve::block_rule("budi@x.test", Some("F-junk"))], false).unwrap();
    st.upsert_emails(&[mail("baru", "budi@x.test", FUTURE), mail("lain", "ani@x.test", FUTURE)]).unwrap();
    assert!(run(&mut st, false).unwrap());
    let ops = st.ops().unwrap();
    assert_eq!(ops.len(), 1);
    assert_eq!((ops[0].kind.as_str(), &ops[0].payload["id"], &ops[0].payload["mailbox"]), ("move", &json!("baru"), &json!("junk")));
    // Dikembalikan pengguna ke Kotak Masuk dengan id baru: tidak dipindah lagi.
    let mut back = mail("baru", "budi@x.test", FUTURE);
    back.id = "kembali".into();
    st.upsert_emails(&[back]).unwrap();
    assert!(!run(&mut st, false).unwrap());
    assert_eq!(st.ops().unwrap().len(), 1);
}

#[test]
fn tanda_dulu_baru_pindah_dan_berhenti() {
    let mut st = store(false);
    let mut first = rule(vec![from("contains", "x.test")], vec![Action::Discard, Action::MarkRead, Action::Label { slug: "a".into() }]);
    first.stop = true;
    save_local(&mut st, &[first, rule(vec![from("contains", "x.test")], vec![Action::Flag])], false).unwrap();
    st.upsert_emails(&[mail("1", "budi@x.test", FUTURE)]).unwrap();
    assert!(run(&mut st, false).unwrap());
    let ops = st.ops().unwrap();
    assert_eq!(ops.iter().map(|o| o.kind.as_str()).collect::<Vec<_>>(), ["seen", "label", "move"]);
    assert_eq!(ops[2].payload["mailbox"], "trash", "dibuang berarti ke Sampah");
    assert!(!st.email("1").unwrap().unwrap().unread);
}

#[test]
fn pop3_memakai_penanda_bukan_tanggal() {
    let mut st = store(true);
    st.upsert_emails(&[mail("lama", "budi@x.test", FUTURE)]).unwrap();
    save_local(&mut st, &[sieve::block_rule("budi@x.test", None)], true).unwrap();
    st.upsert_emails(&[mail("baru", "budi@x.test", "1999-01-01T00:00:00Z")]).unwrap();
    assert!(run(&mut st, true).unwrap());
    assert!(st.email("baru").unwrap().is_none() && st.email("lama").unwrap().is_some());
    assert_eq!(st.ops().unwrap()[0].kind, "destroy");
    assert!(!run(&mut st, true).unwrap());
}

#[test]
fn jalur_folder_untuk_server() {
    let boxes = [Mailbox { id: "INBOX/Tagihan &- Pajak".into(), name: "Tagihan & Pajak".into(), ..Default::default() }];
    let r = [rule(vec![from("is", "a@b.test")], vec![Action::MoveTo { folder: "Tagihan & Pajak".into() }])];
    let s = sieve::generate_with(&r, &paths(&r, &boxes), None);
    assert!(s.contains("fileinto \"INBOX/Tagihan & Pajak\";"), "{s}");
    assert_eq!(sieve::parse_header(&s).as_deref(), Some(&r[..]));
}
