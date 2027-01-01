use super::*;
use crate::store::Email;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

fn folder(id: &str, path: &str, role: Option<&str>) -> Folder {
    let name = path.rsplit('/').next().unwrap_or(path).to_string();
    Folder { mailbox: Mailbox { id: id.into(), name, path: path.into(), role: role.map(str::to_string), ..Default::default() }, selectable: true }
}

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

// ---------- pilihan folder ----------

#[test]
fn folder_berisi_item_kita_didahulukan_lalu_yang_kosong() {
    let f = |list: &[(&str, State)]| choose(&list.iter().map(|(i, s)| (i.to_string(), *s)).collect::<Vec<_>>());
    assert_eq!(f(&[]), None);
    assert_eq!(f(&[("a", State::Empty)]).as_deref(), Some("a"));
    assert_eq!(f(&[("a", State::Foreign)]), None);
    assert_eq!(f(&[("a", State::Foreign), ("b", State::Empty)]).as_deref(), Some("b"));
    assert_eq!(f(&[("a", State::Empty), ("b", State::Ours)]).as_deref(), Some("b"));
}

#[test]
fn satu_email_biasa_membuat_folder_bukan_milik_kita() {
    assert_eq!(state_of(Kind::Tasks, &[]), State::Empty);
    assert_eq!(state_of(Kind::Tasks, &ids(&["task", " Task "])), State::Ours);
    assert_eq!(state_of(Kind::Tasks, &ids(&["task", ""])), State::Foreign);
    assert_eq!(state_of(Kind::Notes, &ids(&["com.apple.mail-note"])), State::Ours);
    assert_eq!(state_of(Kind::Notes, &ids(&["task"])), State::Foreign);
}

#[test]
fn nama_hanya_dicocokkan_di_tingkat_teratas() {
    let list = [folder("in", "INBOX", Some("inbox")), folder("t", "tasks", None), folder("x", "Proyek/Tasks", None), folder("y", "INBOX/Tasks", None)];
    assert!(!inbox_prefixed(&list));
    let got: Vec<_> = named(&list, "Tasks", false).iter().map(|f| f.mailbox.id.clone()).collect();
    assert_eq!(got, ["t"]);
}

#[test]
fn server_yang_menaruh_semua_folder_di_bawah_inbox() {
    let list = [folder("INBOX", "INBOX", Some("inbox")), folder("INBOX.Sent", "INBOX/Sent", Some("sent")), folder("INBOX.Notes", "INBOX/Notes", None)];
    assert!(inbox_prefixed(&list));
    assert_eq!(named(&list, "Notes", true)[0].mailbox.id, "INBOX.Notes");
    assert!(!inbox_prefixed(&list[..1]), "hanya INBOX: belum bisa dipastikan");
}

#[test]
fn folder_yang_hilang_atau_dibuang_ke_sampah_tidak_dipakai_lagi() {
    let mut list = vec![folder("s", "Deleted Items", Some("trash")), folder("a", "Lettra Tasks", None), folder("b", "Deleted Items/Lettra Notes", None)];
    assert!(alive(&list, "a"));
    assert!(!alive(&list, "b"));
    assert!(!alive(&list, "c"));
    list[1].selectable = false;
    assert!(!alive(&list, "a"));
}

#[test]
fn header_tanpa_beda_huruf_dan_baris_lipatan() {
    let raw = b"Subject: x\r\nx-lettra-uid: satu\r\n dua\r\nX-Lettra-Type:task\r\n\r\nX-Lain: isi\r\n";
    assert_eq!(header(raw, "X-Lettra-Uid").as_deref(), Some("satu dua"));
    assert_eq!(header(raw, "X-Lettra-Type").as_deref(), Some("task"));
    assert_eq!(header(raw, "X-Lain"), None, "badan pesan tidak dibaca");
}

// ---------- menyembunyikan ----------

fn email(id: &str, boxes: &[&str]) -> Email {
    Email {
        id: id.into(),
        thread_id: "t".into(),
        from_email: format!("{id}@x.test"),
        received_at: "2026-12-01T00:00:00Z".into(),
        flagged: true,
        unread: true,
        mailbox_ids: ids(boxes),
        keywords: ids(&["$label-kerja"]),
        ..Default::default()
    }
}

