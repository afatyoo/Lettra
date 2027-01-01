//! Sinkronisasi akun IMAP ke cache yang sama dengan JMAP.
//!
//! Id folder adalah nama folder mentah di server (UTF-7 IMAP). Id email adalah
//! `i<UIDVALIDITY>.<UID>.<folder>`, jadi email yang dipindah mendapat id baru di folder tujuan.
use crate::jmap::Error;
use crate::mailconf::{ImapSession, MailConf};
use crate::store::{Body, Email, Mailbox, Op, Store};
use crate::sync::Db;
use futures_util::TryStreamExt;
use std::collections::{HashMap, HashSet};

/// Email terbaru yang diambil per folder saat pertama sync, dan per "muat lama".
const BATCH: usize = 200;
/// Batas UID yang flag-nya dicek ulang tiap sync, supaya folder raksasa tetap cepat.
const FLAG_CHECK: usize = 3000;
/// Header yang cukup untuk daftar email dan percakapan.
const HEADERS: &str = "BODY.PEEK[HEADER.FIELDS (FROM TO CC REPLY-TO SUBJECT DATE MESSAGE-ID REFERENCES IN-REPLY-TO CONTENT-TYPE)]";

fn db(d: &Db) -> std::sync::MutexGuard<'_, Store> {
    d.lock().unwrap_or_else(|p| p.into_inner())
}

pub(crate) fn imap_err(e: async_imap::error::Error) -> Error {
    match e {
        async_imap::error::Error::No(m) | async_imap::error::Error::Bad(m) => Error::Rejected(m.trim().to_string()),
        other => Error::Offline(other.to_string()),
    }
}

/// Jalankan perintah yang harus dijawab OK. Aliran jawaban async-imap untuk STORE dan EXPUNGE berhenti di baris terakhir
/// tanpa melihat statusnya, jadi penolakan server terlihat seperti berhasil.
async fn must(s: &mut ImapSession, cmd: String) -> Result<(), Error> {
    s.run_command_and_check_ok(cmd).await.map_err(imap_err)
}

async fn store_uids(s: &mut ImapSession, set: &str, query: &str) -> Result<(), Error> {
    must(s, format!("UID STORE {set} {query}")).await
}

/// UID SEARCH yang membedakan "tidak ada hasil" dari pencarian yang ditolak server.
pub(crate) async fn uid_search(s: &mut ImapSession, query: &str) -> Result<HashSet<u32>, Error> {
    use async_imap::imap_proto::{MailboxDatum, Response, Status};
    let id = s.run_command(format!("UID SEARCH {query}")).await.map_err(imap_err)?;
    let mut out = HashSet::new();
    loop {
        let Some(r) = s.read_response().await.map_err(|e| Error::Offline(e.to_string()))? else {
            return Err(Error::Offline("Server IMAP menutup koneksi".into()));
        };
        match r.parsed() {
            Response::MailboxData(MailboxDatum::Search(uids)) => out.extend(uids.iter().copied()),
            Response::Done { tag, status, outcome } if *tag == id => {
                return match status {
                    Status::Ok => Ok(out),
                    _ => Err(Error::Rejected(outcome.information.as_deref().unwrap_or("Server menolak pencarian").trim().to_string())),
                };
            }
            _ => {}
        }
    }
}

pub async fn connect(conf: &MailConf, password: &str) -> Result<ImapSession, Error> {
    crate::mailconf::imap_connect(&conf.incoming, password).await.map_err(|e| if e.auth { Error::Unauthorized } else { Error::Offline(e.message) })
}

// ---------- id ----------

pub fn email_id(uid_validity: u32, uid: u32, folder: &str) -> String {
    format!("i{uid_validity}.{uid}.{folder}")
}

/// (UIDVALIDITY, UID, folder) dari id email IMAP.
pub fn parse_id(id: &str) -> Option<(u32, u32, &str)> {
    let rest = id.strip_prefix('i')?;
    let mut it = rest.splitn(3, '.');
    let uv = it.next()?.parse().ok()?;
    let uid = it.next()?.parse().ok()?;
    Some((uv, uid, it.next().filter(|f| !f.is_empty())?))
}

/// Daftar UID ringkas untuk perintah IMAP: `1:5,9,12:13`.
pub fn uid_set(uids: &[u32]) -> String {
    let mut v: Vec<u32> = uids.to_vec();
    v.sort_unstable();
    v.dedup();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < v.len() {
        let start = v[i];
        let mut end = start;
        while i + 1 < v.len() && v[i + 1] == end + 1 {
            i += 1;
            end = v[i];
        }
        out.push(if start == end { start.to_string() } else { format!("{start}:{end}") });
        i += 1;
    }
    out.join(",")
}

/// String IMAP berkutip untuk perintah mentah (SEARCH). Perintah async-imap untuk folder sudah mengutip sendiri.
pub fn quote(name: &str) -> String {
    // Baris baru di dalam tanda kutip akan dibaca server sebagai perintah berikutnya.
    let name = name.replace(['\r', '\n', '\0'], "");
    format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
}

// ---------- folder ----------

