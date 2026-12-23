//! Folder Tugas dan Catatan di server email: mencari atau membuat foldernya, lalu membaca,
//! mengunggah, dan menghapus pesan di dalamnya. Folder yang terpilih disembunyikan dari email.
//!
//! Akun POP3 tidak punya folder di server; semua fungsi di sini menolaknya.
use crate::account::Active;
use crate::ews::{esc, Ews};
use crate::imap::imap_err;
use crate::jmap::{Error, Session};
use crate::mailconf::ImapSession;
use crate::store::{Mailbox, Store};
use futures_util::{StreamExt, TryStreamExt};
use serde_json::{json, Value};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Tasks,
    Notes,
}

/// Folder dengan pesan lebih dari ini dianggap milik pengguna tanpa diperiksa satu per satu.
const CHECK_MAX: usize = 2000;
const PAGE: usize = 100;
/// Isi lengkap diambil sedikit demi sedikit: catatan bisa memuat lampiran besar.
const FETCH_CHUNK: usize = 10;
const MARKER_FIELDS: &str = "X-Lettra-Type X-Uniform-Type-Identifier";

impl Kind {
    fn meta(self) -> &'static str {
        match self {
            Kind::Tasks => "pim.folder.tasks",
            Kind::Notes => "pim.folder.notes",
        }
    }

    /// Nama yang dicoba, berurutan. Exchange sudah punya Tasks dan Notes sendiri (bukan folder email).
    fn names(self, ews: bool) -> &'static [&'static str] {
        match (self, ews) {
            (Kind::Tasks, false) => &["Tasks", "Lettra Tasks"],
            (Kind::Notes, false) => &["Notes", "Lettra Notes"],
            (Kind::Tasks, true) => &["Lettra Tasks"],
            (Kind::Notes, true) => &["Lettra Notes"],
        }
    }

    /// Header penanda item kita beserta nilainya.
    fn marker(self) -> (&'static str, &'static str) {
        match self {
            Kind::Tasks => ("X-Lettra-Type", "task"),
            Kind::Notes => ("X-Uniform-Type-Identifier", "com.apple.mail-note"),
        }
    }

    fn uid_header(self) -> &'static str {
        match self {
            Kind::Tasks => "X-Lettra-Uid",
            Kind::Notes => "X-Universally-Unique-Identifier",
        }
    }

    fn marks(self, value: &str) -> bool {
        value.trim().eq_ignore_ascii_case(self.marker().1)
    }
}

fn db(a: &Active) -> std::sync::MutexGuard<'_, Store> {
    a.db.lock().unwrap_or_else(|p| p.into_inner())
}

fn rejected(m: &str) -> Error {
    Error::Rejected(m.into())
}

fn no_pop3(a: &Active) -> Result<(), Error> {
    if a.is_pop3() {
        return Err(rejected("Folder tidak tersedia untuk akun POP3"));
    }
    Ok(())
}

// ---------- folder yang diingat ----------

/// Id folder yang disembunyikan dari email.
pub fn hidden(db: &Store) -> Vec<String> {
    [Kind::Tasks, Kind::Notes].iter().filter_map(|k| db.meta(k.meta()).ok().flatten()).filter(|id| !id.is_empty()).collect()
}

fn avoid_key(kind: Kind) -> String {
    format!("{}.avoid", kind.meta())
}

/// Folder ini ternyata juga berisi email biasa: tampilkan lagi dan jangan dipilih lagi.
pub fn give_up(db: &mut Store, kind: Kind, id: &str) -> Result<(), String> {
    let mut list: Vec<String> = db.meta(&avoid_key(kind))?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    if !list.iter().any(|x| x == id) {
        list.push(id.to_string());
    }
    db.set_meta(&avoid_key(kind), &serde_json::to_string(&list).unwrap_or_default())?;
    if db.meta(kind.meta())?.as_deref() == Some(id) {
        db.remove_meta(kind.meta())?;
    }
    Ok(())
}

/// Penanda item kita ada di kepala pesan.
pub fn marked(kind: Kind, raw: &[u8]) -> bool {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").or_else(|| raw.windows(2).position(|w| w == b"\n\n")).unwrap_or(raw.len());
    let head = String::from_utf8_lossy(&raw[..end]).to_ascii_lowercase();
    let (name, value) = kind.marker();
    head.lines().any(|l| l.split_once(':').is_some_and(|(n, v)| n.trim().eq_ignore_ascii_case(name) && v.trim().eq_ignore_ascii_case(value)))
}

