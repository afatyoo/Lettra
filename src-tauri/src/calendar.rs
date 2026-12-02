//! Kalender dan acara (JSCalendar) dari server, disimpan di cache lokal.

use crate::jmap::{Error, Session, CALENDARS};
use crate::recurrence::{parse_duration, parse_local};
use crate::store::Store;
use chrono::Duration;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Mutex;

type Db = Mutex<Store>;

const STATE: &str = "eventState";
const DEFAULT: &str = "defaultCalendar";
const PAGE: usize = 100;
const MAX_TITLE: usize = 200;
const MAX_DESCRIPTION: usize = 4000;
const MAX_LOCATION: usize = 200;
const REPEATS: [&str; 5] = ["none", "daily", "weekly", "monthly", "yearly"];

fn db(store: &Db) -> std::sync::MutexGuard<'_, Store> {
    store.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Calendar {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    pub is_default: bool,
    pub is_visible: bool,
    pub can_write: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub frequency: String,
    #[serde(default)]
    pub interval: u32,
    #[serde(default)]
    pub count: Option<u32>,
    #[serde(default)]
    pub until: Option<String>,
    #[serde(default)]
    pub by_day: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: String,
    #[serde(default)]
    pub uid: String,
    pub calendar_id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub location: String,
    pub start: String,
    #[serde(default)]
    pub time_zone: Option<String>,
    pub duration: String,
    pub all_day: bool,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub excluded: Vec<String>,
    #[serde(default)]
    pub overrides: Value,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Occurrence {
    pub event_id: String,
    pub calendar_id: String,
    pub title: String,
    pub start_utc: String,
    pub end_utc: String,
    pub all_day: bool,
    #[serde(default)]
    pub color: Option<String>,
    pub recurring: bool,
    pub local_start: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EventInput {
    #[serde(default)]
    pub id: Option<String>,
    pub calendar_id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub location: String,
    pub start: String,
    #[serde(default)]
    pub time_zone: Option<String>,
    pub duration: String,
    pub all_day: bool,
    pub repeat: String,
    #[serde(default)]
    pub repeat_count: Option<u32>,
}

pub fn parse_calendar(v: &Value) -> Calendar {
    let rights = &v["myRights"];
    Calendar {
        id: v["id"].as_str().unwrap_or_default().to_string(),
        name: v["name"].as_str().unwrap_or_default().to_string(),
        color: v["color"].as_str().map(str::to_string),
        is_default: v["isDefault"].as_bool().unwrap_or(false),
        is_visible: v["isVisible"].as_bool().unwrap_or(true),
        can_write: rights["mayWriteAll"].as_bool().unwrap_or(false) || rights["mayWriteOwn"].as_bool().unwrap_or(false),
    }
}

pub fn parse_event(v: &Value) -> Event {
    let rules = v["recurrenceRules"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| Rule {
            frequency: r["frequency"].as_str().unwrap_or("daily").to_lowercase(),
            interval: r["interval"].as_u64().unwrap_or(1).max(1) as u32,
            count: r["count"].as_u64().map(|c| c as u32),
            until: r["until"].as_str().map(str::to_string),
            by_day: r["byDay"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|d| d["day"].as_str().map(|s| s.to_lowercase()))
                .collect(),
        })
        .collect();
    let overrides = v["recurrenceOverrides"].clone();
    let excluded = overrides
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, val)| val["excluded"].as_bool() == Some(true))
        .map(|(k, _)| k.clone())
        .collect();
    let location = v["locations"]
        .as_object()
        .and_then(|m| m.values().next())
        .and_then(|l| l["name"].as_str())
        .or_else(|| v["location"].as_str())
        .unwrap_or_default()
        .to_string();
    Event {
        id: v["id"].as_str().unwrap_or_default().to_string(),
        uid: v["uid"].as_str().unwrap_or_default().to_string(),
        calendar_id: v["calendarIds"].as_object().and_then(|m| m.keys().next().cloned()).unwrap_or_default(),
        title: v["title"].as_str().unwrap_or_default().to_string(),
        description: v["description"].as_str().unwrap_or_default().to_string(),
        location,
        start: v["start"].as_str().unwrap_or_default().to_string(),
        time_zone: v["timeZone"].as_str().map(str::to_string),
        duration: v["duration"].as_str().unwrap_or("PT1H").to_string(),
        all_day: v["showWithoutTime"].as_bool().unwrap_or(false),
        rules,
        excluded,
        overrides,
    }
}

/// Tambahkan detik kalau layar hanya mengirim sampai menit.
fn normalize_start(start: &str) -> String {
    let trimmed = start.trim();
    if trimmed.len() == 16 {
        format!("{trimmed}:00")
    } else {
        trimmed.to_string()
    }
}