fn role_of(name: &str, attrs: &[async_imap::types::NameAttribute<'_>]) -> Option<String> {
    use async_imap::types::NameAttribute as A;
    for a in attrs {
        let r = match a {
            A::Sent => "sent",
            A::Drafts => "drafts",
            A::Trash => "trash",
            A::Junk => "junk",
            A::Archive => "archive",
            _ => continue,
        };
        return Some(r.into());
    }
    if name.eq_ignore_ascii_case("INBOX") {
        return Some("inbox".into());
    }
    // Server tanpa SPECIAL-USE: tebak dari nama yang umum dipakai.
    let last = name.rsplit(['/', '.']).next().unwrap_or(name).to_ascii_lowercase();
    let r = match last.as_str() {
        "sent" | "sent items" | "sent messages" | "sent mail" | "terkirim" => "sent",
        "drafts" | "draft" => "drafts",
        "trash" | "deleted items" | "deleted messages" | "bin" | "sampah" => "trash",
        "junk" | "spam" | "junk e-mail" | "junk email" => "junk",
        "archive" | "archives" | "arsip" => "archive",
        _ => return None,
    };
    Some(r.into())
}

/// Urutan calon peran: tanda dari server, lalu folder teratas atau anak langsung Kotak Masuk, lalu yang lebih dalam.
fn role_rank(raw: &str, attrs: &[async_imap::types::NameAttribute<'_>], delimiter: Option<&str>) -> u8 {
    if role_of("", attrs).is_some() {
        return 0;
    }
    let path = display_name(raw, delimiter);
    let inner = match path.split_once('/') {
        Some((head, rest)) if head.eq_ignore_ascii_case("INBOX") => rest,
        _ => path.as_str(),
    };
    if inner.contains('/') { 2 } else { 1 }
}

/// Satu peran hanya untuk satu folder, yang urutannya paling kecil; sisanya folder biasa.
/// Tanpa ini "Cadangan/Trash" yang kebetulan disebut lebih dulu menjadi tempat sampah akun.
fn pick_roles(list: &[(Option<String>, u8)]) -> Vec<Option<String>> {
    let mut out: Vec<Option<String>> = vec![None; list.len()];
    let mut taken = HashSet::new();
    for want in 0..=2u8 {
        for (i, (role, rank)) in list.iter().enumerate() {
            if let Some(r) = role {
                if *rank == want && taken.insert(r.clone()) {
                    out[i] = Some(r.clone());
                }
            }
        }
    }
    out
}

/// Nama tampilan: UTF-7 IMAP diurai, pemisah folder diganti `/`.
pub fn display_name(raw: &str, delimiter: Option<&str>) -> String {
    let decoded = utf7_imap::decode_utf7_imap(raw.to_string());
    match delimiter {
        Some(d) if d != "/" && !d.is_empty() => decoded.replace(d, "/"),
        _ => decoded,
    }
}

/// Nama ujung dan kedalaman dari jalur "A/B/C". Anak Kotak Masuk ("INBOX/x") ditampilkan
/// satu tingkat di bawahnya.
pub fn leaf(path: &str) -> (String, u32) {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    match parts.last() {
        Some(last) if parts.len() > 1 => (last.to_string(), (parts.len() - 1) as u32),
        _ => (path.to_string(), 0),
    }
}

pub struct FolderInfo {
    pub mailbox: Mailbox,
    pub selectable: bool,
}

pub async fn folders(s: &mut ImapSession) -> Result<Vec<FolderInfo>, Error> {
    use async_imap::types::NameAttribute as A;
    let names: Vec<_> = s.list(Some(""), Some("*")).await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
    // INBOX selalu ada, jadi daftar kosong berarti server menolak menjawab. Jangan dianggap semua folder hilang.
    if names.is_empty() {
        return Err(Error::Rejected("Daftar folder tidak bisa dibaca".into()));
    }
    let mut out = Vec::new();
    let roles = pick_roles(&names.iter().map(|n| (role_of(n.name(), n.attributes()), role_rank(n.name(), n.attributes(), n.delimiter()))).collect::<Vec<_>>());
    for (n, role) in names.iter().zip(roles) {
        let raw = n.name().to_string();
        let selectable = !n.attributes().iter().any(|a| matches!(a, A::NoSelect));
        let sort = match role.as_deref() {
            Some("inbox") => 0,
            Some(_) => 1,
            None => 10,
        };
        out.push(FolderInfo {
            mailbox: {
                let path = display_name(&raw, n.delimiter());
                let (name, depth) = leaf(&path);
                Mailbox { id: raw.clone(), name, role, sort, depth, path, ..Default::default() }
            },
            selectable,
        });
    }
    Ok(out)
}

// ---------- email ----------

fn rfc3339(d: Option<chrono::DateTime<chrono::FixedOffset>>) -> String {
    d.map(|d| d.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)).unwrap_or_else(|| "1970-01-01T00:00:00Z".into())
}

/// Flag IMAP menjadi keyword gaya JMAP: \Seen → $seen, keyword lain apa adanya.
pub fn keywords(flags: impl Iterator<Item = String>) -> Vec<String> {
    flags
        .filter_map(|f| match f.as_str() {
            "\\Seen" => Some("$seen".into()),
            "\\Flagged" => Some("$flagged".into()),
            "\\Answered" => Some("$answered".into()),
            "\\Draft" => Some("$draft".into()),
            f if f.starts_with('\\') => None,
            f => Some(f.to_string()),
        })
        .collect()
}

fn flag_strings(f: &async_imap::types::Fetch) -> Vec<String> {
    use async_imap::types::Flag;
    f.flags()
        .map(|fl| match fl {
            Flag::Seen => "\\Seen".into(),
            Flag::Answered => "\\Answered".into(),
            Flag::Flagged => "\\Flagged".into(),
            Flag::Deleted => "\\Deleted".into(),
            Flag::Draft => "\\Draft".into(),
            Flag::Recent => "\\Recent".into(),
            Flag::MayCreate => "\\*".into(),
            Flag::Custom(c) => c.to_string(),
        })
        .collect()
}

pub(crate) async fn fetch_headers(s: &mut ImapSession, folder: &str, uv: u32, uids: &[u32]) -> Result<Vec<Email>, Error> {
    let mut out = Vec::new();
    let mut signed = Vec::new();
    for chunk in uids.chunks(100) {
        let query = format!("(UID FLAGS INTERNALDATE RFC822.SIZE {HEADERS})");
        let list: Vec<_> = s.uid_fetch(uid_set(chunk), &query).await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
        for f in &list {
            let Some(uid) = f.uid else { continue };
            let flags = flag_strings(f);
            if flags.iter().any(|x| x == "\\Deleted") {
                continue;
            }
            let raw = f.header().or_else(|| f.body()).unwrap_or_default();
            if crate::mime::is_signed(raw) {
                signed.push(uid);
            }
            out.push(crate::mime::email_from(raw, &email_id(uv, uid, folder), folder, &rfc3339(f.internal_date()), f.size.unwrap_or(0) as u64, keywords(flags.into_iter())));
        }
    }
    // Email bertanda tangan: ada tidaknya lampiran terlihat dari bagian pertamanya, bukan dari kepala emailnya.
    for chunk in signed.chunks(100) {
        let list: Vec<_> = s.uid_fetch(uid_set(chunk), "(UID BODY.PEEK[1.MIME])").await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
        for f in &list {
            let part = async_imap::imap_proto::SectionPath::Part(vec![1], Some(async_imap::imap_proto::MessageSection::Mime));
            let (Some(uid), Some(head)) = (f.uid, f.section(&part)) else { continue };
            let id = email_id(uv, uid, folder);
            if let Some(m) = out.iter_mut().find(|m| m.id == id) {
                m.has_attachment = crate::mime::head_has_attachment(head);
            }
        }
    }
    Ok(out)
}

/// Id email yang masih disebut aksi di antrean: jangan dihapus dari cache sebelum aksinya terkirim.
fn pending_ids(ops: &[Op]) -> HashSet<String> {
    ops.iter().filter_map(|o| o.payload["id"].as_str().map(str::to_string)).collect()
}

/// Sinkron satu folder. Mengembalikan email yang baru masuk cache, jumlah belum dibaca, jumlah seluruhnya,
/// dan apakah semua email barunya sudah diambil.
async fn sync_folder(s: &mut ImapSession, store: &Db, folder: &str, condstore: bool) -> Result<(Vec<Email>, u64, u64, bool), Error> {
    let mbox = s.examine(folder).await.map_err(imap_err)?;
    let modseq_key = format!("imap.modseq.{folder}");
    let top_key = format!("imap.top.{folder}");
    let since: Option<u64> = if condstore { db(store).meta(&modseq_key)?.and_then(|v| v.parse().ok()) } else { None };
    let uv = mbox.uid_validity.unwrap_or(0);
    let uv_key = format!("imap.uv.{folder}");
    let (local, pending, found) = {
        // Satu kunci untuk seluruh blok: meminta kunci kedua selagi yang pertama dipegang membuat sinkron macet.
        let mut st = db(store);
        if st.meta(&uv_key)?.and_then(|v| v.parse::<u32>().ok()) != Some(uv) {
            // UIDVALIDITY berubah: semua UID lama tidak berlaku lagi.
            let old: Vec<String> = st.emails_in(folder, 1_000_000)?.into_iter().map(|m| m.id).collect();
            st.delete_emails(&old)?;
            st.set_meta(&uv_key, &uv.to_string())?;
            st.set_meta(&top_key, "")?;
        }
        (st.emails_in(folder, 1_000_000)?, pending_ids(&st.ops()?), found_ids(&st, folder)?)
    };
    // Email yang sudah ditandai hapus tidak ditampilkan, jadi tidak ikut dihitung.
    let on_server: HashSet<u32> = if mbox.exists == 0 { HashSet::new() } else { uid_search(s, "UNDELETED").await? };
    if on_server.is_empty() && mbox.exists > 0 && uid_search(s, "ALL").await?.is_empty() {
        // Daftar yang tidak terbaca bukan folder kosong: email lokalnya jangan dibuang.
        return Err(Error::Rejected("Daftar email di folder ini tidak bisa dibaca".into()));
    }

    // Email lokal yang id-nya bukan milik folder ini (sisa pindah) atau sudah hilang dari server.
    let mut known: HashMap<u32, Email> = HashMap::new();
    let mut gone = Vec::new();
    for m in local {
        match parse_id(&m.id) {
            Some((v, uid, f)) if v == uv && f == folder && on_server.contains(&uid) => {
                known.insert(uid, m);
            }
            _ if pending.contains(&m.id) => {}
            _ => gone.push(m.id),
        }
    }
    if !gone.is_empty() {
        db(store).delete_emails(&gone)?;
    }

    // Flag email yang sudah dikenal (terbaru dulu, dibatasi).
    // Dengan CONDSTORE cukup minta email yang flag-nya berubah sejak sync terakhir.
    let queries: Vec<(String, String)> = match since {
        Some(n) if !known.is_empty() => vec![("1:*".into(), format!("(UID FLAGS) (CHANGEDSINCE {n})"))],
        _ => {
            let mut known_uids: Vec<u32> = known.keys().copied().collect();
            known_uids.sort_unstable_by(|a, b| b.cmp(a));
            known_uids.truncate(FLAG_CHECK);
            known_uids.chunks(500).map(|c| (uid_set(c), "(UID FLAGS)".to_string())).collect()
        }
    };
    let mut changed = Vec::new();
    // Perubahan pada email yang pindahnya belum terkirim diminta lagi di putaran berikutnya.
    let mut skipped = false;
    for (set, query) in queries {
        let list: Vec<_> = s.uid_fetch(set, query).await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
        for f in &list {
            let Some(uid) = f.uid else { continue };
            let Some(m) = known.get(&uid) else {
                // Di layar sudah pindah, di server masih di sini.
                skipped |= pending.contains(&email_id(uv, uid, folder));
                continue;
            };
            let kw = keywords(flag_strings(f).into_iter());
            let unread = !kw.iter().any(|k| k == "$seen");
            let flagged = kw.iter().any(|k| k == "$flagged");
            if m.unread != unread || m.flagged != flagged || m.keywords != kw {
                let mut m = m.clone();
                m.unread = unread;
                m.flagged = flagged;
                m.keywords = kw;
                changed.push(m);
            }
        }
    }

    // Email baru (UID di atas yang dikenal), plus celah di rentang yang sudah dikenal: misalnya
    // email yang batal dipindah. Folder kosong mengambil batch terbaru saja.
    // Email dari pencarian tidak ikut menentukan rentang.
    let range = || known.iter().filter(|(_, m)| !found.contains(&m.id)).map(|(u, _)| *u);
    let max_known = range().max().unwrap_or(0);
    let min_known = range().min().unwrap_or(u32::MAX);
    let is_new = |u: u32| match known.get(&u) {
        // Email baru yang lebih dulu ditemukan pencarian tetap diberitahukan.
        Some(m) => u > max_known && found.contains(&m.id) && !pending.contains(&m.id),
        // Yang masih menunggu dipindah tetap di folder ini di server, tapi tidak lagi di layar.
        None => (u > max_known || u >= min_known) && !pending.contains(&email_id(uv, u, folder)),
    };
    let mut fresh_uids: Vec<u32> = on_server.iter().copied().filter(|u| is_new(*u)).collect();
    fresh_uids.sort_unstable_by(|a, b| b.cmp(a));
    // Unduhan pertama memang dibatasi; di atas itu, sisanya menyusul di putaran berikutnya.
    let mut complete = !skipped && (max_known == 0 || fresh_uids.len() <= BATCH);
    fresh_uids.truncate(BATCH);
    let fresh = fetch_headers(s, folder, uv, &fresh_uids).await?;
    // Pengambilan yang ditolak server tidak terlihat sebagai galat: yang belum terambil dicoba lagi.
    complete &= fresh.len() >= fresh_uids.len();
    {
        let mut st = db(store);
        crate::ops::from_server(&mut st, &changed)?;
        crate::ops::from_server(&mut st, &fresh)?;
        prune_found(&st, folder, uv, fresh_uids.iter().copied().min().unwrap_or(u32::MAX).min(min_known))?;
    }
    let total = on_server.len() as u64;
    let unread = match uid_search(s, "UNSEEN UNDELETED").await {
        Ok(u) => u.len() as u64,
        Err(Error::Rejected(_)) => 0,
        // Koneksi putus: jangan catat folder ini sebagai selesai dengan jumlah yang salah.
        Err(e) => return Err(e),
    };
    if let Some(m) = mbox.highest_modseq.filter(|_| condstore && !skipped) {
        db(store).set_meta(&modseq_key, &m.to_string())?;
    }
    // UID tertinggi yang pernah ada di folder ini. Tanpa catatan ini, folder yang dikosongkan
    // pengguna tidak bisa dibedakan dari folder yang belum pernah disinkron.
    let seen: Option<u32> = db(store).meta(&top_key)?.and_then(|v| v.parse().ok());
    let top = on_server.iter().copied().max().unwrap_or(0).max(mbox.uid_next.unwrap_or(0).saturating_sub(1));
    db(store).set_meta(&top_key, &top.max(seen.unwrap_or(0)).to_string())?;
    let fresh = match (max_known, seen) {
        // Saat pertama sync semua email "baru"; jangan dianggap email masuk untuk notifikasi.
        (0, None) => Vec::new(),
        (0, Some(seen)) => fresh.into_iter().filter(|m| parse_id(&m.id).is_some_and(|(_, uid, _)| uid > seen)).collect(),
        _ => fresh,
    };
    Ok((fresh, unread, total, complete))
}

/// Sinkron folder dan email. Email baru (untuk notifikasi) dikembalikan.
pub async fn sync(s: &mut ImapSession, store: &Db) -> Result<Vec<Email>, Error> {
    let mut list = folders(s).await?;
    // Folder Tugas dan Catatan tidak disinkron sebagai email.
    let hide = crate::pim_folder::hidden(&db(store));
    list.retain(|f| !hide.contains(&f.mailbox.id));
    let condstore = s.capabilities().await.map(|c| c.has_str("CONDSTORE") || c.has_str("QRESYNC")).unwrap_or(false);
    // Tanpa CONDSTORE, perubahan flag tidak terlihat di STATUS: periksa penuh tiap 10 putaran.
    let round: u64 = db(store).meta("imap.round")?.and_then(|v| v.parse().ok()).unwrap_or(0) + 1;
    db(store).set_meta("imap.round", &round.to_string())?;
    let full = round % 10 == 1;
    let old: HashMap<String, Mailbox> = db(store).mailboxes()?.into_iter().map(|m| (m.id.clone(), m)).collect();
    let mut boxes = Vec::new();
    let mut fresh = Vec::new();
    for f in list {
        let mut mb = f.mailbox;
        if f.selectable {
            // Folder yang tidak berubah (STATUS sama) dilewati tanpa EXAMINE.
            let items = if condstore { "(MESSAGES UIDNEXT UIDVALIDITY UNSEEN HIGHESTMODSEQ)" } else { "(MESSAGES UIDNEXT UIDVALIDITY UNSEEN)" };
            let sig = s.status(&mb.id, items).await.ok().map(|m| format!("{:?}:{:?}:{}:{:?}:{:?}", m.uid_validity, m.uid_next, m.exists, m.unseen, m.highest_modseq));
            let sig_key = format!("imap.sig.{}", mb.id);
            let same = sig.is_some() && db(store).meta(&sig_key)? == sig && (condstore || !full);
            if let (true, Some(prev)) = (same, old.get(&mb.id)) {
                mb.unread = prev.unread;
                mb.total = prev.total;
                boxes.push(mb);
                continue;
            }
            match sync_folder(s, store, &mb.id, condstore).await {
                Ok((new, unread, total, complete)) => {
                    fresh.extend(new);
                    mb.unread = unread;
                    mb.total = total;
                    if let Some(sig) = sig.as_ref().filter(|_| complete) {
                        db(store).set_meta(&sig_key, sig)?;
                    }
                }
                // Satu folder yang bermasalah tidak menghentikan folder lain.
                Err(Error::Rejected(_)) => {
                    if let Some(prev) = old.get(&mb.id) {
                        mb.unread = prev.unread;
                        mb.total = prev.total;
                    }
                }
                Err(e) => return Err(e),
            }
        }
        boxes.push(mb);
    }
    // Folder yang hilang dari server: email lokalnya ikut dibuang.
    {
        let mut st = db(store);
        let ids: HashSet<String> = boxes.iter().map(|b| b.id.clone()).collect();
        for old in st.mailboxes()? {
            if !ids.contains(&old.id) {
                let gone: Vec<String> = st.emails_in(&old.id, 1_000_000)?.into_iter().map(|m| m.id).collect();
                st.delete_emails(&gone)?;
            }
        }
        st.replace_mailboxes(&boxes)?;
    }
    Ok(fresh)
}

/// Sinkron satu folder saja, mis. saat dibuka pengguna (IDLE hanya menjaga Kotak Masuk).
pub async fn sync_one(s: &mut ImapSession, store: &Db, folder: &str) -> Result<usize, Error> {
    let condstore = s.capabilities().await.map(|c| c.has_str("CONDSTORE") || c.has_str("QRESYNC")).unwrap_or(false);
    let (fresh, unread, total, _) = sync_folder(s, store, folder, condstore).await?;
    let mut st = db(store);
    let mut boxes = st.mailboxes()?;
    if let Some(b) = boxes.iter_mut().find(|b| b.id == folder) {
        b.unread = unread;
        b.total = total;
    }
    st.replace_mailboxes(&boxes)?;
    Ok(fresh.len())
}

/// Ambil batch email yang lebih lama dari yang ada di cache.
pub async fn older(s: &mut ImapSession, store: &Db, folder: &str) -> Result<usize, Error> {
    let mbox = s.examine(folder).await.map_err(imap_err)?;
    let uv = mbox.uid_validity.unwrap_or(0);
    let min_known = {
        let st = db(store);
        let found = found_ids(&st, folder)?;
        st.emails_in(folder, 1_000_000)?.iter().filter(|m| !found.contains(&m.id)).filter_map(|m| parse_id(&m.id)).filter(|(v, _, f)| *v == uv && *f == folder).map(|(_, u, _)| u).min()
    };
    let Some(min) = min_known else { return Ok(0) };
    if min <= 1 {
        return Ok(0);
    }
    let mut uids: Vec<u32> = uid_search(s, &format!("UID 1:{} UNDELETED", min - 1)).await?.into_iter().collect();
    uids.sort_unstable_by(|a, b| b.cmp(a));
    uids.truncate(BATCH);
    let list = fetch_headers(s, folder, uv, &uids).await?;
    let mut st = db(store);
    crate::ops::from_server(&mut st, &list)?;
    prune_found(&st, folder, uv, uids.last().copied().unwrap_or(min))?;
    Ok(list.len())
}

/// Email lengkap mentah dari server.
pub async fn raw(s: &mut ImapSession, id: &str) -> Result<Vec<u8>, Error> {
    let (uv, uid, folder) = parse_id(id).ok_or_else(|| Error::Rejected("Email tidak ditemukan".into()))?;
    let mbox = s.examine(folder).await.map_err(imap_err)?;
    if mbox.uid_validity.unwrap_or(0) != uv {
        return Err(Error::Rejected("Email tidak ditemukan".into()));
    }
    let list: Vec<_> = s.uid_fetch(uid.to_string(), "BODY.PEEK[]").await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
    list.iter().find_map(|f| f.body().map(<[u8]>::to_vec)).ok_or_else(|| Error::Rejected("Email tidak ditemukan".into()))
}

/// Header satu email saja.
pub async fn header(s: &mut ImapSession, id: &str) -> Result<Vec<u8>, Error> {
    let gone = || Error::Rejected("Email tidak ditemukan".into());
    let (uid, _) = select_for(s, id).await?.ok_or_else(gone)?;
    let list: Vec<_> = s.uid_fetch(uid.to_string(), "BODY.PEEK[HEADER]").await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
    list.iter().find_map(|f| f.header().map(<[u8]>::to_vec)).ok_or_else(gone)
}

pub async fn mark(s: &mut ImapSession, id: &str, flag: &str) -> Result<(), Error> {
    match select_for(s, id).await? {
        Some((uid, _)) => store_flag(s, uid, flag, true).await,
        None => Ok(()),
    }
}

/// Pemakaian penyimpanan. Kosong bila server tidak mendukung QUOTA.
pub async fn quota(s: &mut ImapSession) -> Result<Vec<crate::quota::QuotaInfo>, Error> {
    use async_imap::types::QuotaResourceName;
    if !s.capabilities().await.map_err(imap_err)?.has_str("QUOTA") {
        return Ok(Vec::new());
    }
    let (_, list) = s.get_quota_root("INBOX").await.map_err(imap_err)?;
    // Satuan STORAGE adalah 1024 byte.
    Ok(list.into_iter().flat_map(|q| q.resources).filter(|r| matches!(r.name, QuotaResourceName::Storage)).map(|r| crate::quota::QuotaInfo {
        used: r.usage * 1024,
        limit: Some(r.limit * 1024).filter(|n| *n > 0),
        name: "Penyimpanan".into(),
    }).collect())
}

/// Email di atas ukuran ini diambil per bagian: teks dan gambar tertanam saja, lampiran nanti.
const PARTIAL_FROM: u64 = 512 * 1024;

/// Satu bagian daun dari BODYSTRUCTURE.
#[derive(Debug, Clone, PartialEq)]
pub struct Leaf {
    pub section: String,
    pub mime: String,
    pub charset: Option<String>,
    pub encoding: String,
    pub name: Option<String>,
    pub cid: Option<String>,
    pub size: u64,
    pub attachment: bool,
    /// Subjenis multipart yang membungkusnya, dari yang terluar.
    pub within: Vec<String>,
}

/// Nama berkas dari parameter BODYSTRUCTURE, diurai seperti di email utuh: `=?UTF-8?B?…?=`, `filename*`, dan potongannya.
fn file_name(common: &async_imap::imap_proto::BodyContentCommon<'_>) -> Option<String> {
    use mail_parser::MimeHeaders;
    let line = |head: &str, params: &async_imap::imap_proto::BodyParams<'_>| {
        let mut out = head.to_string();
        for (k, v) in params.iter().flatten() {
            let k: String = k.chars().filter(|c| c.is_ascii_graphic() && !";=\"".contains(*c)).collect();
            out.push_str(&format!("; {k}={}", quote(v)));
        }
        out + "\r\n"
    };
    let mut head = line("Content-Type: application/octet-stream", &common.ty.params);
    if let Some(d) = &common.disposition {
        head.push_str(&line("Content-Disposition: attachment", &d.params));
    }
    head.push_str("\r\n");
    let m = mail_parser::MessageParser::default().parse_headers(head.as_bytes())?;
    let name = m.parts.first()?.attachment_name()?.trim().to_string();
    (!name.is_empty()).then_some(name)
}

