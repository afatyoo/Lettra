//! Tunda email: disembunyikan dari Kotak Masuk sampai jam yang dipilih. Tersimpan di komputer ini saja.
//!
//! Satu baris per email di tabel `snoozed`. `until` selalu UTC dengan bentuk yang sama, jadi bisa dibandingkan sebagai teks.
//! Setelah waktunya tiba barisnya tetap ada dengan `returned = 1`: di Kotak Masuk email itu diurutkan menurut jam kembalinya,
//! bukan tanggal diterima, supaya muncul di atas dan tidak melompat turun lagi begitu dibuka. Tanggal di emailnya tidak diubah.
//! Baris yang emailnya sedang tidak ada di Kotak Masuk diabaikan dan baru dibuang saat waktunya tiba, karena email bisa
//! hilang sebentar dari cache selama sinkron.
use crate::store::{Email, Store};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub email_id: String,
    /// Mengenali email yang id-nya berubah (IMAP dan Exchange).
    pub print: String,
    pub until: String,
    pub returned: bool,
}

/// Email yang ditunda atau sudah kembali, untuk layar.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Snoozed {
    pub id: String,
    pub until: String,
    pub returned: bool,
}

/// Keadaan satu email sebelum diubah, untuk Urungkan. `until` kosong berarti tidak ditunda.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Before {
    pub id: String,
    pub until: Option<String>,
    pub returned: bool,
}

fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn row(m: &Email, until: String, returned: bool) -> Row {
    Row { email_id: m.id.clone(), print: crate::rules::key(m), until, returned }
}

fn inbox(st: &Store) -> Result<Option<String>, String> {
    Ok(st.mailbox_by_role("inbox")?.map(|m| m.id))
}

/// Email di Kotak Masuk yang sedang ditunda, yang paling cepat kembali dulu.
pub fn waiting(st: &Store) -> Result<Vec<Email>, String> {
    inbox(st)?.map_or(Ok(Vec::new()), |b| st.snoozed_in(&b))
}

/// Yang ditampilkan layar: hanya email yang memang ada di Kotak Masuk.
pub fn visible(st: &Store) -> Result<Vec<Snoozed>, String> {
    let Some(b) = inbox(st)? else { return Ok(Vec::new()) };
    let rows = st.snooze_rows()?;
    let mut out = Vec::new();
    for r in rows {
        if st.email(&r.email_id)?.is_some_and(|m| m.mailbox_ids.contains(&b)) {
            out.push(Snoozed { id: r.email_id, until: r.until, returned: r.returned });
        }
    }
    Ok(out)
}

/// Id yang sedang disembunyikan dari folder ini. Hanya Kotak Masuk yang menyembunyikan email.
pub fn hidden(st: &Store, mailbox: &str) -> Result<HashSet<String>, String> {
    if inbox(st)?.as_deref() != Some(mailbox) {
        return Ok(HashSet::new());
    }
    Ok(st.snoozed_in(mailbox)?.into_iter().map(|m| m.id).collect())
}

/// Folder untuk layar: jumlah di Kotak Masuk tidak menghitung email yang ditunda.
/// Sinkron tetap memakai `Store::mailboxes`, karena angkanya dibandingkan dengan angka server.
pub fn mailboxes(st: &Store) -> Result<Vec<crate::store::Mailbox>, String> {
    let mut list = st.mailboxes()?;
    if let Some(b) = list.iter_mut().find(|m| m.role.as_deref() == Some("inbox")) {
        let hidden = st.snoozed_in(&b.id)?;
        b.unread = b.unread.saturating_sub(hidden.iter().filter(|m| m.unread).count() as u64);
        b.total = b.total.saturating_sub(hidden.len() as u64);
    }
    Ok(list)
}

/// Isi Kotak Masuk untuk layar: tanpa yang ditunda, dan yang sudah kembali selalu ikut walau lebih tua dari batas tampilan.
pub fn inbox_list(st: &Store, mailbox: &str, limit: usize) -> Result<Vec<Email>, String> {
    let rows = st.snooze_rows()?;
    if rows.is_empty() {
        return st.emails_in(mailbox, limit);
    }
    let hidden: HashSet<&str> = rows.iter().filter(|r| !r.returned).map(|r| r.email_id.as_str()).collect();
    let mut list = st.emails_in(mailbox, limit + hidden.len())?;
    list.retain(|m| !hidden.contains(m.id.as_str()));
    list.truncate(limit);
    let shown: HashSet<String> = list.iter().map(|m| m.id.clone()).collect();
    for r in rows.iter().filter(|r| r.returned && !shown.contains(&r.email_id)) {
        list.extend(st.email(&r.email_id)?.filter(|m| m.mailbox_ids.iter().any(|b| b == mailbox)));
    }
    Ok(list)
}

