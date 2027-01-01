//! Alur email dari aksi pengguna sampai cache, lewat server JMAP dan Exchange tiruan.
use crate::ops;
use crate::pim_folder::tests::{exchange, jmap, Log};
use crate::store::{Email, Mailbox, Store};
use crate::sync::{self, Db};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

fn db(d: &Db) -> std::sync::MutexGuard<'_, Store> {
    d.lock().unwrap_or_else(|p| p.into_inner())
}

fn store() -> Arc<Db> {
    let mut st = Store::memory().unwrap();
    let mb = |id: &str, role: Option<&str>| Mailbox { id: id.into(), name: id.into(), role: role.map(str::to_string), ..Default::default() };
    st.replace_mailboxes(&[mb("in", Some("inbox")), mb("arsip", Some("archive")), mb("sampah", Some("trash")), mb("proyek", None)]).unwrap();
    Arc::new(Mutex::new(st))
}

fn mail(id: &str, boxes: &[&str]) -> Email {
    Email { id: id.into(), thread_id: "t".into(), received_at: "2026-12-30T00:00:00Z".into(), mailbox_ids: boxes.iter().map(|b| b.to_string()).collect(), ..Default::default() }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

fn folders() -> Value {
    json!({ "list": [{ "id": "in", "name": "in", "role": "inbox" }, { "id": "arsip", "name": "arsip", "role": "archive" }, { "id": "sampah", "name": "sampah", "role": "trash" }, { "id": "proyek", "name": "proyek" }] })
}

fn server_mail(id: &str, at: &str) -> Value {
    json!({ "id": id, "threadId": "t", "mailboxIds": { "in": true }, "keywords": { "$seen": true }, "receivedAt": at })
}

fn sent(log: &Log, what: &str) -> Vec<String> {
    log.lock().unwrap().iter().filter(|l| l.contains(what)).cloned().collect()
}

// ---------- JMAP ----------

#[tokio::test]
async fn kosongkan_sampah_menyisakan_email_yang_juga_ada_di_folder_lain() {
    // Halaman server lebih kecil dari yang diminta, dan e3 juga ada di folder Proyek.
    let (s, log) = jmap(|name, a| match name {
        "Email/query" => {
            let from = a["position"].as_u64().unwrap();
            json!({ "ids": (from..95.min(from + 40)).map(|i| format!("e{i}")).collect::<Vec<_>>() })
        }
        "Email/get" => json!({ "list": strings(&a["ids"]).iter().map(|id| json!({ "id": id, "mailboxIds": if id == "e3" { json!({ "sampah": true, "proyek": true }) } else { json!({ "sampah": true }) } })).collect::<Vec<_>>() }),
        _ => json!({ "destroyed": a["destroy"] }),
    })
    .await;
    crate::mail_remote::empty_folder(&s, "sampah").await.unwrap();
    let mut gone = Vec::new();
    for l in sent(&log, "Email/set") {
        let v: Value = serde_json::from_str(l.split_once(' ').unwrap().1).unwrap();
        gone.extend(strings(&v["methodCalls"][0][1]["destroy"]));
    }
    assert!(!gone.contains(&"e3".to_string()), "email di Proyek ikut terhapus");
    assert_eq!(gone.len(), 94);
}

#[tokio::test]
async fn hapus_permanen_dari_sampah_tidak_menghapus_dari_folder_lain() {
    let (s, log) = jmap(|_, _| json!({})).await;
    let d = store();
    db(&d).upsert_emails(&[mail("a", &["sampah", "proyek"]), mail("b", &["sampah"])]).unwrap();
    for id in ["a", "b"] {
        ops::queue_email(&mut db(&d), "destroy", json!({ "id": id }), false).unwrap();
    }
    ops::flush(&s, &d).await.unwrap();
    assert_eq!(sent(&log, r#""destroy":["a"]"#).len(), 0);
    assert_eq!(sent(&log, r#"{"a":{"mailboxIds/sampah":null}}"#).len(), 1);
    assert_eq!(sent(&log, r#""destroy":["b"]"#).len(), 1);
}

#[tokio::test]
async fn sinkron_pertama_lengkap_walau_halaman_server_kecil() {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let (s, _) = jmap(move |name, a| match name {
        "Mailbox/get" => folders(),
        "Email/query" => {
            let from = a["position"].as_u64().unwrap();
            json!({ "ids": (from..95.min(from + 40)).map(|i| format!("e{i}")).collect::<Vec<_>>() })
        }
        _ => json!({ "state": "1", "list": strings(&a["ids"]).iter().map(|id| server_mail(id, &now)).collect::<Vec<_>>() }),
    })
    .await;
    let d = store();
    sync::run(&s, &d).await.unwrap();
    assert_eq!(db(&d).emails_in("in", 1000).unwrap().len(), 95);
}

#[tokio::test]
async fn muat_lebih_lama_tidak_melewatkan_email_di_detik_yang_sama() {
    // 120 email impor dengan waktu terima yang sama, lalu 30 yang lebih lama.
    let all: Vec<(String, &str)> = (0..150).map(|i| (format!("e{i:03}"), if i < 120 { "2020-05-01T00:00:00Z" } else { "2020-04-01T00:00:00Z" })).collect();
    let (s, _) = jmap(move |name, a| match name {
        "Email/query" => {
            let f = &a["filter"];
            let hit = all.iter().filter(|(_, at)| f["before"].as_str().is_none_or(|b| *at < b) && f["after"].as_str().is_none_or(|x| *at >= x));
            let from = a["position"].as_u64().unwrap_or(0) as usize;
            json!({ "ids": hit.skip(from).take(a["limit"].as_u64().unwrap() as usize).map(|(id, _)| id).collect::<Vec<_>>() })
        }
        _ => json!({ "list": strings(&a["ids"]).iter().map(|id| server_mail(id, if id.as_str() < "e120" { "2020-05-01T00:00:00Z" } else { "2020-04-01T00:00:00Z" })).collect::<Vec<_>>() }),
    })
    .await;
    let d = store();
    for _ in 0..10 {
        if sync::older(&s, &d, "in").await.unwrap() == 0 {
            break;
        }
    }
    assert_eq!(db(&d).emails_in("in", 1000).unwrap().len(), 150);
}

#[tokio::test]
async fn sinkron_tidak_membatalkan_aksi_yang_masih_antre() {
    for full in [false, true] {
        let d = store();
        db(&d).upsert_emails(&[mail("a", &["in"])]).unwrap();
        if !full {
            db(&d).set_meta(sync::EMAIL_STATE, "1").unwrap();
        }
        let user = d.clone();
        // Pengguna membuang email saat server sedang menjawab dengan keadaan lamanya.
        let (s, _) = jmap(move |name, a| match name {
            "Mailbox/get" => folders(),
            "Email/changes" => json!({ "created": [], "updated": ["a"], "destroyed": [], "newState": "2" }),
            "Email/query" => json!({ "ids": if a["position"] == 0 { json!(["a"]) } else { json!([]) } }),
            _ => {
                if a["ids"] == json!(["a"]) {
                    ops::queue_email(&mut db(&user), "move", json!({ "id": "a", "mailbox": "sampah" }), false).unwrap();
                }
                json!({ "state": "2", "list": strings(&a["ids"]).iter().map(|id| server_mail(id, "2026-12-30T00:00:00Z")).collect::<Vec<_>>() })
            }
        })
        .await;
        sync::run(&s, &d).await.unwrap();
        let m = db(&d).email("a").unwrap().unwrap();
        assert_eq!(m.mailbox_ids, ["sampah"], "sinkron penuh: {full}");
        assert!(m.keywords.contains(&"$seen".to_string()), "perubahan dari server tetap masuk");
    }
}

#[tokio::test]
async fn percakapan_diambil_dengan_cara_baku() {
    // RFC 8621 tidak punya saringan threadId; server menolaknya.
    let (s, log) = jmap(|name, a| match name {
        "Thread/get" => json!({ "list": [{ "id": "t", "emailIds": ["a", "b"] }] }),
        "Email/get" => json!({ "list": strings(&a["ids"]).iter().map(|id| server_mail(id, "2026-12-30T00:00:00Z")).collect::<Vec<_>>() }),
        _ => json!({ "ids": [] }),
    })
    .await;
    let d = store();
    db(&d).upsert_emails(&[mail("a", &["in"])]).unwrap();
    assert_eq!(sync::thread(Some(&s), &d, "t").await.unwrap().len(), 2);
    assert!(sent(&log, r#""filter":{"threadId""#).is_empty());
}

// ---------- Exchange ----------

fn changes(inner: &str) -> String {
    format!(r#"<e><m:SyncFolderItemsResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:SyncState>s2</m:SyncState><m:IncludesLastItemInRange>true</m:IncludesLastItemInRange><m:Changes>{inner}</m:Changes></m:SyncFolderItemsResponseMessage></e>"#)
}

fn item(id: &str) -> String {
    format!(r#"<t:Message><t:ItemId Id="{id}"/><t:Subject>Halo</t:Subject><t:DateTimeReceived>2026-12-30T00:00:00Z</t:DateTimeReceived><t:IsRead>false</t:IsRead></t:Message>"#)
}

#[tokio::test]
async fn exchange_pindah_membawa_label_dan_aksi_berikutnya_ke_id_baru() {
    let (e, log) = exchange(|b| match b {
        b if b.contains("MoveItem") => format!(r#"<e><m:MoveItemResponseMessage ResponseClass="Success"><m:Items>{}</m:Items></m:MoveItemResponseMessage></e>"#, item("baru")),
        b if b.contains("SyncFolderItems") => changes(&format!("<t:Create>{}</t:Create>", item("baru"))),
        _ => r#"<e><m:X ResponseClass="Success"/></e>"#.into(),
    })
    .await;
    let d = store();
    let mut m = mail("lama", &["in"]);
    m.keywords = vec!["$label-kerja".into()];
    db(&d).upsert_emails(&[m]).unwrap();
    ops::queue_email(&mut db(&d), "move", json!({ "id": "lama", "mailbox": "arsip" }), false).unwrap();
    crate::ews::flush(&e, &d).await.unwrap();
    // Sebelum sinkron, layar sudah memakai id baru.
    assert!(db(&d).email("lama").unwrap().is_none());
    assert_eq!(db(&d).emails_in("arsip", 10).unwrap()[0].id, "baru");
    crate::ews::sync_folder(&e, &d, "arsip").await.unwrap();
    let list = db(&d).emails_in("arsip", 10).unwrap();
    assert_eq!(list.len(), 1);
    assert!(list[0].keywords.contains(&"$label-kerja".to_string()), "label hilang: {:?}", list[0].keywords);

    // Dua aksi berurutan dalam satu antrean: yang kedua memakai id baru.
    db(&d).upsert_emails(&[mail("lama", &["in"])]).unwrap();
    db(&d).delete_emails(&["baru".to_string()]).unwrap();
    for (kind, p) in [("move", json!({ "id": "lama", "mailbox": "arsip" })), ("flag", json!({ "id": "lama", "value": true }))] {
        ops::queue_email(&mut db(&d), kind, p, false).unwrap();
    }
    crate::ews::flush(&e, &d).await.unwrap();
    assert!(sent(&log, "UpdateItem").last().unwrap().contains(r#"Id="baru""#));
}

#[tokio::test]
async fn exchange_keadaan_sinkron_yang_rusak_dimulai_ulang() {
    let (e, _) = exchange(|b| match b {
        b if b.contains("<m:SyncState>") && b.contains("busuk") => r#"<e><m:SyncFolderItemsResponseMessage ResponseClass="Error"><m:MessageText>rusak</m:MessageText><m:ResponseCode>ErrorInvalidSyncStateData</m:ResponseCode></m:SyncFolderItemsResponseMessage></e>"#.into(),
        b if b.contains("SyncFolderItems") => changes(&format!("<t:Create>{}</t:Create>", item("ada"))),
        b if b.contains("GetItem") => {
            let one = |id: &str| if id == "ada" { format!(r#"<m:GetItemResponseMessage ResponseClass="Success"><m:Items>{}</m:Items></m:GetItemResponseMessage>"#, item(id)) } else { r#"<m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode></m:GetItemResponseMessage>"#.into() };
            format!("<e>{}</e>", b.split("ItemId Id=\"").skip(1).map(|p| one(p.split('"').next().unwrap())).collect::<String>())
        }
        _ => r#"<e><m:X ResponseClass="Success"/></e>"#.into(),
    })
    .await;
    let d = store();
    db(&d).set_meta("ews.sync.in", "busuk").unwrap();
    // "hantu" dihapus di server selama keadaan sinkronnya tidak berlaku.
    db(&d).upsert_emails(&[mail("hantu", &["in"])]).unwrap();
    crate::ews::sync_folder(&e, &d, "in").await.unwrap();
    let ids: Vec<String> = db(&d).emails_in("in", 10).unwrap().into_iter().map(|m| m.id).collect();
    assert_eq!(ids, ["ada"]);
}

#[tokio::test]
async fn exchange_kotak_masuk_diperiksa_walau_jumlahnya_sama() {
    // Satu email dihapus dari ponsel dan satu email baru masuk: jumlahnya tetap 1.
    let (e, _) = exchange(|b| match b {
        b if b.contains("FindFolder") => r#"<e><m:R ResponseClass="Success"><t:Folder><t:FolderId Id="in"/><t:ParentFolderId Id="akar"/><t:DisplayName>Inbox</t:DisplayName><t:TotalCount>1</t:TotalCount><t:UnreadCount>1</t:UnreadCount></t:Folder></m:R></e>"#.into(),
        b if b.contains("GetFolder") => r#"<e><m:GetFolderResponseMessage ResponseClass="Success"><t:Folder><t:FolderId Id="akar"/></t:Folder></m:GetFolderResponseMessage><m:GetFolderResponseMessage ResponseClass="Success"><t:Folder><t:FolderId Id="in"/></t:Folder></m:GetFolderResponseMessage></e>"#.into(),
        b if b.contains("SyncFolderItems") => changes(&format!(r#"<t:Delete><t:ItemId Id="lama"/></t:Delete><t:Create>{}</t:Create>"#, item("baru"))),
        _ => r#"<e><m:X ResponseClass="Success"/></e>"#.into(),
    })
    .await;
    let d = store();
    db(&d).replace_mailboxes(&[Mailbox { id: "in".into(), name: "Inbox".into(), role: Some("inbox".into()), unread: 1, total: 1, ..Default::default() }]).unwrap();
    db(&d).set_meta("ews.sync.in", "s1").unwrap();
    db(&d).set_meta("ews.round", "3").unwrap();
    db(&d).upsert_emails(&[mail("lama", &["in"])]).unwrap();
    let (fresh, _) = crate::ews::sync(&e, &d).await.unwrap();
    assert_eq!(fresh.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["baru"]);
}
