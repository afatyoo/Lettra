use super::*;
use crate::ical::parse;
use crate::recurrence::expand_in;
use serde_json::json;

const JKT: Option<Tz> = Some(chrono_tz::Asia::Jakarta);

fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-22T03:00:00Z").unwrap().with_timezone(&Utc)
}

fn file(body: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Lain//ID\r\nX-WR-CALNAME:Kantor\r\n{}\r\nEND:VCALENDAR\r\n", body.trim().replace('\n', "\r\n"))
}

fn events(text: &str) -> Vec<Event> {
    parse(text, "x", "c", "", JKT)
}

/// Isian form untuk acara itu, dengan perubahan `extra`.
fn form(e: &Event, extra: serde_json::Value) -> EventInput {
    let people: Vec<_> = e.participants.iter().filter(|p| p.role != "owner").map(|p| json!({ "email": p.email })).collect();
    let mut v = json!({
        "id": e.id, "calendarId": "c", "title": e.title, "description": e.description, "location": e.location,
        "start": e.start, "timeZone": e.time_zone.clone().unwrap_or("Asia/Jakarta".into()), "duration": e.duration, "allDay": e.all_day,
        "repeat": "none", "rules": e.rules, "excluded": e.excluded, "recurrence": "keep",
        "attendees": people.iter().map(|p| p["email"].clone()).collect::<Vec<_>>(), "attendeesBefore": people,
        "organizerEmail": "saya@contoh.test", "alertChanged": false
    });
    v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    serde_json::from_value(v).unwrap()
}

fn change(text: &str, id: &str, extra: serde_json::Value) -> Result<String, String> {
    let e = events(text).into_iter().find(|e| e.id == id).unwrap();
    edit(text, id, &e, &form(&e, extra), JKT, now())
}

fn starts(text: &str, from: &str, to: &str) -> Vec<String> {
    let at = |s: &str| DateTime::parse_from_rfc3339(&format!("{s}T00:00:00Z")).unwrap().with_timezone(&Utc);
    let mut v: Vec<_> = events(text).iter().flat_map(|e| expand_in(e, at(from), at(to), JKT)).map(|o| format!("{} {}", o.start_utc, o.title)).collect();
    v.sort();
    v
}

/// Baris yang hilang dan yang baru.
fn diff(a: &str, b: &str) -> (Vec<String>, Vec<String>) {
    let list = |t: &str| t.split("\r\n").map(str::to_string).collect::<Vec<_>>();
    let (a, b) = (list(a), list(b));
    (a.iter().filter(|l| !b.contains(l)).cloned().collect(), b.iter().filter(|l| !a.contains(l)).cloned().collect())
}

const RICH: &str = "BEGIN:VTIMEZONE\nTZID:Kantor Pusat\nX-LIC-LOCATION:Asia/Jakarta\nBEGIN:STANDARD\nDTSTART:19700101T000000\nTZOFFSETFROM:+0700\nTZOFFSETTO:+0700\nEND:STANDARD\nEND:VTIMEZONE\nBEGIN:VEVENT\nUID:u1\nDTSTAMP:20260101T000000Z\nX-LAIN;P=\"a:b\":jangan\\, hilang\nDTSTART;TZID=Kantor Pusat:20270105T090000\nDTEND;TZID=Kantor Pusat:20270105T100000\nSUMMARY;LANGUAGE=id:Rapat\nDESCRIPTION:Isi yang panjang sekali sampai barisnya harus dilipat supaya muat d\n alam batas\nCATEGORIES:KERJA\nATTACH:https://contoh.test/a.pdf\nBEGIN:VALARM\nUID:al1\nACTION:DISPLAY\nTRIGGER:-PT15M\nX-APPLE:1\nEND:VALARM\nBEGIN:VALARM\nACTION:EMAIL\nTRIGGER:-PT1H\nEND:VALARM\nEND:VEVENT";