/// Belum dibaca di Kotak Masuk, tanpa yang ditunda.
pub fn unread(st: &Store) -> Result<u64, String> {
    Ok(mailboxes(st)?.iter().find(|m| m.role.as_deref() == Some("inbox")).map_or(0, |m| m.unread))
}

/// Email yang dipilih beserta seluruh percakapannya di Kotak Masuk.
fn conversation(st: &Store, inbox: &str, ids: &[String]) -> Result<Vec<Email>, String> {
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    for id in ids {
        let Some(m) = st.email(id)? else { continue };
        let all = if m.thread_id.is_empty() { vec![m] } else { st.thread_in(&m.thread_id, inbox)? };
        out.extend(all.into_iter().filter(|m| m.mailbox_ids.iter().any(|b| b == inbox) && seen.insert(m.id.clone())));
    }
    Ok(out)
}

/// Tunda sampai `until`, atau kembalikan sekarang bila kosong. Mengembalikan keadaan sebelumnya untuk Urungkan.
pub fn set(st: &Store, ids: &[String], until: Option<&str>, now: DateTime<Utc>) -> Result<Vec<Before>, String> {
    let until = match until {
        None => None,
        Some(u) => {
            let at = DateTime::parse_from_rfc3339(u).map_err(|_| "Waktu tunda tidak valid")?.to_utc();
            if at <= now {
                return Err("Pilih waktu yang belum lewat".into());
            }
            Some(stamp(at))
        }
    };
    let Some(b) = inbox(st)? else { return Err("Kotak Masuk tidak ditemukan".into()) };
    let list = conversation(st, &b, ids)?;
    if list.is_empty() {
        return Err("Hanya email di Kotak Masuk yang bisa ditunda".into());
    }
    let old: HashMap<String, Row> = st.snooze_rows()?.into_iter().map(|r| (r.email_id.clone(), r)).collect();
    st.pim_batch(|st| {
        list.iter()
            .map(|m| {
                match &until {
                    Some(u) => st.snooze_put(&row(m, u.clone(), false))?,
                    None => st.snooze_remove(&m.id)?,
                }
                let was = old.get(&m.id);
                Ok(Before { id: m.id.clone(), until: was.map(|r| r.until.clone()), returned: was.is_some_and(|r| r.returned) })
            })
            .collect()
    })
}

/// Urungkan `set`. Email yang sementara itu hilang dilewati.
pub fn restore(st: &Store, before: &[Before]) -> Result<(), String> {
    st.pim_batch(|st| {
        for b in before {
            match (&b.until, st.email(&b.id)?) {
                (Some(u), Some(m)) => st.snooze_put(&row(&m, u.clone(), b.returned))?,
                _ => st.snooze_remove(&b.id)?,
            }
        }
        Ok(())
    })
}

/// Samakan dengan Kotak Masuk setelah sinkron. `fresh` adalah email yang baru datang.
pub fn settle(st: &Store, fresh: &[Email]) -> Result<(), String> {
    let rows = st.snooze_rows()?;
    let Some(b) = inbox(st)?.filter(|_| !rows.is_empty()) else { return Ok(()) };
    let here = st.emails_in(&b, usize::MAX >> 1)?;
    let known: HashSet<&str> = rows.iter().map(|r| r.email_id.as_str()).collect();
    let present: HashMap<&str, &Email> = here.iter().map(|m| (m.id.as_str(), m)).collect();
    let mut threads: HashMap<String, Vec<(&Email, Row)>> = HashMap::new();
    let mut taken: HashSet<&str> = HashSet::new();
    st.pim_batch(|st| {
        for mut r in rows.clone() {
            let m = match present.get(r.email_id.as_str()) {
                Some(m) => *m,
                // Id lama hilang: cari email yang sama dengan id baru. Tidak ketemu berarti dipindah atau dihapus.
                None => {
                    let Some(m) = here.iter().find(|m| !known.contains(m.id.as_str()) && !taken.contains(m.id.as_str()) && crate::rules::key(m) == r.print) else { continue };
                    st.snooze_remove(&r.email_id)?;
                    r = row(m, r.until, r.returned);
                    st.snooze_put(&r)?;
                    m
                }
            };
            taken.insert(m.id.as_str());
            if !r.returned && !m.thread_id.is_empty() {
                threads.entry(m.thread_id.clone()).or_default().push((m, r));
            }
        }
        let arrived: HashSet<&str> = fresh.iter().map(|m| m.id.as_str()).collect();
        for (thread, hidden) in &threads {
            let others: Vec<&Email> = here.iter().filter(|m| &m.thread_id == thread && !taken.contains(m.id.as_str())).collect();
            let newest = hidden.iter().map(|(m, _)| m.received_at.as_str()).max().unwrap_or_default();
            // Tanggal POP3 berasal dari pengirim, jadi email yang baru datang dipercaya walau tanggalnya lebih tua.
            if others.iter().any(|m| arrived.contains(m.id.as_str()) || m.received_at.as_str() > newest) {
                for (m, _) in hidden {
                    st.snooze_remove(&m.id)?;
                }
                continue;
            }
            // Email lama percakapan yang baru dimuat ikut menunggu.
            for m in others {
                st.snooze_put(&row(m, hidden[0].1.until.clone(), false))?;
            }
        }
        Ok(())
    })
}

