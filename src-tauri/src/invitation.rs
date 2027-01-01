//! Undangan rapat di email (`.ics`): baca, jawab, dan impor ke kalender.

use crate::calendar::{self, parse_participants, strip_mailto, Event};
use crate::jmap::{Error, Session};
use crate::recurrence::{format_local, local_to_utc, parse_local};
use crate::store::Store;
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::Mutex;

type Db = Mutex<Store>;

pub const STATUSES: [&str; 3] = ["accepted", "tentative", "declined"];
pub const MAX_ICS_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_IMPORT: usize = 200;
const NO_OCCURRENCE: &str = "Undangan ini untuk satu kejadian dari acara berulang yang belum ada di kalender Anda. Sinkronkan kalendernya, lalu jawab lagi";
const NOT_INVITED: &str = "Anda tidak tercantum sebagai peserta.";
const DROP_KEYS: [&str; 7] = ["id", "baseEventId", "calendarIds", "isDraft", "isOrigin", "method", "iCalendar"];

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InvitationInfo {
    pub blob_id: String,
    pub uid: String,
    pub title: String,
    pub start_local: String,
    pub time_zone: Option<String>,
    pub duration: String,
    pub all_day: bool,
    pub location: String,
    pub organizer: String,
    pub method: String,
    pub my_status: Option<String>,
    pub error: Option<String>,
}

/// Lampiran ini undangan kalender?
pub fn is_calendar(mime: &str, name: &str) -> bool {
    mime.trim().to_lowercase().starts_with("text/calendar") || name.trim().to_lowercase().ends_with(".ics")
}

fn same(a: &str, b: &str) -> bool {
    !a.is_empty() && a.trim().eq_ignore_ascii_case(b.trim())
}

/// Id peserta "saya" dalam objek JSCalendar mentah (hasil `parse`).
pub fn my_participant_id(event: &Value, mine: &[String]) -> Option<String> {
    event["participants"].as_object()?.iter().find_map(|(id, p)| is_mine(p, mine).then(|| id.clone()))
}

fn is_mine(participant: &Value, mine: &[String]) -> bool {
    let email = calendar::participant_email(participant);
    mine.iter().any(|m| same(m, &email))
}

/// Jalur ke status peserta di `PatchObject` (RFC 6901).
fn status_path(id: &str) -> String {
    format!("participants/{}/participationStatus", id.replace('~', "~0").replace('/', "~1"))
}

fn my_participant_in(event: &Event, mine: &[String]) -> Option<calendar::Participant> {
    event.participants.iter().find(|p| mine.iter().any(|m| same(m, &p.email))).cloned()
}

/// Bentuk objek hasil `CalendarEvent/parse` siap untuk `CalendarEvent/set create`.
pub fn prepare_import_event(parsed: &Value, calendar_id: &str) -> Value {
    let mut v = parsed.clone();
    if let Some(m) = v.as_object_mut() {
        for k in DROP_KEYS {
            m.remove(k);
        }
        m.insert("calendarIds".into(), json!({ calendar_id: true }));
    }
    v
}