#[test]
fn hanya_yang_diubah_yang_ditulis_ulang() {
    let text = file(RICH);
    assert_eq!(change(&text, "x", json!({})).unwrap(), text);
    let out = change(&text, "x", json!({ "title": "Rapat; baru" })).unwrap();
    let (gone, new) = diff(&text, &out);
    assert_eq!(gone, ["DTSTAMP:20260101T000000Z", "SUMMARY;LANGUAGE=id:Rapat"]);
    assert_eq!(new, ["DTSTAMP:20261222T030000Z", "SUMMARY:Rapat\\; baru", "LAST-MODIFIED:20261222T030000Z"]);
    // Nama zona dari aplikasi asalnya tetap dipakai, tanpa definisi kedua.
    let out = change(&text, "x", json!({ "start": "2027-01-06T13:30:00", "duration": "PT2H" })).unwrap();
    assert!(out.contains("DTSTART;TZID=Kantor Pusat:20270106T133000\r\nDTEND;TZID=Kantor Pusat:20270106T153000\r\n"), "{out}");
    assert_eq!(out.matches("BEGIN:VTIMEZONE").count(), 1);
    // Zona lain mendapat definisinya sendiri.
    let out = change(&text, "x", json!({ "timeZone": "Europe/Paris" })).unwrap();
    assert!(out.contains("DTSTART;TZID=Europe/Paris:20270105T090000") && out.contains("TZID:Europe/Paris\r\n"));
    assert_eq!(starts(&out, "2027-01-01", "2027-02-01"), ["2027-01-05T08:00:00Z Rapat"]);
    // Pengingat diganti, pengingat email milik server tetap.
    let out = change(&text, "x", json!({ "alertChanged": true, "alertMinutes": 60 })).unwrap();
    assert!(out.contains("TRIGGER:-PT1H") && out.contains("ACTION:EMAIL") && !out.contains("X-APPLE:1"));
    assert_eq!(events(&out)[0].alerts.iter().map(|a| a.offset_seconds).collect::<Vec<_>>(), [-3600]);
    assert!(events(&change(&text, "x", json!({ "alertChanged": true })).unwrap())[0].alerts.is_empty());
    let out = change(&text, "x", json!({ "description": "", "location": "Lantai 2, kiri" })).unwrap();
    assert_eq!((events(&out)[0].description.as_str(), events(&out)[0].location.as_str()), ("", "Lantai 2, kiri"));
    // Seharian dan kembali lagi.
    let day = change(&text, "x", json!({ "allDay": true, "start": "2027-01-05T00:00:00", "duration": "P2D" })).unwrap();
    assert!(day.contains("DTSTART;VALUE=DATE:20270105\r\nDTEND;VALUE=DATE:20270107\r\n"));
    let back = change(&day, "x", json!({ "allDay": false, "start": "2027-01-05T09:00:00", "duration": "PT1H", "timeZone": "Asia/Jakarta" })).unwrap();
    assert_eq!(starts(&back, "2027-01-01", "2027-02-01"), ["2027-01-05T02:00:00Z Rapat"]);
}

#[test]
fn dua_tempat_mengubah_acara_yang_sama() {
    let text = file(RICH);
    let seen = &events(&text)[0];
    let theirs = change(&text, "x", json!({ "title": "Dari sana" })).unwrap();
    let ours = |extra| edit(&theirs, "x", seen, &form(seen, extra), JKT, now());
    // Bagian berbeda digabung.
    let out = ours(json!({ "location": "Ruang 9" })).unwrap();
    assert_eq!((events(&out)[0].title.as_str(), events(&out)[0].location.as_str()), ("Dari sana", "Ruang 9"));
    // Isi yang sama tidak dianggap bentrok, isi yang berbeda ditolak.
    assert_eq!(ours(json!({ "title": "Dari sana" })).unwrap(), theirs);
    assert_eq!(ours(json!({ "title": "Dari sini" })).unwrap_err(), CONFLICT);
    let theirs = change(&text, "x", json!({ "start": "2027-01-05T11:00:00" })).unwrap();
    assert!(edit(&theirs, "x", seen, &form(seen, json!({ "start": "2027-01-05T12:00:00" })), JKT, now()).is_err());
    let out = edit(&theirs, "x", seen, &form(seen, json!({ "title": "Baru" })), JKT, now()).unwrap();
    assert_eq!(starts(&out, "2027-01-01", "2027-02-01"), ["2027-01-05T04:00:00Z Baru"]);
}