/// Ingat folder terpilih dan keluarkan isinya dari cache email.
fn remember(db: &mut Store, kind: Kind, id: &str) -> Result<(), String> {
    if db.meta(kind.meta())?.as_deref() == Some(id) {
        return Ok(());
    }
    db.set_meta(kind.meta(), id)?;
    // Penyimpanan ulang membuang email yang hanya ada di folder tersembunyi.
    let cached = db.emails_in(id, 1_000_000)?;
    db.upsert_emails(&cached)?;
    // Tanda sync folder ini dibuang, supaya isinya diambil utuh kalau kelak tampil lagi.
    for key in ["imap.sig", "imap.uv", "imap.modseq", "ews.sync", "ews.more", "ews.found"] {
        db.remove_meta(&format!("{key}.{id}"))?;
    }
    Ok(())
}

/// Filter JMAP yang melewati folder tersembunyi; tanpa folder tersembunyi filternya tetap.
pub fn exclude(filter: Value, hide: &[String]) -> Value {
    if hide.is_empty() {
        return filter;
    }
    json!({ "operator": "AND", "conditions": [filter, { "inMailboxOtherThan": hide }] })
}

// ---------- pilihan folder ----------

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Empty,
    Ours,
    Foreign,
}

struct Folder {
    mailbox: Mailbox,
    selectable: bool,
}

fn path(m: &Mailbox) -> &str {
    if m.path.is_empty() { &m.name } else { &m.path }
}

fn below<'a>(path: &'a str, parent: &str) -> Option<&'a str> {
    let head = path.get(..parent.len())?;
    path[parent.len()..].strip_prefix('/').filter(|_| head.eq_ignore_ascii_case(parent))
}

/// Server IMAP yang menaruh semua folder di bawah INBOX (mis. Courier).
fn inbox_prefixed(list: &[Folder]) -> bool {
    let mut others = list.iter().filter(|f| !path(&f.mailbox).eq_ignore_ascii_case("INBOX")).peekable();
    others.peek().is_some() && others.all(|f| below(path(&f.mailbox), "INBOX").is_some())
}

/// Folder teratas dengan nama ini (tanpa beda huruf besar-kecil).
fn named<'a>(list: &'a [Folder], name: &str, prefixed: bool) -> Vec<&'a Folder> {
    list.iter()
        .filter(|f| {
            let p = path(&f.mailbox);
            p.eq_ignore_ascii_case(name) || (prefixed && below(p, "INBOX").is_some_and(|rest| rest.eq_ignore_ascii_case(name)))
        })
        .collect()
}

/// Folder yang diingat masih ada dan tidak dibuang ke Sampah.
fn alive(list: &[Folder], id: &str) -> bool {
    let Some(f) = list.iter().find(|f| f.mailbox.id == id) else { return false };
    let trash = list.iter().find(|f| f.mailbox.role.as_deref() == Some("trash"));
    f.selectable && trash.is_none_or(|t| below(path(&f.mailbox), path(&t.mailbox)).is_none())
}

/// Folder yang sudah berisi item kita didahulukan, supaya semua perangkat memakai folder yang sama.
fn choose(found: &[(String, State)]) -> Option<String> {
    let first = |want: State| found.iter().find(|(_, s)| *s == want).map(|(id, _)| id.clone());
    first(State::Ours).or_else(|| first(State::Empty))
}

/// Keadaan folder dari nilai penanda tiap pesan (kosong bila pesannya tidak berpenanda).
fn state_of(kind: Kind, values: &[String]) -> State {
    match values {
        [] => State::Empty,
        v if v.iter().all(|v| kind.marks(v)) => State::Ours,
        _ => State::Foreign,
    }
}

