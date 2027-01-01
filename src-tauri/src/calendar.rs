//! Kalender dan acara (JSCalendar) dari server, disimpan di cache lokal.

use crate::jmap::{Error, Session, CALENDARS};
use crate::recurrence::{parse_duration, parse_local, read_duration};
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
pub(crate) const MAX_DESCRIPTION: usize = 10_000;
const MAX_LOCATION: usize = 200;
const REPEATS: [&str; 5] = ["none", "daily", "weekly", "monthly", "yearly"];

pub(crate) fn db(store: &Db) -> std::sync::MutexGuard<'_, Store> {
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
    /// Kemunculan ke-n dari hari di by_day dalam bulan (1..4, -1 = terakhir). Hanya bulanan dan tahunan.
    #[serde(default)]
    pub nth: Option<i32>,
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
    /// Aturan di server memuat bagian yang tidak disimpan di `rules`; jangan ditulis ulang dari sini.
    #[serde(default)]
    pub rules_partial: bool,
    /// Apakah `description` benar-benar diambil dari server. None: cache dari versi lama, tidak diketahui.
    #[serde(default)]
    pub description_loaded: Option<bool>,
    /// Versi item di Exchange, supaya deskripsi yang tidak berubah tidak diambil ulang.
    #[serde(default)]
    pub change_key: String,
    /// Peserta sudah diambil dari Exchange. None: bukan Exchange, atau cache dari versi lama.
    #[serde(default)]
    pub attendees_loaded: Option<bool>,
    /// Satu kejadian dari seri (Exchange memecah seri per kejadian), tanpa aturan sendiri.
    #[serde(default)]
    pub series_part: bool,
    #[serde(default)]
    pub excluded: Vec<String>,
    #[serde(default)]
    pub overrides: Value,
    #[serde(default)]
    pub participants: Vec<Participant>,
    #[serde(default)]
    pub organizer_email: String,
    #[serde(default)]
    pub alerts: Vec<Alert>,
    /// SEQUENCE dari berkas CalDAV, untuk mengenali undangan yang sudah usang.
    #[serde(default)]
    pub sequence: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Participant {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub email: String,
    /// "owner", "attendee", atau "optional" (Exchange).
    pub role: String,
    /// needs-action, accepted, tentative, declined.
    pub status: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Alert {
    pub id: String,
    /// Detik relatif terhadap MULAI acara (negatif = sebelum mulai).
    #[serde(default)]
    pub offset_seconds: i64,
    /// Waktu UTC mutlak bila pemicunya `AbsoluteTrigger`.
    #[serde(default)]
    pub absolute: Option<String>,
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
    /// Jadwal asli kejadian ini di dalam seri; tetap sama walau kejadiannya dipindah.
    pub local_start: String,
    /// Tempat khusus kejadian ini. None: sama dengan serinya.
    #[serde(default)]
    pub location: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Attendee {
    pub email: String,
    #[serde(default)]
    pub optional: bool,
}

/// Nasib pengulangan saat acara lama disimpan.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum RecurrenceChange {
    /// Tidak disentuh: aturan di server tetap apa adanya.
    Keep,
    /// `rules` dikirim, tetapi pengecualian dan perubahan per kejadian tetap.
    Adjust,
    /// Aturan baru; pengecualian dan perubahan per kejadian yang lama dibuang.
    Replace,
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
    /// Alamat peserta selain diri sendiri.
    #[serde(default)]
    pub attendees: Vec<String>,
    /// Alamat akun sendiri, dipakai sebagai pemilik bila ada peserta. Diisi oleh perintah, bukan layar.
    #[serde(default)]
    pub organizer_email: String,
    #[serde(default)]
    pub alert_minutes: Option<u32>,
    /// Hanya untuk acara lama. Some(false): pengingat di server tidak disentuh. None: antrean dari versi lama.
    #[serde(default)]
    pub alert_changed: Option<bool>,
    /// Hanya untuk acara lama: peserta saat form dibuka, untuk tahu siapa yang ditambah atau dibuang.
    #[serde(default)]
    pub attendees_before: Option<Vec<Attendee>>,
    /// Aturan lengkap (dari impor). Bila ada, menggantikan `repeat` dan `repeat_count`.
    #[serde(default)]
    pub rules: Option<Vec<Rule>>,
    /// Kejadian yang dikecualikan, waktu lokal awal kejadian "YYYY-MM-DDTHH:MM:SS".
    #[serde(default)]
    pub excluded: Vec<String>,
    /// Hanya untuk acara lama. Kosong pada acara baru dan antrean dari versi sebelumnya.
    #[serde(default)]
    pub recurrence: Option<RecurrenceChange>,
    /// Pengganti `recurrenceOverrides` bila kuncinya bergeser karena jam mulai berubah (Keep dan Adjust).
    #[serde(default)]
    pub overrides: Option<Value>,
    /// Hanya untuk acara lama: pengguna mengubah deskripsi atau zona waktu di form.
    #[serde(default)]
    pub description_changed: bool,
    #[serde(default)]
    pub time_zone_changed: bool,
    #[serde(default)]
    pub location_changed: bool,
    /// Hanya Exchange: ubah induk serinya (judul, tempat, deskripsi, pengingat), bukan kejadian yang dibuka.
    #[serde(default)]
    pub whole_series: bool,
    #[serde(default)]
    pub title_changed: bool,
    /// None: acara baru atau antrean v0.1.3, yang menulis `title_changed` salah walau judulnya diganti.
    #[serde(default)]
    pub calendar_changed: Option<bool>,
    /// Kabari peserta seri. Diisi oleh perintah, bukan layar.
    #[serde(default)]
    pub tell_people: bool,
    /// Hanya untuk acara lama: jam, tanggal, zona, atau pengulangan diubah di form.
    #[serde(default)]
    pub time_changed: bool,
    /// Form dibuka dengan deskripsi yang sudah diambil dari server.
    #[serde(default)]
    pub description_loaded: bool,
}

const MAX_ATTENDEES: usize = 50;
pub const ALERT_MINUTES: [u32; 7] = [0, 5, 10, 15, 30, 60, 1440];

/// Buang awalan `mailto:` dari alamat kalender.
pub fn strip_mailto(s: &str) -> String {
    let t = s.trim();
    match t.get(..7) {
        Some(p) if p.eq_ignore_ascii_case("mailto:") => t[7..].to_string(),
        _ => t.to_string(),
    }
}

pub fn participant_email(p: &Value) -> String {
    p["email"].as_str().map(|e| e.trim().to_string()).filter(|e| !e.is_empty())
        .or_else(|| p["calendarAddress"].as_str().map(strip_mailto))
        .or_else(|| p["sendTo"]["imip"].as_str().map(strip_mailto))
        .unwrap_or_default()
}

pub fn parse_participants(v: &Value) -> Vec<Participant> {
    let mut out: Vec<Participant> = v["participants"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, p)| Participant {
            id: id.clone(),
            name: p["name"].as_str().unwrap_or_default().to_string(),
            email: participant_email(p),
            role: if p["roles"]["owner"].as_bool() == Some(true) { "owner".into() } else { "attendee".into() },
            status: p["participationStatus"].as_str().unwrap_or("needs-action").to_string(),
        })
        .collect();
    out.sort_by(|a, b| b.role.cmp(&a.role).then(a.email.cmp(&b.email)));
    out
}

