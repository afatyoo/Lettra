//! Membaca acara iCalendar (VEVENT) dari CalDAV menjadi `Event`. Pembaca barisnya sama dengan tugas.
use crate::calendar::{Alert, Event, Participant};
use crate::recurrence::{format_local, local_to_utc};
use crate::tasks::{end_marker, marker, parse_ics_when, parse_trigger, rule_from_ics, split_prop, unescape, unfold, When};
use chrono::{NaiveDateTime, SecondsFormat};
use chrono_tz::Tz;
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct Block {
    lines: Vec<String>,
    alarms: Vec<Vec<String>>,
}

/// Zona yang ditulis di berkas: nama IANA (boleh berawalan), nama Windows, atau selisih jam dari VTIMEZONE.
fn zone_named(id: &str, defined: &HashMap<String, Tz>) -> Option<Tz> {
    let id = id.trim().trim_matches('/');
    if let Ok(z) = id.parse() {
        return Some(z);
    }
    let parts: Vec<&str> = id.split('/').collect();
    (1..parts.len())
        .find_map(|i| parts[i..].join("/").parse().ok())
        .or_else(|| crate::windows_zones::iana_zone(id).and_then(|z| z.parse().ok()))
        .or_else(|| defined.get(id).copied())
}

/// "+0700" menjadi Etc/GMT-7. Selisih yang bukan jam bulat tidak punya nama.
fn zone_of_offset(v: &str) -> Option<Tz> {
    let v = v.trim();
    let (sign, digits) = (v.get(..1)?, v.get(1..5)?);
    let (h, m): (i32, i32) = (digits.get(..2)?.parse().ok()?, digits.get(2..)?.parse().ok()?);
    match (h, m, sign) {
        (0, 0, _) => Some(Tz::UTC),
        (_, 0, "+") => format!("Etc/GMT-{h}").parse().ok(),
        (_, 0, "-") => format!("Etc/GMT+{h}").parse().ok(),
        _ => None,
    }
}

/// Pisahkan VEVENT dan zona yang didefinisikan di berkas.
pub(crate) fn blocks(text: &str) -> (Vec<Block>, HashMap<String, Tz>) {
    let (mut events, mut zones) = (Vec::new(), HashMap::new());
    let mut stack: Vec<String> = Vec::new();
    let (mut cur, mut alarm) = (Block::default(), Vec::new());
    let (mut tzid, mut location, mut offset) = (String::new(), None, None);
    for line in unfold(text) {
        if let Some(name) = marker(&line, "BEGIN") {
            match name.as_str() {
                "VEVENT" => cur = Block::default(),
                "VALARM" => alarm = Vec::new(),
                "VTIMEZONE" => (tzid, location, offset) = (String::new(), None, None),
                _ => {}
            }
            stack.push(name);
            continue;
        }
        if let Some(name) = end_marker(&line) {
            match name.as_str() {
                "VEVENT" => events.push(std::mem::take(&mut cur)),
                "VALARM" if stack.iter().any(|s| s == "VEVENT") => cur.alarms.push(std::mem::take(&mut alarm)),
                "VTIMEZONE" => {
                    if let Some(z) = location.or(offset) {
                        zones.insert(tzid.trim_matches('/').to_string(), z);
                    }
                }
                _ => {}
            }
            stack.pop();
            continue;
        }
        match stack.last().map(String::as_str) {
            Some("VEVENT") => cur.lines.push(line),
            Some("VALARM") => alarm.push(line),
            Some("VTIMEZONE") => match split_prop(&line) {
                Some(p) if p.name == "TZID" => tzid = p.value.trim().to_string(),
                Some(p) if p.name == "X-LIC-LOCATION" => location = p.value.trim().parse().ok(),
                _ => {}
            },
            Some("STANDARD") => {
                if let Some(p) = split_prop(&line).filter(|p| p.name == "TZOFFSETTO") {
                    offset = zone_of_offset(p.value);
                }
            }
            _ => {}
        }
    }
    (events, zones)
}

pub(crate) struct Reader<'a> {
    pub zones: &'a HashMap<String, Tz>,
    pub machine: Option<Tz>,
}