async fn folders(a: &Active) -> Result<Vec<Folder>, Error> {
    let all = |list: Vec<Mailbox>| list.into_iter().map(|mailbox| Folder { mailbox, selectable: true }).collect();
    if a.is_ews() {
        return Ok(all(crate::ews::folders(&a.ews()?).await?));
    }
    if a.mail().is_some() {
        let mut s = a.imap().await?;
        let r = crate::imap::folders(&mut s).await;
        return Ok(done(s, r)?.into_iter().map(|f| Folder { mailbox: f.mailbox, selectable: f.selectable }).collect());
    }
    let r = a.session().await?.call("Mailbox/get", json!({})).await?;
    Ok(all(crate::sync::nest_mailboxes(r["list"].as_array().ok_or_else(|| rejected("Jawaban server kosong"))?)))
}

/// Kembalikan koneksi ke kumpulan, kecuali koneksinya putus.
fn done<T>(s: crate::account::PooledImap<'_>, r: Result<T, Error>) -> Result<T, Error> {
    if matches!(r, Err(Error::Offline(_))) {
        s.discard();
    }
    r
}

async fn inspect(a: &Active, kind: Kind, folder: &str) -> Result<State, Error> {
    if a.is_ews() {
        return ews_state(&a.ews()?, kind, folder).await;
    }
    if a.mail().is_some() {
        let mut s = a.imap().await?;
        let r = imap_state(&mut s, kind, folder).await;
        return done(s, r);
    }
    jmap_state(&a.session().await?, kind, folder).await
}

/// Folder yang diingat atau yang sudah ada dan layak, beserta daftar folder di server.
/// Folder email tersinkron yang namanya cocok untuk `kind`. Dipakai untuk tahu kapan perangkat lain baru
/// membuat folder Tasks atau Notes, tanpa menunggu jeda pencarian berikutnya.
pub fn seen(st: &Store, kind: Kind, ews: bool) -> Vec<String> {
    let names = kind.names(ews);
    let mut ids: Vec<String> = st
        .mailboxes()
        .unwrap_or_default()
        .into_iter()
        .filter(|m| m.role.is_none() && names.iter().any(|n| m.name.eq_ignore_ascii_case(n)))
        .map(|m| m.id)
        .collect();
    ids.sort();
    ids
}

async fn lookup(a: &Active, kind: Kind) -> Result<(Option<String>, Vec<Folder>), Error> {
    no_pop3(a)?;
    let list = folders(a).await?;
    let remembered = db(a).meta(kind.meta())?;
    if let Some(id) = remembered {
        if alive(&list, &id) {
            return Ok((Some(id), list));
        }
        db(a).remove_meta(kind.meta())?;
    }
    let prefixed = is_imap(a) && inbox_prefixed(&list);
    let avoid: Vec<String> = db(a).meta(&avoid_key(kind))?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let mut found = Vec::new();
    for name in kind.names(a.is_ews()) {
        for f in named(&list, name, prefixed) {
            let m = &f.mailbox;
            if avoid.contains(&m.id) {
                found.push((m.id.clone(), State::Foreign));
                continue;
            }
            let state = if f.selectable && m.role.is_none() { inspect(a, kind, &m.id).await? } else { State::Foreign };
            found.push((m.id.clone(), state));
        }
    }
    let id = choose(&found);
    if let Some(id) = &id {
        remember(&mut db(a), kind, id)?;
    }
    Ok((id, list))
}

fn is_imap(a: &Active) -> bool {
    a.mail().is_some() && !a.is_ews() && !a.is_pop3()
}

/// Folder yang diingat, atau folder yang sudah ada dan layak dipakai. Tidak pernah membuat folder.
pub async fn find(a: &Active, kind: Kind) -> Result<Option<String>, Error> {
    Ok(lookup(a, kind).await?.0)
}

/// Seperti `find`, tetapi membuat foldernya bila belum ada.
pub async fn ensure(a: &Active, kind: Kind) -> Result<String, Error> {
    let (found, list) = lookup(a, kind).await?;
    if let Some(id) = found {
        return Ok(id);
    }
    let prefixed = is_imap(a) && inbox_prefixed(&list);
    let names = kind.names(a.is_ews());
    let Some(name) = names.iter().find(|n| named(&list, n, prefixed).is_empty()) else {
        let last = names.last().copied().unwrap_or_default();
        return Err(Error::Rejected(format!("Folder {last} berisi email lain. Pindahkan emailnya dulu.")));
    };
    let parent = prefixed.then_some("INBOX");
    let id = match crate::commands::pst_create(a, parent, name).await {
        Ok(id) => id,
        Err(Error::Rejected(m)) => {
            // Mungkin baru saja dibuat dari tempat lain.
            if let Some(id) = lookup(a, kind).await?.0 {
                return Ok(id);
            }
            // Hanya ada INBOX: server mungkin mewajibkan folder di bawahnya.
            if !is_imap(a) || list.len() != 1 {
                return Err(Error::Rejected(m));
            }
            crate::commands::pst_create(a, Some("INBOX"), name).await?
        }
        Err(e) => return Err(e),
    };
    if id.is_empty() {
        return Err(rejected("Server tidak mengembalikan folder baru"));
    }
    remember(&mut db(a), kind, &id)?;
    Ok(id)
}