fn organizer_of(v: &Value, participants: &[Participant]) -> String {
    v["organizerCalendarAddress"]
        .as_str()
        .map(strip_mailto)
        .or_else(|| v["replyTo"]["imip"].as_str().map(strip_mailto))
        .or_else(|| participants.iter().find(|p| p.role == "owner").map(|p| p.email.clone()))
        .unwrap_or_default()
}

pub fn parse_alerts(v: &Value, duration: &str) -> Vec<Alert> {
    let length = read_duration(duration).map(|d| d.num_seconds()).unwrap_or(0);
    let mut out: Vec<Alert> = Vec::new();
    for (id, a) in v["alerts"].as_object().into_iter().flatten() {
        let t = &a["trigger"];
        match t["@type"].as_str().unwrap_or("OffsetTrigger") {
            "AbsoluteTrigger" => {
                if let Some(when) = t["when"].as_str() {
                    out.push(Alert { id: id.clone(), offset_seconds: 0, absolute: Some(when.to_string()) });
                }
            }
            _ => {
                let Some(offset) = t["offset"].as_str().and_then(signed_duration) else { continue };
                let from_end = t["relativeTo"].as_str() == Some("end");
                let secs = if from_end { offset + length } else { offset };
                out.push(Alert { id: id.clone(), offset_seconds: secs, absolute: None });
            }
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Durasi ISO 8601 bertanda, misalnya `-PT15M`.
fn signed_duration(s: &str) -> Option<i64> {
    let t = s.trim();
    let (neg, rest) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let secs = read_duration(rest)?.num_seconds();
    Some(if neg { -secs } else { secs })
}

fn simple_email_ok(e: &str) -> bool {
    let mut parts = e.split('@');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(l), Some(d), None) => !l.is_empty() && d.contains('.') && !d.starts_with('.') && !d.ends_with('.') && !e.chars().any(|c| c.is_whitespace() || c == ',' || c == '<' || c == '>'),
        _ => false,
    }
}

/// Alamat peserta yang sudah dirapikan (huruf kecil untuk perbandingan, tanpa yang kosong).
fn clean_attendees(list: &[String]) -> Vec<String> {
    list.iter().map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect()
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

/// Kejadian yang dikecualikan menurut `recurrenceOverrides`.
fn excluded_of(overrides: &Value) -> Vec<String> {
    overrides
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, val)| val["excluded"].as_bool() == Some(true))
        .map(|(k, _)| k.clone())
        .collect()
}

/// Apakah aturan memuat bagian yang tidak tertampung di `Rule`.
fn is_partial(r: &Value, start: &str) -> bool {
    use chrono::Datelike;
    let date = parse_local(start);
    // Satu nilai yang sama dengan tanggal mulai tidak menambah arti apa pun.
    let same = |x: &Value, want: Option<u32>| match x.as_array().map(Vec::as_slice) {
        Some([one]) => want.is_some() && one.as_i64().or_else(|| one.as_str()?.parse().ok()) == want.map(i64::from),
        _ => false,
    };
    let days = r["byDay"].as_array().map(Vec::as_slice).unwrap_or_default();
    let nth = |d: &Value| d["nthOfPeriod"].as_i64();
    let set = r["bySetPosition"].as_array().map(Vec::len).unwrap_or(0);
    let mixed = set > 1 || (days.iter().any(|d| nth(d).is_some()) && (days.len() > 1 || set > 0)) || (set > 0 && days.is_empty());
    mixed
        // Tahunan tanpa bulan: hari ke-n dihitung dalam setahun. Tanpa ke-n: semua hari itu.
        || (r["frequency"] == "yearly" && !days.is_empty() && (r["byMonth"].is_null() || (set == 0 && days.iter().all(|d| nth(d).is_none()))))
        || r.as_object().into_iter().flatten().any(|(k, x)| match k.as_str() {
            "byMonthDay" => !same(x, date.map(|d| d.day())) || !days.is_empty(),
            "byMonth" => r["frequency"] != "yearly" || !same(x, date.map(|d| d.month())),
            // Minggu yang tidak mulai hari Senin mengubah kelompok harinya bila selang-seling.
            "firstDayOfWeek" => x != "mo" && r["interval"].as_u64().unwrap_or(1) > 1 && days.len() > 1,
            "byYearDay" | "byWeekNo" | "byHour" | "byMinute" | "bySecond" => x.as_array().is_none_or(|a| !a.is_empty()),
            "skip" => x != "omit",
            "rscale" => !x.as_str().is_some_and(|c| c.eq_ignore_ascii_case("gregorian")),
            _ => false,
        })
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
            nth: r["bySetPosition"][0].as_i64().or_else(|| r["byDay"][0]["nthOfPeriod"].as_i64()).map(|n| n as i32),
        })
        .collect();
    let overrides = v["recurrenceOverrides"].clone();
    let excluded = excluded_of(&overrides);
    let start = v["start"].as_str().unwrap_or_default();
    let rules_partial = v["recurrenceRules"].as_array().into_iter().flatten().any(|r| is_partial(r, start))
        || v["excludedRecurrenceRules"].as_array().is_some_and(|a| !a.is_empty());
    let location = v["locations"]
        .as_object()
        .and_then(|m| m.values().next())
        .and_then(|l| l["name"].as_str())
        .or_else(|| v["location"].as_str())
        .unwrap_or_default()
        .to_string();
    let participants = parse_participants(v);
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
        rules_partial,
        description_loaded: Some(true),
        attendees_loaded: None,
        change_key: String::new(),
        series_part: false,
        excluded,
        overrides,
        organizer_email: organizer_of(v, &participants),
        alerts: parse_alerts(v, v["duration"].as_str().unwrap_or("PT1H")),
        participants,
        sequence: 0,
    }
}