/// Lama menunggu sampai pengecekan berikutnya. Paling lama `max`: jam `sleep` berhenti selama komputer tidur.
pub fn next_check(st: &Store, now: DateTime<Utc>, max: std::time::Duration) -> std::time::Duration {
    let next = st.snooze_next(&stamp(now)).ok().flatten().and_then(|t| DateTime::parse_from_rfc3339(&t).ok());
    next.and_then(|t| (t.to_utc() - now).to_std().ok()).map_or(max, |d| max.min(d + std::time::Duration::from_millis(50)))
}

/// Kembalikan yang waktunya sudah tiba. Mengembalikan email terbaru tiap percakapan, untuk notifikasi.
/// `tidy`: buang juga baris yang emailnya sudah tidak ada. Hanya saat tidak sedang sinkron, karena cache bisa kosong sebentar.
pub fn wake(st: &mut Store, now: DateTime<Utc>, tidy: bool) -> Result<Vec<Email>, String> {
    let now_text = stamp(now);
    if !st.snooze_rows()?.iter().any(|r| !r.returned && r.until <= now_text) {
        return Ok(Vec::new());
    }
    // Id bisa berubah sejak sinkron terakhir.
    settle(st, &[])?;
    let b = inbox(st)?.unwrap_or_default();
    let old = stamp(now - chrono::Duration::days(30));
    let mut newest: HashMap<String, Email> = HashMap::new();
    for r in st.snooze_rows()? {
        let m = st.email(&r.email_id)?.filter(|m| m.mailbox_ids.contains(&b));
        match m {
            Some(m) if !r.returned && r.until <= now_text => {
                st.snooze_put(&Row { returned: true, ..r })?;
                let key = if m.thread_id.is_empty() { m.id.clone() } else { m.thread_id.clone() };
                if newest.get(&key).is_none_or(|n| n.received_at < m.received_at) {
                    newest.insert(key, m);
                }
            }
            // Dihapus atau dipindah selama ditunda: tidak ada yang perlu kembali.
            None if tidy && ((!r.returned && r.until <= now_text) || (r.returned && r.until < old)) => st.snooze_remove(&r.email_id)?,
            _ => {}
        }
    }
    let mut out: Vec<Email> = newest.into_values().collect();
    out.sort_by(|a, b| b.received_at.cmp(&a.received_at));
    // Cukup email terbaru yang ditandai: percakapan sepuluh email bukan sepuluh email baru.
    for m in out.iter_mut().filter(|m| !m.unread) {
        let payload = json!({ "id": m.id, "value": false, "mailbox": null });
        crate::ops::apply_local(st, "seen", &payload)?;
        st.push_op("seen", &payload)?;
        m.unread = true;
    }
    Ok(out)
}

/// Judul dan isi notifikasi.
pub fn notice(list: &[Email]) -> Option<(String, String)> {
    let en = crate::lang::is_english();
    match list {
        [] => None,
        [m] => Some((if m.from_name.is_empty() { m.from_email.clone() } else { m.from_name.clone() }, format!("{}: {}", crate::lang::tr("Kembali dari tunda", "Back from snooze"), m.subject))),
        _ if en => Some(("Lettra".into(), format!("{} snoozed emails are back", list.len()))),
        _ => Some(("Lettra".into(), format!("{} email kembali dari tunda", list.len()))),
    }
}

/// Sinkron ulang penuh hanya memuat email 30 hari terakhir. Email yang ditunda dan lebih tua diambil lagi;
/// yang sudah tidak ada di server dilupakan.
pub async fn refetch(s: &crate::jmap::Session, store: &crate::sync::Db) -> Result<(), crate::jmap::Error> {
    let lost: Vec<String> = {
        let st = store.lock().unwrap_or_else(|p| p.into_inner());
        let mut lost = Vec::new();
        for r in st.snooze_rows()? {
            if st.email(&r.email_id)?.is_none() {
                lost.push(r.email_id);
            }
        }
        lost
    };
    if lost.is_empty() {
        return Ok(());
    }
    crate::sync::fetch_ids(s, store, &lost).await?;
    let st = store.lock().unwrap_or_else(|p| p.into_inner());
    for id in &lost {
        if st.email(id)?.is_none() {
            st.snooze_remove(id)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "snooze_tests.rs"]
mod tests;
