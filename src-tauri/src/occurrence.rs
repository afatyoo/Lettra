//! Satu kejadian dari acara berulang di akun JMAP. Perubahannya ditulis sebagai `recurrenceOverrides`
//! di serinya (RFC 8984 4.3.5), jadi di cache serinya tetap satu acara. Id kejadian: `idSeri#waktuAsli`.
use crate::calendar::{merge_location, parse_alerts, people_to_tell, server_error, alerts_json, Event, EventInput};
use crate::jmap::{Error, Session};
use crate::recurrence::{expand, parse_local};
use crate::store::Store;
use crate::sync::Db;
use serde_json::{json, Map, Value};

const GONE: &str = "Kejadian ini sudah tidak ada. Muat ulang kalendernya";

/// Id seri dan waktu asli kejadian. None untuk id acara biasa.
pub fn split(id: &str) -> Option<(&str, &str)> {
    id.split_once('#')
}

fn is_excluded(e: &Event, key: &str) -> bool {
    e.excluded.iter().any(|k| k == key) || e.overrides[key]["excluded"].as_bool() == Some(true)
}

/// Apakah waktu ini dihasilkan aturan seri. Yang tidak berarti kejadian tambahan.
fn from_rule(e: &Event, key: &str) -> bool {
    let bare = Event { overrides: Value::Null, excluded: Vec::new(), ..e.clone() };
    e.rules_partial || around(&bare, key).iter().any(|k| k == key)
}

/// Waktu asli semua kejadian di sekitar `key`, menurut cache.
fn around(e: &Event, key: &str) -> Vec<String> {
    let Some(at) = parse_local(key) else { return Vec::new() };
    // Kejadian yang dipindah bisa jauh dari waktu aslinya, jadi pengecualiannya tidak ikut dihitung.
    let plain = Event { overrides: Value::Null, ..e.clone() };
    let day = chrono::Duration::days(3);
    expand(&plain, at.and_utc() - day, at.and_utc() + day).into_iter().map(|o| o.local_start).collect()
}

/// Satu kejadian sebagai acara sendiri, dengan perubahan khususnya.
pub fn view(series: &Event, key: &str) -> Option<Event> {
    if is_excluded(series, key) || !(series.overrides[key].is_object() || from_rule(series, key)) {
        return None;
    }
    let patch = &series.overrides[key];
    let text = |k: &str| patch[k].as_str().map(str::to_string);
    let one = crate::recurrence::one(series, patch, parse_local(key)?);
    let mut e = Event {
        id: format!("{}#{key}", series.id),
        title: one.title,
        start: crate::recurrence::format_local(one.start),
        duration: one.duration,
        time_zone: one.zone,
        all_day: one.all_day,
        rules: Vec::new(),
        rules_partial: false,
        excluded: Vec::new(),
        overrides: Value::Null,
        series_part: true,
        ..series.clone()
    };
    if let Some(place) = one.location {
        e.location = place;
    }
    if patch.get("description").is_some() {
        e.description = text("description").unwrap_or_default();
    }
    if patch.get("alerts").is_some() {
        e.alerts = parse_alerts(patch, &e.duration);
    }
    Some(e)
}

/// Pengingat kejadian yang berbeda dari serinya, menurut waktu aslinya.
pub fn own_alerts(e: &Event) -> std::collections::HashMap<String, Vec<crate::calendar::Alert>> {
    e.overrides.as_object().into_iter().flatten().filter(|(_, p)| p.get("alerts").is_some()).map(|(k, p)| (k.clone(), parse_alerts(p, p["duration"].as_str().unwrap_or(&e.duration)))).collect()
}

/// Acara menurut id, termasuk satu kejadian yang belum punya baris sendiri di cache.
pub fn find(st: &Store, id: &str) -> Result<Option<Event>, String> {
    if let Some(e) = st.event(id)? {
        return Ok(Some(e));
    }
    let Some((base, key)) = split(id) else { return Ok(None) };
    Ok(st.event(base)?.and_then(|s| view(&s, key)))
}