/// Ringkas satu acara hasil parse menjadi kartu undangan.
pub fn map_invitation(blob_id: &str, parsed: &Value, mine: &[String], cached: Option<&Event>) -> InvitationInfo {
    let participants = parse_participants(parsed);
    let organizer = parsed["organizerCalendarAddress"]
        .as_str()
        .map(strip_mailto)
        .or_else(|| participants.iter().find(|p| p.role == "owner").map(|p| if p.name.is_empty() { p.email.clone() } else { format!("{} <{}>", p.name, p.email) }))
        .unwrap_or_default();
    let my_id = my_participant_id(parsed, mine);
    let parsed_status = my_id.as_ref().and_then(|id| parsed["participants"][id]["participationStatus"].as_str().map(str::to_string));
    let location = parsed["locations"].as_object().and_then(|m| m.values().next()).and_then(|l| l["name"].as_str()).unwrap_or_default().to_string();
    let mut info = InvitationInfo {
        blob_id: blob_id.to_string(),
        uid: parsed["uid"].as_str().unwrap_or_default().to_string(),
        title: parsed["title"].as_str().unwrap_or_default().to_string(),
        start_local: parsed["start"].as_str().unwrap_or_default().to_string(),
        time_zone: parsed["timeZone"].as_str().map(str::to_string),
        duration: parsed["duration"].as_str().unwrap_or("PT1H").to_string(),
        all_day: parsed["showWithoutTime"].as_bool().unwrap_or(false),
        location,
        organizer,
        method: parsed["method"].as_str().unwrap_or("request").to_lowercase(),
        my_status: parsed_status,
        ..Default::default()
    };
    if let Some(e) = cached {
        if parsed["recurrenceId"].is_string() {
            // Jawaban untuk seluruh seri bukan jawaban untuk undangan kejadian ini.
            if let Some(status) = occurrence_key(parsed, e).and_then(|k| own_status(e, &k, mine)) {
                info.my_status = Some(status);
            }
        } else if let Some(p) = my_participant_in(e, mine) {
            info.my_status = Some(p.status);
        }
    }
    info
}

/// Waktu asli kejadian yang diundang (`recurrenceId`), dalam zona serinya: kunci di `recurrenceOverrides`.
fn occurrence_key(parsed: &Value, series: &Event) -> Option<String> {
    let at = parse_local(parsed["recurrenceId"].as_str()?)?;
    let zone = |name: Option<&str>| name.and_then(|z| z.parse::<chrono_tz::Tz>().ok());
    let from = zone(parsed["recurrenceIdTimeZone"].as_str().or(parsed["timeZone"].as_str()));
    let at = match (from, zone(series.time_zone.as_deref())) {
        (Some(from), Some(to)) if from != to && !series.all_day => local_to_utc(Some(from), at).with_timezone(&to).naive_local(),
        _ => at,
    };
    Some(format_local(at))
}

/// Tempat status saya di perubahan khusus satu kejadian: di daftar peserta miliknya sendiri, atau sebagai
/// jalur ke peserta serinya.
fn status_slot<'a>(patch: &'a mut Value, series: &Value, mine: &[String]) -> Option<&'a mut Value> {
    if !patch.is_object() {
        *patch = json!({});
    }
    let m = patch.as_object_mut()?;
    if m.get("participants").is_some_and(Value::is_object) {
        let me = m["participants"].as_object_mut()?.values_mut().find(|p| is_mine(p, mine))?;
        return Some(&mut me["participationStatus"]);
    }
    let whole = m.iter().find(|(k, p)| k.strip_prefix("participants/").is_some_and(|rest| !rest.contains('/')) && p.is_object() && is_mine(p, mine)).map(|(k, _)| k.clone());
    if let Some(key) = whole {
        return Some(&mut m[&key]["participationStatus"]);
    }
    let id = my_participant_id(series, mine)?;
    Some(m.entry(status_path(&id)).or_insert(Value::Null))
}

/// Jawaban saya khusus untuk satu kejadian, menurut cache. None bila mengikuti serinya.
fn own_status(series: &Event, key: &str, mine: &[String]) -> Option<String> {
    let people: serde_json::Map<String, Value> = series.participants.iter().map(|p| (p.id.clone(), json!({ "email": p.email }))).collect();
    let mut patch = series.overrides[key].clone();
    let status = status_slot(&mut patch, &json!({ "participants": people }), mine)?.as_str().map(str::to_string);
    status
}