fn filled() -> Store {
    let mut s = Store::memory().unwrap();
    let mb = |id: &str| Mailbox { id: id.into(), name: id.into(), unread: 1, total: 1, ..Default::default() };
    s.replace_mailboxes(&[mb("in"), mb("Tasks")]).unwrap();
    s.upsert_emails(&[email("a", &["in"]), email("b", &["Tasks"]), email("c", &["in", "Tasks"])]).unwrap();
    s.set_body("b", &Default::default()).unwrap();
    s
}

fn seen_ids(s: &Store) -> Vec<Vec<String>> {
    let sorted = |l: Vec<Email>| {
        let mut v: Vec<String> = l.into_iter().map(|m| m.id).collect();
        v.sort();
        v
    };
    vec![
        sorted(s.flagged(10).unwrap()),
        sorted(s.emails_with_keyword("kerja", 10).unwrap()),
        sorted(s.emails_in_thread("t").unwrap()),
        sorted(s.recent(10).unwrap()),
        sorted(s.by_ids(&ids(&["a", "b", "c"])).unwrap()),
    ]
}

#[test]
fn tanpa_folder_yang_diingat_semua_tetap_tampil() {
    let s = filled();
    assert!(hidden(&s).is_empty());
    assert_eq!(s.mailboxes().unwrap().len(), 2);
    assert_eq!(s.emails_in("Tasks", 10).unwrap().len(), 2);
    assert_eq!(s.email("c").unwrap().unwrap().mailbox_ids, ["in", "Tasks"]);
    assert!(seen_ids(&s).iter().all(|l| l == &["a", "b", "c"]));
    let f = json!({ "text": "x" });
    assert_eq!(exclude(f.clone(), &hidden(&s)), f);
}

#[test]
fn folder_yang_diingat_hilang_dari_semua_daftar_email() {
    let mut s = filled();
    s.set_meta("imap.sig.Tasks", "1").unwrap();
    s.set_meta("imap.sig.in", "1").unwrap();
    remember(&mut s, Kind::Tasks, "Tasks").unwrap();
    assert_eq!(hidden(&s), ["Tasks"]);
    assert_eq!(s.mailboxes().unwrap().iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["in"]);
    assert!(s.emails_in("Tasks", 10).unwrap().is_empty());
    assert!(s.body("b").unwrap().is_none());
    assert!(seen_ids(&s).iter().all(|l| l == &["a", "c"]), "email yang juga ada di Kotak Masuk tetap tampil");
    assert_eq!(s.email("c").unwrap().unwrap().mailbox_ids, ["in"]);
    assert!(!s.addresses().unwrap().contains(&"b@x.test".to_string()));
    assert_eq!(s.meta("imap.sig.Tasks").unwrap(), None);
    assert!(s.meta("imap.sig.in").unwrap().is_some());

    // Sync berikutnya membawa pesan lagi, dan satu email dipindah ke folder tersembunyi.
    s.upsert_emails(&[email("d", &["Tasks"]), email("a", &["Tasks"])]).unwrap();
    assert!(seen_ids(&s).iter().all(|l| l == &["c"]));
}

#[test]
fn pencarian_server_melewati_folder_tersembunyi() {
    let f = exclude(json!({ "text": "x" }), &ids(&["T", "N"]));
    assert_eq!(f, json!({ "operator": "AND", "conditions": [{ "text": "x" }, { "inMailboxOtherThan": ["T", "N"] }] }));
}

#[test]
fn notifikasi_melewati_folder_tersembunyi() {
    let fresh = [json!({ "id": "a", "unread": true, "mailboxIds": ["in"] }), json!({ "id": "b", "unread": true, "mailboxIds": ["Tasks"] })];
    assert_eq!(crate::desktop::notify_filter(&fresh, false, "in", &["Tasks"]), ["a"]);
}

// ---------- HTTP tiruan untuk JMAP dan EWS ----------

pub(crate) type Log = Arc<Mutex<Vec<String>>>;

pub(crate) async fn http(reply: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static) -> (String, Log) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let log: Log = Default::default();
    let (log2, reply) = (log.clone(), Arc::new(reply));
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let (log, reply) = (log2.clone(), reply.clone());
            tokio::spawn(async move {
                let mut s = BufReader::new(s);
                let (mut first, mut len) = (String::new(), 0usize);
                s.read_line(&mut first).await.unwrap();
                loop {
                    let mut h = String::new();
                    s.read_line(&mut h).await.unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; len];
                s.read_exact(&mut body).await.unwrap();
                let body = String::from_utf8_lossy(&body).to_string();
                let mut path = first.split(' ').nth(1).unwrap_or("").to_string();
                if first.starts_with("DELETE") {
                    path = format!("DELETE {path}");
                }
                log.lock().unwrap().push(format!("{path} {body}"));
                let (code, out) = reply(&path, &body);
                let head = format!("HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", out.len());
                let _ = s.write_all(format!("{head}{out}").as_bytes()).await;
            });
        }
    });
    (base, log)
}