/// Gabungkan isian form ke perubahan khusus kejadian ini. Hanya yang berbeda dari `before` yang ditulis,
/// supaya bagian lain tetap mengikuti serinya.
fn patched(old: &Value, before: &Event, input: &EventInput, key: &str) -> Value {
    let mut m: Map<String, Value> = old.as_object().cloned().unwrap_or_default();
    m.remove("excluded");
    let title = input.title.trim();
    if title != before.title.trim() {
        m.insert("title".into(), json!(title));
    }
    let start = crate::calendar::normalize_start(&input.start);
    if start != before.start {
        if start == key {
            m.remove("start");
        } else {
            m.insert("start".into(), json!(start));
        }
    }
    let duration = input.duration.trim().to_uppercase();
    if crate::recurrence::parse_duration(&duration) != crate::recurrence::parse_duration(&before.duration) {
        m.insert("duration".into(), json!(duration));
    }
    let zone = input.time_zone.as_deref().map(str::trim).filter(|z| !z.is_empty());
    if input.time_zone_changed && zone != before.time_zone.as_deref() {
        m.insert("timeZone".into(), json!(zone));
    }
    if input.all_day != before.all_day {
        m.insert("showWithoutTime".into(), json!(input.all_day));
    }
    if input.description_changed {
        m.insert("description".into(), json!(input.description.trim()));
    }
    if input.location_changed {
        m.retain(|k, _| k != "locations" && !k.starts_with("locations/"));
        m.insert("locations".into(), merge_location(&input.location));
    }
    if input.alert_changed == Some(true) {
        m.retain(|k, _| k != "alerts" && !k.starts_with("alerts/"));
        m.insert("alerts".into(), alerts_json(input.alert_minutes));
    }
    Value::Object(m)
}

/// Periksa dan lengkapi perubahan satu kejadian sebelum masuk antrean.
pub fn prepare(st: &Store, id: &str, p: &mut Value) -> Result<(), String> {
    let before = find(st, id)?.ok_or(GONE)?;
    if p["calendarId"].as_str() != Some(before.calendar_id.as_str()) {
        return Err("Satu kejadian tidak bisa dipindah ke kalender lain; pindahkan serinya".into());
    }
    p["before"] = serde_json::to_value(before).map_err(|e| e.to_string())?;
    Ok(())
}

/// Terapkan perubahan satu kejadian pada seri di cache.
pub fn apply(st: &mut Store, id: &str, p: &Value) -> Result<(), String> {
    let Some((base, key)) = split(id) else { return Ok(()) };
    let (Some(mut series), Ok(before)) = (st.event(base)?, serde_json::from_value::<Event>(p["before"].clone())) else { return Ok(()) };
    let input: EventInput = serde_json::from_value(p.clone()).map_err(|e| e.to_string())?;
    let new = patched(&series.overrides[key], &before, &input, key);
    set(&mut series, key, new);
    st.upsert_events(&[series])
}

fn set(series: &mut Event, key: &str, value: Value) {
    if !series.overrides.is_object() {
        series.overrides = json!({});
    }
    series.overrides[key] = value;
}

/// Sembunyikan satu kejadian di cache.
pub fn hide(st: &mut Store, id: &str) -> Result<(), String> {
    let Some((base, key)) = split(id) else { return Ok(()) };
    let Some(mut series) = st.event(base)?.filter(|s| !is_excluded(s, key)) else { return Ok(()) };
    set(&mut series, key, json!({ "excluded": true }));
    series.excluded.push(key.to_string());
    st.upsert_events(&[series])
}

/// Seri yang berakhir dan tidak punya kejadian lagi.
fn is_empty(e: &Event) -> bool {
    let ends = !e.rules_partial && !e.rules.is_empty() && e.rules.iter().all(|r| r.count.is_some() || r.until.is_some());
    let far = |y: i32| chrono::NaiveDate::from_ymd_opt(y, 1, 1).map(|d| d.and_time(chrono::NaiveTime::MIN).and_utc());
    match (far(1900), far(2300)) {
        (Some(a), Some(b)) if ends => expand(e, a, b).is_empty(),
        _ => false,
    }
}

