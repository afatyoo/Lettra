//! Kirim perubahan acara akun IMAP lewat CalDAV: buat, ubah, pindah kalender, hapus, dan impor.
use crate::account::Active;
use crate::calendar::{Event, EventInput};
use crate::dav::{db, erase, fetch, new_uid, put, Cache, Dav, DavState, CAL, ICS, READ_ONLY};
use crate::jmap::Error;
use crate::store::Store;
use crate::ical_edit::reply::{self, Invite};
use crate::{ical, ical_edit, imap_invite, invitation};
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::HashSet;
use url::Url;

/// Server mengirim undangan sendiri (RFC 6638).
const SCHEDULING: &str = "dav.schedule";
const NO_INVITES: &str = "Server ini tidak mengirim undangan, jadi peserta tidak bisa ditambah atau dibuang dari sini";

pub(crate) fn base_of(id: &str) -> &str {
    id.split('#').next().unwrap_or_default()
}

/// Berkas di server yang disentuh satu aksi.
fn paths(p: &Value) -> Vec<String> {
    ["id", "tempId"].into_iter().filter_map(|k| p[k].as_str()).map(|i| base_of(i).to_string()).filter(|s| !s.is_empty()).collect()
}

pub fn writable(a: &Active) -> bool {
    db(a).calendars().is_ok_and(|l| l.iter().any(|c| c.can_write))
}

pub fn invites(a: &Active) -> bool {
    db(a).meta(SCHEDULING).ok().flatten().as_deref() == Some("1")
}

/// Kalender ini terakhir disinkron oleh versi yang belum bisa menulis; hak tulisnya belum diketahui.
pub fn unchecked(a: &Active) -> bool {
    db(a).meta(SCHEDULING).is_ok_and(|m| m.is_none())
}

/// Tanya server apakah ia mengirim undangan. Bila gagal, jawaban sebelumnya tetap dipakai.
pub async fn check_scheduling(dav: &Dav, a: &Active, home: &str) {
    let answer = match home.parse::<Url>() {
        Ok(url) => dav.send("OPTIONS", &url, &[], String::new()).await.ok().filter(|(_, r)| r.status().is_success()),
        Err(_) => None,
    };
    let Some((_, r)) = answer else {
        if unchecked(a) {
            let _ = db(a).set_meta(SCHEDULING, "0");
        }
        return;
    };
    let yes = r.headers().get_all("dav").iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).any(|v| v.trim().eq_ignore_ascii_case("calendar-auto-schedule"));
    let _ = db(a).set_meta(SCHEDULING, if yes { "1" } else { "0" });
    if let Some(mine) = match home.parse() { Ok(url) => dav.addresses(&url).await, Err(_) => None } {
        let _ = db(a).set_meta(imap_invite::MINE, &json!(mine).to_string());
    }
}

/// Buang acara di cache beserta kejadian yang diubah (`path#waktu`).
fn drop_paths(st: &mut Store, gone: &HashSet<&str>) -> Result<(), String> {
    let ids: Vec<String> = st.events()?.into_iter().map(|e| e.id).filter(|id| gone.contains(base_of(id))).collect();
    st.delete_events(&ids)
}

/// Simpan hasil sinkron satu kalender. Acara yang perubahannya belum terkirim tidak ditimpa.
pub fn store(st: &mut Store, calendar: &str, _write: bool, gone: &[String], got: &[(String, String, String)]) -> Result<(), String> {
    let waiting: HashSet<String> = st.ops()?.iter().filter(|o| o.kind.starts_with("event_")).flat_map(|o| paths(&o.payload)).collect();
    let gone: HashSet<&str> = gone.iter().filter(|p| !waiting.contains(*p)).map(String::as_str).collect();
    if !gone.is_empty() {
        drop_paths(st, &gone)?;
    }
    let zone = ical::machine_zone();
    let list: Vec<Event> = got.iter().filter(|(p, _, _)| !waiting.contains(p)).flat_map(|(path, tag, text)| ical::parse(text, path, calendar, tag, zone)).collect();
    st.upsert_events(&list)
}