// ---------- pesan ----------

/// Semua id pesan di folder.
pub async fn list(a: &Active, folder: &str) -> Result<Vec<String>, Error> {
    no_pop3(a)?;
    if a.is_ews() {
        return ews_list(&a.ews()?, folder, usize::MAX).await;
    }
    if a.mail().is_some() {
        let mut s = a.imap().await?;
        let r = imap_list(&mut s, folder).await;
        return done(s, r);
    }
    jmap_list(&a.session().await?, folder, usize::MAX).await
}

/// Isi mentah pesan. Pesan yang sudah tidak ada dilewati.
pub async fn fetch(a: &Active, folder: &str, ids: &[String]) -> Result<Vec<(String, Vec<u8>)>, Error> {
    no_pop3(a)?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    if a.is_ews() {
        return ews_fetch(&a.ews()?, ids).await;
    }
    if a.mail().is_some() {
        let mut s = a.imap().await?;
        let r = imap_fetch(&mut s, folder, ids).await;
        return done(s, r);
    }
    jmap_fetch(&a.session().await?, ids).await
}

/// Unggah satu pesan (sudah dibaca). Mengembalikan id barunya. `uid` harus sama dengan header uid di `raw`.
pub async fn upload(a: &Active, folder: &str, raw: &[u8], kind: Kind, uid: &str) -> Result<String, Error> {
    no_pop3(a)?;
    if a.is_ews() {
        return crate::ews::import_one(&a.ews()?, folder, raw).await;
    }
    if a.mail().is_some() {
        let mut s = a.imap().await?;
        let r = imap_upload(&mut s, folder, raw, kind, uid).await;
        return done(s, r);
    }
    jmap_upload(&a.session().await?, folder, raw).await
}

/// Hapus permanen. Pemanggil wajib memastikan setiap id adalah item kita dengan uid yang sama.
/// Pesan yang sudah tidak ada dianggap selesai.
pub async fn delete(a: &Active, folder: &str, ids: &[String]) -> Result<(), Error> {
    no_pop3(a)?;
    if ids.is_empty() {
        return Ok(());
    }
    if a.is_ews() {
        return crate::ews::delete_items(&a.ews()?, ids).await;
    }
    if a.mail().is_some() {
        let mut s = a.imap().await?;
        let r = imap_delete(&mut s, folder, ids).await;
        return done(s, r);
    }
    jmap_delete(&a.session().await?, folder, ids).await
}

/// Nilai satu header dari pesan mentah, dengan baris lipatan disambung.
fn header(raw: &[u8], name: &str) -> Option<String> {
    let mut value: Option<String> = None;
    for line in raw.split(|b| *b == b'\n') {
        let line = String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line));
        if line.is_empty() {
            break;
        }
        if line.starts_with([' ', '\t']) {
            if let Some(v) = &mut value {
                v.push(' ');
                v.push_str(line.trim());
            }
            continue;
        }
        if value.is_some() {
            break;
        }
        value = line.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string());
    }
    value.map(|v| v.trim().to_string())
}

fn marker_of(kind: Kind, raw: &[u8]) -> String {
    header(raw, kind.marker().0).unwrap_or_default()
}

// ---------- JMAP ----------

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