/// Perubahan untuk menjawab satu kejadian. `raw` adalah acara mentah dari server.
fn occurrence_answer(raw: &Value, parsed: &Value, status: &str, mine: &[String]) -> Result<Value, Error> {
    // Hanya kejadian itu yang pernah masuk ke kalender, sebagai acara tersendiri.
    if raw["recurrenceId"].is_string() && raw["recurrenceId"] == parsed["recurrenceId"] {
        let id = my_participant_id(raw, mine).ok_or_else(|| Error::Rejected(NOT_INVITED.into()))?;
        return Ok(json!({ status_path(&id): status }));
    }
    let series = calendar::parse_event(raw);
    let key = occurrence_key(parsed, &series)
        .filter(|k| (!series.rules.is_empty() || series.overrides.is_object()) && crate::occurrence::view(&series, k).is_some())
        .ok_or_else(|| Error::Rejected(NO_OCCURRENCE.into()))?;
    let mut overrides = if series.overrides.is_object() { series.overrides.clone() } else { json!({}) };
    let slot = status_slot(&mut overrides[&key], raw, mine).ok_or_else(|| Error::Rejected(NOT_INVITED.into()))?;
    *slot = json!(status);
    Ok(json!({ "recurrenceOverrides": overrides }))
}

/// Jawab satu kejadian dari seri. Sama seperti `occurrence::write`: seri dibaca ulang tiap percobaan dan hanya
/// ditulis bila belum berubah sejak dibaca.
async fn respond_occurrence(s: &Session, store: &Db, account: &str, id: &str, parsed: &Value, status: &str, mine: &[String]) -> Result<Event, Error> {
    // Stalwart menolak peserta yang menambah kejadian khusus sekaligus mengirim jawabannya ("Cannot modify
    // property RDATE"). Kejadiannya disiapkan dulu tanpa kirim, lalu jawabannya jadi perubahan biasa.
    let (mut prepare, mut prepared) = (false, false);
    for _ in 0..6 {
        let r = s.call("CalendarEvent/get", json!({ "accountId": account, "ids": [id] })).await?;
        let raw = r["list"].get(0).ok_or_else(|| Error::Rejected(NO_OCCURRENCE.into()))?;
        let patch = occurrence_answer(raw, parsed, if prepare { "needs-action" } else { status }, mine)?;
        let args = json!({ "accountId": account, "ifInState": r["state"], "update": { id: patch }, "sendSchedulingMessages": !prepare });
        let done = match s.call("CalendarEvent/set", args).await {
            Err(Error::Rejected(m)) if m.starts_with("stateMismatch") => continue,
            other => other?,
        };
        if let Err(e) = check_answer(&done, id) {
            if prepared || prepare {
                return Err(e);
            }
            prepare = true;
            continue;
        }
        if prepare {
            (prepare, prepared) = (false, true);
            continue;
        }
        return refetch(s, store, account, id).await;
    }
    Err(Error::Offline("Acara ini sedang diubah di tempat lain".into()))
}

fn check_answer(r: &Value, id: &str) -> Result<(), Error> {
    match r["notUpdated"][id].as_object() {
        Some(err) => Err(Error::Rejected(format!("Server menolak jawaban: {}", err.get("description").and_then(Value::as_str).unwrap_or("error")))),
        None => Ok(()),
    }
}

pub fn cached_by_uid(store: &Db, uid: &str) -> Option<Event> {
    if uid.is_empty() {
        return None;
    }
    let events = store.lock().unwrap_or_else(|p| p.into_inner()).events().ok()?;
    // Seri didahulukan: satu kejadiannya bisa tersimpan sebagai acara sendiri dengan uid yang sama.
    let mut found: Vec<Event> = events.into_iter().filter(|e| e.uid == uid).collect();
    let at = found.iter().position(|e| !e.rules.is_empty()).unwrap_or(0);
    (!found.is_empty()).then(|| found.swap_remove(at))
}

/// `CalendarEvent/parse` untuk satu blob. Mengembalikan daftar acara mentah.
pub async fn parse_blob(s: &Session, account: &str, blob_id: &str) -> Result<Vec<Value>, Error> {
    let r = s.call("CalendarEvent/parse", json!({ "accountId": account, "blobIds": [blob_id] })).await?;
    let list = r["parsed"][blob_id].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        return Err(Error::Rejected("Undangan tidak bisa dibaca".into()));
    }
    Ok(list)
}