/// Minta isi berkas itu lagi pada sinkron berikutnya.
fn refetch(st: &mut Store, calendar: &str, path: &str) -> Result<(), String> {
    let mut cache: Cache = st.meta(CAL.key)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    let c = cache.entry(calendar.to_string()).or_default();
    c.items.insert(path.to_string(), String::new());
    c.sig.clear();
    st.set_meta(CAL.key, &serde_json::to_string(&cache).map_err(|e| e.to_string())?)
}

/// Lupakan perubahan lokal yang ditolak atau dibatalkan, supaya isi server diambil lagi.
pub fn forget(st: &mut Store, p: &Value) -> Result<(), String> {
    let list = paths(p);
    drop_paths(st, &list.iter().map(String::as_str).collect())?;
    let mut cache: Cache = st.meta(CAL.key)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    for c in cache.values_mut() {
        c.items.retain(|path, _| !list.contains(path));
        c.sig.clear();
    }
    st.set_meta(CAL.key, &serde_json::to_string(&cache).map_err(|e| e.to_string())?)?;
    st.set_meta("dav.round", "0")
}

fn can_write(st: &Store, calendar: &str) -> Result<bool, String> {
    Ok(st.calendars()?.iter().any(|c| c.id == calendar && c.can_write))
}

/// Pisahkan satu kejadian dari serinya di cache. None: sudah terpisah, sudah dihapus, atau serinya tidak ada.
/// Mengembalikan serinya tanpa kejadian itu, dan kejadian itu sebagai acara sendiri.
fn part_of(st: &Store, id: &str) -> Result<Option<(Event, Event)>, String> {
    let Some((base, key)) = id.split_once('#') else { return Ok(None) };
    if st.event(id)?.is_some() {
        return Ok(None);
    }
    let Some(mut series) = st.event(base)?.filter(|e| !e.excluded.iter().any(|k| k == key)) else { return Ok(None) };
    series.excluded.push(key.to_string());
    let part = Event { id: id.to_string(), start: key.to_string(), rules: Vec::new(), rules_partial: false, excluded: Vec::new(), series_part: true, ..series.clone() };
    Ok(Some((series, part)))
}

/// Lengkapi isian sebelum masuk antrean: CalDAV mengirim selisihnya, jadi keadaan sebelum disunting ikut disimpan.
pub fn prepare(st: &mut Store, id: &str, p: &mut Value) -> Result<(), String> {
    let split = part_of(st, id)?;
    let before = match &split {
        Some((_, part)) => Some(part.clone()),
        None => st.event(id)?,
    };
    if id.contains('#') && before.is_none() {
        return Err("Kejadian ini sudah tidak ada. Muat ulang kalendernya".into());
    }
    let target = p["calendarId"].as_str().unwrap_or_default();
    if !can_write(st, target)? || before.as_ref().is_some_and(|b| !can_write(st, &b.calendar_id).unwrap_or(false)) {
        return Err(READ_ONLY.into());
    }
    if before.as_ref().is_some_and(|b| b.series_part && b.calendar_id != target) {
        return Err("Satu kejadian tidak bisa dipindah ke kalender lain; pindahkan serinya".into());
    }
    let input: EventInput = serde_json::from_value(p.clone()).map_err(|e| e.to_string())?;
    if crate::calendar::attendees_changed(&input) && st.meta(SCHEDULING)?.as_deref() != Some("1") {
        return Err(NO_INVITES.into());
    }
    p["before"] = serde_json::to_value(before).map_err(|e| e.to_string())?;
    if let Some((series, part)) = split {
        st.upsert_events(&[series, part])?;
    }
    Ok(())
}

/// Sembunyikan acara yang dihapus, termasuk kejadian seri yang pernah dipindah.
pub fn hide(st: &mut Store, id: &str) -> Result<(), String> {
    if let Some(e) = st.event(id)?.or(st.event(base_of(id))?) {
        if !can_write(st, &e.calendar_id)? {
            return Err(READ_ONLY.into());
        }
    }
    if let Some((series, _)) = part_of(st, id)? {
        return st.upsert_events(&[series]);
    }
    if id.contains('#') { st.delete_events(&[id.to_string()]) } else { drop_paths(st, &HashSet::from([id])) }
}