/// Id email di folder, halaman demi halaman. Berhenti setelah melewati `cap`.
async fn jmap_list(s: &Session, folder: &str, cap: usize) -> Result<Vec<String>, Error> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut position = 0;
    loop {
        let r = s
            .call(
                "Email/query",
                json!({
                    "filter": { "inMailbox": folder },
                    "sort": [{ "property": "receivedAt", "isAscending": true }],
                    "position": position, "limit": PAGE, "calculateTotal": true,
                }),
            )
            .await?;
        let page = strings(&r["ids"]);
        position += page.len();
        // Server boleh memberi halaman lebih kecil dari `limit`, jadi akhir daftar dilihat dari total.
        let end = page.is_empty() || r["total"].as_u64().is_some_and(|t| position as u64 >= t);
        out.extend(page.into_iter().filter(|id| seen.insert(id.clone())));
        if end || out.len() > cap {
            return Ok(out);
        }
    }
}

async fn jmap_state(s: &Session, kind: Kind, folder: &str) -> Result<State, Error> {
    let ids = jmap_list(s, folder, CHECK_MAX).await?;
    if ids.len() > CHECK_MAX {
        return Ok(State::Foreign);
    }
    let prop = format!("header:{}:asText", kind.marker().0);
    let mut values = Vec::new();
    for chunk in ids.chunks(PAGE) {
        let r = s.call("Email/get", json!({ "ids": chunk, "properties": ["id", prop] })).await?;
        values.extend(r["list"].as_array().into_iter().flatten().map(|m| m[&prop].as_str().unwrap_or_default().to_string()));
        if state_of(kind, &values) == State::Foreign {
            return Ok(State::Foreign);
        }
    }
    if values.is_empty() && !ids.is_empty() {
        // Ada pesan tetapi tidak terbaca: jangan dianggap kosong.
        return Ok(State::Foreign);
    }
    Ok(state_of(kind, &values))
}

async fn jmap_fetch(s: &Session, ids: &[String]) -> Result<Vec<(String, Vec<u8>)>, Error> {
    let mut blobs = Vec::new();
    for chunk in ids.chunks(PAGE) {
        let r = s.call("Email/get", json!({ "ids": chunk, "properties": ["id", "blobId"] })).await?;
        blobs.extend(r["list"].as_array().into_iter().flatten().filter_map(|m| Some((m["id"].as_str()?.to_string(), m["blobId"].as_str()?.to_string()))));
    }
    let got: Vec<Option<(String, Vec<u8>)>> = futures_util::stream::iter(blobs)
        .map(|(id, blob)| async move {
            match s.download(&blob, "item.eml", "message/rfc822").await {
                Ok(raw) => Ok(Some((id, raw))),
                // Terhapus di antara dua permintaan.
                Err(Error::Rejected(m)) if m.starts_with("HTTP 404") => Ok(None),
                Err(e) => Err(e),
            }
        })
        .buffered(4)
        .try_collect()
        .await?;
    Ok(got.into_iter().flatten().collect())
}

/// Id email dari jawaban Email/import (kunci "e").
fn import_id(r: &Value) -> Result<String, Error> {
    if let Some(id) = crate::jmap::created_id(r, "e") {
        return Ok(id);
    }
    let e = &r["notCreated"]["e"];
    // Pesan yang persis sama sudah ada, mis. unggahan sebelumnya yang jawabannya hilang.
    if let Some(id) = e["existingId"].as_str().filter(|_| e["type"] == json!("alreadyExists")) {
        return Ok(id.to_string());
    }
    Err(set_error(e))
}

fn set_error(e: &Value) -> Error {
    Error::Rejected(format!("{} {}", e["type"].as_str().unwrap_or("error"), e["description"].as_str().unwrap_or("")).trim().to_string())
}

async fn jmap_upload(s: &Session, folder: &str, raw: &[u8]) -> Result<String, Error> {
    let blob = s.upload(raw.to_vec(), "message/rfc822").await?;
    let r = s.call("Email/import", json!({ "emails": { "e": { "blobId": blob, "mailboxIds": { folder: true }, "keywords": { "$seen": true } } } })).await?;
    let id = import_id(&r)?;
    // Pesan yang sama sudah ada, mungkin di folder lain atau Sampah: pastikan ia juga ada di folder ini.
    if r["notCreated"]["e"]["type"] == json!("alreadyExists") {
        let u = s.call("Email/set", json!({ "update": { id.as_str(): { format!("mailboxIds/{folder}"): true } } })).await?;
        if u["updated"].get(id.as_str()).is_none() {
            return Err(set_error(&u["notUpdated"][id.as_str()]));
        }
    }
    Ok(id)
}