enum Change<'a> {
    Edit(&'a Event, &'a EventInput),
    Remove,
}

/// Tulis satu kejadian ke seri di server. Seri dibaca ulang tiap percobaan dan hanya ditulis bila belum
/// berubah sejak dibaca, supaya perubahan dari perangkat lain tidak tertimpa.
async fn write(s: &Session, store: &Db, account: &str, id: &str, change: Change<'_>, tell: bool) -> Result<(), Error> {
    let (base, key) = split(id).ok_or_else(|| Error::Rejected(GONE.into()))?;
    for _ in 0..4 {
        let r = s.call("CalendarEvent/get", json!({ "accountId": account, "ids": [base] })).await?;
        let raw = r["list"].get(0).cloned().ok_or_else(|| Error::Rejected(GONE.into()))?;
        let mut series = crate::calendar::parse_event(&raw);
        let gone = view(&series, key).is_none();
        match &change {
            Change::Remove if gone => {
                return db_put(store, series);
            }
            Change::Edit(..) if gone => return Err(Error::Rejected(GONE.into())),
            Change::Edit(before, input) => {
                let new = patched(&series.overrides[key], before, input, key);
                set(&mut series, key, new);
            }
            Change::Remove if from_rule(&series, key) => set(&mut series, key, json!({ "excluded": true })),
            Change::Remove => {
                if let Some(m) = series.overrides.as_object_mut() {
                    m.remove(key);
                }
            }
        }
        let mut args = json!({ "accountId": account, "ifInState": r["state"], "sendSchedulingMessages": tell });
        let last = matches!(change, Change::Remove) && is_empty(&series);
        if last {
            args["destroy"] = json!([base]);
        } else {
            args["update"] = json!({ base: { "recurrenceOverrides": series.overrides } });
        }
        let done = match s.call("CalendarEvent/set", args).await {
            Err(Error::Rejected(m)) if m.starts_with("stateMismatch") => continue,
            other => other?,
        };
        let failed = if last { "notDestroyed" } else { "notUpdated" };
        if done[failed].as_object().is_some_and(|m| !m.is_empty()) {
            return Err(Error::Rejected(server_error(&done[failed], base)));
        }
        if last {
            return crate::calendar::db(store).delete_events(&[base.to_string()]).map_err(Error::Rejected);
        }
        let r = s.call("CalendarEvent/get", json!({ "accountId": account, "ids": [base] })).await?;
        let now = r["list"].get(0).ok_or_else(|| Error::Rejected(GONE.into()))?;
        return db_put(store, crate::calendar::parse_event(now));
    }
    Err(Error::Offline("Acara ini sedang diubah di tempat lain".into()))
}

fn db_put(store: &Db, e: Event) -> Result<(), Error> {
    crate::calendar::db(store).upsert_events(&[e]).map_err(Error::Rejected)
}

/// Simpan perubahan satu kejadian yang menunggu di antrean.
pub async fn save(s: &Session, store: &Db, account: &str, p: &Value) -> Result<(), Error> {
    let input: EventInput = serde_json::from_value(p.clone()).map_err(|e| Error::Rejected(e.to_string()))?;
    crate::calendar::validate(&input).map_err(Error::Rejected)?;
    let before: Event = serde_json::from_value(p["before"].clone()).map_err(|_| Error::Rejected(GONE.into()))?;
    let moved = input.time_changed || input.location_changed || input.time_zone_changed;
    let tell = moved && people_to_tell(&before, &input.organizer_email);
    write(s, store, account, input.id.as_deref().unwrap_or_default(), Change::Edit(&before, &input), tell).await
}

pub async fn delete(s: &Session, store: &Db, account: &str, id: &str, tell: bool) -> Result<(), Error> {
    write(s, store, account, id, Change::Remove, tell).await
}

#[cfg(test)]
#[path = "occurrence_tests.rs"]
mod tests;