const SERIES: &str = "BEGIN:VEVENT\nUID:u\nDTSTART;TZID=Asia/Jakarta:20270104T090000\nDTEND;TZID=Asia/Jakarta:20270104T100000\nSUMMARY:Seri\nRRULE:FREQ=DAILY;UNTIL=20270108T020000Z\nEXDATE;TZID=Asia/Jakarta:20270105T090000\nEND:VEVENT\nBEGIN:VEVENT\nUID:u\nRECURRENCE-ID:20270106T020000Z\nDTSTART;TZID=Asia/Jakarta:20270106T150000\nDTEND;TZID=Asia/Jakarta:20270106T160000\nSUMMARY:Seri\nEND:VEVENT\nBEGIN:VEVENT\nUID:u\nRECURRENCE-ID;TZID=Asia/Jakarta:20270107T090000\nDTSTART;TZID=Asia/Jakarta:20270107T090000\nDTEND;TZID=Asia/Jakarta:20270107T100000\nSUMMARY:Khusus\nEND:VEVENT";

#[test]
fn seri_pindah_jam_membawa_pengecualiannya() {
    let text = file(SERIES);
    assert_eq!(starts(&text, "2027-01-01", "2027-02-01"), ["2027-01-04T02:00:00Z Seri", "2027-01-06T08:00:00Z Seri", "2027-01-07T02:00:00Z Khusus", "2027-01-08T02:00:00Z Seri"]);
    let until = "2027-01-08T11:00:00";
    let rules = json!([{ "frequency": "daily", "interval": 1, "until": until }]);
    let out = change(&text, "x", json!({ "start": "2027-01-04T11:00:00", "title": "Baru", "recurrence": "adjust", "rules": rules })).unwrap();
    // Yang pernah dipindah tetap di jamnya, yang lain ikut; judul khusus tetap.
    assert_eq!(starts(&out, "2027-01-01", "2027-02-01"), ["2027-01-04T04:00:00Z Baru", "2027-01-06T08:00:00Z Baru", "2027-01-07T04:00:00Z Khusus", "2027-01-08T04:00:00Z Baru"]);
    // Zona diganti: jam dindingnya tetap.
    let out = change(&text, "x", json!({ "timeZone": "Asia/Tokyo" })).unwrap();
    assert_eq!(starts(&out, "2027-01-01", "2027-02-01"), ["2027-01-04T00:00:00Z Seri", "2027-01-06T08:00:00Z Seri", "2027-01-07T00:00:00Z Khusus", "2027-01-08T00:00:00Z Seri"]);
    // Aturan baru membuang pengecualian lama.
    let out = change(&text, "x", json!({ "recurrence": "replace", "rules": null, "repeat": "weekly", "repeatCount": 2, "excluded": [] })).unwrap();
    assert!(out.contains("RRULE:FREQ=WEEKLY;COUNT=2") && !out.contains("RECURRENCE-ID") && !out.contains("EXDATE"));
    let out = change(&text, "x", json!({ "recurrence": "replace", "rules": null, "repeat": "none", "excluded": [] })).unwrap();
    assert_eq!(starts(&out, "2027-01-01", "2027-02-01"), ["2027-01-04T02:00:00Z Seri"]);
}

#[test]
fn seri_pindah_hari() {
    let text = file("BEGIN:VEVENT\nUID:u\nDTSTART;TZID=Asia/Jakarta:20270104T090000\nDURATION:PT1H\nSUMMARY:S\nRRULE:FREQ=WEEKLY;COUNT=4;BYDAY=MO\nEXDATE;TZID=Asia/Jakarta:20270111T090000,20270118T090000\nEND:VEVENT");
    let out = change(&text, "x", json!({ "start": "2027-01-05T09:00:00", "recurrence": "adjust", "rules": [{ "frequency": "weekly", "count": 4, "byDay": ["tu"] }] })).unwrap();
    assert_eq!(starts(&out, "2027-01-01", "2027-03-01"), ["2027-01-05T02:00:00Z S", "2027-01-26T02:00:00Z S"]);
    assert!(!out.contains("DURATION"));
}