/// Argumen Email/set untuk membuang email dari folder: dihapus bila hanya ada di folder ini,
/// cukup dikeluarkan bila masih ada di folder lain, dan dibiarkan bila tidak ada di folder ini.
fn delete_args(list: &Value, folder: &str) -> Option<Value> {
    let mut destroy = Vec::new();
    let mut update = serde_json::Map::new();
    for m in list.as_array().into_iter().flatten() {
        let (Some(id), Some(boxes)) = (m["id"].as_str(), m["mailboxIds"].as_object()) else { continue };
        if !boxes.contains_key(folder) {
            continue;
        }
        if boxes.len() == 1 {
            destroy.push(json!(id));
        } else {
            update.insert(id.to_string(), json!({ format!("mailboxIds/{folder}"): null }));
        }
    }
    if destroy.is_empty() && update.is_empty() {
        return None;
    }
    Some(json!({ "destroy": destroy, "update": update }))
}

async fn jmap_delete(s: &Session, folder: &str, ids: &[String]) -> Result<(), Error> {
    for chunk in ids.chunks(PAGE) {
        let r = s.call("Email/get", json!({ "ids": chunk, "properties": ["id", "mailboxIds"] })).await?;
        let Some(args) = delete_args(&r["list"], folder) else { continue };
        let r = s.call("Email/set", args).await?;
        for key in ["notDestroyed", "notUpdated"] {
            if let Some(e) = r[key].as_object().into_iter().flat_map(|m| m.values()).find(|e| e["type"] != json!("notFound")) {
                return Err(set_error(e));
            }
        }
    }
    Ok(())
}

// ---------- IMAP ----------

fn imap_id(uv: u32, uid: u32) -> String {
    format!("{uv}:{uid}")
}

fn parse_imap_id(id: &str) -> Option<(u32, u32)> {
    let (uv, uid) = id.split_once(':')?;
    Some((uv.parse().ok()?, uid.parse().ok().filter(|u| *u > 0)?))
}

/// UID dari daftar id. Ditolak seluruhnya bila ada id dengan UIDVALIDITY lain:
/// UID yang sama sekarang bisa menunjuk pesan yang berbeda.
fn uids_for(ids: &[String], uv: Option<u32>) -> Result<Vec<u32>, Error> {
    ids.iter()
        .map(|id| match parse_imap_id(id) {
            Some((v, uid)) if Some(v) == uv => Ok(uid),
            _ => Err(rejected("Isi folder di server berubah. Sinkronkan dulu, lalu coba lagi.")),
        })
        .collect()
}

async fn imap_list(s: &mut ImapSession, folder: &str) -> Result<Vec<String>, Error> {
    let mbox = s.examine(folder).await.map_err(imap_err)?;
    if mbox.exists == 0 {
        return Ok(Vec::new());
    }
    let uv = mbox.uid_validity.unwrap_or(0);
    // Pesan bertanda \Deleted sudah kita hapus, hanya belum dibersihkan server.
    let mut uids: Vec<u32> = s.uid_search("UNDELETED").await.map_err(imap_err)?.into_iter().collect();
    uids.sort_unstable();
    Ok(uids.into_iter().map(|u| imap_id(uv, u)).collect())
}

/// Header terpilih tiap UID di folder yang sedang terbuka.
async fn imap_headers(s: &mut ImapSession, uids: &[u32], fields: &str) -> Result<Vec<(u32, Vec<u8>)>, Error> {
    let mut out = Vec::new();
    for chunk in uids.chunks(500) {
        let list: Vec<_> = s
            .uid_fetch(crate::imap::uid_set(chunk), format!("(UID BODY.PEEK[HEADER.FIELDS ({fields})])"))
            .await
            .map_err(imap_err)?
            .try_collect()
            .await
            .map_err(imap_err)?;
        out.extend(list.iter().filter_map(|f| Some((f.uid?, f.header().or_else(|| f.body()).unwrap_or_default().to_vec()))));
    }
    Ok(out)
}