fn rules_json(input: &EventInput) -> Value {
    if input.repeat == "none" || !REPEATS.contains(&input.repeat.as_str()) {
        return json!([]);
    }
    let mut rule = json!({ "@type": "RecurrenceRule", "frequency": input.repeat });
    if let Some(count) = input.repeat_count {
        rule["count"] = json!(count);
    }
    json!([rule])
}

fn base_fields(input: &EventInput) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("calendarIds".into(), json!({ input.calendar_id.trim(): true }));
    obj.insert("title".into(), json!(input.title.trim()));
    obj.insert("start".into(), json!(normalize_start(&input.start)));
    obj.insert("duration".into(), json!(input.duration.trim().to_uppercase()));
    obj.insert("showWithoutTime".into(), json!(input.all_day));
    obj.insert("recurrenceRules".into(), rules_json(input));
    if let Some(zone) = input.time_zone.as_deref().map(str::trim).filter(|z| !z.is_empty()) {
        obj.insert("timeZone".into(), json!(zone));
    }
    let description = input.description.trim();
    if !description.is_empty() {
        obj.insert("description".into(), json!(description));
    }
    let location = input.location.trim();
    if !location.is_empty() {
        obj.insert("locations".into(), json!({ "l1": { "name": location } }));
    }
    Value::Object(obj)
}

/// Objek `Event` baru untuk `CalendarEvent/set create`.
pub fn build_create(input: &EventInput, uid: &str) -> Value {
    let mut obj = base_fields(input);
    obj["@type"] = json!("Event");
    obj["uid"] = json!(uid);
    obj
}

/// Patch untuk `CalendarEvent/set update`. Tanpa `uid` dan tanpa identitas.
pub fn build_patch(input: &EventInput) -> Value {
    base_fields(input)
}

/// Periksa isian sebelum dikirim ke server.
pub fn validate(input: &EventInput) -> Result<(), String> {
    let title = input.title.trim();
    if title.is_empty() {
        return Err("Judul acara harus diisi".into());
    }
    if title.chars().count() > MAX_TITLE {
        return Err(format!("Judul paling banyak {MAX_TITLE} karakter"));
    }
    if input.description.trim().chars().count() > MAX_DESCRIPTION {
        return Err(format!("Deskripsi paling banyak {MAX_DESCRIPTION} karakter"));
    }
    if input.location.trim().chars().count() > MAX_LOCATION {
        return Err(format!("Lokasi paling banyak {MAX_LOCATION} karakter"));
    }
    if parse_local(&input.start).is_none() {
        return Err("Waktu mulai tidak valid".into());
    }
    let length = parse_duration(&input.duration).ok_or_else(|| "Durasi tidak valid".to_string())?;
    if length > Duration::days(366) {
        return Err("Durasi paling lama 366 hari".into());
    }
    if !REPEATS.contains(&input.repeat.as_str()) {
        return Err("Pilihan pengulangan tidak dikenal".into());
    }
    if input.repeat != "none" {
        if let Some(count) = input.repeat_count {
            if count == 0 || count > 500 {
                return Err("Jumlah pengulangan antara 1 dan 500".into());
            }
        }
    }
    if let Some(zone) = input.time_zone.as_deref().map(str::trim).filter(|z| !z.is_empty()) {
        if zone.parse::<chrono_tz::Tz>().is_err() {
            return Err(format!("Zona waktu tidak dikenal: {zone}"));
        }
    }
    if input.calendar_id.trim().is_empty() {
        return Err("Pilih kalender".into());
    }
    Ok(())
}