/// Sunting acara impor yang belum terkirim.
pub fn edit_raw(raw: &str, p: &Value) -> Result<String, String> {
    let input: EventInput = serde_json::from_value(p.clone()).map_err(|e| e.to_string())?;
    let zone = ical::machine_zone();
    let before = ical::parse(raw, "x", "", "", zone).into_iter().find(|e| e.id == "x").ok_or("Acara ini tidak bisa dibaca")?;
    ical_edit::edit(raw, "x", &before, &input, zone, Utc::now())
}

/// Impor berkas .ics lewat antrean. Acara yang UID-nya sudah ada dilewati.
pub(crate) fn import(a: &Active, data: &[u8]) -> Result<usize, String> {
    if data.is_empty() {
        return Err("Berkas kosong".into());
    }
    if data.len() > invitation::MAX_ICS_BYTES {
        return Err("Berkas paling besar 2 MB".into());
    }
    let list = ical_edit::split(&crate::vcard::decode_file(data), &a.account.email)?;
    if list.len() > invitation::MAX_IMPORT {
        return Err(format!("Paling banyak {} acara sekali impor", invitation::MAX_IMPORT));
    }
    let mut st = db(a);
    let cals = st.calendars()?;
    let calendar = cals.iter().find(|c| c.is_default && c.can_write).or_else(|| cals.iter().find(|c| c.can_write)).map(|c| c.id.clone()).ok_or(READ_ONLY)?;
    let known: HashSet<String> = st.events()?.into_iter().map(|e| e.uid).collect();
    let zone = ical::machine_zone();
    let start = Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let mut n = 0;
    for (i, (uid, raw)) in list.into_iter().enumerate() {
        let temp = format!("local-{}", start + i as i64);
        let events = ical::parse(&raw, &temp, &calendar, "", zone);
        let Some(title) = events.first().map(|e| e.title.clone()).filter(|_| !known.contains(&uid)) else { continue };
        st.upsert_events(&events)?;
        st.push_op("event_save", &json!({ "id": null, "tempId": temp, "calendarId": calendar, "title": title, "raw": raw }))?;
        n += 1;
    }
    Ok(n)
}

struct Saved {
    path: String,
    calendar: String,
    text: String,
}

fn parent(path: &str) -> String {
    path.rsplit_once('/').map(|(b, _)| format!("{b}/")).unwrap_or_default()
}