fn param(p: &async_imap::imap_proto::BodyParams<'_>, key: &str) -> Option<String> {
    p.as_ref()?.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.to_string())
}

/// Daftar bagian daun beserta nomor seksinya (1, 1.2, 2, ...).
pub fn leaves(b: &async_imap::imap_proto::BodyStructure<'_>, path: &[u32], within: &[String], out: &mut Vec<Leaf>) {
    use async_imap::imap_proto::{BodyStructure as B, ContentEncoding as E};
    let (common, other, is_text) = match b {
        B::Multipart { common, bodies, .. } => {
            let kind: String = common.ty.subtype.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
            let within = [within, &[kind.to_ascii_lowercase()]].concat();
            for (i, child) in bodies.iter().enumerate() {
                let mut p = path.to_vec();
                p.push(i as u32 + 1);
                leaves(child, &p, &within, out);
            }
            return;
        }
        B::Text { common, other, .. } => (common, other, true),
        B::Basic { common, other, .. } | B::Message { common, other, .. } => (common, other, false),
    };
    let section = if path.is_empty() { "1".to_string() } else { path.iter().map(u32::to_string).collect::<Vec<_>>().join(".") };
    let mime = format!("{}/{}", common.ty.ty, common.ty.subtype).to_ascii_lowercase();
    let disposition = common.disposition.as_ref();
    let declared_attachment = disposition.map(|d| d.ty.eq_ignore_ascii_case("attachment")).unwrap_or(false);
    let encoding = match &other.transfer_encoding {
        E::Base64 => "base64".to_string(),
        E::QuotedPrintable => "quoted-printable".to_string(),
        E::SevenBit => "7bit".to_string(),
        E::EightBit => "8bit".to_string(),
        E::Binary => "binary".to_string(),
        E::Other(o) => o.to_string(),
    };
    // Sama dengan mail-parser untuk email utuh: teks bernama, atau bagian kedua dan seterusnya di multipart/related, adalah lampiran.
    let named = common.ty.params.iter().flatten().any(|(k, _)| k.split('*').next().is_some_and(|k| k.eq_ignore_ascii_case("name")));
    let parent = within.last().map(String::as_str).unwrap_or_default();
    let in_body = parent == "alternative" || path.last().is_none_or(|n| *n == 1) || (parent != "related" && !named);
    let body_text = is_text && !declared_attachment && in_body && (mime == "text/plain" || mime == "text/html");
    out.push(Leaf {
        section,
        mime,
        charset: param(&common.ty.params, "charset"),
        encoding,
        name: file_name(common),
        cid: other.id.as_deref().map(crate::sanitize::cid_key).filter(|c| !c.is_empty()),
        size: other.octets as u64,
        attachment: !body_text,
        within: within.to_vec(),
    });
}

/// Satu bagian MIME buatan dari isi seksi yang diambil, agar bisa diurai mail-parser.
fn part_bytes(l: &Leaf, data: &[u8]) -> Vec<u8> {
    let mut h = format!("Content-Type: {}", l.mime);
    if let Some(c) = &l.charset {
        h.push_str(&format!("; charset=\"{}\"", c.replace('"', "")));
    }
    h.push_str(&format!("\r\nContent-Transfer-Encoding: {}\r\n", l.encoding));
    if let Some(c) = &l.cid {
        h.push_str(&format!("Content-ID: <{c}>\r\nContent-Disposition: inline\r\n"));
    }
    h.push_str("\r\n");
    let mut out = h.into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\r\n");
    out
}

/// Rangkai lagi bagian yang diambil dengan susunan multipart aslinya, supaya isi dan pilihannya (teks atau HTML)
/// dipilih persis seperti email utuh. `parts` urut seperti di email.
fn assemble(parts: &[(Leaf, Vec<u8>)]) -> Vec<u8> {
    // Akhiran "-x" mencegah pembatas induk menjadi awalan pembatas anaknya.
    let mark = |p: &[&str]| format!("lettra-{}-x", p.join("."));
    let mut out = b"MIME-Version: 1.0\r\n".to_vec();
    let mut open: Vec<Vec<&str>> = Vec::new();
    for (l, data) in parts {
        let path: Vec<&str> = l.section.split('.').collect();
        let want: Vec<Vec<&str>> = (0..l.within.len()).map(|k| path.iter().take(k).copied().collect()).collect();
        let same = open.iter().zip(&want).take_while(|(a, b)| a == b).count();
        while open.len() > same {
            if let Some(p) = open.pop() {
                out.extend_from_slice(format!("--{}--\r\n", mark(&p)).as_bytes());
            }
        }
        for (kind, p) in l.within.iter().zip(want).skip(same) {
            if let Some(parent) = open.last() {
                out.extend_from_slice(format!("--{}\r\n", mark(parent)).as_bytes());
            }
            out.extend_from_slice(format!("Content-Type: multipart/{kind}; boundary=\"{}\"\r\n\r\n", mark(&p)).as_bytes());
            open.push(p);
        }
        if let Some(parent) = open.last() {
            out.extend_from_slice(format!("--{}\r\n", mark(parent)).as_bytes());
        }
        out.extend_from_slice(&part_bytes(l, data));
    }
    while let Some(p) = open.pop() {
        out.extend_from_slice(format!("--{}--\r\n", mark(&p)).as_bytes());
    }
    out
}

/// Susun isi email dari header dan bagian yang diambil. Lampiran hanya dicatat (unduh nanti).
pub fn body_from_parts(id: &str, header: &[u8], all: &[Leaf], fetched: &[(Leaf, Vec<u8>)]) -> Option<Body> {
    let meta = crate::mime::body_from(header, "")?;
    let mut b = crate::mime::body_from(&assemble(fetched), "")?;
    b.message_id = meta.message_id;
    b.receipt_requested = meta.receipt_requested;
    b.unsubscribe = meta.unsubscribe;
    b.attachments = all
        .iter()
        .filter(|l| l.attachment)
        .map(|l| crate::store::Attachment {
            blob_id: format!("imap:{id}:s{}", l.section),
            name: l.name.clone().unwrap_or_else(|| "lampiran".into()),
            mime: l.mime.clone(),
            // Ukuran base64 di server sekitar 4/3 ukuran berkas.
            size: if l.encoding == "base64" { l.size * 3 / 4 } else { l.size },
            cid: l.cid.clone(),
        })
        .collect();
    Some(b)
}

async fn body_partial(s: &mut ImapSession, id: &str) -> Result<Body, Error> {
    let gone = || Error::Rejected("Email tidak ditemukan".into());
    let (uv, uid, folder) = parse_id(id).ok_or_else(gone)?;
    let mbox = s.examine(folder).await.map_err(imap_err)?;
    if mbox.uid_validity.unwrap_or(0) != uv {
        return Err(gone());
    }
    let list: Vec<_> = s.uid_fetch(uid.to_string(), "(BODYSTRUCTURE BODY.PEEK[HEADER])").await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
    let f = list.first().ok_or_else(gone)?;
    let mut all = Vec::new();
    leaves(f.bodystructure().ok_or_else(gone)?, &[], &[], &mut all);
    let header = f.header().ok_or_else(gone)?.to_vec();
    let want: Vec<Leaf> = all.iter().filter(|l| !l.attachment || (l.cid.is_some() && l.mime.starts_with("image/") && l.size as usize <= 1_400_000)).cloned().collect();
    let mut fetched = Vec::new();
    if !want.is_empty() {
        let items = want.iter().map(|l| format!("BODY.PEEK[{}]", l.section)).collect::<Vec<_>>().join(" ");
        let got: Vec<_> = s.uid_fetch(uid.to_string(), format!("({items})")).await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
        for l in want {
            let path = async_imap::imap_proto::SectionPath::Part(l.section.split('.').filter_map(|n| n.parse().ok()).collect(), None);
            if let Some(d) = got.iter().find_map(|g| g.section(&path)) {
                fetched.push((l, d.to_vec()));
            }
        }
    }
    body_from_parts(id, &header, &all, &fetched).ok_or_else(|| Error::Rejected("Isi email tidak bisa dibaca".into()))
}

/// Isi email: dari cache, atau diunduh lalu disimpan. Pratinjau di daftar ikut diisi.
pub async fn body(a: &crate::account::Active, id: &str) -> Result<Body, Error> {
    let first = body_with(&mut *a.imap().await?, &a.db, id, false).await;
    match first {
        // Daftar bagiannya tidak bisa dibaca dengan aman. Unduh utuh lewat koneksi baru: yang tadi sudah rusak.
        Err(Error::Offline(m)) if m.contains(crate::mailconf::TOO_DEEP) => body_with(&mut *a.imap().await?, &a.db, id, true).await,
        other => other,
    }
}

async fn body_with(s: &mut ImapSession, store: &Db, id: &str, whole: bool) -> Result<Body, Error> {
    if let Some(b) = db(store).body(id)? {
        return Ok(b);
    }
    let big = db(store).email(id)?.map(|m| m.size > PARTIAL_FROM).unwrap_or(false);
    let b = if big && !whole {
        body_partial(s, id).await?
    } else {
        let bytes = raw(s, id).await?;
        crate::mime::body_from(&bytes, &format!("imap:{id}:")).ok_or_else(|| Error::Rejected("Isi email tidak bisa dibaca".into()))?
    };
    let mut st = db(store);
    st.set_body(id, &b)?;
    if let Some(mut m) = st.email(id)? {
        if m.preview.is_empty() && !m.encrypted {
            m.preview = crate::mime::preview_of(&b.text);
            if crate::mime::is_inline_pgp(&m.preview) {
                (m.encrypted, m.preview) = (true, String::new());
            }
            st.upsert_emails(&[m])?;
        }
    }
    Ok(b)
}

/// Lampiran dari blob id `imap:<email id>:<nomor>`.
pub async fn attachment(s: &mut ImapSession, blob_id: &str) -> Result<(String, String, Vec<u8>), Error> {
    let rest = blob_id.strip_prefix("imap:").ok_or_else(|| Error::Rejected("Lampiran tidak ditemukan".into()))?;
    let (id, n) = rest.rsplit_once(':').ok_or_else(|| Error::Rejected("Lampiran tidak ditemukan".into()))?;
    if let Some(section) = n.strip_prefix('s') {
        return attachment_section(s, id, section).await;
    }
    let index: usize = n.parse().map_err(|_| Error::Rejected("Lampiran tidak ditemukan".into()))?;
    let bytes = raw(s, id).await?;
    crate::mime::attachment(&bytes, index).ok_or_else(|| Error::Rejected("Lampiran tidak ditemukan".into()))
}

/// Satu lampiran berdasarkan nomor seksi IMAP, tanpa mengunduh email utuh.
async fn attachment_section(s: &mut ImapSession, id: &str, section: &str) -> Result<(String, String, Vec<u8>), Error> {
    let gone = || Error::Rejected("Lampiran tidak ditemukan".into());
    if !section.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return Err(gone());
    }
    let (uv, uid, folder) = parse_id(id).ok_or_else(gone)?;
    let mbox = s.examine(folder).await.map_err(imap_err)?;
    if mbox.uid_validity.unwrap_or(0) != uv {
        return Err(gone());
    }
    let list: Vec<_> = s.uid_fetch(uid.to_string(), format!("(BODYSTRUCTURE BODY.PEEK[{section}])")).await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
    let f = list.first().ok_or_else(gone)?;
    let mut all = Vec::new();
    leaves(f.bodystructure().ok_or_else(gone)?, &[], &[], &mut all);
    let leaf = all.into_iter().find(|l| l.section == section).ok_or_else(gone)?;
    let path = async_imap::imap_proto::SectionPath::Part(section.split('.').filter_map(|n| n.parse().ok()).collect(), None);
    let data = f.section(&path).ok_or_else(gone)?;
    let bytes = crate::mime::decode_part(&leaf.encoding, data);
    Ok((leaf.name.unwrap_or_else(|| "lampiran".into()), leaf.mime, bytes))
}

/// Email yang diambil per folder dan seluruhnya dalam satu pencarian.
const FOUND_PER_FOLDER: usize = 100;
const FOUND_MAX: usize = 300;