impl Reader<'_> {
    /// Waktu dan zonanya. Waktu tanpa zona mengikuti zona komputer.
    pub fn when(&self, line: &str) -> Option<(When, Option<Tz>)> {
        let p = split_prop(line)?;
        let (w, zone) = parse_ics_when(&p)?;
        if !w.timed {
            return Some((w, None));
        }
        Some((w, zone.or_else(|| p.param("TZID").and_then(|z| zone_named(z, self.zones))).or(self.machine)))
    }

    /// Waktu pada baris itu, dibaca di zona acaranya.
    pub fn local_in(&self, line: &str, all_day: bool, zone: Option<Tz>) -> Option<NaiveDateTime> {
        let (w, z) = self.when(line)?;
        match (all_day || !w.timed, z, zone) {
            (false, Some(from), Some(to)) if from != to => Some(local_to_utc(Some(from), w.at).with_timezone(&to).naive_local()),
            _ => Some(w.at),
        }
    }
}

pub(crate) fn mail_of(value: &str) -> String {
    let v = value.trim();
    v.get(..7).filter(|p| p.eq_ignore_ascii_case("mailto:")).map_or(v, |_| &v[7..]).trim().to_ascii_lowercase()
}

fn duration_text(minutes: i64, all_day: bool) -> String {
    // Acara tanpa lama tetap harus terlihat di kalender.
    if all_day { format!("P{}D", (minutes / 1440).max(1)) } else { format!("PT{}M", minutes.max(1)) }
}

/// Pengingat lewat email dikirim server, bukan ditampilkan aplikasi.
pub(crate) fn is_email_alarm<'a>(mut lines: impl Iterator<Item = &'a str>) -> bool {
    lines.any(|l| split_prop(l).is_some_and(|p| p.name == "ACTION" && p.value.trim().eq_ignore_ascii_case("EMAIL")))
}

fn alarm(lines: &[String], length: i64, n: usize) -> Option<Alert> {
    let props: Vec<_> = lines.iter().filter_map(|l| split_prop(l)).collect();
    if is_email_alarm(lines.iter().map(String::as_str)) {
        return None;
    }
    let t = props.iter().find(|p| p.name == "TRIGGER")?;
    let id = format!("a{n}");
    if let Some((w, zone)) = parse_ics_when(t).filter(|(w, _)| w.timed) {
        return Some(Alert { id, offset_seconds: 0, absolute: Some(local_to_utc(zone, w.at).to_rfc3339_opts(SecondsFormat::Secs, true)) });
    }
    let end = t.param("RELATED").is_some_and(|r| r.eq_ignore_ascii_case("END"));
    let minutes = parse_trigger(t.value)?.checked_add(if end { length } else { 0 })?;
    Some(Alert { id, offset_seconds: minutes.checked_mul(60)?, absolute: None })
}