/// UID sebagai nama berkas. None: garis miring ditolak server walaupun dienkode, dan nama yang terlalu panjang juga.
fn file_name(uid: &str) -> Option<String> {
    let safe = |b: u8| b.is_ascii_alphanumeric() || b"-_.~".contains(&b);
    let name: String = uid.bytes().map(|b| if safe(b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect();
    (!uid.is_empty() && !uid.contains(['/', '\\']) && name.len() <= 200).then_some(name)
}

/// Pindah ke kalender lain tanpa mengubah isinya.
async fn relocate(dav: &Dav, from: &Url, to: &Url) -> Result<(), Error> {
    let (_, r) = dav.send("MOVE", from, &[("Destination", to.as_str()), ("Overwrite", "F")], String::new()).await?;
    if r.status().is_success() {
        return Ok(());
    }
    Err(Error::Rejected("Acara tidak bisa dipindah ke kalender itu".into()))
}

/// UID dan alamat berkas untuk acara baru.
fn new_path(a: &Active, p: &Value) -> (String, String) {
    let uid = new_uid(a, p["tempId"].as_str().unwrap_or_default());
    // Carbonio dan Zimbra menolak berkas yang namanya bukan UID acaranya.
    let own = p["raw"].as_str().and_then(|raw| ical::parse(raw, "x", "", "", ical::machine_zone()).into_iter().next()).and_then(|e| file_name(&e.uid));
    let path = format!("{}/{}.ics", p["calendarId"].as_str().unwrap_or_default().trim_end_matches('/'), own.as_deref().unwrap_or(&uid));
    (uid, path)
}

async fn save(a: &Active, dav: &Dav, base: &Url, p: &Value) -> Result<Saved, Error> {
    let at = |path: &str| base.join(path).map_err(|_| Error::Rejected("Alamat server tidak valid".into()));
    let zone = ical::machine_zone();
    let calendar = p["calendarId"].as_str().unwrap_or_default().to_string();
    let input = serde_json::from_value::<EventInput>(p.clone());
    let mut before: Option<Event> = serde_json::from_value(p["before"].clone()).ok();
    let id = match p["id"].as_str().filter(|i| !i.is_empty()) {
        Some(id) => id.to_string(),
        None => {
            let (uid, path) = new_path(a, p);
            let text = match (p["raw"].as_str(), &input) {
                (Some(raw), _) => raw.to_string(),
                (None, Ok(i)) => ical_edit::create(i, &uid, zone, Utc::now()).map_err(Error::Rejected)?,
                (None, Err(e)) => return Err(Error::Rejected(e.to_string())),
            };
            if put(dav, &at(&path)?, ICS, ("If-None-Match", Some("*")), text.clone()).await? {
                return Ok(Saved { path, calendar, text });
            }
            // Sudah sampai pada percobaan sebelumnya, tapi jawabannya hilang.
            before = None;
            path
        }
    };
    let path = base_of(&id).to_string();
    let url = at(&path)?;
    // Impor yang tidak disunting tidak punya isian form.
    let Ok(input) = input else {
        let text = fetch(dav, &url, ICS).await?.text;
        return Ok(Saved { path, calendar, text });
    };
    for _ in 0..3 {
        let now = fetch(dav, &url, ICS).await?;
        let seen = before.clone().or_else(|| ical::parse(&now.text, &path, "", "", zone).into_iter().find(|e| e.id == id)).ok_or_else(|| Error::Rejected("Acara ini tidak bisa dibaca".into()))?;
        let text = ical_edit::edit(&now.text, &id, &seen, &input, zone, Utc::now()).map_err(Error::Rejected)?;
        if text != now.text && !put(dav, &url, ICS, ("If-Match", now.tag.as_deref()), text.clone()).await? {
            continue;
        }
        let from = before.as_ref().map(|b| b.calendar_id.clone()).unwrap_or_else(|| calendar.clone());
        if from == calendar {
            return Ok(Saved { path, calendar, text });
        }
        let name = path.trim_start_matches(&parent(&path)).to_string();
        let moved = format!("{}/{name}", calendar.trim_end_matches('/'));
        relocate(dav, &url, &at(&moved)?).await?;
        return Ok(Saved { path: moved, calendar, text });
    }
    Err(Error::Offline("Acara ini sedang diubah di tempat lain".into()))
}

/// Tulis jawaban undangan pada acaranya. Belum ada di kalender: dibuat dari isi undangan.
async fn answer(a: &Active, st: &DavState, dav: &Dav, base: &Url, p: &Value) -> Result<Saved, Error> {
    let at = |path: &str| base.join(path).map_err(|_| Error::Rejected("Alamat server tidak valid".into()));
    let zone = ical::machine_zone();
    let raw = p["invite"].as_str().unwrap_or_default();
    let invite = Invite::read(raw, zone).ok_or_else(|| Error::Rejected("Undangan tidak bisa dibaca".into()))?;
    let mine: Vec<String> = serde_json::from_value(p["mine"].clone()).unwrap_or_default();
    let status = p["status"].as_str().unwrap_or_default();
    let mut path = p["id"].as_str().map(|i| base_of(i).to_string()).filter(|i| !i.is_empty());
    let mut lost = None;
    for _ in 0..5 {
        let Some(known) = path.clone() else {
            // Server biasanya sudah menaruh undangan di kalender saat emailnya tiba.
            match crate::dav::sync(a, &DavState { contacts: None, ..st.clone() }).await {
                Ok(()) | Err(Error::Rejected(_)) => {}
                Err(e) => return Err(e),
            }
            path = imap_invite::path_of(&db(a), &invite, lost.as_deref())?;
            if path.is_some() {
                continue;
            }
            let calendar = p["calendarId"].as_str().unwrap_or_default().to_string();
            let name = file_name(&invite.event.uid).unwrap_or_else(|| new_uid(a, &invite.event.uid));
            let new = format!("{}/{name}.ics", calendar.trim_end_matches('/'));
            // Disimpan tanpa jawaban dulu, lalu dijawab di putaran berikutnya: Stalwart hanya mengabari
            // penyelenggara saat jawabannya berubah, bukan saat acaranya dibuat.
            let text = invite.answered(&mine, "needs-action").unwrap_or_else(|_| invite.text.clone());
            put(dav, &at(&new)?, ICS, ("If-None-Match", Some("*")), text).await?;
            path = Some(new);
            continue;
        };
        let url = at(&known)?;
        let now = match fetch(dav, &url, ICS).await {
            Ok(now) => now,
            // Dihapus atau dipindah di tempat lain: cari lagi sekali.
            Err(Error::Rejected(_)) if lost.is_none() => {
                (lost, path) = (Some(known), None);
                continue;
            }
            Err(e) => return Err(e),
        };
        let text = reply::answer(&now.text, &invite, &mine, status, zone, Utc::now()).map_err(Error::Rejected)?;
        if text == now.text || put(dav, &url, ICS, ("If-Match", now.tag.as_deref()), text.clone()).await? {
            return Ok(Saved { calendar: parent(&known), path: known, text });
        }
    }
    Err(Error::Offline("Acara ini sedang diubah di tempat lain".into()))
}

/// Hapus acara, atau satu kejadian dari seri. Some: sisa serinya.
async fn delete(a: &Active, dav: &Dav, base: &Url, p: &Value) -> Result<Option<String>, Error> {
    let id = p["id"].as_str().unwrap_or_default();
    let url = base.join(base_of(id)).map_err(|_| Error::Rejected("Alamat server tidak valid".into()))?;
    let tell = p["notify"].as_bool().unwrap_or(false);
    let quiet = !tell && invites(a);
    if id.contains('#') || quiet {
        for n in 0.. {
            let now = match fetch(dav, &url, ICS).await {
                Ok(g) => g,
                Err(Error::Rejected(_)) => break,
                Err(e) => return Err(e),
            };
            let left = ical_edit::remove(&now.text, id, ical::machine_zone(), Utc::now()).map_err(Error::Rejected)?;
            let part = left.is_some();
            let mut text = left.unwrap_or_else(|| now.text.clone());
            if !part {
                let mine = ical::parse(&now.text, "x", "", "", None).iter().any(|e| e.organizer_email.eq_ignore_ascii_case(&a.account.email));
                match ical_edit::silence(&text).filter(|_| quiet && mine) {
                    Some(t) => text = t,
                    None => break,
                }
            }
            if text == now.text || put(dav, &url, ICS, ("If-Match", now.tag.as_deref()), text.clone()).await? {
                if part {
                    return Ok(Some(text));
                }
                break;
            }
            if n == 2 {
                return Err(Error::Offline("Acara ini sedang diubah di tempat lain".into()));
            }
        }
    }
    // Penyelenggara tidak menerima penolakan kecuali pengguna memintanya (RFC 6638 8.1).
    erase(dav, &url, ICS, if tell { &[] } else { &[("Schedule-Reply", "F")] }).await?;
    Ok(None)
}

/// Kirim perubahan acara yang menunggu, berurutan. Mengembalikan pesan untuk yang ditolak dan jumlah yang diproses.
pub async fn flush(a: &Active, st: &DavState) -> Result<(Vec<String>, usize), Error> {
    let queued: Vec<i64> = db(a).ops()?.into_iter().filter(|o| o.kind.starts_with("event_")).map(|o| o.id).collect();
    let Some(home) = st.calendar.as_ref().filter(|_| !queued.is_empty()) else { return Ok((Vec::new(), 0)) };
    let base: Url = home.parse().map_err(|_| Error::Rejected("Alamat server tidak valid".into()))?;
    let dav = Dav::new(a, st)?;
    let mut problems = Vec::new();
    let total = queued.len();
    for op_id in queued {
        // Dibaca ulang: kiriman sebelumnya bisa memindah berkas yang sama ke kalender lain.
        let Some(mut op) = db(a).ops()?.into_iter().find(|o| o.id == op_id) else { continue };
        let removing = op.kind == "event_delete";
        // Dihapus sebelum jelas apakah pembuatannya sampai.
        if op.payload["made"].is_object() && op.payload["id"].as_str().is_some_and(|i| i.starts_with("local-")) {
            op.payload["id"] = json!(new_path(a, &op.payload["made"]).1);
        }
        crate::ops::making(&a.db, &op)?;
        let result = if removing {
            let path = base_of(op.payload["id"].as_str().unwrap_or_default()).to_string();
            delete(a, &dav, &base, &op.payload).await.map(|left| left.map(|text| Saved { calendar: parent(&path), path, text }))
        } else if op.kind == "event_answer" {
            answer(a, st, &dav, &base, &op.payload).await.map(Some)
        } else {
            save(a, &dav, &base, &op.payload).await.map(Some)
        };
        crate::ops::made(&a.db, &op, &result)?;
        match result {
            Ok(Some(s)) => settle(&mut db(a), &op, &s)?,
            Ok(None) => db(a).delete_op(op.id)?,
            Err(Error::Rejected(m)) => {
                let name = op.payload["title"].as_str().or_else(|| op.payload["before"]["title"].as_str()).filter(|n| !n.trim().is_empty()).unwrap_or("-");
                problems.push(format!("Perubahan pada \"{name}\" ditolak server: {m}"));
                let mut s = db(a);
                forget(&mut s, &op.payload)?;
                s.delete_op(op.id)?;
            }
            Err(other) => return Err(other),
        }
    }
    Ok((problems, total))
}

/// Cocokkan cache dan antrean dengan isi yang baru tersimpan di server.
fn settle(st: &mut Store, op: &crate::store::Op, s: &Saved) -> Result<(), String> {
    let old = paths(&op.payload);
    let events = ical::parse(&s.text, &s.path, &s.calendar, "", ical::machine_zone());
    let latest = st.ops()?.into_iter().find(|o| o.id == op.id).map(|o| o.payload);
    let mut gone: HashSet<&str> = old.iter().map(String::as_str).collect();
    gone.insert(&s.path);
    drop_paths(st, &gone)?;
    st.upsert_events(&events)?;
    refetch(st, &s.calendar, &s.path)?;
    match latest.filter(|p| *p != op.payload) {
        // Disunting lagi selama pengiriman: sisanya dikirim sebagai perubahan atas yang baru tersimpan.
        Some(mut p) => {
            let id = op.payload["id"].as_str().filter(|i| !i.is_empty()).map_or_else(|| s.path.clone(), |i| i.replacen(base_of(i), &s.path, 1));
            p["before"] = serde_json::to_value(events.iter().find(|e| e.id == id)).unwrap_or_default();
            p["id"] = json!(id);
            p["tempId"] = Value::Null;
            p["raw"] = Value::Null;
            p["alertChanged"] = Value::Null;
            st.set_op_payload(op.id, &p)?;
        }
        None => st.delete_op(op.id)?,
    }
    // Perubahan lain yang masih menunggu untuk berkas yang sama tetap terlihat.
    for o in st.ops()?.into_iter().filter(|o| o.kind.starts_with("event_")) {
        let Some(id) = o.payload["id"].as_str().filter(|i| old.iter().any(|p| p == base_of(i)) || base_of(i) == s.path) else { continue };
        let (mut p, new) = (o.payload.clone(), id.replacen(base_of(id), &s.path, 1));
        p["id"] = json!(new);
        if p != o.payload {
            st.set_op_payload(o.id, &p)?;
        }
        if o.kind == "event_delete" && !new.contains('#') {
            drop_paths(st, &HashSet::from([new.as_str()]))?;
        } else {
            // Kejadian yang belum dipisah di server tetap terpisah di sini.
            if let Some((series, part)) = part_of(st, &new)? {
                st.upsert_events(&[series, part])?;
            }
            crate::ops::apply_local(st, &o.kind, &p)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nama_berkas_dari_uid() {
        assert_eq!(file_name("a-1_b.c@google.com").as_deref(), Some("a-1_b.c%40google.com"));
        assert_eq!(file_name("{x} é").as_deref(), Some("%7Bx%7D%20%C3%A9"));
        assert_eq!((file_name(""), file_name("a/../b"), file_name("a\\b"), file_name(&"x".repeat(201))), (None, None, None, None));
    }
}