/// Kriteria SEARCH untuk filter pencarian (folder dipilih terpisah). None: tidak bisa dinyatakan ke server IMAP.
/// `literal`: server menerima literal tanpa menunggu (LITERAL+). Carbonio dan Zimbra menolak huruf di luar ASCII dalam tanda kutip.
pub fn search_criteria(f: &crate::search::SearchFilter, literal: bool) -> Option<String> {
    let quote = |v: &str| if literal && !v.is_ascii() { format!("{{{}+}}\r\n{v}", v.len()) } else { quote(v) };
    let clean = |v: &str| v.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_string();
    let field = |v: &Option<String>| v.as_deref().map(clean).filter(|v| !v.is_empty()).map(|v| quote(&v));
    let mut out: Vec<String> = clean(&f.text).split_whitespace().take(10).map(|w| format!("TEXT {}", quote(w))).collect();
    out.extend(field(&f.from).map(|v| format!("FROM {v}")));
    out.extend(field(&f.to).map(|v| format!("OR TO {v} CC {v}")));
    out.extend(field(&f.subject).map(|v| format!("SUBJECT {v}")));
    if f.has_attachment {
        // Penanda yang sama dengan `mime::has_attachment` saat hanya header yang diambil.
        out.push("HEADER Content-Type \"multipart/mixed\"".into());
    }
    if f.unread {
        out.push("UNSEEN".into());
    }
    if f.flagged {
        out.push("FLAGGED".into());
    }
    for (key, day) in [("SINCE", &f.after), ("BEFORE", &f.before)] {
        if let Some(d) = day.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
            out.push(format!("{key} {}", chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()?.format("%-d-%b-%Y")));
        }
    }
    if let Some(l) = f.label.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
        if !l.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
            return None;
        }
        out.push(format!("KEYWORD $label-{l}"));
    }
    if let Some(kb) = f.min_size_kb.filter(|kb| *kb > 0) {
        out.push(format!("LARGER {}", kb.saturating_mul(1024).min(u32::MAX as u64) - 1));
    }
    if out.is_empty() {
        return None;
    }
    let all = out.join(" ");
    // Sebagian server menolak CHARSET, jadi hanya dikirim bila memang perlu.
    Some(if all.is_ascii() { all } else { format!("CHARSET UTF-8 {all}") })
}

/// Cari di server, folder demi folder, termasuk isi email dan email yang belum ada di cache.
/// `stale` diperiksa di antara folder: pencarian yang sudah diganti kata lain berhenti.
pub async fn search(s: &mut ImapSession, store: &Db, f: &crate::search::SearchFilter, stale: impl Fn() -> bool) -> Result<Vec<Email>, Error> {
    let literal = s.capabilities().await.map(|c| c.has_str("LITERAL+") || c.has_str("LITERAL-")).unwrap_or(false);
    let Some(criteria) = search_criteria(f, literal) else { return Ok(Vec::new()) };
    let order = crate::find_mail::search_folders(&db(store), f)?;
    let (mut found, mut searched, mut refused) = (Vec::new(), 0, None);
    for folder in order {
        if stale() {
            return Ok(Vec::new());
        }
        // Folder yang tidak bisa dibuka (mis. hanya wadah) dilewati; koneksi putus tidak.
        let mbox = match s.examine(&folder).await.map_err(imap_err) {
            Ok(m) => m,
            Err(Error::Rejected(_)) => continue,
            Err(e) => return Err(e),
        };
        if mbox.exists == 0 {
            searched += 1;
            continue;
        }
        let hits = match uid_search(s, &criteria).await {
            Ok(h) => h,
            Err(Error::Rejected(m)) => {
                refused = Some(m);
                continue;
            }
            Err(e) => return Err(e),
        };
        searched += 1;
        let uv = mbox.uid_validity.unwrap_or(0);
        let mut uids: Vec<u32> = hits.into_iter().collect();
        uids.sort_unstable_by(|a, b| b.cmp(a));
        uids.truncate(FOUND_PER_FOLDER);
        let missing: Vec<u32> = {
            let st = db(store);
            // Email yang sudah dihapus di sini tapi antreannya belum terkirim tidak dimunculkan lagi.
            let pending = pending_ids(&st.ops()?);
            let mut missing = Vec::new();
            for uid in uids {
                let id = email_id(uv, uid, &folder);
                match st.email(&id)? {
                    Some(m) => found.push(m),
                    None if pending.contains(&id) => {}
                    None => missing.push(uid),
                }
            }
            missing
        };
        if !missing.is_empty() {
            let list = fetch_headers(s, &folder, uv, &missing).await?;
            cache_found(store, &folder, &list)?;
            found.extend(list);
        }
    }
    if let (0, Some(m)) = (searched, refused) {
        return Err(Error::Rejected(m));
    }
    found.sort_by(|a, b| b.received_at.cmp(&a.received_at));
    found.truncate(FOUND_MAX);
    Ok(found)
}

fn found_key(folder: &str) -> String {
    format!("imap.found.{folder}")
}

/// Id email yang masuk cache lewat pencarian, di luar rentang yang disinkron.
fn found_ids(st: &Store, folder: &str) -> Result<HashSet<String>, Error> {
    Ok(st.meta(&found_key(folder))?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
}

/// Simpan email hasil pencarian. Email ini dicatat, supaya sinkron tidak mengira semua email di antaranya
/// belum diunduh, dan "muat lebih lama" tidak melompatinya.
pub(crate) fn cache_found(store: &Db, folder: &str, list: &[Email]) -> Result<(), Error> {
    let mut st = db(store);
    let mut ids = found_ids(&st, folder)?;
    for m in list {
        if st.email(&m.id)?.is_none() {
            ids.insert(m.id.clone());
        }
    }
    st.set_meta(&found_key(folder), &serde_json::to_string(&ids).unwrap_or_default())?;
    // Email yang menunggu dipindah tidak dikembalikan ke folder lamanya.
    let pending = pending_ids(&st.ops()?);
    let list: Vec<Email> = list.iter().filter(|m| !pending.contains(&m.id)).cloned().collect();
    st.upsert_emails(&list)?;
    Ok(())
}

/// Catatan yang sudah masuk rentang sinkron (mulai dari UID `from`) atau tidak ada lagi dibuang.
fn prune_found(st: &Store, folder: &str, uv: u32, from: u32) -> Result<(), Error> {
    let old = found_ids(st, folder)?;
    if old.is_empty() {
        return Ok(());
    }
    let mut keep = HashSet::new();
    for id in &old {
        if parse_id(id).is_some_and(|(v, uid, _)| v == uv && uid < from) && st.email(id)?.is_some() {
            keep.insert(id.clone());
        }
    }
    if keep.len() != old.len() {
        st.set_meta(&found_key(folder), &serde_json::to_string(&keep).unwrap_or_default())?;
    }
    Ok(())
}

// ---------- aksi dari antrean ----------

/// Kirim antrean aksi ke server IMAP, dengan aturan yang sama dengan `ops::flush`:
/// aksi yang tertimpa dibuang, aksi yang ditolak dibatalkan dan dilaporkan.
pub async fn flush(s: &mut ImapSession, store: &Db) -> Result<Vec<String>, Error> {
    let mut queued = crate::ops::ready(&db(store))?;
    if queued.is_empty() {
        return Ok(Vec::new());
    }
    // Setelah dipindah UID-nya berubah, dan tanda untuk UID lama diabaikan server tanpa galat. Jadi tanda dikirim dulu.
    queued.sort_by_key(|o| matches!(o.kind.as_str(), "move" | "junk" | "destroy"));
    let caps = caps(s).await;
    let mut problems = Vec::new();
    let mut cleared: HashSet<String> = HashSet::new();
    for op in queued {
        let slug = op.payload["label"].as_str().unwrap_or_default();
        if op.kind == crate::label_clear::CLEAR {
            match clear_label(s, store, slug).await {
                Ok(true) => { cleared.insert(slug.to_string()); }
                Ok(false) => {}
                Err(Error::Rejected(m)) => problems.push(format!("Label belum terlepas dari semua email di server: {m}")),
                Err(other) => return Err(other),
            }
            db(store).delete_op(op.id)?;
            continue;
        }
        // Sudah tersapu bersama label yang dihapus.
        if op.kind == "label" && op.payload["value"] == false && cleared.contains(slug) {
            db(store).delete_op(op.id)?;
            continue;
        }
        if crate::ops::PIM_KINDS.contains(&op.kind.as_str()) {
            // Dikirim lewat CardDAV dan CalDAV setelah email.
            continue;
        }
        let id = op.payload["id"].as_str().unwrap_or_default().to_string();
        let result = if op.kind == "destroy" && id.starts_with("draft:") {
            crate::smtp::destroy_draft(s, store, &id).await
        } else if crate::ops::EMAIL_KINDS.contains(&op.kind.as_str()) {
            execute(s, store, &caps, &op).await
        } else {
            Err(Error::Rejected("Tidak tersedia untuk akun IMAP".into()))
        };
        match result {
            Ok(()) => db(store).delete_op(op.id)?,
            Err(Error::Rejected(m)) => {
                problems.push(format!("Perubahan pada \"{}\" ditolak server: {m}", crate::ops::subject_of(store, &id)));
                let mut st = db(store);
                if !crate::ops::undo_local(&mut st, &op)? {
                    recheck(&st, &op)?;
                }
                st.delete_op(op.id)?;
            }
            Err(other) => return Err(other),
        }
    }
    Ok(problems)
}

/// Folder yang disebut aksi ini diperiksa penuh di sinkron berikutnya, walau tidak berubah di server.
fn recheck(st: &Store, op: &Op) -> Result<(), Error> {
    let from = op.payload["id"].as_str().and_then(parse_id).map(|(_, _, f)| f);
    for f in from.into_iter().chain(op.payload["mailbox"].as_str()) {
        st.remove_meta(&format!("imap.sig.{f}"))?;
        st.remove_meta(&format!("imap.modseq.{f}"))?;
    }
    Ok(())
}

async fn select_for(s: &mut ImapSession, id: &str) -> Result<Option<(u32, String)>, Error> {
    let Some((uv, uid, folder)) = parse_id(id) else { return Ok(None) };
    let mbox = s.select(folder).await.map_err(imap_err)?;
    // UIDVALIDITY berbeda: email itu sudah tidak ada dengan UID tersebut.
    Ok((mbox.uid_validity.unwrap_or(0) == uv).then(|| (uid, folder.to_string())))
}

async fn store_flag(s: &mut ImapSession, uid: u32, flag: &str, on: bool) -> Result<(), Error> {
    let cmd = format!("{}FLAGS.SILENT ({flag})", if on { "+" } else { "-" });
    store_uids(s, &uid.to_string(), &cmd).await
}

/// Lepas label dari semua email di semua folder, termasuk yang belum pernah dimuat ke cache.
/// `false`: ada folder yang tidak bisa diperiksa, jadi email di cache tetap harus dilepas satu per satu.
async fn clear_label(s: &mut ImapSession, store: &Db, slug: &str) -> Result<bool, Error> {
    if slug.is_empty() || !slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(Error::Rejected("Label tidak valid".into()));
    }
    let key = crate::label_clear::keyword(slug);
    let folders: Vec<String> = db(store).mailboxes()?.into_iter().map(|m| m.id).collect();
    let (mut all, mut problem) = (true, None);
    for f in folders {
        let found = async {
            if s.examine(&f).await.map_err(imap_err)?.exists == 0 {
                return Ok(HashSet::new());
            }
            uid_search(s, &format!("KEYWORD {key}")).await
        }
        .await;
        let uids: Vec<u32> = match found {
            Ok(u) => u.into_iter().collect(),
            Err(Error::Rejected(_)) => {
                all = false;
                continue;
            }
            Err(e) => return Err(e),
        };
        if uids.is_empty() {
            continue;
        }
        let done = async {
            s.select(&f).await.map_err(imap_err)?;
            for chunk in uids.chunks(500) {
                store_uids(s, &uid_set(chunk), &format!("-FLAGS.SILENT ({key})")).await?;
            }
            Ok(())
        }
        .await;
        match done {
            // Folder yang hanya bisa dibaca tidak menahan folder lain.
            Err(Error::Rejected(m)) => problem = Some(m),
            other => other?,
        }
    }
    problem.map_or(Ok(all), |m| Err(Error::Rejected(m)))
}

/// Hapus permanen email di folder yang sedang terbuka.
pub(crate) async fn expunge_uids(s: &mut ImapSession, uids: &[u32], uidplus: bool) -> Result<(), Error> {
    let set = uid_set(uids);
    store_uids(s, &set, "+FLAGS.SILENT (\\Deleted)").await?;
    let done = if uidplus {
        must(s, format!("UID EXPUNGE {set}")).await
    } else {
        // EXPUNGE biasa membersihkan semua email bertanda, juga yang ditandai aplikasi lain. Kalau ada, email kita cukup bertanda.
        match uid_search(s, "DELETED").await {
            Ok(marked) if marked.iter().all(|u| uids.contains(u)) => must(s, "EXPUNGE".into()).await,
            Ok(_) | Err(Error::Rejected(_)) => Ok(()),
            Err(e) => Err(e),
        }
    };
    if let Err(Error::Rejected(_)) = &done {
        // Tidak jadi dihapus: tandanya dicabut supaya emailnya tampil lagi.
        let _ = store_uids(s, &set, "-FLAGS.SILENT (\\Deleted)").await;
    }
    done
}

pub struct Caps {
    pub mv: bool,
    pub uidplus: bool,
}

pub async fn caps(s: &mut ImapSession) -> Caps {
    match s.capabilities().await {
        Ok(c) => Caps { mv: c.has_str("MOVE"), uidplus: c.has_str("UIDPLUS") },
        Err(_) => Caps { mv: false, uidplus: false },
    }
}

/// Jejak pemindahan yang sedang dikirim. Tetap ada kalau koneksi putus di tengah jalan, supaya percobaan berikutnya
/// mengenali email yang sudah tersalin dan tidak menyalinnya lagi.
#[derive(serde::Serialize, serde::Deserialize)]
struct Trail {
    target: String,
    /// Hanya tanpa perintah MOVE, yang menyalin dulu lalu menghapus.
    copy: Option<Copied>,
}