async fn create_events(s: &Session, account: &str, calendar_id: &str, events: &[Value]) -> Result<Vec<String>, Error> {
    let mut create = serde_json::Map::new();
    for (i, e) in events.iter().enumerate() {
        create.insert(format!("i{i}"), prepare_import_event(e, calendar_id));
    }
    let r = s.call("CalendarEvent/set", json!({ "accountId": account, "create": create })).await?;
    let ids: Vec<String> = (0..events.len()).filter_map(|i| crate::jmap::created_id(&r, &format!("i{i}"))).collect();
    if ids.is_empty() && !events.is_empty() {
        let first = r["notCreated"].as_object().and_then(|m| m.values().next()).cloned().unwrap_or(Value::Null);
        let detail = first["description"].as_str().or(first["type"].as_str()).unwrap_or("error");
        return Err(Error::Rejected(format!("Server menolak acara: {detail}")));
    }
    Ok(ids)
}

async fn refetch(s: &Session, store: &Db, account: &str, id: &str) -> Result<Event, Error> {
    let r = s.call("CalendarEvent/get", json!({ "accountId": account, "ids": [id] })).await?;
    let event = r["list"].as_array().and_then(|l| l.first()).map(calendar::parse_event).ok_or_else(|| Error::Rejected("Acara tidak ditemukan".into()))?;
    store.lock().unwrap_or_else(|p| p.into_inner()).upsert_events(std::slice::from_ref(&event)).map_err(Error::Rejected)?;
    Ok(event)
}

/// Jawab undangan. Bila acaranya belum ada di kalender, impor dulu.
pub async fn respond(s: &Session, store: &Db, account: &str, blob_id: &str, status: &str, mine: &[String]) -> Result<Event, Error> {
    if !STATUSES.contains(&status) {
        return Err(Error::Rejected("Jawaban tidak dikenal".into()));
    }
    let parsed = parse_blob(s, account, blob_id).await?;
    let first = parsed[0].clone();
    if first["method"].as_str().map(|m| m.eq_ignore_ascii_case("cancel")).unwrap_or(false) {
        return Err(Error::Rejected("Acara ini sudah dibatalkan".into()));
    }
    let uid = first["uid"].as_str().unwrap_or_default().to_string();
    if first["recurrenceId"].is_string() {
        let series = cached_by_uid(store, &uid).ok_or_else(|| Error::Rejected(NO_OCCURRENCE.into()))?;
        return respond_occurrence(s, store, account, &series.id, &first, status, mine).await;
    }
    let (event_id, participant) = match cached_by_uid(store, &uid) {
        Some(e) => {
            let p = my_participant_in(&e, mine).map(|p| p.id);
            (e.id, p)
        }
        None => {
            if my_participant_id(&first, mine).is_none() {
                return Err(Error::Rejected(NOT_INVITED.into()));
            }
            let calendar_id = calendar::default_calendar(store).ok_or_else(|| Error::Rejected("Belum ada kalender".into()))?;
            let ids = create_events(s, account, &calendar_id, std::slice::from_ref(&first)).await?;
            let id = ids.into_iter().next().ok_or_else(|| Error::Rejected("Acara gagal diimpor".into()))?;
            // Id peserta bisa berubah setelah disimpan server; baca ulang.
            let stored = refetch(s, store, account, &id).await?;
            let p = my_participant_in(&stored, mine).map(|p| p.id);
            (id, p)
        }
    };
    let participant = participant.ok_or_else(|| Error::Rejected(NOT_INVITED.into()))?;
    let path = status_path(&participant);
    let r = s
        .call("CalendarEvent/set", json!({ "accountId": account, "update": { event_id.clone(): { path: status } }, "sendSchedulingMessages": true }))
        .await?;
    check_answer(&r, &event_id)?;
    refetch(s, store, account, &event_id).await
}