/// Server JMAP tiruan; `method` menjawab satu panggilan.
pub(crate) async fn jmap(method: impl Fn(&str, &Value) -> Value + Send + Sync + 'static) -> (Session, Log) {
    let (base, log) = http(move |path, body| {
        if path == "/.well-known/jmap" {
            let s = json!({
                "apiUrl": "https://x.test/api", "uploadUrl": "https://x.test/up/{accountId}", "downloadUrl": "https://x.test/down/{blobId}", "eventSourceUrl": "https://x.test/ev",
                "primaryAccounts": { crate::jmap::MAIL: "acc" }, "capabilities": {},
            });
            return (200, s.to_string());
        }
        if let Some(blob) = path.strip_prefix("/down/") {
            return if blob == "hilang" { (404, String::new()) } else { (200, format!("isi {blob}")) };
        }
        if path.starts_with("/up/") {
            return (200, json!({ "blobId": "B1" }).to_string());
        }
        let v: Value = serde_json::from_str(body).unwrap();
        let call = &v["methodCalls"][0];
        let name = call[0].as_str().unwrap();
        (200, json!({ "methodResponses": [[name, method(name, &call[1]), "0"]] }).to_string())
    })
    .await;
    (Session::connect(&url::Url::parse(&base).unwrap(), "Bearer x".into()).await.unwrap(), log)
}

/// Email/query dengan halaman paling banyak 40, walau klien meminta lebih.
fn paged(args: &Value, total: usize, with_total: bool) -> Value {
    let from = args["position"].as_u64().unwrap() as usize;
    let page: Vec<String> = (from..total.min(from + 40)).map(|i| format!("e{i}")).collect();
    let mut r = json!({ "ids": page });
    if with_total {
        r["total"] = json!(total);
    }
    r
}

#[tokio::test]
async fn jmap_daftar_lengkap_walau_halaman_server_lebih_kecil() {
    for with_total in [true, false] {
        let (s, _) = jmap(move |_, a| paged(a, 95, with_total)).await;
        let got = jmap_list(&s, "T", usize::MAX).await.unwrap();
        assert_eq!(got.len(), 95);
        assert_eq!(got[94], "e94");
    }
}

#[tokio::test]
async fn jmap_memeriksa_header_dan_membatasi_jumlah() {
    let state = |total: usize, foreign: bool| async move {
        let (s, log) = jmap(move |name, a| {
            if name == "Email/query" {
                return paged(a, total, true);
            }
            let list: Vec<Value> = strings(&a["ids"]).iter().map(|id| json!({ "id": id, "header:X-Lettra-Type:asText": if foreign && id == "e3" { Value::Null } else { json!("task") } })).collect();
            json!({ "list": list })
        })
        .await;
        let st = jmap_state(&s, Kind::Tasks, "T").await.unwrap();
        let gets = log.lock().unwrap().iter().filter(|l| l.contains("Email/get")).count();
        (st, gets)
    };
    assert_eq!(state(0, false).await, (State::Empty, 0));
    assert_eq!(state(5, false).await, (State::Ours, 1));
    assert_eq!(state(150, true).await, (State::Foreign, 1));
    assert_eq!(state(2001, false).await, (State::Foreign, 0));
}