/// Ciri salinan di folder tujuan: UID-nya paling kecil `next`, ukuran dan kepalanya sama dengan aslinya.
#[derive(serde::Serialize, serde::Deserialize)]
struct Copied {
    validity: u32,
    next: u32,
    size: u32,
    head: String,
}

pub(crate) fn trail_key(id: &str) -> String {
    format!("imap.moving.{id}")
}

fn trail(store: &Db, id: &str) -> Result<Option<Trail>, Error> {
    Ok(db(store).meta(&trail_key(id))?.and_then(|t| serde_json::from_str(&t).ok()))
}

/// Ukuran dan sidik kepala email di folder yang terbuka.
async fn prints(s: &mut ImapSession, uids: &[u32]) -> Result<Vec<(u32, u32, String)>, Error> {
    use sha2::{Digest, Sha256};
    let got: Vec<_> = s.uid_fetch(uid_set(uids), "(UID RFC822.SIZE BODY.PEEK[HEADER])").await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
    Ok(got.iter().filter_map(|f| Some((f.uid?, f.size?, Sha256::digest(f.header()?).iter().map(|b| format!("{b:02x}")).collect()))).collect())
}

/// Ciri email yang akan disalin. None: server tidak memberi cukup keterangan.
async fn before_copy(s: &mut ImapSession, uid: u32, target: &str) -> Result<Option<Copied>, Error> {
    let found = async {
        let to = s.status(target, "(UIDNEXT UIDVALIDITY)").await.map_err(imap_err)?;
        let print = prints(s, &[uid]).await?.into_iter().find(|p| p.0 == uid);
        Ok(to.uid_validity.zip(to.uid_next).zip(print).map(|((validity, next), (_, size, head))| Copied { validity, next, size, head }))
    }
    .await;
    match found {
        Err(Error::Rejected(_)) => Ok(None),
        other => other,
    }
}

/// Buka folder tujuan dan cari salinan dari percobaan sebelumnya.
async fn copied(s: &mut ImapSession, t: &Trail) -> Result<Vec<u32>, Error> {
    let Some(c) = &t.copy else { return Ok(Vec::new()) };
    let found = async {
        if s.select(&t.target).await.map_err(imap_err)?.uid_validity != Some(c.validity) {
            return Ok(Vec::new());
        }
        // `n:*` selalu memuat email terakhir, walau UID-nya di bawah n.
        let mut new: Vec<u32> = uid_search(s, &format!("UID {}:*", c.next)).await?.into_iter().filter(|u| *u >= c.next).collect();
        new.sort_unstable();
        let mut out = Vec::new();
        for part in new.chunks(200) {
            out.extend(prints(s, part).await?.into_iter().filter(|(_, size, head)| *size == c.size && *head == c.head).map(|p| p.0));
        }
        // Cukup satu: yang lain memang email kembar.
        out.truncate(1);
        Ok(out)
    }
    .await;
    match found {
        Err(Error::Rejected(_)) => Ok(Vec::new()),
        other => other,
    }
}

async fn open_folder(s: &mut ImapSession, folder: &str) -> Result<(), Error> {
    s.select(folder).await.map(|_| ()).map_err(imap_err)
}

/// Pindahkan satu email dari folder yang terbuka.
async fn transfer(s: &mut ImapSession, caps: &Caps, uid: u32, target: &str) -> Result<(), Error> {
    if caps.mv {
        return s.uid_mv(uid.to_string(), target).await.map_err(imap_err);
    }
    s.uid_copy(uid.to_string(), target).await.map_err(imap_err)?;
    expunge_uids(s, &[uid], caps.uidplus).await
}

async fn relocate(s: &mut ImapSession, store: &Db, caps: &Caps, id: &str, uid: u32, folder: &str, target: &str) -> Result<(), Error> {
    if target.is_empty() {
        return Err(Error::Rejected("Pilih folder tujuan".into()));
    }
    // Perintah atas UID yang sudah tidak ada dijawab OK tanpa berbuat apa-apa.
    let here = !uid_search(s, &format!("UID {uid}")).await?.is_empty();
    let old = trail(store, id)?;
    let copy = match &old {
        Some(t) => copied(s, t).await?.first().copied(),
        None => None,
    };
    let arrived = old.as_ref().is_some_and(|t| t.target == target);
    if !here {
        return match copy {
            // Jawaban percobaan sebelumnya hilang, tetapi emailnya sudah pindah.
            _ if arrived => Ok(()),
            // Sudah pindah, lalu pengguna memilih folder lain.
            Some(c) => transfer(s, caps, c, target).await,
            None => Err(Error::Rejected("Email sudah tidak ada di folder asalnya".into())),
        };
    }
    if let Some(c) = copy {
        if arrived {
            open_folder(s, folder).await?;
            return expunge_uids(s, &[uid], caps.uidplus).await;
        }
        expunge_uids(s, &[c], caps.uidplus).await?;
    }
    if target == folder {
        return Ok(());
    }
    if old.is_some() {
        open_folder(s, folder).await?;
    }
    let copy = if caps.mv { None } else { before_copy(s, uid, target).await? };
    let t = serde_json::to_string(&Trail { target: target.to_string(), copy }).unwrap_or_default();
    db(store).set_meta(&trail_key(id), &t)?;
    transfer(s, caps, uid, target).await
}

/// Jalankan satu aksi email di server. Email yang sudah tidak ada dianggap selesai.
pub async fn execute(s: &mut ImapSession, store: &Db, caps: &Caps, op: &Op) -> Result<(), Error> {
    let result = run(s, store, caps, op).await;
    if matches!(op.kind.as_str(), "move" | "destroy") && matches!(result, Ok(()) | Err(Error::Rejected(_))) {
        db(store).remove_meta(&trail_key(op.payload["id"].as_str().unwrap_or_default()))?;
    }
    result
}

async fn run(s: &mut ImapSession, store: &Db, caps: &Caps, op: &Op) -> Result<(), Error> {
    let id = op.payload["id"].as_str().unwrap_or_default();
    let on = op.payload["value"].as_bool().unwrap_or(false);
    let Some((uid, folder)) = select_for(s, id).await? else { return Ok(()) };
    match op.kind.as_str() {
        "seen" => store_flag(s, uid, "\\Seen", on).await,
        "flag" => store_flag(s, uid, "\\Flagged", on).await,
        "label" => {
            let slug = op.payload["label"].as_str().unwrap_or_default();
            if slug.is_empty() || !slug.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                return Err(Error::Rejected("Label tidak valid".into()));
            }
            store_flag(s, uid, &format!("$label-{slug}"), on).await
        }
        "junk" => {
            let spam = op.payload["value"].as_bool().unwrap_or(true);
            // Hanya penanda untuk penyaring spam: server yang menolak keyword tidak menggagalkan pemindahannya.
            for (flag, on) in [("$Junk", spam), ("$NotJunk", !spam)] {
                match store_flag(s, uid, flag, on).await {
                    Err(Error::Rejected(_)) => {}
                    other => other?,
                }
            }
            Ok(())
        }
        "move" => {
            relocate(s, store, caps, id, uid, &folder, op.payload["mailbox"].as_str().unwrap_or_default()).await
        }
        "destroy" => {
            expunge_uids(s, &[uid], caps.uidplus).await?;
            // Salinan dari pemindahan yang terputus ikut dihapus.
            if let Some(t) = trail(store, id)? {
                let extra = copied(s, &t).await?;
                if !extra.is_empty() {
                    expunge_uids(s, &extra, caps.uidplus).await?;
                }
            }
            Ok(())
        }
        other => Err(Error::Rejected(format!("Aksi tidak dikenal: {other}"))),
    }
}

/// Tandai semua email di folder sudah dibaca, kecuali `skip`.
pub async fn mark_all_read(s: &mut ImapSession, folder: &str, skip: &HashSet<String>) -> Result<(), Error> {
    if skip.is_empty() {
        return flag_all(s, folder, "\\Seen").await;
    }
    let validity = s.select(folder).await.map_err(imap_err)?.uid_validity.unwrap_or(0);
    let hidden: HashSet<u32> = skip.iter().filter_map(|id| parse_id(id)).filter(|x| x.0 == validity).map(|x| x.1).collect();
    let mut uids: Vec<u32> = uid_search(s, "UNSEEN").await?.into_iter().filter(|u| !hidden.contains(u)).collect();
    uids.sort_unstable();
    for part in uids.chunks(500) {
        store_uids(s, &uid_set(part), "+FLAGS.SILENT (\\Seen)").await?;
    }
    Ok(())
}

/// Pasang flag di semua email satu folder.
pub async fn flag_all(s: &mut ImapSession, folder: &str, flag: &str) -> Result<(), Error> {
    let m = s.select(folder).await.map_err(imap_err)?;
    if m.exists == 0 {
        return Ok(());
    }
    store_uids(s, "1:*", &format!("+FLAGS.SILENT ({flag})")).await
}

/// Hapus permanen semua email di satu folder (Sampah, Junk).
pub async fn empty(s: &mut ImapSession, folder: &str) -> Result<(), Error> {
    flag_all(s, folder, "\\Deleted").await?;
    must(s, "EXPUNGE".into()).await
}

/// Pemisah folder di server ini, dilihat dari folder `at` atau dari akar.
async fn delimiter(s: &mut ImapSession, at: Option<&str>) -> Result<Option<String>, Error> {
    let at = at.map(quote);
    let names: Vec<_> = s.list(Some(""), at.as_deref()).await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
    Ok(names.first().and_then(|n| n.delimiter().map(str::to_string)).filter(|d| !d.is_empty()))
}

fn is_child(name: &str, delimiter: Option<&str>, parent: &str) -> bool {
    delimiter.filter(|d| !d.is_empty()).is_some_and(|d| name.strip_prefix(parent).is_some_and(|rest| rest.starts_with(d)))
}

/// Folder tanpa email dan tanpa subfolder menurut server. DELETE di IMAP ikut membuang isinya.
pub async fn folder_empty(s: &mut ImapSession, id: &str) -> Result<bool, Error> {
    use async_imap::types::NameAttribute as A;
    let names: Vec<_> = s.list(Some(""), Some("*")).await.map_err(imap_err)?.try_collect().await.map_err(imap_err)?;
    if names.iter().any(|n| is_child(n.name(), n.delimiter(), id)) {
        return Ok(false);
    }
    // Folder yang hanya wadah tidak bisa berisi email, dan STATUS untuknya ditolak.
    if names.iter().any(|n| n.name() == id && n.attributes().iter().any(|a| matches!(a, A::NoSelect))) {
        return Ok(true);
    }
    Ok(s.status(id, "(MESSAGES)").await.map_err(imap_err)?.exists == 0)
}

/// Buat, ganti nama, atau hapus folder. Id folder adalah nama IMAP mentahnya.
pub async fn folder_op(s: &mut ImapSession, store: &Db, op: &str, id: &str, name: &str) -> Result<String, Error> {
    let raw = utf7_imap::encode_utf7_imap(name.trim().to_string());
    let split = match op {
        "create" => delimiter(s, None).await?,
        "rename" => delimiter(s, Some(id)).await?,
        _ => None,
    };
    if let Some(d) = split.as_deref().filter(|d| name.contains(*d)) {
        // Server akan membuat folder bertingkat, mis. "PT" berisi " Maju".
        return Err(Error::Rejected(format!("Nama folder tidak boleh memuat tanda \"{d}\" di server ini")));
    }
    match op {
        "create" => s.create(&raw).await.map_err(imap_err)?,
        "rename" => {
            // Folder bertingkat tetap di induknya: ganti bagian ujung saja.
            let target = match split.and_then(|d| id.rsplit_once(d.as_str()).map(|(p, _)| format!("{p}{d}{raw}"))) {
                Some(t) => t,
                None => raw.clone(),
            };
            s.rename(id, &target).await.map_err(imap_err)?;
            sync(s, store).await?;
            return Ok(target);
        }
        _ => s.delete(id).await.map_err(imap_err)?,
    }
    sync(s, store).await?;
    Ok(raw)
}

/// Buat folder di bawah `parent` (atau di akar), tanpa sync ulang. Mengembalikan jalur mentahnya.
pub async fn create_child(s: &mut ImapSession, parent: Option<&str>, name: &str) -> Result<String, Error> {
    let d = delimiter(s, None).await?.unwrap_or_else(|| "/".into());
    // Nama dari berkas impor tidak bisa diganti pengguna, jadi tanda pemisahnya yang diganti.
    let raw = utf7_imap::encode_utf7_imap(name.trim().replace(&d, "-"));
    let path = match parent {
        Some(p) => format!("{p}{d}{raw}"),
        None => raw,
    };
    s.create(&path).await.map_err(imap_err)?;
    let _ = s.subscribe(&path).await;
    Ok(path)
}

/// Muat ulang daftar folder ke cache.
pub async fn refresh_folders(s: &mut ImapSession, store: &Db) -> Result<(), Error> {
    sync(s, store).await.map(|_| ())
}

// ---------- IDLE ----------

/// Tunggu email baru di Kotak Masuk dengan IDLE, lalu refresh. Server tanpa IDLE (dan POP3)
/// cukup mengandalkan sync berkala.
pub async fn idle_loop(app: tauri::AppHandle, a: std::sync::Arc<crate::account::Active>) {
    watch(&a, || crate::commands::refresh(&app, &a)).await
}