#[test]
fn satu_kejadian_diubah_dan_dihapus() {
    let text = file(SERIES);
    let id = "x#2027-01-06T09:00:00";
    let out = change(&text, id, json!({ "title": "Sendiri", "start": "2027-01-06T16:00:00" })).unwrap();
    assert_eq!(starts(&out, "2027-01-01", "2027-02-01"), ["2027-01-04T02:00:00Z Seri", "2027-01-06T09:00:00Z Sendiri", "2027-01-07T02:00:00Z Khusus", "2027-01-08T02:00:00Z Seri"]);
    assert!(out.contains("RECURRENCE-ID:20270106T020000Z"));
    let out = remove(&text, id, JKT, now()).unwrap().unwrap();
    assert_eq!(starts(&out, "2027-01-01", "2027-02-01"), ["2027-01-04T02:00:00Z Seri", "2027-01-07T02:00:00Z Khusus", "2027-01-08T02:00:00Z Seri"]);
    assert_eq!(remove(&out, id, JKT, now()).unwrap().unwrap(), out);
    assert!(remove(&text, "x", JKT, now()).unwrap().is_none());
    // Undangan untuk satu kejadian saja, tanpa induk.
    let alone = file("BEGIN:VEVENT\nUID:u\nRECURRENCE-ID:20270106T020000Z\nDTSTART:20270106T020000Z\nSUMMARY:x\nEND:VEVENT");
    let id = events(&alone)[0].id.clone();
    assert!(remove(&alone, &id, JKT, now()).unwrap().is_none());
    assert_eq!(change(&text, "x", json!({ "location": "L" })).unwrap().matches("LOCATION:L").count(), 3);
}

/// Yang disimpan di cache saat pengguna memilih "kejadian ini saja": isi seri, tanpa pengulangan.
fn alone(text: &str, key: &str) -> Event {
    let m = events(text).into_iter().find(|e| !e.id.contains('#')).unwrap();
    Event { id: format!("x#{key}"), start: key.into(), rules: vec![], excluded: vec![], series_part: true, ..m }
}

#[test]
fn satu_kejadian_dipisah_dari_serinya() {
    // Bentuk waktu mengikuti serinya: zona bernama, UTC, tanpa zona, dan seharian.
    for (start, end, key, rid) in [
        ("DTSTART;TZID=Asia/Jakarta:20270104T090000", "DTEND;TZID=Asia/Jakarta:20270104T100000", "2027-01-06T09:00:00", "RECURRENCE-ID;TZID=Asia/Jakarta:20270106T090000"),
        ("DTSTART:20270104T020000Z", "DURATION:PT1H", "2027-01-06T02:00:00", "RECURRENCE-ID:20270106T020000Z"),
        ("DTSTART:20270104T090000", "DTEND:20270104T100000", "2027-01-06T09:00:00", "RECURRENCE-ID:20270106T090000"),
        ("DTSTART;VALUE=DATE:20270104", "DTEND;VALUE=DATE:20270105", "2027-01-06T00:00:00", "RECURRENCE-ID;VALUE=DATE:20270106"),
    ] {
        let text = file(&format!("BEGIN:VEVENT\nUID:u\nX-LAIN:tetap\n{start}\n{end}\nSUMMARY:Seri\nRRULE:FREQ=DAILY;COUNT=4\nBEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT15M\nEND:VALARM\nEND:VEVENT"));
        let id = format!("x#{key}");
        let before = alone(&text, key);
        let go = |extra| edit(&text, &id, &before, &form(&before, extra), JKT, now());
        assert_eq!(go(json!({})).unwrap(), text, "tanpa perubahan tidak ada yang ditulis");
        let out = go(json!({ "title": "Sendiri" })).unwrap();
        assert!(out.contains(rid), "{out}");
        assert_eq!((out.matches("RRULE").count(), out.matches("X-LAIN:tetap").count(), out.matches("TRIGGER:-PT15M").count()), (1, 2, 2), "{out}");
        let (was, is) = (starts(&text, "2027-01-01", "2027-02-01"), starts(&out, "2027-01-01", "2027-02-01"));
        assert_eq!(is, [was[0].clone(), was[1].clone(), was[2].replace("Seri", "Sendiri"), was[3].clone()]);
        // Dihapus: hanya kejadian itu yang hilang, dan tidak bisa disunting lagi.
        let left = remove(&text, &id, JKT, now()).unwrap().unwrap();
        assert!(left.contains(&rid.replace("RECURRENCE-ID", "EXDATE")), "{left}");
        assert_eq!(starts(&left, "2027-01-01", "2027-02-01"), [was[0].clone(), was[1].clone(), was[3].clone()]);
        assert_eq!(remove(&left, &id, JKT, now()).unwrap().unwrap(), left);
        assert_eq!(edit(&left, &id, &before, &form(&before, json!({ "title": "y" })), JKT, now()).unwrap_err(), GONE);
        // Waktu yang bukan bagian seri ini.
        assert_eq!(edit(&text, "x#2027-03-01T09:00:00", &before, &form(&before, json!({ "title": "y" })), JKT, now()).unwrap_err(), GONE);
    }
    // Dipindah jam, lalu kejadian kedua dari seri yang sama dipisah juga.
    let text = file(SERIES);
    let before = alone(&text, "2027-01-08T09:00:00");
    let out = edit(&text, &before.id, &before, &form(&before, json!({ "start": "2027-01-08T13:00:00" })), JKT, now()).unwrap();
    assert_eq!(starts(&out, "2027-01-08", "2027-01-09"), ["2027-01-08T06:00:00Z Seri"]);
    assert_eq!(out.matches("RECURRENCE-ID").count(), text.matches("RECURRENCE-ID").count() + 1);
}