/// Impor isi berkas `.ics`. Acara dengan uid yang sudah ada dilewati. Mengembalikan jumlah yang dibuat.
pub async fn import_ics(s: &Session, store: &Db, account: &str, data: Vec<u8>) -> Result<usize, Error> {
    if data.is_empty() {
        return Err(Error::Rejected("Berkas kosong".into()));
    }
    if data.len() > MAX_ICS_BYTES {
        return Err(Error::Rejected("Berkas paling besar 2 MB".into()));
    }
    let blob = s.upload(data, "text/calendar").await?;
    let parsed = parse_blob(s, account, &blob).await?;
    if parsed.len() > MAX_IMPORT {
        return Err(Error::Rejected(format!("Paling banyak {MAX_IMPORT} acara sekali impor")));
    }
    let existing: std::collections::HashSet<String> = store
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .events()
        .map_err(Error::Rejected)?
        .into_iter()
        .map(|e| e.uid)
        .collect();
    let mut seen = std::collections::HashSet::new();
    let fresh: Vec<Value> = parsed
        .into_iter()
        .filter(|e| {
            let uid = e["uid"].as_str().unwrap_or_default().to_string();
            uid.is_empty() || (!existing.contains(&uid) && seen.insert(uid))
        })
        .collect();
    if fresh.is_empty() {
        return Ok(0);
    }
    let calendar_id = calendar::default_calendar(store).ok_or_else(|| Error::Rejected("Belum ada kalender".into()))?;
    let ids = create_events(s, account, &calendar_id, &fresh).await?;
    for id in &ids {
        let _ = refetch(s, store, account, id).await;
    }
    Ok(ids.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed() -> Value {
        json!({
            "@type": "Event", "id": "x", "baseEventId": "y", "calendarIds": { "z": true }, "isDraft": false, "isOrigin": false,
            "iCalendar": { "x": 1 }, "uid": "rapat-1@contoh.test", "title": "Rapat proyek",
            "start": "2026-12-10T09:00:00", "timeZone": "Asia/Jakarta", "duration": "PT1H",
            "method": "request", "organizerCalendarAddress": "mailto:budi@contoh.test",
            "participants": {
                "11111111-aaaa": { "calendarAddress": "mailto:uji@lettra.test", "name": "Uji", "participationStatus": "needs-action", "expectReply": true },
                "22222222-bbbb": { "roles": { "owner": true }, "calendarAddress": "mailto:budi@contoh.test", "name": "Budi" }
            }
        })
    }

    fn mine() -> Vec<String> {
        vec!["UJI@lettra.test".into()]
    }

    #[test]
    fn kartu_undangan_dari_hasil_parse() {
        let i = map_invitation("blob1", &parsed(), &mine(), None);
        assert_eq!(i.title, "Rapat proyek");
        assert_eq!(i.organizer, "budi@contoh.test");
        assert_eq!(i.method, "request");
        assert_eq!(i.my_status.as_deref(), Some("needs-action"));
        assert_eq!(i.start_local, "2026-12-10T09:00:00");
    }

    #[test]
    fn peserta_saya_lewat_email_juga_dikenali() {
        let v = json!({ "participants": { "p9": { "email": "uji@lettra.test" } } });
        assert_eq!(my_participant_id(&v, &mine()).as_deref(), Some("p9"));
        let lain = json!({ "participants": { "p9": { "email": "orang@lain.test" } } });
        assert_eq!(my_participant_id(&lain, &mine()), None);
    }

    #[test]
    fn status_dari_cache_bila_sudah_di_kalender() {
        let mut e = calendar::parse_event(&parsed());
        e.id = "ev1".into();
        e.participants.iter_mut().for_each(|p| if p.email == "uji@lettra.test" { p.status = "accepted".into() });
        let i = map_invitation("blob1", &parsed(), &mine(), Some(&e));
        assert_eq!(i.my_status.as_deref(), Some("accepted"));
    }

    /// Seri mingguan di zona New York; undangannya menyebut kejadian yang sama di zona Jakarta.
    fn weekly() -> Value {
        json!({
            "id": "s1", "uid": "rapat-1@contoh.test", "calendarIds": { "b": true }, "title": "Rapat proyek",
            "start": "2026-12-02T21:00:00", "timeZone": "America/New_York", "duration": "PT1H",
            "recurrenceRules": [{ "frequency": "weekly" }],
            "participants": { "p/1": { "calendarAddress": "mailto:uji@lettra.test", "participationStatus": "accepted" } }
        })
    }

    fn one_invite(at: &str) -> Value {
        let mut v = parsed();
        v["recurrenceId"] = json!(at);
        v
    }

    #[test]
    fn jawaban_satu_kejadian_tidak_mengubah_seri() {
        let answer = |raw: &Value, at: &str| occurrence_answer(raw, &one_invite(at), "declined", &mine());
        let p = answer(&weekly(), "2026-12-10T09:00:00").unwrap();
        assert_eq!(p, json!({ "recurrenceOverrides": { "2026-12-09T21:00:00": { "participants/p~11/participationStatus": "declined" } } }));

        // Perubahan khusus yang sudah ada tetap, dan daftar peserta milik kejadian itu yang diubah.
        let mut raw = weekly();
        raw["recurrenceOverrides"] = json!({
            "2026-12-09T21:00:00": { "title": "Lain", "participants": { "q": { "email": "uji@lettra.test", "name": "Uji" }, "r": { "email": "x@y.test" } } },
            "2026-12-16T21:00:00": { "excluded": true }
        });
        let p = answer(&raw, "2026-12-10T09:00:00").unwrap();
        let o = &p["recurrenceOverrides"];
        assert_eq!(o["2026-12-09T21:00:00"], json!({ "title": "Lain", "participants": { "q": { "email": "uji@lettra.test", "name": "Uji", "participationStatus": "declined" }, "r": { "email": "x@y.test" } } }));
        assert_eq!(o["2026-12-16T21:00:00"], json!({ "excluded": true }));

        // Kejadian yang tidak ada atau sudah dihapus ditolak, bukan dijawab untuk seluruh seri.
        assert!(answer(&raw, "2026-12-17T09:00:00").is_err());
        assert!(answer(&raw, "2026-12-11T09:00:00").is_err());
        let mut single = weekly();
        single.as_object_mut().unwrap().remove("recurrenceRules");
        assert!(answer(&single, "2026-12-03T09:00:00").is_err());
        // Kejadian yang tersimpan sebagai acara sendiri.
        single["recurrenceId"] = json!("2026-12-10T09:00:00");
        single["participants"] = json!({ "p1": { "email": "uji@lettra.test" } });
        assert_eq!(answer(&single, "2026-12-10T09:00:00").unwrap(), json!({ "participants/p1/participationStatus": "declined" }));
    }

    #[test]
    fn status_satu_kejadian_bukan_status_serinya() {
        let mut raw = weekly();
        let status = |raw: &Value| map_invitation("b", &one_invite("2026-12-10T09:00:00"), &mine(), Some(&calendar::parse_event(raw))).my_status;
        assert_eq!(status(&raw).as_deref(), Some("needs-action"));
        raw["recurrenceOverrides"] = json!({ "2026-12-09T21:00:00": { "participants/p~11/participationStatus": "declined" } });
        assert_eq!(status(&raw).as_deref(), Some("declined"));
    }

    #[test]
    fn pembatalan_terbaca() {
        let mut v = parsed();
        v["method"] = json!("CANCEL");
        assert_eq!(map_invitation("b", &v, &mine(), None).method, "cancel");
    }

    #[test]
    fn persiapan_impor_membuang_kunci_tepat() {
        let v = prepare_import_event(&parsed(), "cal1");
        for k in DROP_KEYS {
            if k == "calendarIds" {
                continue;
            }
            assert!(v.get(k).is_none(), "{k} harus dibuang");
        }
        assert_eq!(v["calendarIds"], json!({ "cal1": true }));
        assert_eq!(v["uid"], "rapat-1@contoh.test");
        assert_eq!(v["title"], "Rapat proyek");
        assert!(v["participants"].is_object());
    }

    #[test]
    fn deteksi_lampiran_kalender() {
        assert!(is_calendar("text/calendar; method=REQUEST", "invite"));
        assert!(is_calendar("application/octet-stream", "Undangan.ICS"));
        assert!(!is_calendar("text/plain", "catatan.txt"));
    }
}