fn string_list(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

fn moved_ids(v: &Value) -> Vec<String> {
    v.as_object().into_iter().flatten().filter(|(_, val)| !val.is_null()).map(|(id, _)| id.clone()).collect()
}

fn server_error(v: &Value, key: &str) -> String {
    let entry = v.get(key).cloned().unwrap_or(Value::Null);
    let kind = entry["type"].as_str().unwrap_or("error");
    let detail = entry["description"].as_str().unwrap_or("");
    if detail.is_empty() {
        format!("Server menolak ({kind})")
    } else {
        format!("Server menolak ({kind}): {detail}")
    }
}

/// Sinkronkan kalender dan acara. Server tanpa kalender dilewati tanpa galat.
pub async fn sync(s: &Session, store: &Db) -> Result<(), Error> {
    if !s.supports(CALENDARS) {
        return Ok(());
    }
    let account = s.account_for(CALENDARS).unwrap_or(&s.account_id).to_string();
    let r = s.call("Calendar/get", json!({ "accountId": account })).await?;
    let list: Vec<Calendar> = r["list"].as_array().into_iter().flatten().map(parse_calendar).collect();
    let default = list
        .iter()
        .find(|c| c.is_default)
        .or_else(|| list.first())
        .map(|c| c.id.clone())
        .unwrap_or_default();
    db(store).replace_calendars(&list).map_err(Error::Rejected)?;
    if !default.is_empty() {
        db(store).set_meta(DEFAULT, &default).map_err(Error::Rejected)?;
    }

    let state = db(store).meta(STATE).map_err(Error::Rejected)?;
    let result = match state {
        Some(_) => changes(s, store, &account).await,
        None => full(s, store, &account).await,
    };
    match result {
        Err(Error::Resync) => {
            db(store).clear_events().map_err(Error::Rejected)?;
            db(store).remove_meta(STATE).map_err(Error::Rejected)?;
            full(s, store, &account).await
        }
        other => other,
    }
}

async fn fetch(s: &Session, account: &str, ids: &[String]) -> Result<Vec<Event>, Error> {
    let mut out = Vec::new();
    for chunk in ids.chunks(PAGE) {
        let r = s.call("CalendarEvent/get", json!({ "accountId": account, "ids": chunk })).await?;
        out.extend(r["list"].as_array().into_iter().flatten().map(parse_event));
    }
    Ok(out)
}

async fn full(s: &Session, store: &Db, account: &str) -> Result<(), Error> {
    let head = s.call("CalendarEvent/get", json!({ "accountId": account, "ids": [] })).await?;
    let state = head["state"].as_str().unwrap_or_default().to_string();
    let mut ids: Vec<String> = Vec::new();
    let mut position = 0;
    loop {
        let r = s
            .call("CalendarEvent/query", json!({ "accountId": account, "position": position, "limit": PAGE }))
            .await?;
        let page = string_list(&r["ids"]);
        let got = page.len();
        ids.extend(page);
        if got < PAGE {
            break;
        }
        position += got;
    }
    let list = fetch(s, account, &ids).await?;
    db(store).replace_events(&list).map_err(Error::Rejected)?;
    db(store).set_meta(STATE, &state).map_err(Error::Rejected)?;
    Ok(())
}

async fn changes(s: &Session, store: &Db, account: &str) -> Result<(), Error> {
    let mut since = db(store).meta(STATE).map_err(Error::Rejected)?.unwrap_or_default();
    loop {
        let r = s
            .call("CalendarEvent/changes", json!({ "accountId": account, "sinceState": since, "maxChanges": 100 }))
            .await?;
        let created = string_list(&r["created"]);
        let updated = string_list(&r["updated"]);
        let destroyed = string_list(&r["destroyed"]);
        let mut want = created;
        want.extend(updated);
        if !want.is_empty() {
            let list = fetch(s, account, &want).await?;
            db(store).upsert_events(&list).map_err(Error::Rejected)?;
        }
        if !destroyed.is_empty() {
            db(store).delete_events(&destroyed).map_err(Error::Rejected)?;
        }
        since = r["newState"].as_str().unwrap_or_default().to_string();
        db(store).set_meta(STATE, &since).map_err(Error::Rejected)?;
        if r["hasMoreChanges"].as_bool() != Some(true) {
            break;
        }
    }
    Ok(())
}

/// Id kalender default yang tersimpan di cache.
pub fn default_calendar(store: &Db) -> Option<String> {
    db(store).meta(DEFAULT).ok().flatten()
}

/// Simpan acara ke server, lalu perbarui cache.
pub async fn save(s: &Session, store: &Db, account: &str, input: &EventInput) -> Result<Event, Error> {
    validate(input).map_err(Error::Rejected)?;
    let id = match input.id.as_deref().map(str::trim).filter(|i| !i.is_empty()) {
        Some(id) => {
            let patch = build_patch(input);
            let r = s
                .call("CalendarEvent/set", json!({ "accountId": account, "update": { id: patch } }))
                .await?;
            if !r["notUpdated"].as_object().map(|m| m.is_empty()).unwrap_or(true) {
                return Err(Error::Rejected(server_error(&r["notUpdated"], id)));
            }
            id.to_string()
        }
        None => {
            let uid = format!("{}@lettra", crate::auth::pkce::random_token());
            let event = build_create(input, &uid);
            let r = s
                .call("CalendarEvent/set", json!({ "accountId": account, "create": { "e": event } }))
                .await?;
            moved_ids(&r["created"])
                .first()
                .cloned()
                .ok_or_else(|| Error::Rejected(server_error(&r["notCreated"], "e")))?
        }
    };
    let mut list = fetch(s, account, &[id]).await?;
    let event = list.pop().ok_or_else(|| Error::Rejected("Acara tidak ditemukan setelah disimpan".into()))?;
    db(store).upsert_events(&[event.clone()]).map_err(Error::Rejected)?;
    Ok(event)
}

/// Hapus acara di server lalu di cache.
pub async fn delete(s: &Session, store: &Db, account: &str, id: &str) -> Result<(), Error> {
    let r = s.call("CalendarEvent/set", json!({ "accountId": account, "destroy": [id] })).await?;
    if !r["notDestroyed"].as_object().map(|m| m.is_empty()).unwrap_or(true) {
        return Err(Error::Rejected(server_error(&r["notDestroyed"], id)));
    }
    db(store).delete_events(&[id.to_string()]).map_err(Error::Rejected)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> EventInput {
        EventInput {
            id: None,
            calendar_id: "b".into(),
            title: "Rapat mingguan".into(),
            description: "Bahas rilis".into(),
            location: "Ruang 2".into(),
            start: "2026-12-03T10:00:00".into(),
            time_zone: Some("Asia/Jakarta".into()),
            duration: "PT1H".into(),
            all_day: false,
            repeat: "weekly".into(),
            repeat_count: Some(3),
        }
    }

    #[test]
    fn parse_acara_dengan_aturan_dan_byday() {
        let v = json!({
            "id": "e1", "uid": "u1", "calendarIds": { "b": true },
            "title": "Rapat", "start": "2026-12-03T10:00:00", "timeZone": "Asia/Jakarta",
            "duration": "PT1H", "showWithoutTime": false,
            "recurrenceRules": [{ "frequency": "weekly", "interval": 2, "count": 5, "byDay": [{ "day": "mo" }, { "day": "we" }] }],
            "locations": { "l1": { "name": "Ruang 2" } },
            "recurrenceOverrides": { "2026-12-09T10:00:00": { "excluded": true } }
        });
        let e = parse_event(&v);
        assert_eq!(e.id, "e1");
        assert_eq!(e.calendar_id, "b");
        assert_eq!(e.title, "Rapat");
        assert_eq!(e.location, "Ruang 2");
        assert_eq!(e.rules.len(), 1);
        assert_eq!(e.rules[0].frequency, "weekly");
        assert_eq!(e.rules[0].interval, 2);
        assert_eq!(e.rules[0].count, Some(5));
        assert_eq!(e.rules[0].by_day, ["mo", "we"]);
        assert_eq!(e.excluded, ["2026-12-09T10:00:00"]);
    }

    #[test]
    fn parse_kalender_memakai_hak_tulis() {
        let v = json!({ "id": "b", "name": "Pribadi", "isDefault": true, "isVisible": true, "myRights": { "mayWriteOwn": true } });
        let c = parse_calendar(&v);
        assert!(c.is_default);
        assert!(c.can_write);
        assert_eq!(c.name, "Pribadi");
    }

    #[test]
    fn build_create_memuat_bentuk_jscalendar() {
        let v = build_create(&input(), "u1@lettra");
        assert_eq!(v["@type"], "Event");
        assert_eq!(v["uid"], "u1@lettra");
        assert_eq!(v["calendarIds"]["b"], true);
        assert_eq!(v["start"], "2026-12-03T10:00:00");
        assert_eq!(v["timeZone"], "Asia/Jakarta");
        assert_eq!(v["duration"], "PT1H");
        assert_eq!(v["recurrenceRules"][0]["frequency"], "weekly");
        assert_eq!(v["recurrenceRules"][0]["count"], 3);
        assert_eq!(v["locations"]["l1"]["name"], "Ruang 2");
        assert_eq!(v["description"], "Bahas rilis");
    }

    #[test]
    fn build_patch_tanpa_uid_dan_ulangi_none_kosong() {
        let mut i = input();
        i.id = Some("e1".into());
        i.repeat = "none".into();
        i.repeat_count = None;
        let v = build_patch(&i);
        assert!(v.get("uid").is_none());
        assert_eq!(v["recurrenceRules"], json!([]));
        assert!(v.get("id").is_none());
    }

    #[test]
    fn validasi_isian_acara() {
        assert!(validate(&input()).is_ok());
        let mut kosong = input();
        kosong.title = "  ".into();
        assert!(validate(&kosong).is_err());

        let mut tanggal = input();
        tanggal.start = "2026-13-01T10:00:00".into();
        assert!(validate(&tanggal).is_err());

        let mut nol = input();
        nol.duration = "PT0M".into();
        assert!(validate(&nol).is_err());

        let mut panjang = input();
        panjang.duration = "P400D".into();
        assert!(validate(&panjang).is_err());

        let mut zona = input();
        zona.time_zone = Some("Bukan/Zona".into());
        assert!(validate(&zona).is_err());

        let mut nol_ulang = input();
        nol_ulang.repeat_count = Some(0);
        assert!(validate(&nol_ulang).is_err());

        let mut terlalu = input();
        terlalu.repeat_count = Some(501);
        assert!(validate(&terlalu).is_err());

        let mut judul = input();
        judul.title = "x".repeat(201);
        assert!(validate(&judul).is_err());
    }
}