#[test]
fn peserta_ditambah_dan_dibuang() {
    let text = file("BEGIN:VEVENT\nUID:u\nDTSTART:20270105T020000Z\nDTEND:20270105T030000Z\nSUMMARY:R\nSEQUENCE:4\nORGANIZER;CN=Saya:mailto:saya@contoh.test\nATTENDEE;PARTSTAT=ACCEPTED:mailto:saya@contoh.test\nATTENDEE;CN=Ani;PARTSTAT=ACCEPTED:mailto:ani@contoh.test\nATTENDEE;PARTSTAT=DECLINED:mailto:budi@contoh.test\nEND:VEVENT");
    let out = change(&text, "x", json!({ "attendees": ["ani@contoh.test", "cici@contoh.test"] })).unwrap();
    let (gone, new) = diff(&text, &out);
    assert_eq!(gone, ["SEQUENCE:4", "ATTENDEE;PARTSTAT=DECLINED:mailto:budi@contoh.test"]);
    assert!(new.contains(&"SEQUENCE:5".to_string()) && events(&out)[0].participants.len() == 3, "{out}");
    let out = change(&text, "x", json!({ "attendees": [] })).unwrap();
    assert!(!out.contains("ATTENDEE") && !out.contains("ORGANIZER"));
    // Rapat orang lain: peserta tidak tersentuh.
    let theirs = text.replace("CN=Saya:mailto:saya", "CN=Bos:mailto:bos");
    assert_eq!(change(&theirs, "x", json!({ "attendees": [] })).unwrap(), theirs);
    let quiet = silence(&text).unwrap();
    assert_eq!(quiet.replace("\r\n ", "").matches("ATTENDEE;SCHEDULE-AGENT=NONE;").count(), 3);
    assert_eq!(silence(&quiet).unwrap(), quiet);
    assert!(silence(&text.replace("ATTENDEE;CN=Ani", "ATTENDEE;SCHEDULE-AGENT=CLIENT;CN=Ani")).unwrap().replace("\r\n ", "").contains("ATTENDEE;SCHEDULE-AGENT=NONE;CN=Ani;PARTSTAT"));
}

#[test]
fn acara_baru() {
    let input = |extra: serde_json::Value| -> EventInput {
        let mut v = json!({ "calendarId": "c", "title": "Baru, sekali", "description": "satu\ndua", "start": "2027-03-27T09:00:00", "timeZone": "Europe/Paris", "duration": "PT90M", "allDay": false, "repeat": "none", "organizerEmail": "saya@contoh.test" });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    };
    let make = |extra| create(&input(extra), "uid-1", JKT, now()).unwrap();
    let out = make(json!({ "repeat": "daily", "repeatCount": 3, "alertMinutes": 0, "attendees": ["ani@contoh.test"] }));
    // Lewat pergantian jam musim panas.
    assert_eq!(starts(&out, "2027-03-01", "2027-04-01"), ["2027-03-27T08:00:00Z Baru, sekali", "2027-03-28T07:00:00Z Baru, sekali", "2027-03-29T07:00:00Z Baru, sekali"]);
    let e = &events(&out)[0];
    assert_eq!((e.uid.as_str(), e.description.as_str(), e.duration.as_str(), e.alerts[0].offset_seconds, e.organizer_email.as_str()), ("uid-1", "satu\ndua", "PT90M", 0, "saya@contoh.test"));
    assert_eq!(e.participants.iter().map(|p| p.role.as_str()).collect::<Vec<_>>(), ["owner", "attendee"]);
    assert!(out.split("\r\n").all(|l| l.len() <= 75));
    let out = make(json!({ "allDay": true, "start": "2027-12-24T00:00:00", "duration": "P1D", "rules": [{ "frequency": "yearly" }], "excluded": ["2028-12-24T00:00:00"] }));
    assert!(out.contains("DTEND;VALUE=DATE:20271225") && out.contains("EXDATE;VALUE=DATE:20281224") && !out.contains("VTIMEZONE") && !out.contains("ATTENDEE"));
    assert!(make(json!({ "timeZone": "UTC" })).contains("DTSTART:20270327T090000Z"));
    // Percobaan ulang setelah jawaban hilang: tidak ada yang berubah.
    let i = input(json!({ "repeat": "weekly", "alertMinutes": 5 }));
    let text = create(&i, "u", JKT, now()).unwrap();
    assert_eq!(edit(&text, "x", &events(&text)[0], &i, JKT, now()).unwrap(), text);
}

