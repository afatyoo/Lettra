//! Mencari email menurut Message-ID: dari cache dulu, lalu di server.
//! Dipakai tombol "Buka email" pada tugas yang dibuat dari email.
use crate::account::Active;
use crate::ews::{esc, Node};
use crate::jmap::Error;
use crate::store::{Email, Mailbox};
use futures_util::TryStreamExt;
use serde_json::json;

pub const NOT_FOUND: &str = "Email asal tidak ditemukan";
/// Batas folder IMAP yang diperiksa satu per satu.
const MAX_FOLDERS: usize = 60;

/// Message-ID tanpa kurung sudut dan spasi di ujung. None bila kosong atau memuat karakter kontrol.
pub fn normalize(raw: &str) -> Option<String> {
    let id = raw.trim().trim_start_matches('<').trim_end_matches('>').trim();
    if id.is_empty() || id.len() > 998 || id.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(id.to_string())
}

/// Boleh dikirim ke perintah IMAP SEARCH: hanya ASCII cetak (tanpa CHARSET).
pub fn imap_safe(id: &str) -> bool {
    id.chars().all(|c| c.is_ascii_graphic() || c == ' ')
}

/// Urutan folder IMAP yang diperiksa: Kotak Masuk, Arsip, Terkirim, lalu folder lain,
/// Sampah dan Junk paling akhir. Folder tersembunyi (Tugas, Catatan) dilewati.
pub fn search_order(folders: &[(Mailbox, bool)], hidden: &[String]) -> Vec<String> {
    let rank = |m: &Mailbox| match m.role.as_deref() {
        Some("inbox") => 0,
        Some("archive") => 1,
        Some("sent") => 2,
        Some("drafts") => 4,
        Some("trash") | Some("junk") => 5,
        _ => 3,
    };
    let mut list: Vec<&Mailbox> = folders.iter().filter(|(m, ok)| *ok && !hidden.contains(&m.id)).map(|(m, _)| m).collect();
    list.sort_by_key(|m| rank(m));
    list.into_iter().take(MAX_FOLDERS).map(|m| m.id.clone()).collect()
}

/// Folder yang dicari di server untuk satu filter, sesuai `search_order`.
pub fn search_folders(st: &crate::store::Store, f: &crate::search::SearchFilter) -> Result<Vec<String>, Error> {
    let want = f.folder.as_deref().map(str::trim).filter(|v| !v.is_empty());
    let boxes: Vec<(Mailbox, bool)> = st.mailboxes()?.into_iter().map(|m| {
        let ok = want.is_none_or(|w| crate::search::is_folder(&m, w));
        (m, ok)
    }).collect();
    Ok(search_order(&boxes, &crate::pim_folder::hidden(st)))
}

/// Message-ID dari potongan header mentah.
pub fn header_message_id(raw: &[u8]) -> Option<String> {
    let msg = mail_parser::MessageParser::default().parse_headers(raw)?;
    msg.message_id().and_then(normalize)
}

