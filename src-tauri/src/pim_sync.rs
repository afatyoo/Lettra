//! Tugas dan catatan di penyimpanan lokal, dan penyamaannya dengan server.
//!
//! Setiap perubahan ditulis dulu ke tabel `pim` (lengkap dengan pesan yang akan diunggah), lalu
//! dikirim oleh `refresh`. Satu item selalu punya satu baris; `dirty` naik tiap kali diubah, jadi
//! perubahan yang dibuat saat pengiriman sedang berjalan tidak dianggap sudah terkirim.
use crate::account::Active;
use crate::jmap::Error;
use crate::notes::{self, Note, NoteInput};
use crate::pim_folder::{self, Kind};
use crate::store::{PimRow, Store};
use crate::tasks::{self, Task};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// Folder yang belum ada dicari ulang paling cepat tiap sekian menit.
const LOOKUP_MINUTES: i64 = 10;
const FETCH: usize = 20;

fn name(kind: Kind) -> &'static str {
    match kind {
        Kind::Tasks => "tasks",
        Kind::Notes => "notes",
    }
}

fn db(a: &Active) -> std::sync::MutexGuard<'_, Store> {
    a.db.lock().unwrap_or_else(|p| p.into_inner())
}

fn new_uid() -> String {
    let b: [u8; 16] = rand::random();
    let h: String = b.iter().map(|x| format!("{x:02X}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// Uid yang selalu sama untuk asal yang sama, supaya mencentang dua kali tidak membuat dua salinan.
fn derived_uid(parts: &[&str]) -> String {
    Sha256::digest(parts.join("\n").as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect()
}

fn time(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc))
}

/// Waktu ubah baru. Formatnya berketelitian detik, jadi selalu dibuat lebih baru dari yang lama.
fn stamp(now: DateTime<Utc>, before: Option<&str>) -> String {
    let t = match before.and_then(time) {
        Some(b) if b >= now - Duration::seconds(1) => b + Duration::seconds(1),
        _ => now,
    };
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

// ---------- perubahan lokal ----------

/// Tulis perubahan lokal. Akun POP3 tidak punya server untuk dikirimi, jadi barisnya langsung bersih.
fn put_local(st: &Store, kind: Kind, uid: &str, updated: &str, data: String, raw: &[u8], local_only: bool) -> Result<(), String> {
    let old = st.pim_row(name(kind), uid)?.unwrap_or_default();
    let row = PimRow { uid: uid.into(), updated: updated.into(), data, dirty: if local_only { 0 } else { old.dirty + 1 }, deleted: false, error: None, ..old };
    st.pim_put(name(kind), &row, Some(raw))
}

fn delete_local(st: &Store, kind: Kind, uid: &str, now: DateTime<Utc>, local_only: bool) -> Result<(), String> {
    let Some(old) = st.pim_row(name(kind), uid)? else { return Ok(()) };
    // Baris tetap disimpan sebagai tanda hapus: pengiriman mungkin sedang berjalan.
    if local_only {
        return st.pim_remove(name(kind), uid);
    }
    let row = PimRow { updated: stamp(now, Some(&old.updated)), dirty: old.dirty + 1, deleted: true, error: None, ..old };
    st.pim_put(name(kind), &row, None)
}

fn live_tasks(st: &Store) -> Result<Vec<Task>, String> {
    Ok(st.pim_rows("tasks")?.into_iter().filter(|r| !r.deleted).filter_map(|r| serde_json::from_str(&r.data).ok()).collect())
}

fn put_task(st: &Store, t: &Task, from: &str, local_only: bool) -> Result<(), String> {
    let data = serde_json::to_string(t).map_err(|e| e.to_string())?;
    put_local(st, Kind::Tasks, &t.uid, &t.updated, data, &tasks::build_message(t, from), local_only)
}

/// Antarmuka mengenali teks ini, lalu mengulang simpanan di atas isi terbaru (CHANGED di Tasks.tsx).
const CHANGED: &str = "Tugas ini sudah diubah di tempat lain";

fn save_task(st: &Store, mut t: Task, from: &str, now: DateTime<Utc>, local_only: bool) -> Result<Task, String> {
    t.title = t.title.trim().to_string();
    let old = if t.uid.is_empty() { None } else { live_tasks(st)?.into_iter().find(|x| x.uid == t.uid) };
    if t.uid.is_empty() {
        t.uid = new_uid();
    } else if old.is_none() {
        return Err("Tugas tidak ditemukan".into());
    }
    // `updated` kosong berarti pemanggil tidak meminta pemeriksaan.
    if old.as_ref().is_some_and(|o| !t.updated.is_empty() && t.updated != o.updated) {
        return Err(CHANGED.into());
    }
    if t.priority.is_empty() {
        t.priority = "normal".into();
    }
    if t.status.is_empty() {
        t.status = "todo".into();
    }
    if t.status == "done" {
        t.percent = 100;
        t.completed_at.get_or_insert_with(|| now.to_rfc3339_opts(SecondsFormat::Secs, true));
    } else {
        t.completed_at = None;
        t.percent = t.percent.min(99);
    }
    if t.due.as_deref().is_some_and(|d| d.contains('T')) {
        if t.time_zone.as_deref().unwrap_or_default().is_empty() {
            t.time_zone = iana_time_zone::get_timezone().ok();
        }
    } else {
        t.time_zone = None;
    }
    if let Some(old) = &old {
        t.id = old.id.clone();
        t.created = old.created.clone();
        if t.extra.is_empty() {
            t.extra = old.extra.clone();
        }
    }
    t.updated = stamp(now, old.as_ref().map(|o| o.updated.as_str()));
    if time(&t.created).is_none() {
        t.created = t.updated.clone();
    }
    tasks::validate(&t)?;
    put_task(st, &t, from, local_only)?;
    Ok(t)
}

fn toggle(st: &Store, uid: &str, done: bool, from: &str, now: DateTime<Utc>, local_only: bool) -> Result<(), String> {
    let all = live_tasks(st)?;
    let mut t = all.iter().find(|t| t.uid == uid).cloned().ok_or("Tugas tidak ditemukan")?;
    if (t.status == "done") == done {
        return Ok(());
    }
    let next_uid = derived_uid(&[&t.uid, t.due.as_deref().unwrap_or_default()]);
    t.status = if done { "done" } else { "todo" }.into();
    t.percent = 0;
    t.completed_at = None;
    let t = save_task(st, t, from, now, local_only)?;
    let existing = all.iter().find(|x| x.uid == next_uid);
    if !done {
        // Tugas berikutnya ditarik kembali selama ia dan subtugasnya belum disentuh.
        let fresh = |t: &Task| t.status == "todo" && t.updated == t.created;
        let copies: HashSet<String> = all.iter().filter(|c| c.parent.as_deref() == Some(uid)).map(|c| derived_uid(&[&c.uid, &next_uid])).collect();
        let children: Vec<&Task> = all.iter().filter(|c| c.parent.as_deref() == Some(next_uid.as_str())).collect();
        if let Some(next) = existing.filter(|n| fresh(n) && children.iter().all(|c| fresh(c) && copies.contains(&c.uid))) {
            for child in children {
                delete_local(st, Kind::Tasks, &child.uid, now, local_only)?;
            }
            delete_local(st, Kind::Tasks, &next.uid, now, local_only)?;
        }
        return Ok(());
    }
    if existing.is_some() || t.parent.is_some() {
        return Ok(());
    }
    let Some(mut next) = tasks::next_task(&t, &next_uid, now) else { return Ok(()) };
    // Bila uid ini pernah dihapus, waktu ubahnya harus lebih baru dari tanda hapusnya.
    let before = st.pim_row("tasks", &next_uid)?.map(|r| r.updated);
    next.updated = stamp(now, before.as_deref());
    next.created = next.updated.clone();
    next.id = String::new();
    put_task(st, &next, from, local_only)?;
    for c in all.iter().filter(|c| c.parent.as_deref() == Some(uid)) {
        let child_uid = derived_uid(&[&c.uid, &next_uid]);
        let before = st.pim_row("tasks", &child_uid)?.map(|r| r.updated);
        let when = stamp(now, before.as_deref());
        let copy = Task {
            uid: child_uid, id: String::new(), parent: Some(next_uid.clone()), status: "todo".into(), percent: 0, completed_at: None,
            due: None, start: None, time_zone: None, alert_minutes: None, created: when.clone(), updated: when, ..c.clone()
        };
        put_task(st, &copy, from, local_only)?;
    }
    Ok(())
}

pub fn tasks(a: &Active) -> Result<Vec<Task>, String> {
    live_tasks(&db(a))
}

pub fn task_save(a: &Active, input: Task) -> Result<Task, String> {
    save_task(&db(a), input, &a.account.email, Utc::now(), a.is_pop3())
}

pub fn task_delete(a: &Active, uid: &str) -> Result<(), String> {
    let st = db(a);
    let now = Utc::now();
    for c in live_tasks(&st)?.iter().filter(|c| c.parent.as_deref() == Some(uid)) {
        delete_local(&st, Kind::Tasks, &c.uid, now, a.is_pop3())?;
    }
    delete_local(&st, Kind::Tasks, uid, now, a.is_pop3())
}

pub fn task_toggle(a: &Active, uid: &str, done: bool) -> Result<(), String> {
    toggle(&db(a), uid, done, &a.account.email, Utc::now(), a.is_pop3())
}

pub fn task_lists_rename(a: &Active, from: &str, to: &str) -> Result<(), String> {
    if from.is_empty() {
        return Ok(());
    }
    let st = db(a);
    for mut t in live_tasks(&st)?.into_iter().filter(|t| t.list == from) {
        t.list = to.trim().to_string();
        save_task(&st, t, &a.account.email, Utc::now(), a.is_pop3())?;
    }
    Ok(())
}

fn live_notes(st: &Store) -> Result<Vec<Note>, String> {
    Ok(st.pim_rows("notes")?.into_iter().filter(|r| !r.deleted).filter_map(|r| serde_json::from_str(&r.data).ok()).collect())
}

fn save_note(st: &Store, input: NoteInput, from: &str, now: DateTime<Utc>, local_only: bool) -> Result<Note, String> {
    notes::validate(&input)?;
    let given = input.uid.clone().unwrap_or_default();
    let old = if given.is_empty() { None } else { live_notes(st)?.into_iter().find(|n| n.uid == given) };
    if !given.is_empty() && old.is_none() {
        return Err("Catatan tidak ditemukan".into());
    }
    if old.as_ref().is_some_and(|n| n.read_only) {
        return Err("Catatan ini hanya bisa dibaca".into());
    }
    if old.as_ref().is_some_and(|o| input.base.as_deref().is_some_and(|b| b != o.updated)) {
        return Err("Catatan ini sudah diubah di perangkat lain. Muat versi terbaru dulu.".into());
    }
    let uid = if given.is_empty() { new_uid() } else { given };
    let updated = stamp(now, old.as_ref().map(|n| n.updated.as_str()));
    let created = old.as_ref().map(|n| n.created.clone()).unwrap_or_else(|| updated.clone());
    let old_raw = if old.is_some() { st.pim_raw("notes", &uid)? } else { None };
    let raw = notes::build_message(&input, &uid, &created, &updated, from, old_raw.as_deref())?;
    let id = old.map(|n| n.id).unwrap_or_default();
    let note = notes::parse_message(&raw, &id, false).ok_or("Catatan tidak bisa dibaca ulang")?;
    put_local(st, Kind::Notes, &uid, &updated, serde_json::to_string(&note).map_err(|e| e.to_string())?, &raw, local_only)?;
    Ok(note)
}

pub fn notes(a: &Active) -> Result<Vec<Note>, String> {
    live_notes(&db(a))
}

fn full_note(st: &Store, uid: &str) -> Result<Note, String> {
    let row = st.pim_row("notes", uid)?.filter(|r| !r.deleted).ok_or("Catatan tidak ditemukan")?;
    let raw = st.pim_raw("notes", uid)?.unwrap_or_default();
    notes::parse_message(&raw, &row.server_id, true).ok_or_else(|| "Catatan tidak bisa dibaca ulang".into())
}

pub fn note(a: &Active, uid: &str) -> Result<Note, String> {
    full_note(&db(a), uid)
}

pub fn note_save(a: &Active, input: NoteInput) -> Result<Note, String> {
    save_note(&db(a), input, &a.account.email, Utc::now(), a.is_pop3())
}

pub fn note_delete(a: &Active, uid: &str) -> Result<(), String> {
    let st = db(a);
    if live_notes(&st)?.iter().any(|n| n.uid == uid && n.read_only) {
        return Err("Catatan ini hanya bisa dibaca".into());
    }
    delete_local(&st, Kind::Notes, uid, Utc::now(), a.is_pop3())
}

fn rename_label(st: &Store, from_label: &str, to: &str, from: &str, now: DateTime<Utc>, local_only: bool) -> Result<(), String> {
    let to = to.trim();
    for n in live_notes(st)?.into_iter().filter(|n| !n.read_only && n.labels.iter().any(|l| l == from_label)) {
        let full = full_note(st, &n.uid)?;
        let mut labels: Vec<String> = Vec::new();
        for l in &full.labels {
            let l = if l == from_label { to } else { l.as_str() };
            if !l.is_empty() && !labels.iter().any(|x| x == l) {
                labels.push(l.to_string());
            }
        }
        save_note(st, NoteInput { uid: Some(n.uid), html: full.html, labels, pinned: full.pinned, files: full.files, base: None }, from, now, local_only)?;
    }
    Ok(())
}

pub fn note_labels_rename(a: &Active, from: &str, to: &str) -> Result<(), String> {
    rename_label(&db(a), from, to, &a.account.email, Utc::now(), a.is_pop3())
}

// ---------- impor massal (PST) ----------

/// Hasil impor massal.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Imported {
    pub saved: usize,
    pub duplicates: usize,
    pub failed: usize,
    pub error: Option<String>,
}

fn words(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Kunci duplikat tugas: judul plus tanggal tenggat (tanpa jam).
fn task_key(t: &Task) -> (String, String) {
    (words(&t.title), t.due.as_deref().map(|d| d.chars().take(10).collect()).unwrap_or_default())
}

fn insert(st: &Store, kind: Kind, uid: &str, updated: &str, data: String, raw: &[u8], local_only: bool) -> Result<(), String> {
    let row = PimRow { uid: uid.into(), updated: updated.into(), data, dirty: if local_only { 0 } else { 1 }, ..Default::default() };
    st.pim_put(name(kind), &row, Some(raw))
}

/// Simpan banyak tugas baru dalam satu transaksi. Waktu buat dan ubah asli dipertahankan;
/// yang sudah ada (judul + tenggat), di penyimpanan atau di daftar ini, dilewati.
fn import_tasks_in(st: &Store, list: Vec<Task>, from: &str, now: DateTime<Utc>, local_only: bool) -> Result<Imported, String> {
    let mut seen: HashSet<(String, String)> = live_tasks(st)?.iter().map(task_key).collect();
    let now_s = now.to_rfc3339_opts(SecondsFormat::Secs, true);
    st.pim_batch(|st| {
        let mut out = Imported::default();
        for mut t in list {
            t.title = t.title.trim().to_string();
            if !seen.insert(task_key(&t)) {
                out.duplicates += 1;
                continue;
            }
            t.uid = new_uid();
            t.id = String::new();
            for (v, d) in [(&mut t.priority, "normal"), (&mut t.status, "todo")] {
                if v.is_empty() {
                    *v = d.into();
                }
            }
            if time(&t.updated).is_none() {
                t.updated = now_s.clone();
            }
            if time(&t.created).is_none() {
                t.created = t.updated.clone();
            }
            if let Err(e) = tasks::validate(&t) {
                out.failed += 1;
                out.error.get_or_insert(e);
                continue;
            }
            let data = serde_json::to_string(&t).map_err(|e| e.to_string())?;
            insert(st, Kind::Tasks, &t.uid, &t.updated, data, &tasks::build_message(&t, from), local_only)?;
            out.saved += 1;
        }
        Ok(out)
    })
}

/// Seperti `import_tasks_in`, untuk catatan; duplikat = teks yang sama (spasi dan huruf besar diabaikan).
fn import_notes_in(st: &Store, list: Vec<crate::pst_items::NoteImport>, from: &str, now: DateTime<Utc>, local_only: bool) -> Result<Imported, String> {
    let mut seen: HashSet<String> = live_notes(st)?.iter().map(|n| words(&n.text)).collect();
    let now_s = now.to_rfc3339_opts(SecondsFormat::Secs, true);
    st.pim_batch(|st| {
        let mut out = Imported::default();
        for n in list {
            let uid = new_uid();
            let updated = if time(&n.updated).is_some() { n.updated.clone() } else { now_s.clone() };
            let built = notes::validate(&n.input)
                .and_then(|_| notes::build_message(&n.input, &uid, &n.created, &updated, from, None))
                .and_then(|raw| notes::parse_message(&raw, "", false).map(|note| (raw, note)).ok_or_else(|| "Catatan tidak bisa dibaca ulang".to_string()));
            let (raw, note) = match built {
                Ok(x) => x,
                Err(e) => {
                    out.failed += 1;
                    out.error.get_or_insert(e);
                    continue;
                }
            };
            if !seen.insert(words(&note.text)) {
                out.duplicates += 1;
                continue;
            }
            insert(st, Kind::Notes, &uid, &note.updated, serde_json::to_string(&note).map_err(|e| e.to_string())?, &raw, local_only)?;
            out.saved += 1;
        }
        Ok(out)
    })
}

pub fn import_tasks(a: &Active, list: Vec<Task>) -> Result<Imported, String> {
    import_tasks_in(&db(a), list, &a.account.email, Utc::now(), a.is_pop3())
}

pub fn import_notes(a: &Active, list: Vec<crate::pst_items::NoteImport>) -> Result<Imported, String> {
    import_notes_in(&db(a), list, &a.account.email, Utc::now(), a.is_pop3())
}

/// Item yang ditolak server dicoba lagi pada sinkron berikutnya.
pub fn clear_errors(a: &Active) -> Result<(), String> {
    let st = db(a);
    for kind in ["tasks", "notes"] {
        for mut r in st.pim_rows(kind)?.into_iter().filter(|r| r.error.is_some()) {
            r.error = None;
            st.pim_put(kind, &r, None)?;
        }
    }
    Ok(())
}

// ---------- server ----------

struct Parsed {
    uid: String,
    updated: String,
    data: String,
    /// Boleh dihapus bila ada salinan yang lebih baru.
    ours: bool,
}

fn parse(kind: Kind, raw: &[u8], id: &str) -> Option<Parsed> {
    match kind {
        Kind::Tasks => {
            let t = tasks::parse_message(raw, id)?;
            Some(Parsed { data: serde_json::to_string(&t).ok()?, uid: t.uid, updated: t.updated, ours: true })
        }
        Kind::Notes => {
            let n = notes::parse_message(raw, id, false)?;
            Some(Parsed { data: serde_json::to_string(&n).ok()?, uid: n.uid, updated: n.updated, ours: !n.read_only })
        }
    }
}

#[allow(clippy::too_many_arguments)]
/// Gabungkan satu pesan dari server. `ids` adalah semua id yang sekarang ada di folder.
fn absorb(st: &Store, kind: Kind, p: Parsed, id: &str, raw: &[u8], ids: &HashSet<String>, folder: &str, from: &str) -> Result<(), String> {
    let k = name(kind);
    let Some(mut row) = st.pim_row(k, &p.uid)? else {
        let row = PimRow { uid: p.uid, server_id: id.into(), folder: folder.into(), updated: p.updated, data: p.data, ..Default::default() };
        return st.pim_put(k, &row, Some(raw));
    };
    if row.server_id == id || row.stale.iter().any(|s| s == id) {
        return Ok(());
    }
    let (local, remote) = (time(&row.updated), time(&p.updated));
    // Salinan di folder lain tidak dihitung: folder akun mungkin sudah berganti.
    let old_there = row.folder == folder && ids.contains(&row.server_id);
    let remote_wins = match remote.cmp(&local) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        // Sama persis: perubahan lokal menang; selain itu pilihannya harus sama di semua perangkat.
        std::cmp::Ordering::Equal => row.dirty == 0 && (!old_there || id > row.server_id.as_str()),
    };
    let loser = if remote_wins { std::mem::replace(&mut row.server_id, id.into()) } else { id.to_string() };
    // Isi lokal yang sudah terkirim tetapi salinannya hilang dari server dikirim ulang.
    if !remote_wins && row.dirty == 0 && !old_there {
        row.dirty = 1;
    }
    // Versi dari perangkat lain yang belum pernah kita lihat, sementara kita juga mengubahnya: dua-duanya
    // ketikan sungguhan. Yang kalah disimpan sebagai salinan "(konflik)".
    if !remote_wins && row.dirty > 0 && !row.deleted && p.ours {
        let local = st.pim_raw(k, &row.uid)?.unwrap_or_default();
        if !same_content(kind, &local, raw) {
            keep_raw(st, kind, raw, from)?;
        }
    }
    if p.ours && ids.contains(&loser) {
        row.stale.push(loser);
    }
    if remote_wins {
        // Perubahan lokal yang belum terkirim disimpan sebagai salinan, bukan dibuang.
        if row.dirty > 0 && !row.deleted && !same_content(kind, &st.pim_raw(k, &row.uid)?.unwrap_or_default(), raw) {
            keep_copy(st, kind, &row.uid, from)?;
        }
        row = PimRow { updated: p.updated, data: p.data, dirty: 0, deleted: false, error: None, folder: folder.into(), ..row };
        return st.pim_put(k, &row, Some(raw));
    }
    st.pim_put(k, &row, None)
}

/// Simpan isi lokal sebagai item baru berjudul "(konflik)", supaya ketikan yang kalah tidak hilang.
fn keep_copy(st: &Store, kind: Kind, uid: &str, from: &str) -> Result<(), String> {
    match st.pim_raw(name(kind), uid)? {
        Some(raw) => keep_raw(st, kind, &raw, from),
        None => Ok(()),
    }
}

/// Simpan isi pesan `raw` sebagai item baru berjudul "(konflik)".
fn keep_raw(st: &Store, kind: Kind, raw: &[u8], from: &str) -> Result<(), String> {
    let now = Utc::now();
    let suffix = crate::lang::tr("(konflik)", "(conflict)");
    match kind {
        Kind::Tasks => {
            let Some(mut t) = tasks::parse_message(raw, "") else { return Ok(()) };
            t.uid = new_uid();
            t.id = String::new();
            t.title = format!("{} {suffix}", t.title).chars().take(200).collect();
            t.updated = stamp(now, None);
            put_task(st, &t, from, false)
        }
        Kind::Notes => {
            let Some(n) = notes::parse_message(raw, "", true) else { return Ok(()) };
            // Penanda masuk ke baris pertama (judul), supaya salinannya mudah dikenali di daftar.
            let html = match n.html.find("</") {
                Some(i) if i > 0 => format!("{} {suffix}{}", &n.html[..i], &n.html[i..]),
                _ => format!("<p>{suffix}</p>{}", n.html),
            };
            save_note(st, NoteInput { uid: None, html, labels: n.labels, pinned: n.pinned, files: n.files, base: None }, from, now, false).map(|_| ())
        }
    }
}

/// Isi dua pesan sama, tanpa menghitung waktu ubah dan id server.
fn same_content(kind: Kind, a: &[u8], b: &[u8]) -> bool {
    match kind {
        Kind::Tasks => match (tasks::parse_message(a, ""), tasks::parse_message(b, "")) {
            (Some(x), Some(y)) => Task { updated: String::new(), ..x } == Task { updated: String::new(), ..y },
            _ => false,
        },
        Kind::Notes => match (notes::parse_message(a, "", false), notes::parse_message(b, "", false)) {
            (Some(x), Some(y)) => (x.html, x.labels, x.pinned) == (y.html, y.labels, y.pinned),
            _ => false,
        },
    }
}

/// Setelah membaca isi folder: buang baris yang pesannya dihapus dari perangkat lain, dan kirim ulang
/// item yang salinannya ada di folder lain (folder akun berganti, diganti nama, atau dibuang).
/// Mengembalikan true bila ada yang perlu dikirim ulang.
fn prune(st: &Store, kind: Kind, folder: &str, ids: &HashSet<String>) -> Result<bool, String> {
    let mut resend = false;
    for mut r in st.pim_rows(name(kind))? {
        if r.server_id.is_empty() {
            continue;
        }
        if r.folder != folder {
            // Tanda hapus disimpan: kalau folder lamanya muncul lagi, itemnya tidak hidup kembali.
            if !r.deleted {
                r.server_id.clear();
                r.stale.clear();
                r.folder.clear();
                r.dirty += 1;
                st.pim_put(name(kind), &r, None)?;
                resend = true;
            }
            continue;
        }
        if !ids.contains(&r.server_id) && (r.dirty == 0 || r.deleted) {
            st.pim_remove(name(kind), &r.uid)?;
        }
    }
    Ok(resend)
}

/// Setelah unggah berhasil: catat id baru. Perubahan yang datang selama pengiriman tetap menunggu.
fn uploaded(st: &Store, kind: Kind, uid: &str, rev: i64, id: &str, folder: &str) -> Result<(), String> {
    let Some(mut row) = st.pim_row(name(kind), uid)? else { return Ok(()) };
    let old = std::mem::replace(&mut row.server_id, id.into());
    let same_folder = std::mem::replace(&mut row.folder, folder.into()) == folder;
    if !old.is_empty() && old != id && same_folder && !row.stale.contains(&old) {
        row.stale.push(old);
    }
    row.stale.retain(|s| s != id);
    if row.dirty == rev {
        row.dirty = 0;
        row.error = None;
    }
    if let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&row.data) {
        v["id"] = id.into();
        row.data = v.to_string();
    }
    st.pim_put(name(kind), &row, None)
}

fn set_error(a: &Active, kind: Kind, uid: &str, rev: i64, message: &str) -> Result<(), String> {
    let st = db(a);
    if let Some(mut r) = st.pim_row(name(kind), uid)?.filter(|r| r.dirty == rev) {
        r.error = Some(message.into());
        st.pim_put(name(kind), &r, None)?;
    }
    Ok(())
}

fn title(row: &PimRow) -> String {
    let v: serde_json::Value = serde_json::from_str(&row.data).unwrap_or_default();
    v["title"].as_str().filter(|s| !s.is_empty()).unwrap_or("-").to_string()
}

async fn flush(a: &Active, kind: Kind, problems: &mut Vec<String>) -> Result<(), Error> {
    let k = name(kind);
    let waiting: Vec<PimRow> = db(a).pim_rows(k)?.into_iter().filter(|r| r.dirty > 0 && r.error.is_none()).collect();
    let mut folder: Option<String> = None;
    for r in waiting {
        if r.deleted {
            // Salinan dihapus oleh `clean`; baris dibuang setelah tidak ada lagi salinan di server.
            let st = db(a);
            if let Some(mut row) = st.pim_row(k, &r.uid)?.filter(|x| x.deleted) {
                let last = std::mem::take(&mut row.server_id);
                if !last.is_empty() && !row.stale.contains(&last) {
                    row.stale.push(last);
                }
                st.pim_put(k, &row, None)?;
            }
            continue;
        }
        if folder.is_none() {
            match pim_folder::ensure(a, kind).await {
                Err(Error::Rejected(m)) => {
                    // Foldernya tidak bisa dibuat: semua item menunggu, tidak ada yang hilang.
                    problems.push(m);
                    return Ok(());
                }
                other => folder = Some(other?),
            }
        }
        let folder = folder.clone().unwrap_or_default();
        let raw = db(a).pim_raw(k, &r.uid)?.unwrap_or_default();
        // Isi dan nomor perubahan harus sepasang: bila berubah di antaranya, kirim pada putaran berikut.
        if db(a).pim_row(k, &r.uid)?.map(|x| x.dirty) != Some(r.dirty) {
            continue;
        }
        match pim_folder::upload(a, &folder, &raw, kind, &r.uid).await {
            Ok(id) => uploaded(&db(a), kind, &r.uid, r.dirty, &id, &folder)?,
            Err(Error::Rejected(m)) => {
                set_error(a, kind, &r.uid, r.dirty, &m)?;
                problems.push(format!("\"{}\" belum tersimpan di server: {m}", title(&r)));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Hapus salinan lama di server. Salinan baru sudah pasti tersimpan saat sampai di sini.
async fn clean(a: &Active, kind: Kind, folder: &str) -> Result<(), Error> {
    let k = name(kind);
    let rows: Vec<PimRow> = db(a).pim_rows(k)?;
    // Salinan lama hanya dihapus dari folder yang sekarang dipakai.
    for r in rows.into_iter().filter(|r| r.folder == folder || r.folder.is_empty()).filter(|r| !r.stale.is_empty() || (r.deleted && r.server_id.is_empty())) {
        let result = if r.stale.is_empty() { Ok(()) } else { pim_folder::delete(a, folder, &r.stale).await };
        match result {
            // Ditolak biasanya karena id-nya sudah tidak berlaku; salinan yang tersisa ditemukan lagi saat sinkron.
            Ok(()) | Err(Error::Rejected(_)) => {
                let st = db(a);
                if let Some(mut row) = st.pim_row(k, &r.uid)? {
                    row.stale.retain(|s| !r.stale.contains(s));
                    if row.deleted && row.server_id.is_empty() && row.stale.is_empty() && result.is_ok() {
                        st.pim_remove(k, &row.uid)?;
                    } else {
                        st.pim_put(k, &row, None)?;
                    }
                }
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Mengembalikan true bila folder ini ternyata juga berisi email biasa.
async fn pull(a: &Active, kind: Kind, folder: &str) -> Result<(bool, bool), Error> {
    let k = name(kind);
    let ids = pim_folder::list(a, folder).await?;
    let there: HashSet<String> = ids.iter().cloned().collect();
    let ignored_key = format!("pim.ignored.{k}");
    let (known, ignored) = {
        let st = db(a);
        let known: HashSet<String> = st.pim_rows(k)?.into_iter().flat_map(|r| r.stale.into_iter().chain([r.server_id])).collect();
        let ignored: Vec<String> = st.meta(&ignored_key)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        (known, ignored)
    };
    let mut ignored: HashSet<String> = ignored.into_iter().filter(|i| there.contains(i)).collect();
    let new: Vec<String> = ids.into_iter().filter(|i| !known.contains(i) && !ignored.contains(i)).collect();
    let mut foreign = false;
    for chunk in new.chunks(FETCH) {
        for (id, raw) in pim_folder::fetch(a, folder, chunk).await? {
            match parse(kind, &raw, &id) {
                Some(p) => absorb(&db(a), kind, p, &id, &raw, &there, folder, &a.account.email)?,
                // Bukan milik kita atau rusak: biarkan di server, jangan diunduh terus.
                None => {
                    // Email biasa (tanpa penanda) berarti folder ini juga dipakai pengguna. Catatan Apple
                    // tanpa uid tetap dianggap catatan.
                    foreign |= !pim_folder::marked(kind, &raw);
                    ignored.insert(id);
                }
            }
        }
    }
    let st = db(a);
    st.set_meta(&ignored_key, &serde_json::to_string(&ignored).unwrap_or_default())?;
    if foreign {
        return Ok((true, false));
    }
    Ok((false, prune(&st, kind, folder, &there)?))
}

async fn run(a: &Active, kind: Kind, problems: &mut Vec<String>) -> Result<(), Error> {
    let k = name(kind);
    let folder_key = format!("pim.folder.{k}");
    let checked_key = format!("pim.checked.{k}");
    // Tarik dulu, baru kirim: perubahan dari perangkat lain harus terlihat sebelum ditimpa versi kita.
    let now = Utc::now();
    let seen_key = format!("pim.checked.{k}.seen");
    let (remembered, checked, seen) = {
        let st = db(a);
        let seen = serde_json::to_string(&pim_folder::seen(&st, kind, a.is_ews())).unwrap_or_default();
        let fresh = st.meta(&seen_key)?.is_some_and(|s| s == seen);
        (st.meta(&folder_key)?.filter(|s| !s.is_empty()), st.meta(&checked_key)?.as_deref().and_then(time).filter(|_| fresh), seen)
    };
    // Jeda pencarian dilewati bila ada folder bernama Tasks/Notes yang baru muncul (dibuat perangkat lain).
    if remembered.is_none() && checked.is_some_and(|t| t <= now && now - t < Duration::minutes(LOOKUP_MINUTES)) {
        return flush(a, kind, problems).await;
    }
    let Some(folder) = pim_folder::find(a, kind).await? else {
        {
            let st = db(a);
            st.set_meta(&checked_key, &now.to_rfc3339())?;
            st.set_meta(&seen_key, &seen)?;
            // Foldernya hilang dari server: kirim ulang saat item berikutnya disimpan, jangan buang satu-satunya salinan.
            prune(&st, kind, "", &HashSet::new())?;
        }
        return flush(a, kind, problems).await;
    };
    clean(a, kind, &folder).await?;
    let (foreign, resend) = pull(a, kind, &folder).await?;
    if foreign {
        pim_folder::give_up(&mut db(a), kind, &folder)?;
        problems.push(match kind {
            Kind::Tasks => "Folder Tasks juga berisi email biasa, jadi tampil lagi sebagai folder email. Tugas dipindah ke folder Lettra Tasks.",
            Kind::Notes => "Folder Notes juga berisi email biasa, jadi tampil lagi sebagai folder email. Catatan dipindah ke folder Lettra Notes.",
        }.to_string());
        // Item kita dikirim ulang ke folder baru; salinan lama tetap ada di folder itu.
        prune(&db(a), kind, "", &HashSet::new())?;
        return flush(a, kind, problems).await;
    }
    clean(a, kind, &folder).await?;
    let _ = resend;
    flush(a, kind, problems).await?;
    clean(a, kind, &folder).await
}

/// Kirim perubahan lalu tarik dari server. Dipanggil dari `refresh`, yang sudah memegang `busy`.
/// Kegagalannya tidak boleh menutupi hasil email, jadi hanya dikembalikan sebagai pesan.
pub async fn refresh(a: &Active) -> Option<String> {
    if a.is_pop3() {
        return None;
    }
    // Item yang ditolak dicoba lagi sesekali, bukan di setiap putaran.
    let last = db(a).meta("pim.retry").ok().flatten().as_deref().and_then(time);
    let now = Utc::now();
    if last.is_none_or(|t| t > now || now - t > Duration::minutes(30)) {
        let _ = clear_errors(a);
        let _ = db(a).set_meta("pim.retry", &now.to_rfc3339());
    }
    let mut problems = Vec::new();
    for kind in [Kind::Tasks, Kind::Notes] {
        if let Err(e) = run(a, kind, &mut problems).await {
            problems.push(e.to_string());
        }
    }
    problems.dedup();
    crate::ops::summary(&problems)
}

#[cfg(test)]
#[path = "pim_sync_tests.rs"]
mod tests;