/// Tambahkan detik kalau layar hanya mengirim sampai menit.
pub(crate) fn normalize_start(start: &str) -> String {
    let trimmed = start.trim();
    if trimmed.len() == 16 {
        format!("{trimmed}:00")
    } else {
        trimmed.to_string()
    }
}

fn rules_json(input: &EventInput) -> Value {
    if let Some(rules) = &input.rules {
        return Value::Array(rules.iter().map(|r| rule_json(r, &input.start)).collect());
    }
    if input.repeat == "none" || !REPEATS.contains(&input.repeat.as_str()) {
        return json!([]);
    }
    let mut rule = json!({ "@type": "RecurrenceRule", "frequency": input.repeat });
    if let Some(count) = input.repeat_count {
        rule["count"] = json!(count);
    }
    json!([rule])
}

fn rule_json(r: &Rule, start: &str) -> Value {
    let mut v = json!({ "@type": "RecurrenceRule", "frequency": r.frequency, "interval": r.interval.max(1) });
    if let Some(c) = r.count {
        v["count"] = json!(c);
    }
    if let Some(u) = &r.until {
        v["until"] = json!(u);
    }
    if !r.by_day.is_empty() {
        v["byDay"] = Value::Array(
            r.by_day
                .iter()
                .map(|d| {
                    let mut day = json!({ "@type": "NDay", "day": d });
                    if let (Some(n), true) = (r.nth, r.by_day.len() == 1) {
                        day["nthOfPeriod"] = json!(n);
                    }
                    day
                })
                .collect(),
        );
        if let (Some(n), true) = (r.nth, r.by_day.len() > 1) {
            v["bySetPosition"] = json!([n]);
        }
        // Tanpa bulan, "Kamis keempat" tahunan berarti dalam setahun (RFC 8984 4.3.3).
        if let (Some(at), Some(_), "yearly") = (parse_local(&normalize_start(start)), r.nth, r.frequency.as_str()) {
            v["byMonth"] = json!([chrono::Datelike::month(&at).to_string()]);
        }
    }
    v
}

fn base_fields(input: &EventInput) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("calendarIds".into(), json!({ input.calendar_id.trim(): true }));
    obj.insert("title".into(), json!(input.title.trim()));
    obj.insert("start".into(), json!(normalize_start(&input.start)));
    obj.insert("duration".into(), json!(input.duration.trim().to_uppercase()));
    obj.insert("showWithoutTime".into(), json!(input.all_day));
    obj.insert("recurrenceRules".into(), rules_json(input));
    if !input.excluded.is_empty() {
        let o: serde_json::Map<String, Value> = input.excluded.iter().map(|k| (k.clone(), json!({ "excluded": true }))).collect();
        obj.insert("recurrenceOverrides".into(), Value::Object(o));
    }
    if let Some(zone) = input.time_zone.as_deref().map(str::trim).filter(|z| !z.is_empty()) {
        obj.insert("timeZone".into(), json!(zone));
    }
    let description = input.description.trim();
    if !description.is_empty() {
        obj.insert("description".into(), json!(description));
    }
    let location = input.location.trim();
    if !location.is_empty() {
        obj.insert("locations".into(), merge_location(location));
    }
    let attendees = clean_attendees(&input.attendees);
    if !attendees.is_empty() && !input.organizer_email.trim().is_empty() {
        let me = input.organizer_email.trim();
        let mut people = serde_json::Map::new();
        people.insert("p1".into(), person(me, true));
        for (i, who) in attendees.iter().enumerate() {
            people.insert(format!("p{}", i + 2), person(who, false));
        }
        obj.insert("participants".into(), Value::Object(people));
        obj.insert("organizerCalendarAddress".into(), json!(format!("mailto:{me}")));
    }
    // Tanpa peserta di isian, patch tidak menyentuh peserta yang sudah ada (misalnya undangan dari orang lain).
    obj.insert("alerts".into(), alerts_json(input.alert_minutes));
    Value::Object(obj)
}

/// Pengingat untuk server. Null: tanpa pengingat.
pub(crate) fn alerts_json(minutes: Option<u32>) -> Value {
    match minutes {
        Some(m) => json!({ "a1": {
            "@type": "Alert", "action": "display",
            "trigger": { "@type": "OffsetTrigger", "relativeTo": "start", "offset": if m == 0 { "PT0S".to_string() } else { format!("-PT{m}M") } }
        }}),
        None => Value::Null,
    }
}

/// Tempat untuk server. Null: tanpa tempat.
pub(crate) fn merge_location(place: &str) -> Value {
    match place.trim() {
        "" => Value::Null,
        name => json!({ "l1": { "name": name } }),
    }
}

/// Rapat buatan sendiri yang punya peserta lain: mereka perlu tahu bila jam atau tempatnya berubah.
pub(crate) fn people_to_tell(e: &Event, me: &str) -> bool {
    let me = me.trim();
    !me.is_empty() && e.organizer_email.eq_ignore_ascii_case(me) && e.participants.iter().any(|p| !p.email.is_empty() && !p.email.eq_ignore_ascii_case(me))
}

/// Objek `Event` baru untuk `CalendarEvent/set create`.
pub fn build_create(input: &EventInput, uid: &str) -> Value {
    let mut obj = base_fields(input);
    if let Some(m) = obj.as_object_mut() {
        m.retain(|_, v| !v.is_null());
    }
    obj["@type"] = json!("Event");
    obj["uid"] = json!(uid);
    obj
}