/// Satu VEVENT. Mengembalikan acaranya, zonanya, dan RECURRENCE-ID mentah bila ini perubahan satu kejadian.
fn event(b: &Block, r: &Reader) -> Option<(Event, Option<Tz>, Option<String>, bool)> {
    let line = |name: &str| b.lines.iter().find(|l| split_prop(l).is_some_and(|p| p.name == name));
    let text = |name: &str| line(name).and_then(|l| split_prop(l)).map(|p| unescape(p.value).trim().to_string()).unwrap_or_default();
    let (start, zone) = r.when(line("DTSTART")?)?;
    let all_day = !start.timed;
    let minutes = if let Some(l) = line("DTEND") {
        let (end, end_zone) = r.when(l)?;
        if all_day { (end.at - start.at).num_minutes() } else { (local_to_utc(end_zone, end.at) - local_to_utc(zone, start.at)).num_minutes() }
    } else {
        line("DURATION").and_then(|l| split_prop(l)).and_then(|p| parse_trigger(p.value)).unwrap_or(0)
    };
    let mut out = Event {
        uid: text("UID"),
        title: text("SUMMARY"),
        description: text("DESCRIPTION"),
        description_loaded: Some(true),
        location: text("LOCATION"),
        sequence: text("SEQUENCE").parse().unwrap_or(0),
        start: format_local(start.at),
        time_zone: zone.map(|z| z.name().to_string()),
        duration: duration_text(minutes, all_day),
        all_day,
        ..Default::default()
    };
    for l in &b.lines {
        let Some(p) = split_prop(l) else { continue };
        match p.name.as_str() {
            "RRULE" => match rule_from_ics(p.value, Some(start), zone) {
                Some(rule) => out.rules.push(rule),
                None => out.rules_partial = true,
            },
            "RDATE" | "EXRULE" => out.rules_partial = true,
            "EXDATE" => {
                let head = &l[..l.len() - p.value.len()];
                out.excluded.extend(p.value.split(',').filter_map(|v| r.local_in(&format!("{head}{v}"), all_day, zone)).map(format_local));
            }
            "ORGANIZER" => out.organizer_email = mail_of(p.value),
            _ => {}
        }
    }
    let status = |s: Option<&str>| match s.unwrap_or_default().to_ascii_lowercase().as_str() {
        v @ ("accepted" | "tentative" | "declined") => v.to_string(),
        _ => "needs-action".into(),
    };
    for p in b.lines.iter().filter_map(|l| split_prop(l)).filter(|p| p.name == "ATTENDEE") {
        let email = mail_of(p.value);
        let role = if email == out.organizer_email { "owner" } else if p.param("ROLE").is_some_and(|r| r.eq_ignore_ascii_case("OPT-PARTICIPANT")) { "optional" } else { "attendee" };
        out.participants.push(Participant { id: format!("p{}", out.participants.len()), name: p.param("CN").unwrap_or_default().to_string(), role: role.into(), status: status(p.param("PARTSTAT")), email });
    }
    out.alerts = b.alarms.iter().enumerate().filter_map(|(n, a)| alarm(a, minutes, n)).collect();
    let cancelled = text("STATUS").eq_ignore_ascii_case("CANCELLED");
    Some((out, zone, line("RECURRENCE-ID").cloned(), cancelled))
}

/// Semua acara dalam satu berkas CalDAV: induk (id = `href`) dan tiap kejadian yang diubah (`href#waktu`).
/// Acara yang dibatalkan tidak dimunculkan.
pub fn parse(text: &str, href: &str, calendar: &str, etag: &str, machine: Option<Tz>) -> Vec<Event> {
    let (list, zones) = blocks(text);
    let r = Reader { zones: &zones, machine };
    let mut master: Option<(Event, Option<Tz>, bool)> = None;
    let mut parts = Vec::new();
    for b in &list {
        match event(b, &r) {
            Some((e, _, Some(rid), cancelled)) => parts.push((e, rid, cancelled)),
            Some((e, zone, None, cancelled)) => master = Some((e, zone, cancelled)),
            None => {}
        }
    }
    let mut out = Vec::new();
    for (mut e, rid, cancelled) in parts {
        let (all_day, zone) = master.as_ref().map_or((e.all_day, e.time_zone.as_deref().and_then(|z| z.parse().ok())), |(m, z, _)| (m.all_day, *z));
        let Some(at) = r.local_in(&rid, all_day, zone).map(format_local) else { continue };
        if let Some((m, ..)) = &mut master {
            m.excluded.push(at.clone());
        }
        if !cancelled {
            e.id = format!("{href}#{at}");
            e.series_part = true;
            out.push(e);
        }
    }
    if let Some((mut m, _, false)) = master {
        m.id = href.to_string();
        out.insert(0, m);
    } else if matches!(master, Some((_, _, true))) {
        out.clear();
    }
    for e in &mut out {
        e.calendar_id = calendar.to_string();
        e.change_key = etag.to_string();
    }
    out
}