/// Isi `idle_loop`; `changed` dipanggil saat mungkin ada email baru.
pub(crate) async fn watch<F: std::future::Future<Output = ()>>(a: &crate::account::Active, changed: impl Fn() -> F) {
    use async_imap::extensions::idle::IdleResponse;
    use std::time::Duration;
    if a.is_pop3() || a.is_ews() {
        return;
    }
    // Router sering membuang koneksi yang diam lebih lama dari ini tanpa memberi tahu.
    const WAIT: Duration = Duration::from_secs(10 * 60);
    const RETRY: u64 = 5;
    let mut wait = RETRY;
    let mut again = false;
    loop {
        let start = std::time::Instant::now();
        let round = async {
            let mut s = a.imap_fresh().await?;
            let caps = s.capabilities().await.map_err(imap_err)?;
            if !caps.has_str("IDLE") {
                return Ok::<bool, Error>(false);
            }
            s.select("INBOX").await.map_err(imap_err)?;
            // Email bisa masuk selama koneksi putus.
            if std::mem::replace(&mut again, true) {
                changed().await;
            }
            loop {
                let mut idle = s.idle();
                idle.init().await.map_err(imap_err)?;
                idle.as_mut().wait_up_to(Some(WAIT * 2));
                let got = {
                    let (wait_fut, _stop) = idle.wait_with_timeout(WAIT);
                    wait_fut.await.map_err(imap_err)?
                };
                idle.as_mut().wait_up_to(None);
                s = idle.done().await.map_err(imap_err)?;
                if let IdleResponse::NewData(_) = got {
                    changed().await;
                }
            }
        }
        .await;
        match round {
            // Server tidak mendukung IDLE: berhenti, timer sync tetap berjalan.
            Ok(false) => return,
            Ok(true) => {}
            Err(_) => {
                // Koneksi yang sempat bertahan lama: mulai lagi dari jeda pendek.
                if start.elapsed() > Duration::from_secs(60) {
                    wait = RETRY;
                }
                tokio::time::sleep(Duration::from_secs(wait)).await;
                wait = (wait * 2).min(600);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn penolakan_tanpa_keadaan_lama_memeriksa_ulang_kedua_folder() {
        let st = Store::memory().unwrap();
        for f in ["INBOX", "Arsip", "Lain"] {
            st.set_meta(&format!("imap.sig.{f}"), "x").unwrap();
            st.set_meta(&format!("imap.modseq.{f}"), "1").unwrap();
        }
        recheck(&st, &Op { id: 1, kind: "move".into(), payload: json!({ "id": email_id(1, 5, "INBOX"), "mailbox": "Arsip" }), error: None }).unwrap();
        let left: Vec<&str> = ["INBOX", "Arsip", "Lain"].into_iter().filter(|f| st.meta(&format!("imap.sig.{f}")).unwrap().is_some() || st.meta(&format!("imap.modseq.{f}")).unwrap().is_some()).collect();
        assert_eq!(left, ["Lain"]);
    }

    #[test]
    fn pencarian_tidak_membatalkan_pemindahan_yang_masih_menunggu() {
        let mut st = Store::memory().unwrap();
        let mail = |uid: u32| Email { id: email_id(1, uid, "INBOX"), received_at: "2026-12-01T00:00:00Z".into(), mailbox_ids: vec!["INBOX".into()], ..Default::default() };
        st.upsert_emails(&[mail(5)]).unwrap();
        crate::ops::queue_email(&mut st, "move", json!({ "id": mail(5).id, "mailbox": "Arsip" }), true).unwrap();
        let store: Db = std::sync::Mutex::new(st);
        cache_found(&store, "INBOX", &[mail(5), mail(6)]).unwrap();
        let st = store.lock().unwrap();
        assert_eq!(st.email(&mail(5).id).unwrap().unwrap().mailbox_ids, ["Arsip"]);
        assert!(st.email(&mail(6).id).unwrap().is_some());
    }

    #[test]
    fn subfolder_dikenali_menurut_pemisah_server() {
        assert!(is_child("Proyek/2026", Some("/"), "Proyek"));
        assert!(is_child("INBOX.Proyek.A", Some("."), "INBOX.Proyek"));
        assert!(!is_child("Proyek", Some("/"), "Proyek"));
        assert!(!is_child("Proyek Lama", Some("/"), "Proyek"));
        assert!(!is_child("Proyek/2026", None, "Proyek"));
    }

    #[test]
    fn isi_dari_bagian_dan_lampiran_belum_diunduh() {
        let leaf = |section: &str, mime: &str, attachment: bool, cid: Option<&str>, encoding: &str| Leaf {
            section: section.into(),
            mime: mime.into(),
            charset: Some("utf-8".into()),
            encoding: encoding.into(),
            name: attachment.then(|| "a.pdf".to_string()),
            cid: cid.map(str::to_string),
            size: 400,
            attachment,
            within: ["mixed", "alternative"].iter().take(section.split('.').count()).map(|s| s.to_string()).collect(),
        };
        let all = vec![
            leaf("1.1", "text/plain", false, None, "7bit"),
            leaf("1.2", "text/html", false, None, "quoted-printable"),
            leaf("2", "image/png", true, Some("logo"), "base64"),
            leaf("3", "application/pdf", true, None, "base64"),
        ];
        let fetched = vec![
            (all[0].clone(), b"Halo".to_vec()),
            (all[1].clone(), b"<p>Halo =C3=A7</p>".to_vec()),
            (all[2].clone(), b"iVBORw0KGgo=".to_vec()),
        ];
        let header = b"Message-ID: <x@y>\r\nList-Unsubscribe: <https://y/u>\r\nSubject: t\r\n\r\n";
        let b = body_from_parts("i1.5.INBOX", header, &all, &fetched).unwrap();
        assert_eq!(b.text.trim(), "Halo");
        assert!(b.html.contains("Halo ç"), "{}", b.html);
        assert_eq!(b.message_id, "x@y");
        assert!(b.unsubscribe.is_some());
        assert!(b.inline.contains_key("logo"));
        let ids: Vec<_> = b.attachments.iter().map(|a| a.blob_id.as_str()).collect();
        assert_eq!(ids, vec!["imap:i1.5.INBOX:s2", "imap:i1.5.INBOX:s3"]);
    }

    /// Daftar bagian dari teks BODYSTRUCTURE seperti yang dikirim server.
    fn parts_of(structure: &str) -> Vec<Leaf> {
        use async_imap::imap_proto::{AttributeValue, Response};
        let line = format!("* 1 FETCH (BODYSTRUCTURE {structure})\r\n");
        let Ok((_, Response::Fetch(_, attrs))) = Response::parse(line.as_bytes()) else { panic!("{line}") };
        let mut out = Vec::new();
        for a in &attrs {
            if let AttributeValue::BodyStructure(b) = a {
                leaves(b, &[], &[], &mut out);
            }
        }
        out
    }

    #[test]
    fn nama_lampiran_tersandi_dibuka() {
        let l = parts_of(concat!(
            r#"(("TEXT" "PLAIN" ("CHARSET" "utf-8") NIL NIL "7BIT" 4 1 NIL NIL NIL NIL)"#,
            r#"("APPLICATION" "PDF" ("NAME" "=?UTF-8?B?w6cucGRm?=") NIL NIL "BASE64" 40 NIL ("ATTACHMENT" ("FILENAME" "=?UTF-8?B?w6cucGRm?=")) NIL NIL)"#,
            r#"("APPLICATION" "PDF" NIL NIL NIL "BASE64" 40 NIL ("ATTACHMENT" ("FILENAME*" "UTF-8''%C3%A9%20a.pdf")) NIL NIL)"#,
            r#"("TEXT" "PLAIN" ("NAME" "log.txt") NIL NIL "7BIT" 4 1 NIL NIL NIL NIL)"#,
            r#" "MIXED" ("BOUNDARY" "b") NIL NIL NIL)"#
        ));
        let names: Vec<_> = l.iter().map(|l| l.name.as_deref().unwrap_or_default()).collect();
        assert_eq!(names, ["", "ç.pdf", "é a.pdf", "log.txt"]);
        // Teks bernama adalah lampiran, sama seperti email utuh.
        assert_eq!(l.iter().map(|l| l.attachment).collect::<Vec<_>>(), [false, true, true, true]);
        assert!(l.iter().all(|l| l.within == ["mixed"]));
    }

    #[test]
    fn email_besar_yang_hanya_berisi_lampiran_tetap_terbuka() {
        let all = parts_of(r#"("APPLICATION" "PDF" ("NAME" "a.pdf") NIL NIL "BASE64" 900000 NIL ("ATTACHMENT" ("FILENAME" "a.pdf")) NIL NIL)"#);
        let b = body_from_parts("i1.5.INBOX", b"Subject: x\r\nMessage-ID: <a@x>\r\n\r\n", &all, &[]).expect("lampirannya harus bisa diunduh");
        assert_eq!((b.attachments.len(), b.attachments[0].name.as_str(), b.message_id.as_str()), (1, "a.pdf", "a@x"));
    }

    #[test]
    fn email_besar_menampilkan_semua_potongan_isi() {
        let leaf = |section: &str, mime: &str, within: &[&str]| Leaf {
            section: section.into(), mime: mime.into(), charset: Some("utf-8".into()), encoding: "7bit".into(), name: None, cid: None, size: 9, attachment: false,
            within: within.iter().map(|s| s.to_string()).collect(),
        };
        let all = vec![leaf("1.1", "text/plain", &["mixed", "alternative"]), leaf("1.2.1", "text/html", &["mixed", "alternative", "related"]), leaf("3", "text/plain", &["mixed"])];
        let fetched: Vec<_> = all.iter().cloned().zip([b"Pembuka".to_vec(), b"<p>Pembuka</p>".to_vec(), b"Penutup".to_vec()]).collect();
        let b = body_from_parts("i1.5.INBOX", b"Subject: t\r\n\r\n", &all, &fetched).unwrap();
        for part in [&b.text, &b.html] {
            assert_eq!((part.matches("Pembuka").count(), part.matches("Penutup").count()), (1, 1), "{part}");
        }
        assert!(b.html.contains("<p>Pembuka</p>"));
    }

    #[test]
    fn peran_folder_mengutamakan_tanda_server_lalu_folder_teratas() {
        use async_imap::types::NameAttribute as A;
        let pick = |list: &[(&str, &[A<'_>])]| pick_roles(&list.iter().map(|(n, a)| (role_of(n, a), role_rank(n, a, Some("/")))).collect::<Vec<_>>());
        let trash = Some("trash".to_string());
        assert_eq!(pick(&[("Cadangan/Trash", &[]), ("Trash", &[])]), [None, trash.clone()]);
        assert_eq!(pick(&[("Trash", &[]), ("Tong", &[A::Trash])]), [None, trash.clone()]);
        assert_eq!(pick(&[("A/B/Trash", &[]), ("INBOX/Trash", &[])]), [None, trash.clone()]);
        // Satu-satunya calon tetap dipakai walau letaknya dalam.
        assert_eq!(pick(&[("mail/Trash", &[])]), [trash]);
    }

    type Log = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

    /// Sambungan ke server tiruan. `reply` memberi baris jawaban dan status akhir ("OK x", "NO x").
    async fn fake(reply: impl Fn(&str) -> (String, &'static str) + Send + 'static) -> (ImapSession, Log) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (near, far) = tokio::io::duplex(1 << 16);
        let log: Log = Default::default();
        let seen = log.clone();
        tokio::spawn(async move {
            let mut s = BufReader::new(far);
            s.write_all(b"* OK siap\r\n").await.unwrap();
            let mut line = String::new();
            while s.read_line(&mut line).await.unwrap_or(0) > 0 {
                let (tag, cmd) = line.trim_end().split_once(' ').map(|(t, c)| (t.to_string(), c.to_string())).unwrap();
                let (out, status) = if cmd.starts_with("LOGIN") { (String::new(), "OK masuk") } else { reply(&cmd) };
                seen.lock().unwrap().push(cmd);
                s.write_all(format!("{out}{tag} {status}\r\n").as_bytes()).await.unwrap();
                line.clear();
            }
        });
        let mut c = async_imap::Client::new(crate::mailconf::Guard::new(Box::new(near) as Box<dyn crate::mailconf::Io>));
        c.read_response().await.unwrap();
        (c.login("u", "p").await.map_err(|(e, _)| e).unwrap(), log)
    }

    /// Isi server tanpa MOVE: (folder, uid, isi kepala).
    #[derive(Default)]
    struct Boxes {
        mails: Vec<(String, u32, String)>,
        marked: HashSet<(String, u32)>,
        /// Putuskan koneksi sesudah perintah yang berawalan ini dikerjakan.
        cut: Option<&'static str>,
    }

    impl Boxes {
        fn next(&self, f: &str) -> u32 {
            self.mails.iter().filter(|m| m.0 == f).map(|m| m.1).max().unwrap_or(0) + 1
        }
        fn answer(&mut self, at: &mut String, cmd: &str) -> String {
            let words: Vec<&str> = cmd.split(' ').collect();
            let plain = |w: &str| w.trim_matches('"').to_string();
            let hit = |set: &str, u: u32, last: u32| match set.split_once(':') {
                Some((a, _)) => u >= a.parse().unwrap() || u == last,
                None => set.split(',').any(|x| x.parse() == Ok(u)),
            };
            let here: Vec<(u32, String)> = self.mails.iter().filter(|m| m.0 == *at).map(|m| (m.1, m.2.clone())).collect();
            let last = here.iter().map(|m| m.0).max().unwrap_or(0);
            match words[..] {
                ["CAPABILITY"] => "* CAPABILITY IMAP4rev1 UIDPLUS\r\n".into(),
                ["SELECT", f] => {
                    *at = plain(f);
                    format!("* {} EXISTS\r\n* OK [UIDVALIDITY 1] x\r\n* OK [UIDNEXT {}] x\r\n", self.mails.iter().filter(|m| m.0 == *at).count(), self.next(at))
                }
                ["STATUS", f, ..] => format!("* STATUS {f} (UIDNEXT {} UIDVALIDITY 1)\r\n", self.next(&plain(f))),
                ["UID", "SEARCH", "UID", set] => {
                    let got: Vec<String> = here.iter().filter(|m| hit(set, m.0, last)).map(|m| m.0.to_string()).collect();
                    format!("* SEARCH {}\r\n", got.join(" "))
                }
                ["UID", "FETCH", set, ..] => here.iter().enumerate().filter(|(_, m)| hit(set, m.0, last))
                    .map(|(i, (u, h))| format!("* {} FETCH (UID {u} RFC822.SIZE {} BODY[HEADER] {{{}}}\r\n{h})\r\n", i + 1, h.len() + 10, h.len())).collect(),
                ["UID", "COPY", u, f] => {
                    let (to, text) = (plain(f), here.iter().find(|m| m.0.to_string() == u).unwrap().1.clone());
                    let uid = self.next(&to);
                    self.mails.push((to, uid, text));
                    String::new()
                }
                ["UID", "STORE", u, "+FLAGS.SILENT", ..] => {
                    self.marked.insert((at.clone(), u.parse().unwrap()));
                    String::new()
                }
                ["UID", "EXPUNGE", u] => {
                    let (at, marked) = (at.clone(), &self.marked);
                    self.mails.retain(|m| !(m.0 == at && m.1.to_string() == u && marked.contains(&(m.0.clone(), m.1))));
                    String::new()
                }
                _ => String::new(),
            }
        }
    }

    async fn no_move(world: &std::sync::Arc<std::sync::Mutex<Boxes>>) -> ImapSession {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (near, far) = tokio::io::duplex(1 << 16);
        let world = world.clone();
        tokio::spawn(async move {
            let (mut s, mut line, mut at) = (BufReader::new(far), String::new(), String::new());
            s.write_all(b"* OK siap\r\n").await.unwrap();
            while s.read_line(&mut line).await.unwrap_or(0) > 0 {
                let (tag, cmd) = line.trim_end().split_once(' ').map(|(t, c)| (t.to_string(), c.to_string())).unwrap();
                let out = {
                    let mut w = world.lock().unwrap();
                    let out = w.answer(&mut at, &cmd);
                    if w.cut.is_some_and(|c| cmd.starts_with(c)) {
                        w.cut = None;
                        return;
                    }
                    out
                };
                s.write_all(format!("{out}{tag} OK x\r\n").as_bytes()).await.unwrap();
                line.clear();
            }
        });
        let mut c = async_imap::Client::new(crate::mailconf::Guard::new(Box::new(near) as Box<dyn crate::mailconf::Io>));
        c.read_response().await.unwrap();
        c.login("u", "p").await.map_err(|(e, _)| e).unwrap()
    }

    /// Koneksi putus di tengah pemindahan pada server tanpa MOVE: emailnya tetap satu, apa pun langkah pengguna berikutnya.
    #[tokio::test]
    async fn pindah_yang_terputus_tidak_menggandakan_email() {
        for cut in ["UID COPY", "UID STORE", "UID EXPUNGE"] {
            for (next, place) in [("coba lagi", Some("Arsip")), ("folder lain", Some("Klien")), ("urungkan", Some("INBOX")), ("hapus", None)] {
                let head = |n: &str| format!("Subject: {n}\r\nMessage-ID: <{n}@x>\r\n\r\n");
                let world = std::sync::Arc::new(std::sync::Mutex::new(Boxes { cut: Some(cut), ..Default::default() }));
                // Arsip sudah punya email kembar lama, dan email lain tiba sesudahnya.
                world.lock().unwrap().mails = vec![("INBOX".into(), 5, head("a")), ("INBOX".into(), 6, head("b")), ("Arsip".into(), 9, head("a"))];
                let mut st = Store::memory().unwrap();
                let mail = Email { id: "i1.5.INBOX".into(), mailbox_ids: vec!["INBOX".into()], ..Default::default() };
                st.upsert_emails(&[mail]).unwrap();
                let push = |st: &mut Store, kind: &str, to: &str| {
                    crate::ops::queue_email(st, kind, serde_json::json!({ "id": "i1.5.INBOX", "mailbox": to }), true).unwrap();
                    crate::ops::release_moves(st).unwrap();
                };
                push(&mut st, "move", "Arsip");
                let store: Db = std::sync::Mutex::new(st);
                assert!(flush(&mut no_move(&world).await, &store).await.is_err());
                world.lock().unwrap().mails.push(("Arsip".into(), 50, head("c")));
                match next {
                    "coba lagi" => {}
                    "hapus" => push(&mut db(&store), "destroy", ""),
                    _ => push(&mut db(&store), "move", place.unwrap()),
                }
                let problems = flush(&mut no_move(&world).await, &store).await.unwrap();
                assert!(problems.is_empty(), "{cut}, {next}: {problems:?}");
                let w = world.lock().unwrap();
                let mut at: Vec<&str> = w.mails.iter().filter(|m| m.2 == head("a") && (m.0.as_str(), m.1) != ("Arsip", 9)).map(|m| m.0.as_str()).collect();
                at.sort_unstable();
                assert_eq!(at, place.into_iter().collect::<Vec<_>>(), "{cut}, {next}");
                assert_eq!(w.mails.len(), 3 + place.iter().count(), "email lain tidak tersentuh: {cut}, {next}");
                let st = db(&store);
                assert!(st.ops().unwrap().is_empty() && st.meta(&trail_key("i1.5.INBOX")).unwrap().is_none());
            }
        }
    }

    fn sent(log: &Log, start: &str) -> Vec<String> {
        log.lock().unwrap().iter().filter(|c| c.starts_with(start)).cloned().collect()
    }

    fn opened(exists: u32) -> String {
        format!("* {exists} EXISTS\r\n* OK [UIDVALIDITY 1] x\r\n* OK [UIDNEXT 900] x\r\n")
    }

    /// Draft yang dibuang tanpa koneksi: penghapusannya menyusul, bukan tertinggal di folder Draft selamanya.
    #[tokio::test]
    async fn draft_yang_dibuang_dari_antrean_terhapus_di_server() {
        let (mut s, log) = fake(|cmd| match cmd {
            c if c.starts_with("SELECT") => (opened(1), "OK x"),
            c if c.starts_with("UID SEARCH") => ("* SEARCH 7\r\n".into(), "OK x"),
            c if c.starts_with("CAPABILITY") => ("* CAPABILITY IMAP4rev1 UIDPLUS\r\n".into(), "OK x"),
            _ => (String::new(), "OK x"),
        })
        .await;
        let mut st = Store::memory().unwrap();
        st.replace_mailboxes(&[crate::store::Mailbox { id: "Draf".into(), name: "Draf".into(), role: Some("drafts".into()), unread: 0, total: 1, sort: 0, depth: 0, path: String::new() }]).unwrap();
        st.push_op("destroy", &serde_json::json!({ "id": "draft:a@x" })).unwrap();
        let store: Db = std::sync::Mutex::new(st);
        assert!(flush(&mut s, &store).await.unwrap().is_empty());
        assert!(sent(&log, "UID SEARCH")[0].contains("a@x"));
        assert_eq!(sent(&log, "UID EXPUNGE"), ["UID EXPUNGE 7"]);
        assert!(db(&store).ops().unwrap().is_empty());
    }

    #[tokio::test]
    async fn penolakan_server_menjadi_galat() {
        let (mut s, _) = fake(|cmd| match cmd {
            c if c.starts_with("SELECT") => (opened(2), "OK x"),
            _ => (String::new(), "NO [NOPERM] tidak boleh"),
        })
        .await;
        let plain = Caps { mv: false, uidplus: true };
        for (kind, extra) in [("seen", serde_json::json!({ "value": true })), ("destroy", serde_json::json!({})), ("move", serde_json::json!({ "mailbox": "Arsip" }))] {
            let mut payload = extra;
            payload["id"] = "i1.5.INBOX".into();
            let st = Store::memory().unwrap();
            let id = st.push_op(kind, &payload).unwrap();
            let op = st.ops().unwrap().into_iter().find(|o| o.id == id).unwrap();
            let st: Db = std::sync::Mutex::new(st);
            for caps in [&plain, &Caps { mv: true, uidplus: true }] {
                assert!(matches!(execute(&mut s, &st, caps, &op).await, Err(Error::Rejected(_))), "{kind}");
            }
        }
        assert!(matches!(uid_search(&mut s, "ALL").await, Err(Error::Rejected(m)) if m.contains("tidak boleh")));
        assert!(empty(&mut s, "Trash").await.is_err());
    }

    #[tokio::test]
    async fn hapus_yang_ditolak_mencabut_tanda_dan_tanpa_uidplus_email_lain_aman() {
        let (mut s, log) = fake(|cmd| match cmd {
            c if c.starts_with("UID EXPUNGE") => (String::new(), "NO x"),
            "UID SEARCH DELETED" => ("* SEARCH 5 9\r\n".into(), "OK x"),
            _ => (String::new(), "OK x"),
        })
        .await;
        assert!(expunge_uids(&mut s, &[5], true).await.is_err());
        assert_eq!(sent(&log, "UID STORE"), ["UID STORE 5 +FLAGS.SILENT (\\Deleted)", "UID STORE 5 -FLAGS.SILENT (\\Deleted)"]);
        // Email 9 ditandai aplikasi lain: EXPUNGE biasa akan ikut membuangnya.
        expunge_uids(&mut s, &[5], false).await.unwrap();
        assert!(sent(&log, "EXPUNGE").is_empty());
        expunge_uids(&mut s, &[5, 9], false).await.unwrap();
        assert_eq!(sent(&log, "EXPUNGE").len(), 1);
    }

    fn cached(uid: u32) -> Email {
        crate::mime::email_from(b"Subject: x\r\n\r\n", &email_id(1, uid, "INBOX"), "INBOX", "2026-01-01T00:00:00Z", 1, vec![])
    }

    #[tokio::test]
    async fn pencarian_yang_ditolak_tidak_mengosongkan_folder() {
        let (mut s, _) = fake(|cmd| match cmd {
            c if c.starts_with("LIST") => ("* LIST () \"/\" INBOX\r\n".into(), "OK x"),
            c if c.starts_with("CAPABILITY") => ("* CAPABILITY IMAP4rev1\r\n".into(), "OK x"),
            c if c.starts_with("STATUS") => ("* STATUS INBOX (MESSAGES 1 UIDNEXT 900 UIDVALIDITY 1 UNSEEN 1)\r\n".into(), "OK x"),
            c if c.starts_with("EXAMINE") => (opened(1), "OK x"),
            c if c.starts_with("UID SEARCH") => (String::new(), "NO [SERVERBUG] rusak"),
            _ => (String::new(), "OK x"),
        })
        .await;
        let d: Db = std::sync::Mutex::new(Store::memory().unwrap());
        db(&d).set_meta("imap.uv.INBOX", "1").unwrap();
        db(&d).upsert_emails(&[cached(5)]).unwrap();
        sync(&mut s, &d).await.unwrap();
        assert_eq!(db(&d).emails_in("INBOX", 10).unwrap().len(), 1);
        assert_eq!(db(&d).meta("imap.sig.INBOX").unwrap(), None, "dicoba lagi di putaran berikutnya");
    }

    #[tokio::test]
    async fn sisa_email_baru_diambil_di_putaran_berikutnya() {
        let last = 10 + BATCH as u32 + 5;
        let (mut s, log) = fake(move |cmd| match cmd {
            c if c.starts_with("LIST") => ("* LIST () \"/\" INBOX\r\n".into(), "OK x"),
            c if c.starts_with("CAPABILITY") => ("* CAPABILITY IMAP4rev1 CONDSTORE\r\n".into(), "OK x"),
            c if c.starts_with("STATUS") => ("* STATUS INBOX (MESSAGES 9 UIDNEXT 900 UIDVALIDITY 1 UNSEEN 0 HIGHESTMODSEQ 7)\r\n".into(), "OK x"),
            c if c.starts_with("EXAMINE") => (opened(9), "OK x"),
            "UID SEARCH UNDELETED" => (format!("* SEARCH{}\r\n", (10..=last).map(|u| format!(" {u}")).collect::<String>()), "OK x"),
            c if c.starts_with("UID FETCH") => (format!("{}", c.split(' ').nth(2).unwrap().split(',').flat_map(|p| {
                let (a, b) = p.split_once(':').unwrap_or((p, p));
                a.parse::<u32>().unwrap()..=b.parse::<u32>().unwrap()
            }).map(|u| row(u, "")).collect::<String>()), "OK x"),
            _ => (String::new(), "OK x"),
        })
        .await;
        let d: Db = std::sync::Mutex::new(Store::memory().unwrap());
        db(&d).set_meta("imap.uv.INBOX", "1").unwrap();
        db(&d).upsert_emails(&[cached(10)]).unwrap();
        sync(&mut s, &d).await.unwrap();
        assert_eq!(db(&d).meta("imap.sig.INBOX").unwrap(), None);
        // Setelah sisanya cukup sedikit, folder yang tidak berubah boleh dilewati lagi.
        db(&d).upsert_emails(&(10..=last).map(cached).collect::<Vec<_>>()).unwrap();
        sync(&mut s, &d).await.unwrap();
        assert!(db(&d).meta("imap.sig.INBOX").unwrap().is_some());
        let n = sent(&log, "EXAMINE").len();
        sync(&mut s, &d).await.unwrap();
        assert_eq!(sent(&log, "EXAMINE").len(), n);
    }

    /// INBOX berisi `uids` menurut server, tanpa CONDSTORE. `fetch` menjawab UID FETCH.
    async fn inbox(search: &'static str, exists: u32, fetch: impl Fn(&str) -> (String, &'static str) + Send + 'static) -> (ImapSession, Log) {
        fake(move |cmd| match cmd {
            c if c.starts_with("LIST") => ("* LIST () \"/\" INBOX\r\n".into(), "OK x"),
            c if c.starts_with("CAPABILITY") => ("* CAPABILITY IMAP4rev1\r\n".into(), "OK x"),
            c if c.starts_with("STATUS") => (format!("* STATUS INBOX (MESSAGES {exists} UIDNEXT 900 UIDVALIDITY 1 UNSEEN 0)\r\n"), "OK x"),
            c if c.starts_with("EXAMINE") || c.starts_with("SELECT") => (opened(exists), "OK x"),
            "UID SEARCH UNSEEN" | "UID SEARCH UNSEEN UNDELETED" => ("* SEARCH\r\n".into(), "OK x"),
            "UID SEARCH UNDELETED" => (format!("* SEARCH{search}\r\n"), "OK x"),
            // Semua UID sampai 800; yang tidak ada di `search` bertanda \Deleted.
            "UID SEARCH ALL" => (format!("* SEARCH{}\r\n", (1..=exists).map(|u| format!(" {u}")).collect::<String>()), "OK x"),
            c if c.starts_with("UID FETCH") => fetch(c),
            _ => (String::new(), "OK x"),
        })
        .await
    }

    fn row(uid: u32, flags: &str) -> String {
        format!("* {uid} FETCH (UID {uid} FLAGS ({flags}) INTERNALDATE \"01-Dec-2026 10:00:00 +0000\" RFC822.SIZE 10 BODY[HEADER.FIELDS (SUBJECT)] {{14}}\r\nSubject: x\r\n\r\n)\r\n")
    }

    #[tokio::test]
    async fn email_bertanda_hapus_tidak_menutupi_email_lain() {
        // 300 email terbaru ditandai hapus oleh aplikasi lain, tanpa dibuang; email 1 sampai 5 biasa.
        let (mut s, _) = inbox(" 1 2 3 4 5", 305, |c| {
            let set = c.split(' ').nth(2).unwrap();
            let uids = set.split(',').flat_map(|p| {
                let (a, b) = p.split_once(':').unwrap_or((p, p));
                a.parse::<u32>().unwrap()..=b.parse::<u32>().unwrap()
            });
            (uids.map(|u| row(u, if u > 5 { "\\Deleted" } else { "" })).collect(), "OK x")
        })
        .await;
        let d: Db = std::sync::Mutex::new(Store::memory().unwrap());
        for _ in 0..2 {
            sync(&mut s, &d).await.unwrap();
        }
        assert_eq!(db(&d).emails_in("INBOX", 10).unwrap().len(), 5);
        assert_eq!(db(&d).mailboxes().unwrap()[0].total, 5);
    }

    #[tokio::test]
    async fn pengambilan_yang_ditolak_dicoba_lagi() {
        let (mut s, _) = inbox(" 5 6", 2, |_| (String::new(), "NO [UNAVAILABLE] nanti")).await;
        let d: Db = std::sync::Mutex::new(Store::memory().unwrap());
        sync(&mut s, &d).await.unwrap();
        assert_eq!(db(&d).meta("imap.sig.INBOX").unwrap(), None, "email belum terambil, jadi foldernya belum selesai");
    }

    #[tokio::test]
    async fn daftar_folder_yang_ditolak_tidak_mengosongkan_akun() {
        let (mut s, _) = fake(|cmd| match cmd {
            c if c.starts_with("LIST") => (String::new(), "NO [UNAVAILABLE] nanti"),
            _ => (String::new(), "OK x"),
        })
        .await;
        let d: Db = std::sync::Mutex::new(Store::memory().unwrap());
        db(&d).replace_mailboxes(&[Mailbox { id: "INBOX".into(), ..Default::default() }]).unwrap();
        db(&d).upsert_emails(&[cached(5)]).unwrap();
        let _ = sync(&mut s, &d).await;
        assert_eq!(db(&d).emails_in("INBOX", 10).unwrap().len(), 1);
        assert_eq!(db(&d).mailboxes().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn sinkron_tidak_mengembalikan_email_yang_baru_dipindah() {
        let d: std::sync::Arc<Db> = std::sync::Arc::new(std::sync::Mutex::new(Store::memory().unwrap()));
        db(&d).set_meta("imap.uv.INBOX", "1").unwrap();
        db(&d).upsert_emails(&[cached(5)]).unwrap();
        let user = d.clone();
        // Pengguna memindahkan email tepat saat server menjawab bahwa tandanya berubah.
        let (mut s, _) = inbox(" 5", 1, move |_| {
            crate::ops::queue_email(&mut db(&user), "move", json!({ "id": email_id(1, 5, "INBOX"), "mailbox": "Trash" }), true).unwrap();
            ("* 1 FETCH (UID 5 FLAGS (\\Seen))\r\n".into(), "OK x")
        })
        .await;
        sync(&mut s, &d).await.unwrap();
        assert_eq!(db(&d).email(&email_id(1, 5, "INBOX")).unwrap().unwrap().mailbox_ids, ["Trash"]);
    }

    #[tokio::test]
    async fn urungkan_yang_terlambat_tidak_diam_diam_hilang() {
        // Email 5 sudah terlanjur dipindah ke Trash di server, jadi tidak ada lagi di INBOX.
        let (mut s, _) = fake(|cmd| match cmd {
            c if c.starts_with("SELECT") => (opened(1), "OK x"),
            c if c.starts_with("UID SEARCH") => ("* SEARCH\r\n".into(), "OK x"),
            _ => (String::new(), "OK x"),
        })
        .await;
        let d: Db = std::sync::Mutex::new(Store::memory().unwrap());
        let mut m = cached(5);
        m.mailbox_ids = vec!["Trash".into()];
        db(&d).upsert_emails(&[m.clone()]).unwrap();
        crate::ops::queue_email(&mut db(&d), "move", json!({ "id": m.id, "mailbox": "INBOX" }), false).unwrap();
        let problems = flush(&mut s, &d).await.unwrap();
        assert_eq!(problems.len(), 1, "pengguna harus tahu");
        assert_eq!(db(&d).email(&m.id).unwrap().unwrap().mailbox_ids, ["Trash"]);
    }

    #[tokio::test]
    async fn perubahan_dari_perangkat_lain_tidak_hilang_selama_pindah_ditahan() {
        let (mut s, log) = fake(move |cmd| match cmd {
            c if c.starts_with("LIST") => ("* LIST () \"/\" INBOX\r\n".into(), "OK x"),
            c if c.starts_with("CAPABILITY") => ("* CAPABILITY IMAP4rev1 CONDSTORE\r\n".into(), "OK x"),
            c if c.starts_with("STATUS") => ("* STATUS INBOX (MESSAGES 2 UIDNEXT 12 UIDVALIDITY 1 UNSEEN 0 HIGHESTMODSEQ 9)\r\n".into(), "OK x"),
            c if c.starts_with("EXAMINE") => (opened(2), "OK x"),
            "UID SEARCH UNDELETED" => ("* SEARCH 10 11\r\n".into(), "OK x"),
            "UID SEARCH UNSEEN UNDELETED" => ("* SEARCH\r\n".into(), "OK x"),
            c if c.contains("CHANGEDSINCE 5") => ("* 2 FETCH (UID 11 FLAGS (\\Flagged))\r\n".into(), "OK x"),
            _ => (String::new(), "OK x"),
        })
        .await;
        let d: Db = std::sync::Mutex::new(Store::memory().unwrap());
        db(&d).set_meta("imap.uv.INBOX", "1").unwrap();
        db(&d).set_meta("imap.modseq.INBOX", "5").unwrap();
        db(&d).upsert_emails(&[cached(10), cached(11)]).unwrap();
        let id = email_id(1, 11, "INBOX");
        crate::ops::queue_email(&mut db(&d), "move", serde_json::json!({ "id": id, "mailbox": "Arsip" }), true).unwrap();
        sync(&mut s, &d).await.unwrap();
        // Diurungkan: bintang dari perangkat lain tetap sampai.
        crate::ops::queue_email(&mut db(&d), "move", serde_json::json!({ "id": id, "mailbox": "INBOX" }), true).unwrap();
        crate::ops::release_moves(&db(&d)).unwrap();
        flush(&mut s, &d).await.unwrap();
        sync(&mut s, &d).await.unwrap();
        assert!(db(&d).email(&id).unwrap().unwrap().flagged, "{:?}", sent(&log, "UID FETCH"));
    }

    #[tokio::test]
    async fn email_bertanda_hapus_tidak_menutupi_email_lain_dan_folder_tetap_bisa_dilewati() {
        // UID 11 ada di celah; 12 dan seterusnya ditandai hapus aplikasi lain dan belum dibersihkan.
        let last = 12 + BATCH as u32 + 5;
        let row = |u: u32, flags: &str| {
            let head = "Subject: x\r\n\r\n";
            format!("* {u} FETCH (UID {u} FLAGS ({flags}) INTERNALDATE \"01-Jan-2026 00:00:00 +0000\" RFC822.SIZE 9 BODY[HEADER] {{{}}}\r\n{head})\r\n", head.len())
        };
        let list = move |from: u32| format!("* SEARCH{}\r\n", (from..=last).map(|u| format!(" {u}")).collect::<String>());
        let (mut s, log) = fake(move |cmd| match cmd {
            c if c.starts_with("LIST") => ("* LIST () \"/\" INBOX\r\n".into(), "OK x"),
            c if c.starts_with("CAPABILITY") => ("* CAPABILITY IMAP4rev1 CONDSTORE\r\n".into(), "OK x"),
            c if c.starts_with("STATUS") => ("* STATUS INBOX (MESSAGES 9 UIDNEXT 900 UIDVALIDITY 1 UNSEEN 0 HIGHESTMODSEQ 7)\r\n".into(), "OK x"),
            c if c.starts_with("EXAMINE") => (opened(9), "OK x"),
            "UID SEARCH UNDELETED" => ("* SEARCH 10 11\r\n".into(), "OK x"),
            "UID SEARCH ALL" => (list(10), "OK x"),
            "UID SEARCH UNSEEN UNDELETED" => ("* SEARCH\r\n".into(), "OK x"),
            c if c.starts_with("UID FETCH") && c.contains("INTERNALDATE") => {
                let set = c.split(' ').nth(2).unwrap();
                let (a, b) = set.split_once(':').unwrap_or((set, set));
                ((a.parse::<u32>().unwrap()..=b.parse().unwrap()).map(|u| row(u, if u >= 12 { "\\Deleted" } else { "" })).collect(), "OK x")
            }
            _ => (String::new(), "OK x"),
        })
        .await;
        let d: Db = std::sync::Mutex::new(Store::memory().unwrap());
        db(&d).set_meta("imap.uv.INBOX", "1").unwrap();
        db(&d).upsert_emails(&[cached(10)]).unwrap();
        sync(&mut s, &d).await.unwrap();
        assert!(db(&d).email(&email_id(1, 11, "INBOX")).unwrap().is_some());
        let n = sent(&log, "EXAMINE").len();
        sync(&mut s, &d).await.unwrap();
        assert_eq!(sent(&log, "EXAMINE").len(), n, "folder yang tidak berubah tidak diperiksa terus");
    }

    #[tokio::test]
    async fn folder_berspasi_diganti_nama_di_induknya_dan_tanda_pemisah_ditolak() {
        let (mut s, log) = fake(|cmd| match cmd {
            r#"LIST "" "INBOX.Proyek Lama""# => ("* LIST () \".\" \"INBOX.Proyek Lama\"\r\n".into(), "OK x"),
            "LIST \"\" \"\"" => ("* LIST (\\Noselect) \".\" \"\"\r\n".into(), "OK x"),
            c if c.starts_with("LIST") && c.ends_with('*') => ("* LIST () \".\" INBOX\r\n".into(), "OK x"),
            c if c.starts_with("LIST") => (String::new(), "BAD x"),
            _ => (String::new(), "OK x"),
        })
        .await;
        let d: Db = std::sync::Mutex::new(Store::memory().unwrap());
        assert_eq!(folder_op(&mut s, &d, "rename", "INBOX.Proyek Lama", "Arsip Baru").await.unwrap(), "INBOX.Arsip Baru");
        for op in ["create", "rename"] {
            assert!(matches!(folder_op(&mut s, &d, op, "INBOX.Proyek Lama", "PT. Maju").await, Err(Error::Rejected(m)) if m.contains("\".\"")));
        }
        assert!(sent(&log, "CREATE").is_empty());
        assert_eq!(create_child(&mut s, Some("INBOX"), "PT. Maju").await.unwrap(), "INBOX.PT- Maju");
    }

    #[test]
    fn folder_bertingkat_jadi_nama_ujung() {
        assert_eq!(leaf("INBOX/Billing"), ("Billing".to_string(), 1));
        assert_eq!(leaf("Proyek/2026/Q1"), ("Q1".to_string(), 2));
        assert_eq!(leaf("Notes"), ("Notes".to_string(), 0));
    }

    #[test]
    fn id_email_bolak_balik_termasuk_folder_bertitik() {
        let id = email_id(7, 42, "INBOX.Proyek.2026");
        assert_eq!(id, "i7.42.INBOX.Proyek.2026");
        assert_eq!(parse_id(&id), Some((7, 42, "INBOX.Proyek.2026")));
        assert_eq!(parse_id("Mabc"), None);
        assert_eq!(parse_id("i7.x.INBOX"), None);
        assert_eq!(parse_id("i7.1."), None);
    }

    #[test]
    fn daftar_uid_diringkas() {
        assert_eq!(uid_set(&[5, 1, 2, 3, 9, 12, 13, 2]), "1:3,5,9,12:13");
        assert_eq!(uid_set(&[4]), "4");
    }

    #[test]
    fn nama_folder_dikutip_dan_diurai() {
        assert_eq!(quote(r#"A"b\c"#), r#""A\"b\\c""#);
        assert_eq!(quote("a\r\nA1 DELETE x"), r#""aA1 DELETE x""#);
        assert_eq!(display_name("INBOX.Proyek", Some(".")), "INBOX/Proyek");
        assert_eq!(display_name("Entw&APw-rfe", Some("/")), "Entwürfe");
    }

    #[test]
    fn peran_dari_nama_umum() {
        assert_eq!(role_of("INBOX", &[]).as_deref(), Some("inbox"));
        assert_eq!(role_of("INBOX.Sent Items", &[]).as_deref(), Some("sent"));
        assert_eq!(role_of("Spam", &[]).as_deref(), Some("junk"));
        assert_eq!(role_of("Proyek", &[]), None);
    }

    #[test]
    fn flag_menjadi_keyword() {
        let k = keywords(["\\Seen", "\\Recent", "$label-kerja", "\\Flagged"].into_iter().map(String::from));
        assert_eq!(k, ["$seen", "$label-kerja", "$flagged"]);
    }
}