/// Pembatas FindItem: InternetMessageId sama persis, dengan atau tanpa kurung sudut.
pub fn ews_restriction(id: &str) -> String {
    let eq = |v: &str| format!(r#"<t:IsEqualTo><t:FieldURI FieldURI="message:InternetMessageId"/><t:FieldURIOrConstant><t:Constant Value="{}"/></t:FieldURIOrConstant></t:IsEqualTo>"#, esc(v));
    format!("<m:Restriction><t:Or>{}{}</t:Or></m:Restriction>", eq(&format!("<{id}>")), eq(id))
}

/// Pasangan (folder, id item) dari jawaban FindItem; satu pesan respons per folder, berurutan.
pub fn ews_hits(root: &Node, folders: &[String]) -> Vec<(String, String)> {
    let mut msgs = Vec::new();
    root.find_all("FindItemResponseMessage", &mut msgs);
    let mut out = Vec::new();
    for (i, m) in msgs.iter().enumerate() {
        if m.attr("ResponseClass") != Some("Success") {
            continue;
        }
        let mut items = Vec::new();
        m.find_all("ItemId", &mut items);
        for it in items {
            if let (Some(id), Some(folder)) = (it.attr("Id"), folders.get(i)) {
                out.push((folder.clone(), id.to_string()));
            }
        }
    }
    out
}

fn first_visible(list: Vec<Email>, avoid: &[String]) -> Option<Email> {
    let pos = list.iter().position(|m| !m.mailbox_ids.iter().any(|b| avoid.contains(b))).unwrap_or(0);
    list.into_iter().nth(pos)
}

/// Folder Sampah dan Junk: dipilih terakhir bila email ada di beberapa tempat.
fn avoid(a: &Active) -> Vec<String> {
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    ["trash", "junk"].iter().filter_map(|r| db.mailbox_by_role(r).ok().flatten().map(|m| m.id)).collect()
}

/// Cari email. Mengembalikan email yang sudah tersimpan di cache, siap dibuka.
pub async fn find(a: &Active, raw_id: &str) -> Result<Email, String> {
    let id = normalize(raw_id).ok_or(NOT_FOUND)?;
    let avoid = avoid(a);
    if let Some(m) = a.db.lock().unwrap_or_else(|p| p.into_inner()).email_by_message_id(&id, &avoid)? {
        return Ok(m);
    }
    if a.is_pop3() {
        return Err(NOT_FOUND.into());
    }
    let found = if a.is_ews() {
        ews_find(a, &id).await?
    } else if a.mail().is_some() {
        imap_find(a, &id).await?
    } else {
        jmap_find(a, &id).await?
    };
    first_visible(found, &avoid).ok_or_else(|| NOT_FOUND.into())
}

async fn jmap_find(a: &Active, id: &str) -> Result<Vec<Email>, Error> {
    let s = a.session().await?;
    let hide = crate::pim_folder::hidden(&a.db.lock().unwrap_or_else(|p| p.into_inner()));
    let filter = crate::pim_folder::exclude(json!({ "header": ["Message-ID", id] }), &hide);
    let r = s.call("Email/query", json!({ "filter": filter, "limit": 10 })).await?;
    let ids: Vec<String> = r["ids"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    // Filter header bisa cocok sebagian, jadi Message-ID diperiksa lagi.
    let g = s.call("Email/get", json!({ "ids": ids, "properties": ["id", "messageId"] })).await?;
    let exact: Vec<String> = g["list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["messageId"].as_array().into_iter().flatten().any(|m| m.as_str().and_then(normalize).as_deref() == Some(id)))
        .filter_map(|e| e["id"].as_str().map(str::to_string))
        .collect();
    if exact.is_empty() {
        return Ok(Vec::new());
    }
    crate::sync::fetch_ids(&s, &a.db, &exact).await
}

async fn imap_find(a: &Active, id: &str) -> Result<Vec<Email>, Error> {
    if !imap_safe(id) {
        return Ok(Vec::new());
    }
    let mut s = a.imap().await?;
    let r = imap_search(&mut s, a, id).await;
    if r.is_err() {
        s.discard();
    }
    r
}

async fn imap_search(s: &mut crate::mailconf::ImapSession, a: &Active, id: &str) -> Result<Vec<Email>, Error> {
    use crate::imap::{email_id, imap_err, quote, uid_set};
    let hidden = crate::pim_folder::hidden(&a.db.lock().unwrap_or_else(|p| p.into_inner()));
    let folders: Vec<(Mailbox, bool)> = crate::imap::folders(s).await?.into_iter().map(|f| (f.mailbox, f.selectable)).collect();
    for folder in search_order(&folders, &hidden) {
        let Ok(mbox) = s.examine(&folder).await else { continue };
        let uv = mbox.uid_validity.unwrap_or(0);
        let Ok(hits) = s.uid_search(format!("HEADER Message-ID {}", quote(id))).await else { continue };
        let mut uids: Vec<u32> = hits.into_iter().collect();
        if uids.is_empty() {
            continue;
        }
        uids.sort_unstable();
        uids.truncate(20);
        // SEARCH HEADER mencocokkan sebagian, jadi header-nya diperiksa lagi.
        let list: Vec<_> = s.uid_fetch(uid_set(&uids), "(UID BODY.PEEK[HEADER.FIELDS (MESSAGE-ID)])").await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
        let exact: Vec<u32> = list.iter().filter(|f| f.header().and_then(header_message_id).as_deref() == Some(id)).filter_map(|f| f.uid).collect();
        if exact.is_empty() {
            continue;
        }
        let emails = crate::imap::fetch_headers(s, &folder, uv, &exact).await?;
        crate::imap::cache_found(&a.db, &folder, &emails)?;
        let st = a.db.lock().unwrap_or_else(|p| p.into_inner());
        return Ok(st.by_ids(&exact.iter().map(|u| email_id(uv, *u, &folder)).collect::<Vec<_>>())?);
    }
    Ok(Vec::new())
}

async fn ews_find(a: &Active, id: &str) -> Result<Vec<Email>, Error> {
    let ews = a.ews()?;
    // Daftar folder email dari cache, sudah tanpa folder Tugas dan Catatan.
    let folders: Vec<String> = a.db.lock().unwrap_or_else(|p| p.into_inner()).mailboxes()?.into_iter().map(|m| m.id).collect();
    for chunk in folders.chunks(20) {
        let parents: String = chunk.iter().map(|f| format!(r#"<t:FolderId Id="{}"/>"#, esc(f))).collect();
        let body = format!(
            r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="10" Offset="0" BasePoint="Beginning"/>{}<m:ParentFolderIds>{parents}</m:ParentFolderIds></m:FindItem>"#,
            ews_restriction(id)
        );
        let root = crate::ews::parse_tree(&ews.call(&body).await?);
        let hits = ews_hits(&root, chunk);
        if hits.is_empty() {
            continue;
        }
        let ids: String = hits.iter().map(|(_, i)| format!(r#"<t:ItemId Id="{}"/>"#, esc(i))).collect();
        let body = format!(
            r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>{}<t:FieldURI FieldURI="item:ParentFolderId"/></t:AdditionalProperties></m:ItemShape><m:ItemIds>{ids}</m:ItemIds></m:GetItem>"#,
            crate::ews::ITEM_PROPS
        );
        let root = ews.tree(&body).await?;
        let mut items = Vec::new();
        root.find_all("Message", &mut items);
        let mut emails = Vec::new();
        for (n, (folder, _)) in items.iter().zip(hits.iter()) {
            // Server bisa saja mengabaikan pembatas, jadi Message-ID diperiksa lagi.
            if normalize(&n.text_of("InternetMessageId")).as_deref() != Some(id) {
                continue;
            }
            let parent = n.child("ParentFolderId").and_then(|p| p.attr("Id")).filter(|p| folders.iter().any(|f| f == p));
            if let Some(m) = crate::ews::email_of(n, parent.unwrap_or(folder)) {
                emails.push(m);
            }
        }
        if emails.is_empty() {
            continue;
        }
        let ids: Vec<String> = emails.iter().map(|m| m.id.clone()).collect();
        crate::ews::cache_found(&a.db, &emails)?;
        let st = a.db.lock().unwrap_or_else(|p| p.into_inner());
        return Ok(st.by_ids(&ids)?);
    }
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mb(id: &str, role: Option<&str>) -> (Mailbox, bool) {
        (Mailbox { id: id.into(), name: id.into(), role: role.map(str::to_string), ..Default::default() }, true)
    }

    #[test]
    fn message_id_dirapikan_dan_yang_berbahaya_ditolak() {
        assert_eq!(normalize(" <a@b> ").as_deref(), Some("a@b"));
        assert_eq!(normalize("a@b").as_deref(), Some("a@b"));
        assert_eq!(normalize("<>"), None);
        assert_eq!(normalize("a@b\r\nA1 LOGOUT"), None);
        assert!(imap_safe("a.b$c@d"));
        assert!(!imap_safe("ä@b"));
    }

    #[test]
    fn urutan_folder_imap() {
        let f = vec![mb("Trash", Some("trash")), mb("X", None), mb("Sent", Some("sent")), mb("INBOX", Some("inbox")), mb("Tasks", None), mb("Archive", Some("archive")), (Mailbox { id: "NoSel".into(), ..Default::default() }, false)];
        assert_eq!(search_order(&f, &["Tasks".into()]), ["INBOX", "Archive", "Sent", "X", "Trash"]);
    }

    #[test]
    fn header_message_id_dibaca() {
        assert_eq!(header_message_id(b"Message-ID: <x@y.test>\r\n\r\n").as_deref(), Some("x@y.test"));
        assert_eq!(header_message_id(b"Subject: a\r\n\r\n"), None);
    }

    #[test]
    fn pembatas_ews_di_escape() {
        let r = ews_restriction(r#"a"&<b>@c"#);
        assert!(r.contains(r#"Value="&lt;a&quot;&amp;&lt;b&gt;@c&gt;""#), "{r}");
        assert!(!r.contains(r#"a"&"#));
    }

    #[test]
    fn hasil_finditem_per_folder() {
        let xml = r#"<r><m:FindItemResponseMessage ResponseClass="Success"><m:RootFolder><t:Items/></m:RootFolder></m:FindItemResponseMessage><m:FindItemResponseMessage ResponseClass="Success"><t:Items><t:Message><t:ItemId Id="it1" ChangeKey="k"/></t:Message></t:Items></m:FindItemResponseMessage><m:FindItemResponseMessage ResponseClass="Error"><t:ItemId Id="x"/></m:FindItemResponseMessage></r>"#;
        let root = crate::ews::parse_tree(xml);
        assert_eq!(ews_hits(&root, &["f1".into(), "f2".into(), "f3".into()]), [("f2".to_string(), "it1".to_string())]);
    }
}
