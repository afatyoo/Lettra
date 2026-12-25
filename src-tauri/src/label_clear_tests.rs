use super::*;
use crate::store::Email;
use std::cell::{Cell, RefCell};

const KEY: &str = "$label-proyek";

/// Server JMAP tiruan: `mails` berisi id dan apakah masih berlabel.
#[derive(Default)]
struct Server {
    mails: RefCell<Vec<(String, bool)>>,
    refuse: Vec<String>,
    /// Pencarian masih mengembalikan email yang sudah bersih.
    stale: bool,
    max: usize,
    calls: Cell<usize>,
}

impl Server {
    fn new(n: usize) -> Self {
        Server { mails: RefCell::new((0..n).map(|i| (format!("e{i}"), true)).collect()), max: 500, ..Default::default() }
    }

    fn left(&self) -> usize {
        self.mails.borrow().iter().filter(|m| m.1).count()
    }

    async fn call(&self, method: &'static str, args: Value) -> Result<Value, Error> {
        self.calls.set(self.calls.get() + 1);
        assert!(self.calls.get() < 1000, "berputar tanpa henti");
        let mut mails = self.mails.borrow_mut();
        match method {
            "Email/query" => {
                let (at, limit) = (args["position"].as_u64().unwrap() as usize, args["limit"].as_u64().unwrap() as usize);
                let found: Vec<&String> = mails.iter().filter(|m| m.1 || self.stale).map(|m| &m.0).skip(at).take(limit).collect();
                Ok(json!({ "ids": found }))
            }
            "Email/set" => {
                let update = args["update"].as_object().unwrap();
                if update.len() > self.max {
                    return Err(Error::Rejected("requestTooLarge".into()));
                }
                let mut bad = serde_json::Map::new();
                for id in update.keys() {
                    if self.refuse.contains(id) {
                        bad.insert(id.clone(), json!({ "type": "forbidden", "description": "hanya baca" }));
                    } else if let Some(m) = mails.iter_mut().find(|m| &m.0 == id) {
                        m.1 = false;
                    }
                }
                Ok(json!({ "notUpdated": bad }))
            }
            _ => {
                let list: Vec<Value> = ids(&args["ids"]).iter().filter_map(|id| mails.iter().find(|m| &m.0 == id)).map(|m| json!({ "id": m.0, "keywords": if m.1 { json!({ KEY: true }) } else { json!({}) } })).collect();
                Ok(json!({ "list": list }))
            }
        }
    }

    async fn clear(&self) -> Result<(), String> {
        on_server(|m, a| self.call(m, a), KEY, self.max).await
    }
}

#[tokio::test]
async fn lebih_dari_seribu_email_bersih_semua() {
    let s = Server::new(2345);
    s.clear().await.unwrap();
    assert_eq!(s.left(), 0);
}

#[tokio::test]
async fn batas_server_yang_kecil_dipatuhi() {
    let s = Server { max: 7, ..Server::new(50) };
    s.clear().await.unwrap();
    assert_eq!(s.left(), 0);
}

#[tokio::test]
async fn email_yang_ditolak_tidak_menahan_yang_lain_dan_dilaporkan() {
    // Lebih dari satu halaman penuh yang ditolak, tersebar di depan dan di tengah.
    let refuse: Vec<String> = (0..30).chain(60..70).map(|i| format!("e{i}")).collect();
    let s = Server { refuse, max: 10, ..Server::new(200) };
    let e = s.clear().await.unwrap_err();
    assert_eq!(e, "Label belum dihapus: 40 email ditolak server (hanya baca). Coba lagi.");
    assert_eq!(s.left(), 40);
}

#[tokio::test]
async fn pencarian_yang_tertinggal_bukan_kegagalan() {
    let s = Server { stale: true, max: 10, ..Server::new(35) };
    s.clear().await.unwrap();
    assert_eq!(s.left(), 0);
}

#[tokio::test]
async fn koneksi_putus_menjadi_error() {
    let e = on_server(|_, _| async { Err(Error::Offline("putus".into())) }, KEY, 500).await.unwrap_err();
    assert!(e.contains("putus"));
}

fn store(n: usize) -> Store {
    let mut st = Store::memory().unwrap();
    let list: Vec<Email> = (0..n).map(|i| Email { id: format!("e{i}"), mailbox_ids: vec!["in".into()], keywords: vec![KEY.into(), "$label-lain".into()], ..Default::default() }).collect();
    st.upsert_emails(&list).unwrap();
    st
}

#[test]
fn cache_dan_antrean_jmap_bersih_seluruhnya() {
    let mut st = store(5200);
    st.push_op("label", &json!({ "id": "e1", "label": "proyek", "value": true })).unwrap();
    st.push_op("label", &json!({ "id": "e1", "label": "lain", "value": true })).unwrap();
    forget(&mut st, "proyek").unwrap();
    assert!(st.emails_with_keyword("proyek", 10).unwrap().is_empty());
    assert_eq!(st.emails_with_keyword("lain", 10_000).unwrap().len(), 5200, "label lain tidak tersentuh");
    let ops = st.ops().unwrap();
    assert_eq!((ops.len(), &ops[0].payload["label"]), (1, &json!("lain")));
}

#[test]
fn antrean_imap_menyapu_semua_folder_lebih_dulu() {
    let mut st = store(3);
    queue(&mut st, "proyek", true).unwrap();
    let ops = st.ops().unwrap();
    assert_eq!((ops.len(), ops[0].kind.as_str(), &ops[0].payload), (4, CLEAR, &json!({ "label": "proyek" })));
    let mut st = store(3);
    queue(&mut st, "proyek", false).unwrap();
    assert!(st.ops().unwrap().iter().all(|o| o.kind == "label"));
}