/// Acara sementara untuk cache sebelum server menjawab (antrean offline).
/// Pada acara lama, uid dan peserta yang tidak diubah dipertahankan.
pub fn local_event(input: &EventInput, id: &str, existing: Option<&Event>) -> Event {
    let mut v = build_create(input, existing.map(|e| e.uid.as_str()).unwrap_or(""));
    v["id"] = json!(id);
    let mut e = parse_event(&v);
    if let Some(old) = existing {
        if !attendees_changed(input) {
            e.participants = old.participants.clone();
            e.organizer_email = old.organizer_email.clone();
        }
        for p in &mut e.participants {
            if input.attendees_before.iter().flatten().any(|b| b.optional && b.email.trim().eq_ignore_ascii_case(&p.email)) {
                p.role = "optional".into();
            }
        }
        if input.alert_changed == Some(false) {
            e.alerts = old.alerts.clone();
        }
        e.attendees_loaded = old.attendees_loaded;
        e.series_part = old.series_part;
        e.description_loaded = old.description_loaded;
        if matches!(input.recurrence, Some(RecurrenceChange::Keep | RecurrenceChange::Adjust)) {
            if input.recurrence == Some(RecurrenceChange::Keep) {
                e.rules = old.rules.clone();
                e.rules_partial = old.rules_partial;
            }
            e.overrides = input.overrides.clone().unwrap_or_else(|| old.overrides.clone());
            e.excluded = if e.overrides.is_object() { excluded_of(&e.overrides) } else { input.excluded.clone() };
        }
    }
    e
}

/// Apakah daftar peserta di form berbeda dari saat form dibuka. Tanpa catatan itu (antrean versi lama),
/// daftar kosong berarti tidak diubah.
pub fn attendees_changed(input: &EventInput) -> bool {
    let set = |l: Vec<String>| l.into_iter().map(|a| a.to_lowercase()).collect::<std::collections::BTreeSet<_>>();
    let now = set(clean_attendees(&input.attendees));
    match &input.attendees_before {
        Some(b) => now != set(b.iter().map(|a| a.email.trim().to_string()).collect()),
        None => !now.is_empty(),
    }
}

/// Siapa yang diberi tahu server saat acara disimpan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Notify {
    None,
    /// Hanya peserta yang ditambah atau dibuang.
    Changed,
    All,
}

/// Peserta diberi tahu tentang acara baru, dan saat jam atau tempatnya berubah. Judul, deskripsi, dan
/// pengingat tidak mengubah kapan dan di mana mereka harus hadir, jadi tidak mengirim apa pun.
/// Acara milik orang lain datang tanpa peserta di isian, jadi tidak pernah mengirim.
pub fn notify(input: &EventInput) -> Notify {
    let new = input.id.as_deref().is_none_or(|i| i.trim().is_empty() || i.starts_with("local-"));
    let people = !clean_attendees(&input.attendees).is_empty();
    if people && (new || input.time_changed || input.location_changed || input.time_zone_changed) {
        Notify::All
    } else if !new && attendees_changed(input) {
        Notify::Changed
    } else {
        Notify::None
    }
}

fn person(email: &str, owner: bool) -> Value {
    let roles = if owner { json!({ "owner": true, "attendee": true }) } else { json!({ "attendee": true }) };
    json!({
        "@type": "Participant", "email": email, "calendarAddress": format!("mailto:{email}"), "roles": roles,
        "participationStatus": if owner { "accepted" } else { "needs-action" }, "expectReply": !owner
    })
}

/// Peserta untuk ditulis saat server harus memberi tahu mereka. Yang tetap diundang mempertahankan jawabannya.
/// Acara dari Lettra beta.11 ke bawah memakai `sendTo`, yang tidak dianggap undangan oleh server: dilengkapi di sini.
fn merge_people(old: &Value, input: &EventInput) -> Value {
    let me = input.organizer_email.trim();
    let now = clean_attendees(&input.attendees);
    let mut out = serde_json::Map::new();
    let mut seen: Vec<String> = Vec::new();
    for (key, p) in old.as_object().into_iter().flatten() {
        let email = participant_email(p);
        if !email.eq_ignore_ascii_case(me) && !now.iter().any(|a| a.eq_ignore_ascii_case(&email)) {
            continue;
        }
        let mut p = p.clone();
        if let Some(m) = p.as_object_mut() {
            m.remove("sendTo");
            m.entry("calendarAddress").or_insert_with(|| json!(format!("mailto:{email}")));
        }
        seen.push(email.to_lowercase());
        out.insert(key.clone(), p);
    }
    let mut n = 0;
    for (email, owner) in std::iter::once((me, true)).chain(now.iter().map(|a| (a.as_str(), false))) {
        if seen.contains(&email.to_lowercase()) {
            continue;
        }
        let key = loop {
            n += 1;
            let k = format!("p{n}");
            if !out.contains_key(&k) {
                break k;
            }
        };
        out.insert(key, person(email, owner));
        seen.push(email.to_lowercase());
    }
    Value::Object(out)
}

/// Jam, tanggal, dan zona acara lama tidak disentuh di form. Antrean versi lama tidak punya penandanya.
pub(crate) fn same_when(input: &EventInput) -> bool {
    input.alert_changed.is_some() && !input.time_changed && !input.time_zone_changed
}

pub(crate) fn same_title(input: &EventInput) -> bool {
    input.calendar_changed.is_some() && !input.title_changed
}

/// Isian acara baru sebagai perubahan atas acara yang sudah ada: hanya yang berbeda yang ditandai.
pub fn as_edit(input: &EventInput, now: &Event) -> EventInput {
    let want = local_event(input, &now.id, None);
    let at = |e: &Event| (e.start.clone(), read_duration(&e.duration), e.all_day);
    let keys = |e: &Event| e.excluded.iter().cloned().collect::<std::collections::BTreeSet<_>>();
    let alerts = |e: &Event| e.alerts.iter().map(|a| (a.offset_seconds, a.absolute.clone())).collect::<Vec<_>>();
    let same_rules = want.rules == now.rules && keys(&want) == keys(now);
    let people = now.participants.iter().filter(|p| p.role != "owner" && !p.email.eq_ignore_ascii_case(&now.organizer_email));
    EventInput {
        id: Some(now.id.clone()),
        title_changed: want.title != now.title,
        calendar_changed: Some(want.calendar_id != now.calendar_id),
        description_changed: want.description != now.description,
        description_loaded: true,
        location_changed: want.location != now.location,
        time_changed: at(&want) != at(now) || !same_rules,
        time_zone_changed: want.time_zone != now.time_zone,
        alert_changed: Some(alerts(&want) != alerts(now)),
        attendees_before: Some(people.map(|p| Attendee { email: p.email.clone(), optional: p.role == "optional" }).collect()),
        recurrence: Some(if same_rules { RecurrenceChange::Keep } else { RecurrenceChange::Replace }),
        overrides: None,
        ..input.clone()
    }
}