async fn imap_state(s: &mut ImapSession, kind: Kind, folder: &str) -> Result<State, Error> {
    let mbox = s.examine(folder).await.map_err(imap_err)?;
    if mbox.exists == 0 {
        return Ok(State::Empty);
    }
    if mbox.exists as usize > CHECK_MAX {
        return Ok(State::Foreign);
    }
    let uids: Vec<u32> = s.uid_search("ALL").await.map_err(imap_err)?.into_iter().collect();
    let heads = imap_headers(s, &uids, MARKER_FIELDS).await?;
    if heads.is_empty() {
        // Ada pesan tetapi tidak terbaca: jangan dianggap kosong.
        return Ok(State::Foreign);
    }
    Ok(state_of(kind, &heads.iter().map(|(_, h)| marker_of(kind, h)).collect::<Vec<_>>()))
}

async fn imap_fetch(s: &mut ImapSession, folder: &str, ids: &[String]) -> Result<Vec<(String, Vec<u8>)>, Error> {
    let mbox = s.examine(folder).await.map_err(imap_err)?;
    let uids = uids_for(ids, mbox.uid_validity.or(Some(0)))?;
    let uv = mbox.uid_validity.unwrap_or(0);
    let mut out = Vec::new();
    for chunk in uids.chunks(FETCH_CHUNK) {
        let list: Vec<_> = s.uid_fetch(crate::imap::uid_set(chunk), "(UID BODY.PEEK[])").await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
        out.extend(list.iter().filter_map(|f| Some((imap_id(uv, f.uid.filter(|u| chunk.contains(u))?), f.body()?.to_vec()))));
    }
    Ok(out)
}

async fn imap_upload(s: &mut ImapSession, folder: &str, raw: &[u8], kind: Kind, uid: &str) -> Result<String, Error> {
    s.append(folder, Some("(\\Seen)"), None, raw).await.map_err(imap_err)?;
    let mbox = s.examine(folder).await.map_err(imap_err)?;
    let name = kind.uid_header();
    let mut uids: Vec<u32> = Vec::new();
    if !uid.is_empty() && uid.is_ascii() && !uid.chars().any(|c| c.is_ascii_control()) {
        uids = match s.uid_search(format!("HEADER {name} {}", crate::imap::quote(uid))).await.map_err(imap_err) {
            Ok(hits) => hits.into_iter().collect(),
            Err(Error::Rejected(_)) => Vec::new(),
            Err(e) => return Err(e),
        };
    }
    if uids.is_empty() {
        // Server tidak bisa mencari header ini: periksa pesan terbaru saja.
        uids = s.uid_search("ALL").await.map_err(imap_err)?.into_iter().collect();
        uids.sort_unstable_by(|a, b| b.cmp(a));
        uids.truncate(50);
    }
    // Pencarian HEADER mencocokkan potongan teks, jadi nilainya dipastikan sama persis.
    let heads = imap_headers(s, &uids, name).await?;
    let found = heads.iter().filter(|(_, h)| header(h, name).as_deref() == Some(uid)).map(|(u, _)| *u).max();
    found.map(|u| imap_id(mbox.uid_validity.unwrap_or(0), u)).ok_or_else(|| rejected("Pesan terunggah, tetapi tidak ditemukan di server"))
}

async fn imap_delete(s: &mut ImapSession, folder: &str, ids: &[String]) -> Result<(), Error> {
    let uidplus = crate::imap::caps(s).await.uidplus;
    let mbox = s.select(folder).await.map_err(imap_err)?;
    let uids = uids_for(ids, mbox.uid_validity)?;
    for chunk in uids.chunks(500) {
        let set = crate::imap::uid_set(chunk);
        let _: Vec<_> = s.uid_store(&set, "+FLAGS.SILENT (\\Deleted)").await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
        if uidplus {
            let _: Vec<_> = s.uid_expunge(&set).await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
        }
    }
    if !uidplus {
        // EXPUNGE biasa membersihkan semua pesan bertanda: hanya aman bila semuanya milik kita.
        let marked = s.uid_search("DELETED").await.map_err(imap_err)?;
        if !marked.is_empty() && marked.iter().all(|u| uids.contains(u)) {
            let _: Vec<_> = s.expunge().await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
        }
    }
    Ok(())
}

// ---------- EWS ----------

fn find_body(folder: &str, offset: usize) -> String {
    format!(
        r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="{PAGE}" Offset="{offset}" BasePoint="Beginning"/><m:ParentFolderIds><t:FolderId Id="{}"/></m:ParentFolderIds></m:FindItem>"#,
        esc(folder)
    )
}