pub fn machine_zone() -> Option<Tz> {
    iana_time_zone::get_timezone().ok().and_then(|z| z.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recurrence::expand_in;
    use chrono::{DateTime, Utc};

    fn read(body: &str) -> Vec<Event> {
        parse(&format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{}\r\nEND:VCALENDAR\r\n", body.trim().replace('\n', "\r\n")), "/cal/a.ics", "/cal/", "\"1\"", Some(chrono_tz::Asia::Jakarta))
    }

    fn starts(list: &[Event], from: &str, to: &str) -> Vec<(String, String)> {
        let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        let mut v: Vec<_> = list.iter().flat_map(|e| expand_in(e, at(from), at(to), Some(chrono_tz::Asia::Jakarta))).map(|o| (o.start_utc, o.title)).collect();
        v.sort();
        v
    }

    #[test]
    fn acara_lengkap() {
        let e = &read("BEGIN:VEVENT\nUID:u1\nDTSTART;TZID=Asia/Jakarta:20270105T090000\nDTEND;TZID=Asia/Jakarta:20270105T103000\nSUMMARY:Rapat\\, tim\nDESCRIPTION:baris\\nsatu\nLOCATION:Ruang 1\nORGANIZER;CN=Budi:mailto:Budi@contoh.test\nATTENDEE;PARTSTAT=ACCEPTED:mailto:budi@contoh.test\nATTENDEE;CN=\"Ani, S\";ROLE=OPT-PARTICIPANT;PARTSTAT=DECLINED:MAILTO:ani@contoh.test\nBEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT15M\nEND:VALARM\nBEGIN:VALARM\nACTION:AUDIO\nTRIGGER;RELATED=END:-PT30M\nEND:VALARM\nBEGIN:VALARM\nACTION:DISPLAY\nTRIGGER;VALUE=DATE-TIME:20270105T010000Z\nEND:VALARM\nBEGIN:VALARM\nACTION:EMAIL\nTRIGGER:-PT1H\nEND:VALARM\nEND:VEVENT")[0];
        assert_eq!((e.id.as_str(), e.calendar_id.as_str(), e.change_key.as_str(), e.uid.as_str()), ("/cal/a.ics", "/cal/", "\"1\"", "u1"));
        assert_eq!((e.title.as_str(), e.description.as_str(), e.location.as_str()), ("Rapat, tim", "baris\nsatu", "Ruang 1"));
        assert_eq!((e.start.as_str(), e.duration.as_str(), e.time_zone.as_deref(), e.all_day), ("2027-01-05T09:00:00", "PT90M", Some("Asia/Jakarta"), false));
        assert_eq!(e.organizer_email, "budi@contoh.test");
        let p: Vec<_> = e.participants.iter().map(|p| (p.name.as_str(), p.email.as_str(), p.role.as_str(), p.status.as_str())).collect();
        assert_eq!(p, [("", "budi@contoh.test", "owner", "accepted"), ("Ani, S", "ani@contoh.test", "optional", "declined")]);
        let a: Vec<_> = e.alerts.iter().map(|a| (a.offset_seconds, a.absolute.as_deref())).collect();
        assert_eq!(a, [(-900, None), (3600, None), (0, Some("2027-01-05T01:00:00Z"))]);
    }

    #[test]
    fn seri_dengan_kejadian_dihapus_dipindah_dan_dibatalkan() {
        let list = read("BEGIN:VEVENT\nUID:u\nDTSTART;TZID=Asia/Jakarta:20270104T090000\nDURATION:PT1H\nSUMMARY:Seri\nRRULE:FREQ=DAILY;COUNT=5\nEXDATE;TZID=Asia/Jakarta:20270105T090000\nEND:VEVENT\nBEGIN:VEVENT\nUID:u\nRECURRENCE-ID:20270106T020000Z\nDTSTART;TZID=Asia/Jakarta:20270106T150000\nDURATION:PT1H\nSUMMARY:Pindah\nEND:VEVENT\nBEGIN:VEVENT\nUID:u\nRECURRENCE-ID;TZID=Asia/Jakarta:20270107T090000\nDTSTART;TZID=Asia/Jakarta:20270107T090000\nSTATUS:CANCELLED\nEND:VEVENT");
        assert_eq!(list.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["/cal/a.ics", "/cal/a.ics#2027-01-06T09:00:00"]);
        let got = starts(&list, "2027-01-01T00:00:00Z", "2027-02-01T00:00:00Z");
        let want = [("2027-01-04T02:00:00Z", "Seri"), ("2027-01-06T08:00:00Z", "Pindah"), ("2027-01-08T02:00:00Z", "Seri")];
        assert_eq!(got.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>(), want);
    }

    #[test]
    fn seharian_dan_tanpa_lama() {
        let e = &read("BEGIN:VEVENT\nUID:u\nDTSTART;VALUE=DATE:20271224\nDTEND;VALUE=DATE:20271226\nRRULE:FREQ=YEARLY\nEXDATE;VALUE=DATE:20281224\nEND:VEVENT")[0];
        assert_eq!((e.all_day, e.duration.as_str(), e.time_zone.as_deref(), e.rules.len()), (true, "P2D", None, 1));
        assert_eq!(e.excluded, ["2028-12-24T00:00:00"]);
        assert_eq!(read("BEGIN:VEVENT\nUID:u\nDTSTART;VALUE=DATE:20271224\nEND:VEVENT")[0].duration, "P1D");
        assert_eq!(starts(&read("BEGIN:VEVENT\nUID:u\nDTSTART:20270105T020000Z\nSUMMARY:x\nEND:VEVENT"), "2027-01-05T00:00:00Z", "2027-01-06T00:00:00Z").len(), 1);
    }

    #[test]
    fn zona_dari_berbagai_aplikasi() {
        let zone = |tz: &str, def: &str| read(&format!("{def}BEGIN:VEVENT\nUID:u\nDTSTART{tz}:20270705T090000\nDURATION:PT1H\nEND:VEVENT"))[0].time_zone.clone().unwrap();
        assert_eq!(zone("", ""), "Asia/Jakarta");
        assert_eq!(zone(";TZID=/mozilla.org/20050126_1/Europe/Paris", ""), "Europe/Paris");
        let outlook = zone(";TZID=\"W. Europe Standard Time\"", "");
        assert_eq!(local_to_utc(outlook.parse().ok(), chrono::NaiveDate::from_ymd_opt(2027, 7, 5).unwrap().and_hms_opt(9, 0, 0).unwrap()).to_rfc3339(), "2027-07-05T07:00:00+00:00");
        let def = "BEGIN:VTIMEZONE\nTZID:Kantor\nBEGIN:STANDARD\nDTSTART:19700101T000000\nTZOFFSETFROM:+0700\nTZOFFSETTO:+0700\nEND:STANDARD\nEND:VTIMEZONE\n";
        assert_eq!(zone(";TZID=Kantor", def), "Etc/GMT-7");
        assert_eq!(zone(";TZID=Kantor", &def.replace("BEGIN:STANDARD", "X-LIC-LOCATION:Asia/Makassar\nBEGIN:STANDARD")), "Asia/Makassar");
    }

    #[test]
    fn isi_rusak_atau_bukan_acara_tidak_panik() {
        assert!(read("BEGIN:VTODO\nUID:t\nSUMMARY:Tugas\nEND:VTODO").is_empty());
        assert!(read("BEGIN:VEVENT\nUID:u\nEND:VEVENT").is_empty());
        assert!(read("BEGIN:VEVENT\nUID:u\nDTSTART:bukan\nEND:VEVENT").is_empty());
        assert!(read("BEGIN:VEVENT\nUID:u\nDTSTART:20270105T020000Z\nSTATUS:CANCELLED\nEND:VEVENT").is_empty());
        assert!(read("BEGIN:VEVENT\nUID:u\nDTSTART:20270105T020000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=1,15\nEND:VEVENT")[0].rules_partial);
        let whole = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART;TZID=é:20270105T020000\r\nATTENDEE:é\r\nEXDATE:,é\r\nBEGIN:VALARM\r\nTRIGGER:-P\r\nEND:VALARM\r\nEND:VEVENT\r\n";
        for i in (0..=whole.len()).filter(|i| whole.is_char_boundary(*i)) {
            let _ = parse(&whole[..i], "h", "c", "", None);
        }
    }
}