#[test]
fn definisi_zona() {
    let paris = vtimezone(chrono_tz::Europe::Paris, 2027);
    assert!(paris.contains("BEGIN:DAYLIGHT\r\nDTSTART:19700329T020000\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU"), "{paris}");
    assert!(paris.contains("DTSTART:19701025T030000") && paris.matches("BEGIN:").count() == 3);
    let ny = vtimezone(chrono_tz::America::New_York, 2027);
    assert!(ny.contains("BYMONTH=3;BYDAY=2SU") && ny.contains("BYMONTH=11;BYDAY=1SU"), "{ny}");
    let jkt = vtimezone(chrono_tz::Asia::Jakarta, 2027);
    assert!(jkt.contains("BEGIN:STANDARD\r\nDTSTART:19700101T000000\r\nTZOFFSETFROM:+0700") && !jkt.contains("RRULE") && !jkt.contains("DAYLIGHT"));
    // Pola yang tidak tetap ditulis satu per satu.
    let maroko = vtimezone(chrono_tz::Africa::Casablanca, 2025);
    assert!(!maroko.contains("RRULE") && maroko.matches("DTSTART").count() > 10);
    for z in chrono_tz::TZ_VARIANTS {
        assert!(component(&vtimezone(z, 2027)).is_some(), "{z}");
    }
}

#[test]
fn berkas_dipecah_per_acara() {
    let zone = "BEGIN:VTIMEZONE\nTZID:Kantor\nBEGIN:STANDARD\nDTSTART:19700101T000000\nTZOFFSETFROM:+0700\nTZOFFSETTO:+0700\nEND:STANDARD\nEND:VTIMEZONE\n";
    let text = file(&format!("METHOD:PUBLISH\n{zone}{}\nBEGIN:VEVENT\nUID:b\nDTSTART;TZID=Kantor:20270105T090000\nORGANIZER:mailto:saya@contoh.test\nATTENDEE:mailto:ani@contoh.test\nEND:VEVENT\nBEGIN:VTODO\nUID:t\nEND:VTODO\nBEGIN:VEVENT\nDTSTART:20270105T020000Z\nSUMMARY:tanpa uid\nEND:VEVENT", SERIES));
    let list = split(&text, "saya@contoh.test").unwrap();
    assert_eq!(list.len(), 3);
    assert!(list.iter().all(|(uid, t)| !t.contains("METHOD") && !t.contains("VTODO") && events(t).iter().all(|e| e.uid == *uid)));
    assert_eq!(events(&list[0].1).len(), 3);
    assert_eq!(list.iter().map(|(_, t)| t.contains("VTIMEZONE")).collect::<Vec<_>>(), [false, true, false]);
    assert!(list[1].1.contains("SCHEDULE-AGENT=NONE"));
    assert_eq!(split(&text, "").unwrap()[2].0, list[2].0);
    assert!(split("bukan kalender", "").is_err());
}

#[test]
fn isi_rusak_tidak_panik() {
    let text = file(&format!("{RICH}\n{}", SERIES.replace("UID:u\n", "UID:é\n")));
    let e = &events(&text)[0];
    for i in (0..text.len()).filter(|i| text.is_char_boundary(*i)) {
        assert!(edit(&text[..i], "x", e, &form(e, json!({ "title": "b" })), JKT, now()).is_err() || i + 2 >= text.len());
        let _ = (remove(&text[..i], "x#2027-01-06T09:00:00", JKT, now()), silence(&text[..i]), split(&text[..i], ""));
    }
    for bad in ["", "END:VCALENDAR", "BEGIN:VCALENDAR\r\nEND:VEVENT\r\n", &"BEGIN:X\r\n".repeat(5000)] {
        assert!(tree(bad).is_none());
    }
}