/// Patch untuk `CalendarEvent/set update`. Tanpa `uid` dan tanpa identitas.
pub fn build_patch(input: &EventInput) -> Value {
    let mut patch = base_fields(input);
    // Isian kosong tidak ikut di base_fields; yang sengaja dikosongkan harus dihapus di server.
    if let Some(m) = patch.as_object_mut() {
        if input.description_changed && input.description.trim().is_empty() {
            m.insert("description".into(), json!(""));
        }
        if input.location_changed && input.location.trim().is_empty() {
            m.insert("locations".into(), Value::Null);
        }
        // Tempat yang tidak diubah bisa punya koordinat, tautan, atau tempat lain yang tidak dikenal Lettra.
        // Antrean versi lama tidak punya penanda apa pun, jadi tempatnya tetap dikirim.
        if !input.location_changed && input.alert_changed.is_some() {
            m.remove("locations");
        }
        if input.alert_changed == Some(false) {
            m.remove("alerts");
        }
        // Yang tidak diubah di form tidak ikut dikirim: perangkat lain mungkin sudah mengubahnya.
        if same_title(input) {
            m.remove("title");
        }
        if input.calendar_changed == Some(false) {
            m.remove("calendarIds");
        }
        if input.alert_changed.is_some() {
            if !input.description_changed {
                m.remove("description");
            }
            if same_when(input) {
                for k in ["start", "duration", "showWithoutTime"] {
                    m.remove(k);
                }
            }
            if !input.time_zone_changed {
                m.remove("timeZone");
            }
        }
        // Menulis ulang peserta yang sama akan mengembalikan jawaban mereka ke "belum dijawab".
        if input.attendees_before.is_some() {
            if !attendees_changed(input) {
                m.remove("participants");
                m.remove("organizerCalendarAddress");
            } else if clean_attendees(&input.attendees).is_empty() {
                m.insert("participants".into(), Value::Null);
                m.insert("organizerCalendarAddress".into(), Value::Null);
                m.insert("replyTo".into(), Value::Null);
            }
        }
    }
    let (Some(change), Some(m)) = (input.recurrence, patch.as_object_mut()) else { return patch };
    match change {
        RecurrenceChange::Replace => {
            // null menghapus pengecualian lama yang tidak cocok lagi dengan aturan baru.
            m.entry("recurrenceOverrides").or_insert(Value::Null);
        }
        RecurrenceChange::Keep | RecurrenceChange::Adjust => {
            if change == RecurrenceChange::Keep {
                m.remove("recurrenceRules");
            }
            m.remove("recurrenceOverrides");
            if let Some(o) = &input.overrides {
                m.insert("recurrenceOverrides".into(), o.clone());
            }
        }
    }
    patch
}