#[tokio::test]
async fn jmap_unggah_memberi_id_dan_tanda_dibaca() {
    let (s, log) = jmap(|_, _| json!({ "created": { "e": { "id": "baru" } } })).await;
    assert_eq!(jmap_upload(&s, "T", b"Subject: x\r\n\r\n").await.unwrap(), "baru");
    let log = log.lock().unwrap().join("\n");
    assert!(log.contains("/up/acc Subject: x"), "{log}");
    assert!(log.contains(r#""mailboxIds":{"T":true}"#) && log.contains(r#""$seen":true"#) && log.contains(r#""blobId":"B1""#), "{log}");
}

#[test]
fn jmap_hasil_unggah() {
    assert_eq!(import_id(&json!({ "notCreated": { "e": { "type": "alreadyExists", "existingId": "lama" } } })).unwrap(), "lama");
    assert_eq!(import_id(&json!({ "notCreated": { "e": { "type": "overQuota", "description": "penuh" } } })).unwrap_err(), Error::Rejected("overQuota penuh".into()));
    assert!(import_id(&json!({})).is_err());
}

#[tokio::test]
async fn jmap_ambil_isi_melewati_yang_hilang() {
    let (s, _) = jmap(|_, _| json!({ "list": [{ "id": "a", "blobId": "x" }, { "id": "b", "blobId": "hilang" }], "notFound": ["c"] })).await;
    let got = jmap_fetch(&s, &ids(&["a", "b", "c"])).await.unwrap();
    assert_eq!(got, vec![("a".to_string(), b"isi x".to_vec())]);
}

#[test]
fn jmap_hapus_hanya_bila_tidak_ada_di_folder_lain() {
    let list = json!([
        { "id": "a", "mailboxIds": { "T": true } },
        { "id": "b", "mailboxIds": { "T": true, "in": true } },
        { "id": "c", "mailboxIds": { "in": true } },
    ]);
    assert_eq!(delete_args(&list, "T").unwrap(), json!({ "destroy": ["a"], "update": { "b": { "mailboxIds/T": null } } }));
    assert_eq!(delete_args(&json!([{ "id": "c", "mailboxIds": { "in": true } }]), "T"), None);
    assert_eq!(delete_args(&json!([]), "T"), None);
}

#[tokio::test]
async fn jmap_hapus_melaporkan_penolakan() {
    let run = |kind: &'static str| async move {
        let (s, _) = jmap(move |name, _| match name {
            "Email/get" => json!({ "list": [{ "id": "a", "mailboxIds": { "T": true } }] }),
            _ => json!({ "notDestroyed": { "a": { "type": kind } } }),
        })
        .await;
        jmap_delete(&s, "T", &ids(&["a"])).await
    };
    assert!(run("notFound").await.is_ok());
    assert_eq!(run("forbidden").await, Err(Error::Rejected("forbidden".into())));
}

// ---------- EWS ----------

pub(crate) async fn exchange(reply: impl Fn(&str) -> String + Send + Sync + 'static) -> (Ews, Log) {
    let (base, log) = http(move |_, body| (200, reply(body))).await;
    let server = crate::mailconf::ServerConf { host: "127.0.0.1".into(), port: 1, security: crate::mailconf::Security::None, username: "u".into(), pinned_cert: None };
    let conf = crate::mailconf::MailConf { protocol: crate::mailconf::Protocol::Ews, incoming: server.clone(), smtp: server, pop_delete: false, ews_url: Some(base) };
    (Ews::new(&conf, "p").unwrap(), log)
}

fn find_reply(body: &str, total: usize) -> String {
    let from: usize = body.split("Offset=\"").nth(1).unwrap().split('"').next().unwrap().parse().unwrap();
    let to = total.min(from + PAGE);
    let items: String = (from..to).map(|i| format!(r#"<t:Message><t:ItemId Id="i{i}" ChangeKey="c"/></t:Message>"#)).collect();
    format!(r#"<e><m:FindItemResponseMessage ResponseClass="Success"><m:RootFolder IndexedPagingOffset="{to}" IncludesLastItemInRange="{}"><t:Items>{items}</t:Items></m:RootFolder></m:FindItemResponseMessage></e>"#, to == total)
}

fn get_reply(body: &str, header: &str) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let msgs: String = body
        .split("ItemId Id=\"")
        .skip(1)
        .map(|p| p.split('"').next().unwrap())
        .map(|id| match id {
            "hilang" => r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>x</m:MessageText><m:ResponseCode>ErrorItemNotFound</m:ResponseCode></m:GetItemResponseMessage>"#.to_string(),
            "rusak" => r#"<m:GetItemResponseMessage ResponseClass="Error"><m:MessageText>Akses ditolak</m:MessageText><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:GetItemResponseMessage>"#.to_string(),
            _ => format!(
                r#"<m:GetItemResponseMessage ResponseClass="Success"><m:Items><t:Message><t:MimeContent>{}</t:MimeContent><t:ItemId Id="{id}"/></t:Message></m:Items></m:GetItemResponseMessage>"#,
                STANDARD.encode(format!("{header}\r\nX-Id: {id}\r\n\r\nisi"))
            ),
        })
        .collect();
    format!("<e>{msgs}</e>")
}

#[tokio::test]
async fn ews_daftar_berhalaman() {
    let (e, log) = exchange(|b| find_reply(b, 230)).await;
    let got = ews_list(&e, "F&1", usize::MAX).await.unwrap();
    assert_eq!((got.len(), got[229].as_str()), (230, "i229"));
    let log = log.lock().unwrap().clone();
    assert_eq!(log.len(), 3);
    assert!(log[0].contains(r#"<t:FolderId Id="F&amp;1"/>"#));
    let (e, _) = exchange(|b| find_reply(b, 0)).await;
    assert!(ews_list(&e, "F", usize::MAX).await.unwrap().is_empty());
}

#[tokio::test]
async fn ews_ambil_isi_per_kelompok_dan_melewati_yang_hilang() {
    let (e, log) = exchange(|b| get_reply(b, "X-Lettra-Type: task")).await;
    let mut want: Vec<String> = (0..12).map(|i| format!("i{i}")).collect();
    want[4] = "hilang".into();
    let got = ews_fetch(&e, &want).await.unwrap();
    assert_eq!(got.len(), 11);
    assert!(got.iter().all(|(id, raw)| header(raw, "X-Id").as_deref() == Some(id)));
    assert_eq!(log.lock().unwrap().len(), 2);
    assert_eq!(ews_fetch(&e, &ids(&["rusak"])).await.unwrap_err(), Error::Rejected("Exchange menolak: Akses ditolak".into()));
}

#[tokio::test]
async fn ews_keadaan_folder() {
    let state = |total: usize, header: &'static str| async move {
        let (e, _) = exchange(move |b| if b.contains("FindItem") { find_reply(b, total) } else { get_reply(b, header) }).await;
        ews_state(&e, Kind::Notes, "F").await.unwrap()
    };
    assert_eq!(state(0, "").await, State::Empty);
    assert_eq!(state(15, "X-Uniform-Type-Identifier: com.apple.mail-note").await, State::Ours);
    assert_eq!(state(15, "X-Lain: 1").await, State::Foreign);
    assert_eq!(state(2001, "X-Uniform-Type-Identifier: com.apple.mail-note").await, State::Foreign);
}

#[tokio::test]
async fn ews_unggah_bukan_draft_dan_memberi_id() {
    let (e, log) = exchange(|_| r#"<e><m:CreateItemResponseMessage ResponseClass="Success"><m:Items><t:Message><t:ItemId Id="baru"/></t:Message></m:Items></m:CreateItemResponseMessage></e>"#.into()).await;
    assert_eq!(crate::ews::import_one(&e, "F", b"abc").await.unwrap(), "baru");
    let log = log.lock().unwrap().join("");
    assert!(log.contains(r#"MessageDisposition="SaveOnly""#) && log.contains(">YWJj</t:MimeContent>") && log.contains("<t:Value>1</t:Value>"), "{log}");
}

// ---------- IMAP tiruan ----------

struct Msg {
    uid: u32,
    raw: String,
    deleted: bool,
}

struct Server {
    uv: u32,
    uidplus: bool,
    /// Server yang tidak menemukan header buatan sendiri.
    blind: bool,
    msgs: Vec<Msg>,
    log: Vec<String>,
}

fn in_set(set: &str, uid: u32) -> bool {
    set.split(',').any(|p| match p.split_once(':') {
        Some((a, b)) => a.parse::<u32>().unwrap() <= uid && uid <= b.parse::<u32>().unwrap(),
        None => p.parse::<u32>() == Ok(uid),
    })
}

impl Server {
    fn expunge(&mut self, set: Option<&str>) -> String {
        let (mut out, mut i) = (String::new(), 0);
        while i < self.msgs.len() {
            if self.msgs[i].deleted && set.is_none_or(|s| in_set(s, self.msgs[i].uid)) {
                self.msgs.remove(i);
                out += &format!("* {} EXPUNGE\r\n", i + 1);
            } else {
                i += 1;
            }
        }
        out
    }

    fn reply(&mut self, cmd: &str) -> String {
        let words: Vec<&str> = cmd.split(' ').collect();
        let search = |hit: &dyn Fn(&Msg) -> bool| {
            let uids: String = self.msgs.iter().filter(|m| hit(m)).map(|m| format!(" {}", m.uid)).collect();
            format!("* SEARCH{uids}\r\n")
        };
        match words[0] {
            "CAPABILITY" => format!("* CAPABILITY IMAP4rev1{}\r\n", if self.uidplus { " UIDPLUS" } else { "" }),
            "SELECT" | "EXAMINE" => format!("* {} EXISTS\r\n* OK [UIDVALIDITY {}] x\r\n", self.msgs.len(), self.uv),
            "EXPUNGE" => self.expunge(None),
            "UID" => match words[1] {
                "EXPUNGE" => self.expunge(Some(words[2])),
                "SEARCH" => match words[2] {
                    "ALL" => search(&|_| true),
                    "UNDELETED" => search(&|m| !m.deleted),
                    "DELETED" => search(&|m| m.deleted),
                    _ => search(&|m| !self.blind && header(m.raw.as_bytes(), words[3]).is_some_and(|v| v.contains(words[4].trim_matches('"')))),
                },
                "STORE" => {
                    assert_eq!(&words[3..], ["+FLAGS.SILENT", "(\\Deleted)"]);
                    self.msgs.iter_mut().filter(|m| in_set(words[2], m.uid)).for_each(|m| m.deleted = true);
                    String::new()
                }
                "FETCH" => {
                    let full = cmd.contains("BODY.PEEK[]");
                    let mut out = String::new();
                    for (i, m) in self.msgs.iter().enumerate().filter(|(_, m)| in_set(words[2], m.uid)) {
                        let (sec, data) = if full { ("BODY[]".to_string(), m.raw.as_str()) } else {
                            let fields = cmd.split("HEADER.FIELDS (").nth(1).unwrap().split(')').next().unwrap();
                            (format!("BODY[HEADER.FIELDS ({fields})]"), &m.raw[..m.raw.find("\r\n\r\n").unwrap() + 4])
                        };
                        out += &format!("* {} FETCH (UID {} {sec} {{{}}}\r\n{data})\r\n", i + 1, m.uid, data.len());
                    }
                    out
                }
                other => panic!("UID {other}"),
            },
            "LOGIN" => String::new(),
            other => panic!("{other}"),
        }
    }
}

async fn imap(uv: u32, uidplus: bool, msgs: &[(u32, &str, bool)]) -> (ImapSession, Arc<Mutex<Server>>) {
    let srv = Arc::new(Mutex::new(Server {
        uv,
        uidplus,
        blind: false,
        msgs: msgs.iter().map(|(uid, head, deleted)| Msg { uid: *uid, raw: format!("{head}\r\n\r\nisi {uid}"), deleted: *deleted }).collect(),
        log: Vec::new(),
    }));
    let (near, far) = tokio::io::duplex(1 << 16);
    let srv2 = srv.clone();
    tokio::spawn(async move {
        let mut s = BufReader::new(far);
        s.write_all(b"* OK siap\r\n").await.unwrap();
        let mut line = String::new();
        while s.read_line(&mut line).await.unwrap_or(0) > 0 {
            let (tag, cmd) = line.trim_end().split_once(' ').map(|(t, c)| (t.to_string(), c.to_string())).unwrap();
            let mut out = String::new();
            if cmd.starts_with("APPEND") {
                let len: usize = cmd.rsplit('{').next().unwrap().trim_end_matches('}').parse().unwrap();
                s.write_all(b"+ lanjut\r\n").await.unwrap();
                let mut raw = vec![0; len + 2];
                s.read_exact(&mut raw).await.unwrap();
                raw.truncate(len);
                let mut v = srv2.lock().unwrap();
                let uid = v.msgs.iter().map(|m| m.uid).max().unwrap_or(0) + 1;
                v.msgs.push(Msg { uid, raw: String::from_utf8(raw).unwrap(), deleted: false });
            } else {
                out = srv2.lock().unwrap().reply(&cmd);
            }
            srv2.lock().unwrap().log.push(cmd);
            s.write_all(format!("{out}{tag} OK selesai\r\n").as_bytes()).await.unwrap();
            line.clear();
        }
    });
    let mut c = async_imap::Client::new(crate::mailconf::Guard::new(Box::new(near) as Box<dyn crate::mailconf::Io>));
    c.read_response().await.unwrap();
    (c.login("u", "p").await.map_err(|(e, _)| e).unwrap(), srv)
}

fn uids(srv: &Arc<Mutex<Server>>) -> Vec<(u32, bool)> {
    srv.lock().unwrap().msgs.iter().map(|m| (m.uid, m.deleted)).collect()
}

const TASK: &str = "X-Lettra-Type: task";

#[test]
fn id_imap_bolak_balik_dan_uidvalidity_lain_ditolak() {
    assert_eq!(parse_imap_id(&imap_id(7, 42)), Some((7, 42)));
    for bad in ["7", "7:", ":4", "7:0", "7:x", "i7.4.INBOX", "7:4:1", "-1:4"] {
        assert_eq!(parse_imap_id(bad), None, "{bad}");
    }
    assert_eq!(uids_for(&ids(&["7:1", "7:2"]), Some(7)).unwrap(), [1, 2]);
    assert!(uids_for(&ids(&["7:1", "8:2"]), Some(7)).is_err());
    assert!(uids_for(&ids(&["7:1"]), None).is_err());
}

#[tokio::test]
async fn imap_daftar_dan_isi() {
    let (mut s, _) = imap(7, true, &[(3, TASK, false), (5, TASK, true), (9, TASK, false)]).await;
    assert_eq!(imap_list(&mut s, "Tasks").await.unwrap(), ["7:3", "7:9"]);
    let got = imap_fetch(&mut s, "Tasks", &ids(&["7:9", "7:4", "7:3"])).await.unwrap();
    let mut got: Vec<_> = got.into_iter().map(|(id, raw)| (id, String::from_utf8(raw).unwrap())).collect();
    got.sort();
    assert_eq!(got, [("7:3".to_string(), format!("{TASK}\r\n\r\nisi 3")), ("7:9".to_string(), format!("{TASK}\r\n\r\nisi 9"))]);
    assert!(imap_fetch(&mut s, "Tasks", &ids(&["8:9"])).await.is_err());
    let (mut s, _) = imap(7, true, &[]).await;
    assert!(imap_list(&mut s, "Tasks").await.unwrap().is_empty());
}

#[tokio::test]
async fn imap_keadaan_folder() {
    let (mut s, _) = imap(1, true, &[]).await;
    assert_eq!(imap_state(&mut s, Kind::Tasks, "Tasks").await.unwrap(), State::Empty);
    let (mut s, _) = imap(1, true, &[(1, TASK, false), (2, TASK, false)]).await;
    assert_eq!(imap_state(&mut s, Kind::Tasks, "Tasks").await.unwrap(), State::Ours);
    assert_eq!(imap_state(&mut s, Kind::Notes, "Tasks").await.unwrap(), State::Foreign);
    let (mut s, _) = imap(1, true, &[(1, TASK, false), (2, "Subject: biasa", false)]).await;
    assert_eq!(imap_state(&mut s, Kind::Tasks, "Tasks").await.unwrap(), State::Foreign);
    let many: Vec<_> = (1..=2001).map(|u| (u, TASK, false)).collect();
    let (mut s, srv) = imap(1, true, &many).await;
    assert_eq!(imap_state(&mut s, Kind::Tasks, "Tasks").await.unwrap(), State::Foreign);
    assert!(!srv.lock().unwrap().log.iter().any(|l| l.contains("FETCH")));
}

#[tokio::test]
async fn imap_unggah_menemukan_uid_tertinggi_yang_persis_sama() {
    for blind in [false, true] {
        // UID 8 memuat uid yang sama sebagai potongan teks: bukan pesan kita.
        let (mut s, srv) = imap(7, true, &[(4, "X-Lettra-Uid: abc", false), (8, "X-Lettra-Uid: abc-2", false)]).await;
        srv.lock().unwrap().blind = blind;
        let id = imap_upload(&mut s, "Lettra Tasks", b"X-Lettra-Uid: abc\r\n\r\nbaru", Kind::Tasks, "abc").await.unwrap();
        assert_eq!(id, "7:9");
        assert!(srv.lock().unwrap().log.iter().any(|l| l.starts_with("APPEND \"Lettra Tasks\" (\\Seen)")));
    }
    let (mut s, _) = imap(7, true, &[]).await;
    let id = imap_upload(&mut s, "Notes", b"X-Universally-Unique-Identifier: N1\r\n\r\n", Kind::Notes, "N1").await.unwrap();
    assert_eq!(id, "7:1");
    assert!(imap_upload(&mut s, "Notes", b"Subject: x\r\n\r\n", Kind::Notes, "N2").await.is_err());
}

#[tokio::test]
async fn imap_hapus_hanya_uid_yang_diminta() {
    let (mut s, srv) = imap(7, true, &[(1, TASK, false), (2, TASK, true), (3, TASK, false)]).await;
    imap_delete(&mut s, "Tasks", &ids(&["7:1"])).await.unwrap();
    assert_eq!(uids(&srv), [(2, true), (3, false)]);
}

#[tokio::test]
async fn imap_uidvalidity_berubah_tidak_menghapus_apa_pun() {
    let (mut s, srv) = imap(8, true, &[(1, TASK, false), (2, TASK, false)]).await;
    let e = imap_delete(&mut s, "Tasks", &ids(&["8:1", "7:2"])).await.unwrap_err();
    assert!(matches!(e, Error::Rejected(_)));
    assert_eq!(uids(&srv), [(1, false), (2, false)]);
    assert!(!srv.lock().unwrap().log.iter().any(|l| l.contains("STORE") || l.contains("EXPUNGE")));
}

#[tokio::test]
async fn imap_tanpa_uidplus_expunge_hanya_bila_aman() {
    let (mut s, srv) = imap(7, false, &[(1, TASK, false), (2, TASK, false)]).await;
    imap_delete(&mut s, "Tasks", &ids(&["7:1"])).await.unwrap();
    assert_eq!(uids(&srv), [(2, false)]);

    // UID 2 ditandai klien lain: dibiarkan, dan pesan kita cukup bertanda.
    let (mut s, srv) = imap(7, false, &[(1, TASK, false), (2, TASK, true)]).await;
    imap_delete(&mut s, "Tasks", &ids(&["7:1"])).await.unwrap();
    assert_eq!(uids(&srv), [(1, true), (2, true)]);
    assert!(imap_list(&mut s, "Tasks").await.unwrap().is_empty());
}

// ---------- server sungguhan ----------

/// Satu putaran di akun uji, dalam folder sementara yang dihapus lagi di akhir.
/// LETTRA_LIVE_HOST=host LETTRA_LIVE_USER=.. LETTRA_LIVE_PASS=.. cargo test live_pim_folder_imap -- --ignored --nocapture
#[tokio::test]
#[ignore = "butuh server sungguhan"]
async fn live_pim_folder_imap() {
    let var = |k: &str| std::env::var(k).unwrap();
    let conf = crate::mailconf::ServerConf { host: var("LETTRA_LIVE_HOST"), port: 993, security: crate::mailconf::Security::Tls, username: var("LETTRA_LIVE_USER"), pinned_cert: None };
    let mut s = crate::mailconf::imap_connect(&conf, &var("LETTRA_LIVE_PASS")).await.unwrap();
    let dir = crate::imap::create_child(&mut s, None, &format!("Lettra Uji {}", chrono::Utc::now().timestamp())).await.unwrap();
    let result = async {
        assert_eq!(imap_state(&mut s, Kind::Tasks, &dir).await?, State::Empty);
        let raw = b"Subject: uji\r\nX-Lettra-Type: task\r\nX-Lettra-Uid: uji-1\r\n\r\nisi\r\n";
        let old = imap_upload(&mut s, &dir, raw, Kind::Tasks, "uji-1").await?;
        let new = imap_upload(&mut s, &dir, raw, Kind::Tasks, "uji-1").await?;
        println!("{old} lalu {new}");
        assert_ne!(old, new);
        assert_eq!(imap_state(&mut s, Kind::Tasks, &dir).await?, State::Ours);
        imap_delete(&mut s, &dir, &[old]).await?;
        assert_eq!(imap_list(&mut s, &dir).await?, std::slice::from_ref(&new));
        assert_eq!(imap_fetch(&mut s, &dir, &[new]).await?.len(), 1);
        Ok::<_, Error>(())
    }
    .await;
    s.delete(&dir).await.unwrap();
    result.unwrap();
}

#[tokio::test]
async fn ews_daftar_acara_untuk_impor_membaca_semua_halaman() {
    let (e, log) = exchange(|b| {
        let first = b.contains("Offset=\"0\"");
        let (id, last) = if first { ("a", "false") } else { ("b", "true") };
        format!(r#"<e><m:FindItemResponseMessage ResponseClass="Success"><m:RootFolder IndexedPagingOffset="1" IncludesLastItemInRange="{last}"><t:Items><t:CalendarItem><t:ItemId Id="{id}"/><t:Subject>Rapat {id}</t:Subject><t:Start>2020-01-06T02:00:00Z</t:Start><t:End>2020-01-06T03:00:00Z</t:End></t:CalendarItem></t:Items></m:RootFolder></m:FindItemResponseMessage></e>"#)
    })
    .await;
    let got = crate::ews_pim::existing_events(&e).await.unwrap();
    assert_eq!(got.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Rapat a", "Rapat b"]);
    // Tanpa CalendarView: seri datang sebagai satu induk, dan tidak ada batas tanggal.
    assert!(!log.lock().unwrap()[0].contains("CalendarView"));
}