/// Id di satu halaman FindItem dan apakah itu halaman terakhir.
fn find_page(root: &crate::ews::Node) -> (Vec<String>, bool) {
    let ids: Vec<String> = root
        .find("Items")
        .map(|items| items.children.iter().filter_map(|i| i.child("ItemId")?.attr("Id").map(str::to_string)).collect())
        .unwrap_or_default();
    let last = root.find("RootFolder").and_then(|f| f.attr("IncludesLastItemInRange")).map(|v| v == "true");
    let last = last.unwrap_or(ids.len() < PAGE) || ids.is_empty();
    (ids, last)
}

async fn ews_list(ews: &Ews, folder: &str, cap: usize) -> Result<Vec<String>, Error> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut offset = 0;
    loop {
        let (page, last) = find_page(&ews.tree(&find_body(folder, offset)).await?);
        offset += page.len();
        out.extend(page.into_iter().filter(|id| seen.insert(id.clone())));
        if last || out.len() > cap {
            return Ok(out);
        }
    }
}

fn get_body(ids: &[String]) -> String {
    let items: String = ids.iter().map(|i| format!(r#"<t:ItemId Id="{}"/>"#, esc(i))).collect();
    format!(r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:IncludeMimeContent>true</t:IncludeMimeContent></m:ItemShape><m:ItemIds>{items}</m:ItemIds></m:GetItem>"#)
}

/// Isi MIME dari jawaban GetItem. Satu pesan respons per id, berurutan; item yang hilang dilewati.
fn mimes(root: &crate::ews::Node, ids: &[String]) -> Result<Vec<(String, Vec<u8>)>, Error> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let mut msgs = Vec::new();
    root.find_all("GetItemResponseMessage", &mut msgs);
    if msgs.len() != ids.len() {
        return Err(rejected("Jawaban Exchange tidak lengkap"));
    }
    let mut out = Vec::new();
    for (m, id) in msgs.iter().zip(ids) {
        if m.attr("ResponseClass") != Some("Success") {
            if m.text_of("ResponseCode") == "ErrorItemNotFound" {
                continue;
            }
            return Err(Error::Rejected(format!("Exchange menolak: {}", m.text_of("MessageText"))));
        }
        let text: String = m.find("MimeContent").map(|n| n.text.split_whitespace().collect()).unwrap_or_default();
        let raw = STANDARD.decode(text).ok().filter(|r| !r.is_empty()).ok_or_else(|| rejected("Isi email tidak bisa dibaca"))?;
        out.push((id.clone(), raw));
    }
    Ok(out)
}

async fn ews_fetch(ews: &Ews, ids: &[String]) -> Result<Vec<(String, Vec<u8>)>, Error> {
    let mut out = Vec::new();
    for chunk in ids.chunks(FETCH_CHUNK) {
        match ews.call(&get_body(chunk)).await {
            Ok(xml) => out.extend(mimes(&crate::ews::parse_tree(&xml), chunk)?),
            // Kelompok berlampiran besar bisa kehabisan waktu: ambil satu per satu.
            Err(Error::Offline(_)) if chunk.len() > 1 => {
                for id in chunk.chunks(1) {
                    out.extend(mimes(&crate::ews::parse_tree(&ews.call(&get_body(id)).await?), id)?);
                }
            }
            Err(e) => return Err(e),
        }
    }
    Ok(out)
}

/// Penanda dibaca dari MIME, karena tidak semua server Exchange bisa mencari header buatan sendiri.
async fn ews_state(ews: &Ews, kind: Kind, folder: &str) -> Result<State, Error> {
    let ids = ews_list(ews, folder, CHECK_MAX).await?;
    if ids.len() > CHECK_MAX {
        return Ok(State::Foreign);
    }
    let mut state = State::Empty;
    for chunk in ids.chunks(FETCH_CHUNK) {
        let values: Vec<String> = ews_fetch(ews, chunk).await?.iter().map(|(_, raw)| marker_of(kind, raw)).collect();
        match state_of(kind, &values) {
            State::Foreign => return Ok(State::Foreign),
            State::Ours => state = State::Ours,
            State::Empty => {}
        }
    }
    Ok(state)
}

#[cfg(test)]
#[path = "pim_folder_tests.rs"]
mod tests;
