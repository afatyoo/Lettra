use super::*;
use crate::calendar::{Calendar, Rule};

const ID: &str = "e1#2027-01-06T09:00:00";
const KEY: &str = "2027-01-06T09:00:00";

fn series(count: u32) -> Event {
    Event {
        id: "e1".into(),
        uid: "u".into(),
        calendar_id: "c".into(),
        title: "Rapat".into(),
        description: "Isi seri".into(),
        location: "Ruang 1".into(),
        start: "2027-01-04T09:00:00".into(),
        time_zone: Some("Asia/Jakarta".into()),
        duration: "PT1H".into(),
        rules: vec![Rule { frequency: "daily".into(), interval: 1, count: Some(count), until: None, by_day: vec![], nth: None }],
        ..Default::default()
    }
}

fn store(e: Event) -> Store {
    let mut st = Store::memory().unwrap();
    st.replace_calendars(&[Calendar { id: "c".into(), can_write: true, ..Default::default() }]).unwrap();
    st.upsert_events(&[e]).unwrap();
    st
}

/// Isian form yang dibuka dari kejadian ini, dengan perubahan `extra`.
fn form(st: &Store, extra: Value) -> Value {
    let e = find(st, ID).unwrap().unwrap();
    let mut v = json!({ "id": ID, "calendarId": "c", "title": e.title, "description": e.description, "location": e.location, "start": e.start, "timeZone": e.time_zone, "duration": e.duration, "allDay": e.all_day, "repeat": "none", "alertChanged": false });
    v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    v
}

fn edit(st: &mut Store, extra: Value) {
    let mut p = form(st, extra);
    prepare(st, ID, &mut p).unwrap();
    crate::ops::apply_local(st, "event_save", &p).unwrap();
}

fn patch(st: &Store) -> Value {
    st.event("e1").unwrap().unwrap().overrides[KEY].clone()
}

#[test]
fn hanya_yang_diubah_yang_ditulis() {
    let mut st = store(series(5));
    edit(&mut st, json!({ "title": "Khusus" }));
    assert_eq!(patch(&st), json!({ "title": "Khusus" }));
    edit(&mut st, json!({ "start": "2027-01-06T13:00:00", "duration": "PT30M", "timeChanged": true }));
    assert_eq!(patch(&st), json!({ "title": "Khusus", "start": "2027-01-06T13:00:00", "duration": "PT30M" }));
    // Dikembalikan ke jam aslinya: tidak perlu ditulis lagi.
    edit(&mut st, json!({ "start": KEY, "location": "", "locationChanged": true, "alertMinutes": 10, "alertChanged": true }));
    let p = patch(&st);
    assert!(p.get("start").is_none() && p["locations"].is_null() && p.get("locations").is_some(), "{p}");
    let one = find(&st, ID).unwrap().unwrap();
    assert_eq!((one.title.as_str(), one.location.as_str(), one.description.as_str(), one.alerts[0].offset_seconds), ("Khusus", "", "Isi seri", -600));
    assert!(one.series_part && one.rules.is_empty());
    // Serinya sendiri tidak ikut berubah.
    let s = st.event("e1").unwrap().unwrap();
    assert_eq!((s.title.as_str(), s.location.as_str(), s.alerts.len(), own_alerts(&s).len()), ("Rapat", "Ruang 1", 0, 1));
}

#[test]
fn hapus_satu_menyisakan_yang_lain() {
    let mut st = store(series(3));
    crate::ops::apply_local(&mut st, "event_delete", &json!({ "id": ID })).unwrap();
    let s = st.event("e1").unwrap().unwrap();
    assert_eq!(s.overrides[KEY], json!({ "excluded": true }));
    let days: Vec<_> = expand(&s, "2027-01-01T00:00:00Z".parse().unwrap(), "2027-02-01T00:00:00Z".parse().unwrap()).into_iter().map(|o| o.local_start[8..10].to_string()).collect();
    assert_eq!(days, ["04", "05"]);
    assert!(find(&st, ID).unwrap().is_none());
    assert!(prepare(&st, ID, &mut json!({ "calendarId": "c" })).is_err());
}

#[test]
fn kejadian_yang_tidak_ada_ditolak() {
    let st = store(series(5));
    assert!(find(&st, "e1#2027-01-06T10:00:00").unwrap().is_none());
    assert!(find(&st, "e1#2027-03-06T09:00:00").unwrap().is_none());
    assert!(find(&st, "lain#2027-01-06T09:00:00").unwrap().is_none());
    assert!(prepare(&st, ID, &mut json!({ "calendarId": "lain" })).unwrap_err().contains("kalender lain"));
}

#[test]
fn seri_tanpa_sisa_dikenali() {
    let mut e = series(2);
    assert!(!is_empty(&e));
    e.overrides = json!({ "2027-01-04T09:00:00": { "excluded": true }, "2027-01-05T09:00:00": { "excluded": true } });
    assert!(is_empty(&e));
    e.rules[0].count = None;
    assert!(!is_empty(&e), "seri tanpa akhir tidak pernah habis");
}

#[test]
fn kejadian_tambahan_dikenali() {
    let mut e = series(2);
    e.overrides = json!({ "2027-01-20T10:00:00": { "title": "Tambahan" } });
    assert_eq!(view(&e, "2027-01-20T10:00:00").unwrap().title, "Tambahan");
    assert!(!from_rule(&e, "2027-01-20T10:00:00") && from_rule(&e, "2027-01-05T09:00:00"));
}