/// Periksa isian sebelum dikirim ke server.
pub fn validate(input: &EventInput) -> Result<(), String> {
    let title = input.title.trim();
    if title.is_empty() {
        return Err("Judul acara harus diisi".into());
    }
    // Isian panjang dari aplikasi lain tidak menghalangi perubahan isian lain.
    let old = input.id.as_deref().is_some_and(|i| !i.trim().is_empty());
    if !(old && same_title(input)) && title.chars().count() > MAX_TITLE {
        return Err(format!("Judul paling banyak {MAX_TITLE} karakter"));
    }
    let same_description = old && input.description_loaded && !input.description_changed;
    if !same_description && input.description.trim().chars().count() > MAX_DESCRIPTION {
        return Err(format!("Deskripsi paling banyak {MAX_DESCRIPTION} karakter"));
    }
    let same_location = old && input.alert_changed.is_some() && !input.location_changed;
    if !same_location && input.location.trim().chars().count() > MAX_LOCATION {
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
    if let Some(m) = input.alert_minutes {
        if !ALERT_MINUTES.contains(&m) {
            return Err("Pilihan pengingat tidak dikenal".into());
        }
    }
    let attendees = clean_attendees(&input.attendees);
    let same_people = old && input.attendees_before.is_some() && !attendees_changed(input);
    if !same_people && attendees.len() > MAX_ATTENDEES {
        return Err(format!("Peserta paling banyak {MAX_ATTENDEES} orang"));
    }
    let me = input.organizer_email.trim().to_lowercase();
    let mut seen = std::collections::HashSet::new();
    for a in &attendees {
        if !simple_email_ok(a) {
            return Err(format!("Alamat peserta tidak valid: {a}"));
        }
        let low = a.to_lowercase();
        if !me.is_empty() && low == me {
            return Err("Alamat Anda sendiri tidak perlu ditambahkan sebagai peserta".into());
        }
        if !seen.insert(low) {
            return Err(format!("Peserta ganda: {a}"));
        }
    }
    Ok(())
}

fn string_list(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

pub(crate) fn server_error(v: &Value, key: &str) -> String {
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
#[cfg(test)]
pub async fn save(s: &Session, store: &Db, account: &str, input: &EventInput) -> Result<Event, Error> {
    let uid = format!("{}@lettra", crate::auth::pkce::random_token());
    save_as(s, store, account, input, &uid).await
}

/// `uid`: selalu sama untuk acara baru yang sama. Bila jawaban percobaan sebelumnya hilang, acaranya ditemukan lagi,
/// bukan dibuat dan diundang dua kali.
pub async fn save_as(s: &Session, store: &Db, account: &str, input: &EventInput, uid: &str) -> Result<Event, Error> {
    validate(input).map_err(Error::Rejected)?;
    let new = input.id.as_deref().is_none_or(|i| i.trim().is_empty());
    let made = if new { crate::jmap::id_by_uid(s, "CalendarEvent", account, uid).await? } else { None };
    let made = match made {
        Some(id) => fetch(s, account, &[id]).await?.pop().map(|now| as_edit(input, &now)),
        None => None,
    };
    let input = made.as_ref().unwrap_or(input);
    let id = match input.id.as_deref().map(str::trim).filter(|i| !i.is_empty()) {
        Some(id) => {
            let mut patch = build_patch(input);
            let tell = notify(input) != Notify::None;
            if tell && !clean_attendees(&input.attendees).is_empty() && !input.organizer_email.trim().is_empty() {
                let r = s.call("CalendarEvent/get", json!({ "accountId": account, "ids": [id], "properties": ["participants", "replyTo"] })).await?;
                let old = &r["list"][0];
                patch["participants"] = merge_people(&old["participants"], input);
                patch["organizerCalendarAddress"] = json!(format!("mailto:{}", input.organizer_email.trim()));
                if !old["replyTo"].is_null() {
                    patch["replyTo"] = Value::Null;
                }
            }
            let r = if patch == json!({}) { Value::Null } else {
                s.call("CalendarEvent/set", json!({ "accountId": account, "update": { id: patch }, "sendSchedulingMessages": tell })).await?
            };
            if !r["notUpdated"].as_object().map(|m| m.is_empty()).unwrap_or(true) {
                return Err(Error::Rejected(server_error(&r["notUpdated"], id)));
            }
            id.to_string()
        }
        None => {
            let event = build_create(input, uid);
            let r = s
                .call("CalendarEvent/set", json!({ "accountId": account, "create": { "e": event }, "sendSchedulingMessages": notify(input) != Notify::None }))
                .await?;
            crate::jmap::created_id(&r, "e").ok_or_else(|| Error::Rejected(server_error(&r["notCreated"], "e")))?
        }
    };
    let mut list = fetch(s, account, &[id]).await?;
    let event = list.pop().ok_or_else(|| Error::Rejected("Acara tidak ditemukan setelah disimpan".into()))?;
    db(store).upsert_events(&[event.clone()]).map_err(Error::Rejected)?;
    Ok(event)
}

/// Hapus acara di server lalu di cache.
/// `tell`: server mengirim pembatalan ke peserta.
pub async fn delete(s: &Session, store: &Db, account: &str, id: &str, tell: bool) -> Result<(), Error> {
    let r = s.call("CalendarEvent/set", json!({ "accountId": account, "destroy": [id], "sendSchedulingMessages": tell })).await?;
    // Sudah dihapus dari perangkat lain atau pada percobaan sebelumnya.
    if !r["notDestroyed"].as_object().is_none_or(|m| m.values().all(|e| e["type"] == "notFound")) {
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
            ..Default::default()
        }
    }

    #[test]
    fn peserta_lama_dilengkapi_tanpa_kehilangan_jawaban() {
        let old = json!({
            "p1": { "email": "uji@lettra.test", "roles": { "owner": true }, "sendTo": { "imip": "mailto:uji@lettra.test" } },
            "p2": { "email": "Sari@contoh.test", "participationStatus": "accepted", "sendTo": { "imip": "mailto:sari@contoh.test" } },
            "p3": { "calendarAddress": "mailto:tono@contoh.test", "participationStatus": "declined" }
        });
        let i = EventInput { attendees: vec!["sari@contoh.test".into(), "baru@contoh.test".into()], organizer_email: "uji@lettra.test".into(), ..input() };
        let p = merge_people(&old, &i);
        assert_eq!(p.as_object().unwrap().len(), 3, "{p}");
        assert_eq!((p["p2"]["participationStatus"].as_str(), p["p2"]["calendarAddress"].as_str()), (Some("accepted"), Some("mailto:Sari@contoh.test")));
        assert!(p["p2"].get("sendTo").is_none() && p["p1"]["calendarAddress"] == "mailto:uji@lettra.test");
        let baru = p.as_object().unwrap().values().find(|v| v["email"] == "baru@contoh.test").unwrap();
        assert_eq!(baru["participationStatus"], "needs-action");
        assert!(!p.to_string().contains("tono"));
    }

    #[test]
    fn parse_peserta_dari_email_calendaraddress_dan_pemilik() {
        let v = json!({
            "id": "e1", "calendarIds": { "b": true }, "title": "Rapat", "start": "2026-12-03T10:00:00", "duration": "PT1H",
            "organizerCalendarAddress": "mailto:budi@contoh.test",
            "participants": {
                "x1": { "calendarAddress": "mailto:uji@lettra.test", "name": "Uji", "participationStatus": "needs-action", "expectReply": true },
                "x2": { "roles": { "owner": true }, "email": "budi@contoh.test", "name": "Budi", "participationStatus": "accepted" },
                "x3": { "sendTo": { "imip": "MAILTO:sari@contoh.test" }, "participationStatus": "tentative" }
            }
        });
        let e = parse_event(&v);
        assert_eq!(e.organizer_email, "budi@contoh.test");
        assert_eq!(e.participants.len(), 3);
        assert_eq!(e.participants[0].role, "owner");
        assert_eq!(e.participants[0].email, "budi@contoh.test");
        let uji = e.participants.iter().find(|p| p.id == "x1").unwrap();
        assert_eq!(uji.email, "uji@lettra.test");
        assert_eq!(uji.status, "needs-action");
        assert_eq!(e.participants.iter().find(|p| p.id == "x3").unwrap().email, "sari@contoh.test");
    }

    #[test]
    fn parse_pengingat_relatif_mulai_akhir_dan_mutlak() {
        let v = json!({
            "id": "e1", "start": "2026-12-03T10:00:00", "duration": "PT1H",
            "alerts": {
                "a": { "trigger": { "@type": "OffsetTrigger", "offset": "-PT15M" } },
                "b": { "trigger": { "@type": "OffsetTrigger", "relativeTo": "end", "offset": "-PT10M" } },
                "c": { "trigger": { "@type": "AbsoluteTrigger", "when": "2026-12-03T02:00:00Z" } },
                "d": { "trigger": { "offset": "PT0S" } }
            }
        });
        let e = parse_event(&v);
        assert_eq!(e.alerts.len(), 4);
        assert_eq!(e.alerts[0].offset_seconds, -900);
        assert_eq!(e.alerts[1].offset_seconds, 3000, "akhir (60 menit) dikurangi 10 menit");
        assert_eq!(e.alerts[2].absolute.as_deref(), Some("2026-12-03T02:00:00Z"));
        assert_eq!(e.alerts[3].offset_seconds, 0);
    }

    #[test]
    fn build_create_dengan_peserta_dan_pengingat() {
        let mut i = input();
        i.attendees = vec!["budi@contoh.test".into(), " sari@contoh.test ".into()];
        i.organizer_email = "uji@lettra.test".into();
        i.alert_minutes = Some(15);
        let v = build_create(&i, "u1");
        let p = v["participants"].as_object().unwrap();
        assert_eq!(p.len(), 3);
        assert_eq!(v["participants"]["p1"]["roles"]["owner"], true);
        assert_eq!(v["participants"]["p1"]["participationStatus"], "accepted");
        assert_eq!(v["participants"]["p3"]["email"], "sari@contoh.test");
        assert_eq!(v["participants"]["p2"]["calendarAddress"], "mailto:budi@contoh.test");
        assert_eq!(v["participants"]["p2"]["participationStatus"], "needs-action");
        assert_eq!(v["alerts"]["a1"]["trigger"]["offset"], "-PT15M");
        assert_eq!(v["alerts"]["a1"]["action"], "display");
        let polos = build_create(&input(), "u2");
        assert!(polos.get("participants").is_none() && polos.get("alerts").is_none());
        let mut nol = input();
        nol.alert_minutes = Some(0);
        assert_eq!(build_create(&nol, "u3")["alerts"]["a1"]["trigger"]["offset"], "PT0S");
    }

    #[test]
    fn patch_tanpa_peserta_tidak_menyentuh_peserta_dan_menghapus_pengingat() {
        let mut i = input();
        i.id = Some("e1".into());
        let v = build_patch(&i);
        assert!(v.get("participants").is_none());
        assert!(v["alerts"].is_null() && v.get("alerts").is_some());
    }

    #[test]
    fn validasi_peserta_dan_pengingat() {
        let mut i = input();
        i.organizer_email = "uji@lettra.test".into();
        i.attendees = vec!["budi@contoh.test".into()];
        assert!(validate(&i).is_ok());
        i.attendees = vec!["bukan-email".into()];
        assert!(validate(&i).is_err());
        i.attendees = vec!["Uji@Lettra.test".into()];
        assert!(validate(&i).unwrap_err().contains("sendiri"));
        i.attendees = vec!["a@b.test".into(), "A@B.test".into()];
        assert!(validate(&i).unwrap_err().contains("ganda"));
        i.attendees = (0..51).map(|n| format!("o{n}@b.test")).collect();
        assert!(validate(&i).unwrap_err().contains("50"));
        let mut a = input();
        a.alert_minutes = Some(7);
        assert!(validate(&a).is_err());
        a.alert_minutes = Some(1440);
        assert!(validate(&a).is_ok());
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
    fn nth_rule_round_trips_through_jmap_json() {
        let mut input = input();
        input.rules = Some(vec![Rule { frequency: "monthly".into(), interval: 1, count: None, until: None, by_day: vec!["fr".into()], nth: Some(-1) }]);
        input.excluded = vec!["2026-02-27T09:00:00".into()];
        let v = build_create(&input, "");
        assert_eq!(v["recurrenceRules"][0]["byDay"][0], json!({ "@type": "NDay", "day": "fr", "nthOfPeriod": -1 }));
        assert_eq!(v["recurrenceOverrides"]["2026-02-27T09:00:00"]["excluded"], json!(true));
        let e = parse_event(&v);
        assert_eq!(e.rules[0].nth, Some(-1));
        assert_eq!(e.excluded, vec!["2026-02-27T09:00:00"]);
    }

    #[test]
    fn multi_day_nth_uses_by_set_position() {
        let mut input = input();
        let days = ["mo", "tu", "we", "th", "fr"].map(String::from).to_vec();
        input.rules = Some(vec![Rule { frequency: "monthly".into(), interval: 1, count: None, until: None, by_day: days, nth: Some(-1) }]);
        let v = build_create(&input, "");
        assert_eq!(v["recurrenceRules"][0]["bySetPosition"], json!([-1]));
        assert!(v["recurrenceRules"][0]["byDay"][0].get("nthOfPeriod").is_none());
        let e = parse_event(&v);
        assert_eq!(e.rules[0].nth, Some(-1));
        assert_eq!(e.rules[0].by_day.len(), 5);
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

    fn seri() -> Event {
        parse_event(&json!({
            "id": "e1", "uid": "u1", "calendarIds": { "b": true }, "title": "Lama", "start": "2026-01-30T09:00:00", "duration": "PT1H",
            "recurrenceRules": [{ "@type": "RecurrenceRule", "frequency": "monthly", "interval": 1, "byDay": [{ "@type": "NDay", "day": "fr", "nthOfPeriod": -1 }] }],
            "recurrenceOverrides": { "2026-02-27T09:00:00": { "excluded": true }, "2026-03-27T09:00:00": { "title": "Pindah" } }
        }))
    }

    /// Isian seperti yang dikirim form: dari JSON, bukan dari struct.
    #[test]
    fn peserta_dan_pengingat_yang_tidak_diubah_tidak_ditulis() {
        let me = json!({ "organizerEmail": "me@x.test", "attendees": ["a@x.test"], "attendeesBefore": [{ "email": "A@x.test" }], "alertChanged": false });
        let p = build_patch(&ubahan(me));
        assert!(["participants", "organizerCalendarAddress", "alerts"].iter().all(|k| p.get(k).is_none()), "{p}");
        let p = build_patch(&ubahan(json!({ "organizerEmail": "me@x.test", "attendees": [], "attendeesBefore": [{ "email": "a@x.test" }] })));
        assert_eq!(p.get("participants"), Some(&Value::Null));
        // Antrean versi lama: daftar kosong tidak menyentuh peserta.
        assert!(build_patch(&ubahan(json!({ "attendees": [] }))).get("participants").is_none());
    }

    fn ubahan(extra: Value) -> EventInput {
        let mut v = json!({
            "id": "e1", "calendarId": "b", "title": "Baru", "start": "2026-01-30T09:00:00", "duration": "PT1H", "allDay": false,
            "repeat": "monthly", "repeatCount": null, "recurrence": "keep", "excluded": ["2026-02-27T09:00:00"],
            "rules": [{ "frequency": "monthly", "interval": 1, "count": null, "until": null, "byDay": ["fr"], "nth": -1 }]
        });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn pengulangan_yang_tidak_disentuh_tidak_dikirim_dan_tetap_di_cache() {
        let i = ubahan(json!({}));
        assert!(validate(&i).is_ok());
        let p = build_patch(&i);
        assert!(p.get("recurrenceRules").is_none() && p.get("recurrenceOverrides").is_none(), "{p}");
        assert_eq!(p["title"], "Baru");
        let old = seri();
        let e = local_event(&i, "e1", Some(&old));
        assert_eq!((&e.rules, &e.excluded, &e.overrides), (&old.rules, &old.excluded, &old.overrides));
        assert_eq!(e.title, "Baru");
    }

    #[test]
    fn jam_mulai_berubah_mengirim_kunci_yang_digeser() {
        let o = json!({ "2026-02-27T11:00:00": { "excluded": true }, "2026-03-27T11:00:00": { "title": "Pindah" } });
        let i = ubahan(json!({ "start": "2026-01-30T11:00:00", "excluded": ["2026-02-27T11:00:00"], "overrides": o }));
        let p = build_patch(&i);
        assert!(p.get("recurrenceRules").is_none());
        assert_eq!(p["recurrenceOverrides"], o);
        let e = local_event(&i, "e1", Some(&seri()));
        assert_eq!((e.excluded, e.overrides), (vec!["2026-02-27T11:00:00".to_string()], o));
    }

    #[test]
    fn aturan_disesuaikan_mempertahankan_pengecualian() {
        let i = ubahan(json!({ "recurrence": "adjust", "rules": [{ "frequency": "monthly", "interval": 1, "count": 6, "byDay": ["fr"], "nth": -1 }] }));
        let p = build_patch(&i);
        assert_eq!(p["recurrenceRules"][0]["count"], 6);
        assert!(p.get("recurrenceOverrides").is_none());
        let e = local_event(&i, "e1", Some(&seri()));
        assert_eq!((e.rules[0].count, e.rules[0].nth, e.overrides), (Some(6), Some(-1), seri().overrides));
    }

    #[test]
    fn aturan_diganti_atau_dimatikan_membuang_pengecualian() {
        for (repeat, rules) in [("weekly", 1), ("none", 0)] {
            let i = ubahan(json!({ "recurrence": "replace", "repeat": repeat, "rules": null, "excluded": [] }));
            let p = build_patch(&i);
            assert_eq!(p["recurrenceRules"].as_array().unwrap().len(), rules);
            assert!(p.get("recurrenceOverrides").is_some_and(Value::is_null), "{p}");
            let e = local_event(&i, "e1", Some(&seri()));
            assert_eq!((e.rules.len(), e.excluded.len(), e.overrides), (rules, 0, Value::Null));
        }
    }

    #[test]
    fn antrean_lama_tanpa_tanda_berperilaku_seperti_dulu() {
        let mut v = serde_json::to_value(input()).unwrap();
        v.as_object_mut().unwrap().remove("recurrence");
        let i: EventInput = serde_json::from_value(v).unwrap();
        assert_eq!(i.recurrence, None);
        let p = build_patch(&i);
        assert_eq!(p["recurrenceRules"][0]["frequency"], "weekly");
        assert!(p.get("recurrenceOverrides").is_none());
    }

    #[test]
    fn aturan_yang_tidak_tertampung_ditandai() {
        let partial = |rule: Value| parse_event(&json!({ "id": "e", "start": "2026-01-15T09:00:00", "duration": "PT1H", "recurrenceRules": [rule] })).rules_partial;
        assert!(!partial(json!({ "@type": "RecurrenceRule", "frequency": "weekly", "interval": 2, "firstDayOfWeek": "su", "byDay": [{ "day": "mo" }] })));
        assert!(!partial(json!({ "frequency": "monthly", "byMonthDay": [15] })));
        assert!(!partial(json!({ "frequency": "yearly", "byMonth": ["1"], "byMonthDay": [15] })));
        assert!(!partial(json!({ "frequency": "monthly", "byDay": [{ "day": "mo" }, { "day": "tu" }], "bySetPosition": [1] })));
        assert!(partial(json!({ "frequency": "monthly", "byMonthDay": [1, 15] })));
        assert!(partial(json!({ "frequency": "monthly", "byMonthDay": [-1] })));
        assert!(partial(json!({ "frequency": "daily", "byMonth": ["1"] })));
        assert!(partial(json!({ "frequency": "monthly", "byDay": [{ "day": "mo", "nthOfPeriod": 1 }, { "day": "fr", "nthOfPeriod": 3 }] })));
        assert!(partial(json!({ "frequency": "monthly", "byDay": [{ "day": "mo" }], "bySetPosition": [1, 3] })));
        assert!(!seri().rules_partial);
    }

    #[test]
    fn deskripsi_panjang_yang_tidak_diubah_tidak_ditolak() {
        let mut i = ubahan(json!({ "description": "x".repeat(MAX_DESCRIPTION + 1), "descriptionLoaded": true }));
        assert!(validate(&i).is_ok());
        i.description_changed = true;
        assert!(validate(&i).is_err());
        i.description_changed = false;
        i.id = None;
        assert!(validate(&i).is_err());
    }

    #[test]
    fn penanda_deskripsi_dan_seri_tetap_di_cache() {
        let old = Event { description_loaded: Some(false), series_part: true, change_key: "CK".into(), ..seri() };
        let e = local_event(&ubahan(json!({})), "e1", Some(&old));
        // change_key dikosongkan: isi cache bukan lagi versi server.
        assert_eq!((e.description_loaded, e.series_part, e.change_key.as_str()), (Some(false), true, ""));
        assert_eq!(serde_json::from_value::<Event>(json!({ "id": "a", "calendarId": "b", "title": "", "start": "", "duration": "", "allDay": false })).unwrap().description_loaded, None);
    }

    #[test]
    fn tempat_yang_tidak_diubah_tidak_ditulis_ulang() {
        let place = |extra: Value| {
            let mut v = json!({ "location": "Ruang 2" });
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            build_patch(&ubahan(v))["locations"]["l1"]["name"].as_str().map(str::to_string)
        };
        assert_eq!(place(json!({ "locationChanged": false, "alertChanged": false })), None);
        assert_eq!(place(json!({ "locationChanged": true, "alertChanged": false })).as_deref(), Some("Ruang 2"));
        // Antrean versi lama tanpa penanda.
        assert_eq!(place(json!({})).as_deref(), Some("Ruang 2"));
    }

    #[test]
    fn pengingat_dalam_minggu_dan_detik_terbaca() {
        let v = json!({ "alerts": { "a": { "trigger": { "offset": "-P1W" } }, "b": { "trigger": { "offset": "PT30S", "relativeTo": "end" } }, "c": { "trigger": { "offset": "PT0S" } } } });
        assert_eq!(parse_alerts(&v, "PT0S").iter().map(|a| a.offset_seconds).collect::<Vec<_>>(), [-604_800, 30, 0]);
    }

    #[test]
    fn deskripsi_dan_lokasi_yang_dikosongkan_terhapus() {
        let i = ubahan(json!({ "description": "", "location": " ", "descriptionChanged": true, "locationChanged": true }));
        let p = build_patch(&i);
        assert_eq!(p["description"], "");
        assert!(p.get("locations").is_some_and(Value::is_null), "{p}");
        let p = build_patch(&ubahan(json!({ "description": "", "location": "" })));
        assert!(p.get("description").is_none() && p.get("locations").is_none());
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
