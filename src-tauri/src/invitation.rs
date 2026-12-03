//! Undangan rapat di email (`.ics`): baca, jawab, dan impor ke kalender.

use crate::calendar::{self, parse_participants, strip_mailto, Event};
use crate::jmap::{Error, Session};
use crate::store::Store;
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::Mutex;

type Db = Mutex<Store>;

pub const STATUSES: [&str; 3] = ["accepted", "tentative", "declined"];
pub const MAX_ICS_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_IMPORT: usize = 200;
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
    pub my_participant_id: Option<String>,
    pub already_in_calendar: bool,
    pub event_id: Option<String>,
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
    event["participants"].as_object()?.iter().find_map(|(id, p)| {
        let email = calendar::participant_email(p);
        mine.iter().any(|m| same(m, &email)).then(|| id.clone())
    })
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
        my_participant_id: my_id,
        ..Default::default()
    };
    if let Some(e) = cached {
        info.already_in_calendar = true;
        info.event_id = Some(e.id.clone());
        if let Some(p) = my_participant_in(e, mine) {
            info.my_status = Some(p.status);
            info.my_participant_id = Some(p.id);
        }
    }
    info
}

pub fn cached_by_uid(store: &Db, uid: &str) -> Option<Event> {
    if uid.is_empty() {
        return None;
    }
    let events = store.lock().unwrap_or_else(|p| p.into_inner()).events().ok()?;
    events.into_iter().find(|e| e.uid == uid)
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
    let (event_id, participant) = match cached_by_uid(store, &uid) {
        Some(e) => {
            let p = my_participant_in(&e, mine).map(|p| p.id);
            (e.id, p)
        }
        None => {
            if my_participant_id(&first, mine).is_none() {
                return Err(Error::Rejected("Anda tidak tercantum sebagai peserta.".into()));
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
    let participant = participant.ok_or_else(|| Error::Rejected("Anda tidak tercantum sebagai peserta.".into()))?;
    let path = format!("participants/{participant}/participationStatus");
    let r = s
        .call("CalendarEvent/set", json!({ "accountId": account, "update": { event_id.clone(): { path: status } }, "sendSchedulingMessages": true }))
        .await?;
    if let Some(err) = r["notUpdated"][&event_id].as_object() {
        let detail = err.get("description").and_then(Value::as_str).unwrap_or("error");
        return Err(Error::Rejected(format!("Server menolak jawaban: {detail}")));
    }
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
        assert_eq!(i.my_participant_id.as_deref(), Some("11111111-aaaa"));
        assert_eq!(i.my_status.as_deref(), Some("needs-action"));
        assert!(!i.already_in_calendar);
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
        assert!(i.already_in_calendar);
        assert_eq!(i.event_id.as_deref(), Some("ev1"));
        assert_eq!(i.my_status.as_deref(), Some("accepted"));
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
