//! Menulis acara iCalendar untuk CalDAV. Acara lama disunting pada teks aslinya: hanya baris yang diubah pengguna
//! yang ditulis ulang, sisanya kembali persis seperti dari server.
use crate::calendar::{attendees_changed, Event, EventInput, RecurrenceChange, Rule};
use crate::contact_tools::escape;
use crate::ical::{blocks, is_email_alarm, mail_of, Reader};
use crate::recurrence::{format_local, local_to_utc, parse_duration, parse_local, read_duration};
use crate::tasks::{end_marker, format_trigger, ics_stamp, marker, rule_to_ics, split_prop, unescape, When};
use crate::vcard::{lines, Line};
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, Offset, TimeZone, Utc};
use chrono_tz::Tz;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const CONFLICT: &str = "Acara ini juga diubah di tempat lain; isi dari server yang dipakai";
const UNREADABLE: &str = "Acara ini tidak bisa dibaca";
const GONE: &str = "Kejadian ini sudah tidak ada di server";
const MAX_DEPTH: usize = 8;

enum Node {
    Prop(Line),
    Comp(Comp),
}

struct Comp {
    begin: Line,
    items: Vec<Node>,
    end: Line,
}

/// Pohon komponen dari satu VCALENDAR. None bila tidak utuh.
fn tree(text: &str) -> Option<Comp> {
    let mut stack: Vec<Comp> = Vec::new();
    let mut root = None;
    for l in lines(text) {
        if root.is_some() {
            return None;
        }
        if marker(&l.text, "BEGIN").is_some() {
            if stack.len() >= MAX_DEPTH {
                return None;
            }
            stack.push(Comp { begin: l, items: Vec::new(), end: Line::new(String::new()) });
        } else if let Some(name) = end_marker(&l.text) {
            let mut c = stack.pop().filter(|c| c.name() == name)?;
            c.end = l;
            match stack.last_mut() {
                Some(parent) => parent.items.push(Node::Comp(c)),
                None => root = Some(c),
            }
        } else {
            stack.last_mut()?.items.push(Node::Prop(l));
        }
    }
    root.filter(|r| stack.is_empty() && r.name() == "VCALENDAR")
}

impl Comp {
    fn name(&self) -> String {
        marker(&self.begin.text, "BEGIN").unwrap_or_default()
    }

    fn write(&self, out: &mut String) {
        out.push_str(&self.begin.raw);
        for n in &self.items {
            match n {
                Node::Prop(l) => out.push_str(&l.raw),
                Node::Comp(c) => c.write(out),
            }
        }
        out.push_str(&self.end.raw);
    }

    fn text(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    fn props(&self, name: &str) -> impl Iterator<Item = &Line> {
        let name = name.to_string();
        self.items.iter().filter_map(move |n| match n {
            Node::Prop(l) if l.name() == name => Some(l),
            _ => None,
        })
    }

    fn prop(&self, name: &str) -> Option<&Line> {
        self.props(name).next()
    }

    fn comps(&self) -> impl Iterator<Item = &Comp> {
        self.items.iter().filter_map(|n| match n {
            Node::Comp(c) => Some(c),
            _ => None,
        })
    }

    /// Ganti semua baris bernama `name` dengan `new`, di tempat baris pertama yang lama.
    fn set(&mut self, name: &str, new: Vec<String>) {
        let is = |n: &Node| matches!(n, Node::Prop(l) if l.name() == name);
        let at = self.items.iter().position(is).unwrap_or_else(|| self.items.iter().position(|n| matches!(n, Node::Comp(_))).unwrap_or(self.items.len()));
        self.items.retain(|n| !is(n));
        let at = at.min(self.items.len());
        self.items.splice(at..at, new.into_iter().map(|t| Node::Prop(Line::new(t))));
    }

    /// Teks yang tampil pada properti itu, sama seperti dibaca `ical.rs`.
    fn shown(&self, name: &str) -> String {
        self.prop(name).and_then(|l| split_prop(&l.text)).map(|p| unescape(p.value).trim().to_string()).unwrap_or_default()
    }

    fn set_text(&mut self, name: &str, value: &str) {
        self.set(name, if value.is_empty() { Vec::new() } else { vec![format!("{name}:{}", escape(value))] });
        // Salinan dalam bentuk lain yang isinya sudah tidak cocok.
        match name {
            "DESCRIPTION" => self.set("X-ALT-DESC", Vec::new()),
            "LOCATION" => {
                self.set("X-APPLE-STRUCTURED-LOCATION", Vec::new());
                self.set("GEO", Vec::new());
            }
            _ => {}
        }
    }
}

/// Zona untuk ditulis, dengan nama yang sudah dipakai berkasnya bila ada.
#[derive(Clone)]
struct Zone {
    tz: Option<Tz>,
    id: String,
}

impl Zone {
    fn new(tz: Option<Tz>) -> Self {
        Zone { tz, id: tz.map(|z| z.name().to_string()).unwrap_or_default() }
    }

    /// Waktu acara lama: zona yang sama tetap memakai nama lamanya.
    fn like(tz: Option<Tz>, line: Option<&Line>, r: &Reader) -> Self {
        let kept = line.and_then(|l| {
            let named = split_prop(&l.text)?.param("TZID")?.to_string();
            (r.when(&l.text)?.1 == tz).then_some(named)
        });
        Zone { id: kept.unwrap_or_else(|| Zone::new(tz).id), tz }
    }

    /// Parameter dan nilai, dari `;` atau `:` pertama.
    fn value(&self, at: NaiveDateTime, all_day: bool) -> (String, String) {
        if all_day {
            return (";VALUE=DATE".into(), at.format("%Y%m%d").to_string());
        }
        let v = at.format("%Y%m%dT%H%M%S").to_string();
        match self.tz {
            None => (String::new(), v),
            Some(Tz::UTC) => (String::new(), format!("{v}Z")),
            Some(_) if self.id.contains([':', ';', ',']) => (format!(";TZID=\"{}\"", self.id), v),
            Some(_) => (format!(";TZID={}", self.id), v),
        }
    }

    fn line(&self, name: &str, at: NaiveDateTime, all_day: bool) -> String {
        let (params, v) = self.value(at, all_day);
        format!("{name}{params}:{v}")
    }
}

/// Jadwal acara menurut form atau cache, dibandingkan sampai menit seperti di form.
#[derive(Clone)]
struct Slot {
    start: NaiveDateTime,
    length: Duration,
    zone: Option<Tz>,
    all_day: bool,
}

impl PartialEq for Slot {
    fn eq(&self, o: &Self) -> bool {
        let minute = |t: NaiveDateTime| t.and_utc().timestamp().div_euclid(60);
        self.all_day == o.all_day
            && if self.all_day {
                self.start.date() == o.start.date() && self.length.num_days() == o.length.num_days()
            } else {
                minute(self.start) == minute(o.start) && self.length.num_minutes() == o.length.num_minutes() && self.zone == o.zone
            }
    }
}

fn tz_of(name: Option<&str>) -> Option<Tz> {
    name.and_then(|z| z.trim().parse().ok())
}

impl Slot {
    fn of(e: &Event) -> Option<Slot> {
        Some(Slot { start: parse_local(&e.start)?, length: read_duration(&e.duration)?, zone: tz_of(e.time_zone.as_deref()), all_day: e.all_day })
    }

    fn wanted(i: &EventInput, machine: Option<Tz>) -> Option<Slot> {
        let at = i.start.trim();
        let start = parse_local(&if at.len() == 16 { format!("{at}:00") } else { at.to_string() })?;
        let zone = tz_of(i.time_zone.as_deref()).or(machine);
        Some(if i.all_day {
            Slot { start: start.date().and_hms_opt(0, 0, 0)?, length: parse_duration(&i.duration)?.max(Duration::days(1)), zone: None, all_day: true }
        } else {
            Slot { start, length: parse_duration(&i.duration)?, zone, all_day: false }
        })
    }

    fn end(&self) -> NaiveDateTime {
        if self.all_day {
            return self.start + Duration::days(self.length.num_days().max(1));
        }
        let end = local_to_utc(self.zone, self.start) + self.length;
        self.zone.map_or(self.start + self.length, |z| end.with_timezone(&z).naive_local())
    }

    fn write(&self, c: &mut Comp, zone: &Zone) {
        let end = self.end();
        c.set("DTSTART", vec![zone.line("DTSTART", self.start, self.all_day)]);
        c.set("DURATION", Vec::new());
        c.set("DTEND", vec![zone.line("DTEND", end, self.all_day)]);
    }

    fn rules(&self, rules: &[Rule]) -> Option<Vec<String>> {
        rules.iter().map(|r| rule_to_ics(r, Some(When { at: self.start, timed: !self.all_day }), self.zone).map(|r| format!("RRULE:{r}"))).collect()
    }
}

fn wanted_rules(i: &EventInput) -> Vec<Rule> {
    match &i.rules {
        Some(r) => r.clone(),
        None if i.repeat == "none" || i.repeat.is_empty() => Vec::new(),
        None => vec![Rule { frequency: i.repeat.clone(), interval: 1, count: i.repeat_count, ..Default::default() }],
    }
}

fn alarms(e: &Event) -> BTreeSet<(i64, Option<String>)> {
    e.alerts.iter().map(|a| (a.offset_seconds, a.absolute.clone())).collect()
}

fn set_alarm(c: &mut Comp, minutes: Option<u32>, title: &str) {
    c.items.retain(|n| !matches!(n, Node::Comp(a) if a.name() == "VALARM" && !is_email_alarm(a.items.iter().filter_map(|n| match n { Node::Prop(l) => Some(l.text.as_str()), _ => None }))));
    let Some(m) = minutes else { return };
    let props = ["ACTION:DISPLAY".to_string(), format!("DESCRIPTION:{}", escape(title)), format!("TRIGGER:{}", format_trigger(-i64::from(m)))];
    c.items.push(Node::Comp(Comp {
        begin: Line::new("BEGIN:VALARM".into()),
        items: props.into_iter().map(|t| Node::Prop(Line::new(t))).collect(),
        end: Line::new("END:VALARM".into()),
    }));
}

/// Tambah dan buang peserta. Jawaban yang tetap diundang tidak tersentuh.
fn set_people(c: &mut Comp, input: &EventInput) {
    let clean = |s: &str| s.trim().to_lowercase();
    let me = clean(&input.organizer_email);
    let now: Vec<String> = input.attendees.iter().map(|a| a.trim().to_string()).filter(|a| !a.is_empty()).collect();
    let before: BTreeSet<String> = input.attendees_before.iter().flatten().map(|a| clean(&a.email)).collect();
    let keep = |mail: &str| now.iter().any(|a| clean(a) == mail);
    let mail = |l: &Line| split_prop(&l.text).map(|p| mail_of(p.value)).unwrap_or_default();
    c.items.retain(|n| match n {
        Node::Prop(l) if l.name() == "ATTENDEE" => {
            let m = mail(l);
            m == me || keep(&m) || !before.contains(&m)
        }
        _ => true,
    });
    let there: BTreeSet<String> = c.props("ATTENDEE").map(mail).collect();
    if now.is_empty() && there.iter().all(|m| *m == me) {
        c.set("ATTENDEE", Vec::new());
        c.set("ORGANIZER", Vec::new());
        return;
    }
    if c.prop("ORGANIZER").is_none() {
        c.set("ORGANIZER", vec![format!("ORGANIZER:mailto:{me}")]);
    }
    let mut add = Vec::new();
    if !there.contains(&me) {
        add.push(format!("ATTENDEE;PARTSTAT=ACCEPTED:mailto:{me}"));
    }
    add.extend(now.iter().filter(|a| !there.contains(&clean(a))).map(|a| format!("ATTENDEE;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{a}")));
    let at = c.items.iter().rposition(|n| matches!(n, Node::Prop(l) if matches!(l.name().as_str(), "ATTENDEE" | "ORGANIZER"))).map_or(0, |i| i + 1);
    c.items.splice(at..at, add.into_iter().map(|t| Node::Prop(Line::new(t))));
}

/// Definisi zona untuk TZID yang dipakai tapi belum ada di berkas.
fn define(root: &mut Comp, zone: &Zone, year: i32) {
    let Some(tz) = zone.tz.filter(|z| *z != Tz::UTC) else { return };
    let known = root.comps().any(|c| c.name() == "VTIMEZONE" && c.shown("TZID").trim_matches('/') == zone.id.trim_matches('/'));
    if known || zone.id != tz.name() {
        return;
    }
    if let Some(c) = component(&vtimezone(tz, year)) {
        let at = root.items.iter().position(|n| matches!(n, Node::Comp(_))).unwrap_or(root.items.len());
        root.items.insert(at, Node::Comp(c));
    }
}

/// Satu komponen dari teks buatan sendiri.
fn component(text: &str) -> Option<Comp> {
    let root = tree(&format!("BEGIN:VCALENDAR\r\n{text}END:VCALENDAR\r\n"))?;
    root.items.into_iter().find_map(|n| match n {
        Node::Comp(c) => Some(c),
        _ => None,
    })
}

struct Change {
    /// Waktu setempat sebelum pergantian.
    at: NaiveDateTime,
    from: i32,
    to: i32,
}

fn offset(tz: Tz, utc: NaiveDateTime) -> i32 {
    tz.offset_from_utc_datetime(&utc).fix().local_minus_utc()
}

/// Pergantian jam di zona itu selama `years` tahun.
fn changes(tz: Tz, first: i32, years: i32) -> Vec<Change> {
    let day = |y: i32| NaiveDate::from_ymd_opt(y, 1, 1).and_then(|d| d.and_hms_opt(0, 0, 0)).unwrap_or_default();
    let (mut at, end) = (day(first), day(first + years));
    let mut out = Vec::new();
    while at < end {
        let next = at + Duration::days(1);
        let (from, to) = (offset(tz, at), offset(tz, next));
        if from != to {
            let (mut lo, mut hi) = (at, next);
            while hi - lo > Duration::seconds(1) {
                let mid = lo + (hi - lo) / 2;
                if offset(tz, mid) == from { lo = mid } else { hi = mid }
            }
            out.push(Change { at: hi + Duration::seconds(from.into()), from, to });
        }
        at = next;
    }
    out
}

fn offset_text(seconds: i32) -> String {
    let (sign, s) = (if seconds < 0 { '-' } else { '+' }, seconds.abs());
    let tail = if s % 60 == 0 { String::new() } else { format!("{:02}", s % 60) };
    format!("{sign}{:02}{:02}{tail}", s / 3600, s / 60 % 60)
}

fn nth_of(d: NaiveDate) -> i32 {
    (d.day() as i32 - 1) / 7 + 1
}

fn is_last(d: NaiveDate) -> bool {
    (d + Duration::days(7)).month() != d.month()
}

const CODES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

/// VTIMEZONE dari data zona: aturan tahunan bila polanya tetap, selain itu tiap pergantian ditulis sendiri.
fn vtimezone(tz: Tz, year: i32) -> String {
    const YEARS: i32 = 12;
    let first = year.clamp(1970, 2025);
    let list = changes(tz, first, YEARS);
    let start = NaiveDate::from_ymd_opt(first, 1, 1).and_then(|d| d.and_hms_opt(0, 0, 0)).unwrap_or_default();
    let mut out = format!("BEGIN:VTIMEZONE\r\nTZID:{}\r\n", tz.name());
    let mut part = |at: NaiveDateTime, from: i32, to: i32, rule: &str| {
        let kind = if to > from { "DAYLIGHT" } else { "STANDARD" };
        let (from, to) = (offset_text(from), offset_text(to));
        out.push_str(&format!("BEGIN:{kind}\r\nDTSTART:{}\r\nTZOFFSETFROM:{from}\r\nTZOFFSETTO:{to}\r\n{rule}END:{kind}\r\n", at.format("%Y%m%dT%H%M%S")));
    };
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).and_then(|d| d.and_hms_opt(0, 0, 0)).unwrap_or_default();
    let mut groups: BTreeMap<(u32, u32, i32, i32, String), Vec<NaiveDate>> = BTreeMap::new();
    for c in &list {
        groups.entry((c.at.month(), c.at.weekday().num_days_from_monday(), c.from, c.to, c.at.format("%H%M%S").to_string())).or_default().push(c.at.date());
    }
    let nth = |days: &[NaiveDate]| {
        if days.iter().all(|d| is_last(*d)) {
            Some(-1)
        } else {
            days.iter().all(|d| nth_of(*d) == nth_of(days[0])).then(|| nth_of(days[0]))
        }
    };
    let yearly: Option<Vec<_>> = groups.iter().map(|(k, days)| nth(days).filter(|_| days.len() == YEARS as usize).map(|n| (k, n))).collect();
    match yearly {
        Some(rules) if rules.len() == 2 => {
            for ((month, weekday, from, to, _), n) in rules {
                let Some(sample) = list.iter().find(|c| c.at.month() == *month && c.from == *from) else { continue };
                // Kejadian pertama pola ini sejak 1970.
                let day = (1..=31).filter_map(|d| NaiveDate::from_ymd_opt(1970, *month, d)).find(|d| d.weekday().num_days_from_monday() == *weekday && if n < 0 { is_last(*d) } else { nth_of(*d) == n });
                let Some(day) = day else { continue };
                part(day.and_time(sample.at.time()), *from, *to, &format!("RRULE:FREQ=YEARLY;BYMONTH={month};BYDAY={n}{}\r\n", CODES[*weekday as usize]));
            }
        }
        _ => {
            let base = offset(tz, start);
            part(epoch, base, base, "");
            for c in &list {
                part(c.at, c.from, c.to, "");
            }
        }
    }
    out.push_str("END:VTIMEZONE\r\n");
    out
}

fn stamp(c: &mut Comp, now: DateTime<Utc>) {
    for name in ["DTSTAMP", "LAST-MODIFIED"] {
        c.set(name, vec![format!("{name}:{}", ics_stamp(now))]);
    }
}

/// Acara baru.
pub fn create(input: &EventInput, uid: &str, machine: Option<Tz>, now: DateTime<Utc>) -> Result<String, String> {
    let slot = Slot::wanted(input, machine).ok_or("Waktu mulai tidak valid")?;
    let zone = Zone::new(slot.zone);
    let skeleton = format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Lettra//Calendar//EN\r\nBEGIN:VEVENT\r\nUID:{}\r\nDTSTAMP:{1}\r\nCREATED:{1}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n", escape(uid), ics_stamp(now));
    let mut root = tree(&skeleton).ok_or(UNREADABLE)?;
    let rules = slot.rules(&wanted_rules(input)).ok_or("Pengulangan ini tidak bisa disimpan")?;
    for n in &mut root.items {
        let Node::Comp(c) = n else { continue };
        slot.write(c, &zone);
        for (name, v) in [("SUMMARY", &input.title), ("LOCATION", &input.location), ("DESCRIPTION", &input.description)] {
            c.set_text(name, v.trim());
        }
        c.set("RRULE", rules.clone());
        set_excluded(c, input, &slot, &zone);
        if attendees_changed(input) {
            set_people(c, input);
        }
        set_alarm(c, input.alert_minutes, input.title.trim());
    }
    define(&mut root, &zone, slot.start.year());
    Ok(root.text())
}

fn set_excluded(c: &mut Comp, input: &EventInput, slot: &Slot, zone: &Zone) {
    let list = input.excluded.iter().filter_map(|k| parse_local(k)).map(|k| zone.line("EXDATE", k, slot.all_day)).collect();
    c.set("EXDATE", list);
}

/// Pergeseran jadwal asli kejadian saat awal serinya pindah, sama dengan `shiftKey` di layar.
struct Shift {
    from: NaiveDateTime,
    to: NaiveDateTime,
    days: i64,
}

impl Shift {
    fn apply(&self, key: NaiveDateTime) -> NaiveDateTime {
        let time = if key.time() == self.from.time() { self.to.time() } else { key.time() };
        (key.date() + Duration::days(self.days)).and_time(time)
    }
}

/// Geser EXDATE atau RDATE. Baris yang tidak terbaca dibiarkan.
fn shift_dates(c: &mut Comp, name: &str, r: &Reader, old: &Slot, new: &Slot, by: &Shift, zone: &Zone) {
    for n in &mut c.items {
        let Node::Prop(l) = n else { continue };
        if l.name() != name {
            continue;
        }
        let Some(p) = split_prop(&l.text) else { continue };
        let head = &l.text[..l.text.len() - p.value.len()];
        let dates: Option<Vec<_>> = p.value.split(',').map(|v| r.local_in(&format!("{head}{v}"), old.all_day, old.zone)).collect();
        let Some(dates) = dates.filter(|_| !p.param("VALUE").is_some_and(|v| v.eq_ignore_ascii_case("PERIOD"))) else { continue };
        let values: Vec<String> = dates.into_iter().map(|d| zone.value(by.apply(d), new.all_day).1).collect();
        *l = Line::new(format!("{name}{}:{}", zone.value(new.start, new.all_day).0, values.join(",")));
    }
}

/// Kunci kejadian dari RECURRENCE-ID, di zona seri.
fn key_of(c: &Comp, r: &Reader, all_day: bool, zone: Option<Tz>) -> Option<NaiveDateTime> {
    r.local_in(&c.prop("RECURRENCE-ID")?.text, all_day, zone)
}

/// Induk seri: VEVENT tanpa RECURRENCE-ID.
fn is_master(c: &Comp) -> bool {
    c.name() == "VEVENT" && c.prop("RECURRENCE-ID").is_none()
}

fn events_mut(root: &mut Comp) -> impl Iterator<Item = &mut Comp> {
    root.items.iter_mut().filter_map(|n| match n {
        Node::Comp(c) if c.name() == "VEVENT" => Some(c),
        _ => None,
    })
}

fn part_key(id: &str) -> Option<&str> {
    id.split_once('#').map(|(_, k)| k)
}

/// Keadaan seri di berkas: apakah seharian dan zonanya, untuk membaca RECURRENCE-ID.
fn series(root: &Comp, r: &Reader) -> Option<(bool, Option<Tz>)> {
    let line = root.comps().find(|c| is_master(c))?.prop("DTSTART")?;
    let (w, zone) = r.when(&line.text)?;
    Some((!w.timed, zone))
}

/// Posisi VEVENT yang dituju di antara VEVENT lain.
fn position(root: &Comp, key: Option<&str>, r: &Reader) -> Option<usize> {
    let at = series(root, r);
    root.comps().filter(|c| c.name() == "VEVENT").position(|c| match key {
        None => is_master(c),
        Some(k) => {
            let (all_day, zone) = at.or_else(|| {
                let (w, zone) = r.when(&c.prop("DTSTART")?.text)?;
                Some((!w.timed, zone))
            }).unwrap_or_default();
            key_of(c, r, all_day, zone).is_some_and(|t| format_local(t) == k)
        }
    })
}

/// Parameter dan nilai untuk waktu `at`, dalam bentuk yang sama dengan DTSTART acara itu.
fn like_start(c: &Comp, at: NaiveDateTime) -> Option<String> {
    let text = &c.prop("DTSTART")?.text;
    let p = split_prop(text)?;
    let head = &text[p.name.len()..text.len() - p.value.len()];
    let value = match p.value.trim() {
        v if v.len() == 8 => at.format("%Y%m%d").to_string(),
        v => format!("{}{}", at.format("%Y%m%dT%H%M%S"), if v.ends_with(['Z', 'z']) { "Z" } else { "" }),
    };
    Some(format!("{head}{value}"))
}

/// Induk seri di berkas itu, bila aturannya memang menghasilkan kejadian `key` yang belum dihapus atau dipisah.
fn series_with(text: &str, key: &str, machine: Option<Tz>) -> Option<(Event, NaiveDateTime)> {
    let m = crate::ical::parse(text, "x", "", "", machine).into_iter().find(|e| part_key(&e.id).is_none())?;
    let at = parse_local(key)?;
    let near = Utc.from_utc_datetime(&at);
    let found = crate::recurrence::expand_in(&m, near - Duration::days(2), near + Duration::days(2), machine).iter().any(|o| o.recurring && o.local_start == key);
    found.then_some((m, at))
}

/// Pisahkan satu kejadian dari serinya menjadi VEVENT sendiri, dengan isi yang masih sama.
fn detach(text: &str, key: &str, machine: Option<Tz>) -> Option<String> {
    let (m, at) = series_with(text, key, machine)?;
    let mut root = tree(text)?;
    let place = root.items.iter().position(|n| matches!(n, Node::Comp(c) if is_master(c)))?;
    let Node::Comp(master) = &root.items[place] else { return None };
    let mut c = component(&master.text())?;
    let start = like_start(&c, at)?;
    let end = like_start(&c, Slot { start: at, ..Slot::of(&m)? }.end())?;
    for name in ["RRULE", "RDATE", "EXDATE", "EXRULE"] {
        c.set(name, Vec::new());
    }
    c.set("DTSTART", vec![format!("DTSTART{start}")]);
    if c.prop("DTEND").is_some() {
        c.set("DTEND", vec![format!("DTEND{end}")]);
    }
    c.set("RECURRENCE-ID", vec![format!("RECURRENCE-ID{start}")]);
    root.items.insert(place + 1, Node::Comp(c));
    Some(root.text())
}

fn same_text(a: &str, b: &str) -> bool {
    a.replace("\r\n", "\n").trim() == b.replace("\r\n", "\n").trim()
}

/// Terapkan suntingan pengguna pada teks dari server. `before` = acara yang dilihat pengguna saat menyunting.
/// Bagian yang juga diganti di tempat lain dengan isi berbeda ditolak.
pub fn edit(original: &str, id: &str, before: &Event, input: &EventInput, machine: Option<Tz>, now: DateTime<Utc>) -> Result<String, String> {
    let key = part_key(id);
    let detached = key.and_then(|k| detach(original, k, machine));
    let text = detached.as_deref().unwrap_or(original);
    let (_, zones): (_, HashMap<String, Tz>) = blocks(text);
    let r = Reader { zones: &zones, machine };
    let there = crate::ical::parse(text, "x", "", "", machine).into_iter().find(|e| part_key(&e.id) == key).ok_or(GONE)?;
    let mut root = tree(text).ok_or(UNREADABLE)?;
    let target = position(&root, key, &r).ok_or(GONE)?;
    let want = Slot::wanted(input, machine).ok_or("Waktu mulai tidak valid")?;
    let (old, seen) = (Slot::of(&there).ok_or(UNREADABLE)?, Slot::of(before).ok_or(UNREADABLE)?);
    let whole = key.is_none();
    let (mut touched, mut notable) = (false, false);

    // ---------- teks ----------
    for (name, was, has, new) in [
        ("SUMMARY", &before.title, &there.title, &input.title),
        ("LOCATION", &before.location, &there.location, &input.location),
        ("DESCRIPTION", &before.description, &there.description, &input.description),
    ] {
        if same_text(new, was) || same_text(new, has) {
            continue;
        }
        if !same_text(has, was) {
            return Err(CONFLICT.into());
        }
        for (i, c) in events_mut(&mut root).enumerate() {
            // Kejadian yang teksnya sama dengan serinya ikut berubah.
            if i == target || (whole && same_text(&c.shown(name), has)) {
                c.set_text(name, new.trim());
            }
        }
        touched = true;
        notable |= name == "LOCATION";
    }

    // ---------- jadwal ----------
    let moved = want != seen && want != old;
    if moved && old != seen {
        return Err(CONFLICT.into());
    }
    let zone = {
        let line = root.comps().filter(|c| c.name() == "VEVENT").nth(target).and_then(|c| c.prop("DTSTART"));
        Zone::like(if moved { want.zone } else { old.zone }, line, &r)
    };
    let slot = if moved { want.clone() } else { old.clone() };
    let rules = wanted_rules(input);
    let (now_rules, new_rules) = (old.rules(&there.rules), slot.rules(&rules));
    let change = match input.recurrence {
        _ if !whole => RecurrenceChange::Keep,
        Some(c) => c,
        None if now_rules == new_rules => RecurrenceChange::Keep,
        None => RecurrenceChange::Replace,
    };
    if change != RecurrenceChange::Keep && now_rules != new_rules && now_rules != seen.rules(&before.rules) {
        return Err(CONFLICT.into());
    }
    if moved {
        let follows = matches!((there.rules.as_slice(), there.rules_partial), ([one], false) if one.by_day.is_empty() || rules.first().is_some_and(|n| n.by_day != one.by_day));
        let by = Shift { from: old.start, to: want.start, days: if follows { (want.start.date() - old.start.date()).num_days() } else { 0 } };
        for (i, c) in events_mut(&mut root).enumerate() {
            if i == target {
                want.write(c, &zone);
                if whole {
                    for name in ["EXDATE", "RDATE"] {
                        shift_dates(c, name, &r, &old, &want, &by, &zone);
                    }
                }
            } else if let Some(k) = whole.then(|| key_of(c, &r, old.all_day, old.zone)).flatten() {
                let to = by.apply(k);
                // Kejadian yang jamnya tidak pernah dipindah mengikuti jam baru serinya.
                let own = c.prop("DTSTART").and_then(|l| Some((r.local_in(&l.text, old.all_day, old.zone)?, r.when(&l.text)?.0.timed)));
                if own == Some((k, !old.all_day)) {
                    let length = length_of(c, &r).filter(|l| *l != old.length).filter(|_| old.all_day == want.all_day).unwrap_or(want.length);
                    Slot { start: to, length, ..want.clone() }.write(c, &zone);
                }
                c.set("RECURRENCE-ID", vec![zone.line("RECURRENCE-ID", to, want.all_day)]);
            }
        }
        define(&mut root, &zone, want.start.year());
        (touched, notable) = (true, true);
    }

    // ---------- pengulangan ----------
    // Batas akhir ditulis dalam UTC atau tanggal, jadi ikut bentuk jadwal yang baru.
    let until = moved && !there.rules_partial && there.rules.iter().any(|r| r.until.is_some());
    let lines = match change {
        RecurrenceChange::Keep if until => Some(slot.rules(&there.rules)),
        RecurrenceChange::Keep => None,
        _ => Some(new_rules),
    };
    if let Some(lines) = lines {
        let lines = lines.ok_or("Pengulangan ini tidak bisa disimpan")?;
        let replace = change == RecurrenceChange::Replace;
        if replace {
            root.items.retain(|n| !matches!(n, Node::Comp(c) if c.name() == "VEVENT" && c.prop("RECURRENCE-ID").is_some()));
        }
        for c in events_mut(&mut root).filter(|c| is_master(c)) {
            c.set("RRULE", lines.clone());
            if replace {
                c.set("EXRULE", Vec::new());
                c.set("RDATE", Vec::new());
                set_excluded(c, input, &slot, &zone);
            }
        }
        (touched, notable) = (true, true);
    }

    // ---------- pengingat ----------
    let alert: BTreeSet<_> = input.alert_minutes.iter().map(|m| (-i64::from(*m) * 60, None)).collect();
    let (has, was) = (alarms(&there), alarms(before));
    if input.alert_changed != Some(false) && alert != has && alert != was {
        if has != was {
            return Err(CONFLICT.into());
        }
        let quiet = |c: &Comp| crate::ical::parse(&format!("BEGIN:VCALENDAR\r\n{}END:VCALENDAR\r\n", c.text()), "x", "", "", machine).first().map(alarms);
        for (i, c) in events_mut(&mut root).enumerate() {
            if i == target && !whole || whole && (is_master(c) || quiet(c).as_ref() == Some(&has)) {
                set_alarm(c, input.alert_minutes, input.title.trim());
            }
        }
        touched = true;
    }

    // ---------- peserta ----------
    let mine = there.organizer_email.is_empty() || there.organizer_email.eq_ignore_ascii_case(input.organizer_email.trim());
    if mine && attendees_changed(input) {
        for (i, c) in events_mut(&mut root).enumerate() {
            if whole || i == target {
                set_people(c, input);
            }
        }
        (touched, notable) = (true, true);
    }

    if !touched {
        return Ok(original.to_string());
    }
    for (i, c) in events_mut(&mut root).enumerate() {
        if !(whole || i == target) {
            continue;
        }
        stamp(c, now);
        if notable && (c.prop("ORGANIZER").is_some() || c.prop("SEQUENCE").is_some()) {
            let n: u64 = c.shown("SEQUENCE").parse().unwrap_or(0);
            c.set("SEQUENCE", vec![format!("SEQUENCE:{}", n.saturating_add(1))]);
        }
    }
    Ok(root.text())
}

fn length_of(c: &Comp, r: &Reader) -> Option<Duration> {
    let (start, zone) = r.when(&c.prop("DTSTART")?.text)?;
    if let Some(l) = c.prop("DTEND") {
        let (end, end_zone) = r.when(&l.text)?;
        return Some(local_to_utc(end_zone, end.at) - local_to_utc(zone, start.at));
    }
    crate::tasks::parse_trigger(&c.shown("DURATION")).map(Duration::minutes)
}

/// Hapus satu kejadian dari serinya. None: tidak ada lagi yang tersisa, berkasnya dihapus saja.
pub fn remove(text: &str, id: &str, machine: Option<Tz>, now: DateTime<Utc>) -> Result<Option<String>, String> {
    let Some(key) = part_key(id) else { return Ok(None) };
    let (_, zones) = blocks(text);
    let r = Reader { zones: &zones, machine };
    let mut root = tree(text).ok_or(UNREADABLE)?;
    let Some(at) = position(&root, Some(key), &r) else {
        // Belum pernah dipisah: cukup dikecualikan dari serinya.
        let Some((_, at)) = series_with(text, key, machine) else { return Ok(Some(text.to_string())) };
        for c in events_mut(&mut root).filter(|c| is_master(c)) {
            let Some(when) = like_start(c, at) else { return Err(UNREADABLE.into()) };
            let all = c.props("EXDATE").map(|l| l.text.clone()).chain([format!("EXDATE{when}")]).collect();
            c.set("EXDATE", all);
            stamp(c, now);
        }
        return Ok(Some(root.text()));
    };
    let mut rid = None;
    let mut n = 0;
    root.items.retain(|item| {
        let Node::Comp(c) = item else { return true };
        if c.name() != "VEVENT" {
            return true;
        }
        n += 1;
        if n - 1 == at {
            rid = c.prop("RECURRENCE-ID").map(|l| l.text.clone());
        }
        n - 1 != at
    });
    let rid = rid.ok_or(GONE)?;
    let p = split_prop(&rid).ok_or(UNREADABLE)?;
    let params = &rid[p.name.len()..];
    let mut left = false;
    for c in events_mut(&mut root) {
        left = true;
        if is_master(c) {
            // Tanpa ini kejadian aslinya muncul lagi di jam semula.
            let mut all: Vec<String> = c.props("EXDATE").map(|l| l.text.clone()).collect();
            all.push(format!("EXDATE{params}"));
            c.set("EXDATE", all);
            stamp(c, now);
        }
    }
    Ok(left.then(|| root.text()))
}

/// Tandai supaya server tidak mengirim apa pun kepada peserta (RFC 6638 7.1).
pub fn silence(text: &str) -> Option<String> {
    let mut root = tree(text)?;
    for c in events_mut(&mut root) {
        for n in &mut c.items {
            let Node::Prop(l) = n else { continue };
            if l.name() != "ATTENDEE" || split_prop(&l.text).is_some_and(|p| p.param("SCHEDULE-AGENT").is_some_and(|v| v.eq_ignore_ascii_case("NONE"))) {
                continue;
            }
            let rest: String = strip_param(&l.text["ATTENDEE".len()..], "SCHEDULE-AGENT");
            *l = Line::new(format!("ATTENDEE;SCHEDULE-AGENT=NONE{rest}"));
        }
    }
    Some(root.text())
}

/// Buang satu parameter dari `;A=1;B=2:nilai`.
fn strip_param(tail: &str, name: &str) -> String {
    let (mut quoted, mut cuts) = (false, vec![]);
    let mut colon = tail.len();
    for (i, ch) in tail.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            ';' if !quoted => cuts.push(i),
            ':' if !quoted => {
                colon = i;
                break;
            }
            _ => {}
        }
    }
    cuts.push(colon);
    let kept: String = cuts.windows(2).map(|w| &tail[w[0]..w[1]]).filter(|p| !p[1..].split('=').next().is_some_and(|n| n.eq_ignore_ascii_case(name))).collect();
    format!("{kept}{}", &tail[colon..])
}

/// Pecah berkas .ics menjadi satu berkas per acara (uid, isi), seperti yang diminta CalDAV.
/// `me`: rapat buatan sendiri tidak mengirim undangan ulang.
pub fn split(text: &str, me: &str) -> Result<Vec<(String, String)>, String> {
    let text = text.trim_start_matches('\u{feff}');
    let root = tree(text).ok_or("Berkas ini bukan kalender yang utuh")?;
    let head: String = root.items.iter().filter_map(|n| match n {
        Node::Prop(l) if matches!(l.name().as_str(), "VERSION" | "PRODID" | "CALSCALE") => Some(l.raw.as_str()),
        _ => None,
    }).collect();
    let zones: Vec<(String, String)> = root.comps().filter(|c| c.name() == "VTIMEZONE").map(|c| (c.shown("TZID"), c.text())).collect();
    let mut order: Vec<String> = Vec::new();
    let mut bodies: HashMap<String, String> = HashMap::new();
    for (n, c) in root.comps().filter(|c| c.name() == "VEVENT").enumerate() {
        let uid = c.shown("UID");
        // Acara tanpa UID berdiri sendiri; UID-nya dibuat dari isinya supaya impor ulang tetap dikenali.
        let (uid, body) = if uid.is_empty() {
            use sha2::{Digest, Sha256};
            let body = c.text();
            let h: String = Sha256::digest(format!("{n}{body}")).iter().take(16).map(|b| format!("{b:02x}")).collect();
            let named = body.replacen(&c.begin.raw, &format!("{}UID:{h}@lettra\r\n", c.begin.raw), 1);
            (format!("{h}@lettra"), named)
        } else {
            (uid, c.text())
        };
        if !bodies.contains_key(&uid) {
            order.push(uid.clone());
        }
        bodies.entry(uid).or_default().push_str(&body);
    }
    Ok(order.into_iter().filter_map(|uid| {
        let body = bodies.remove(&uid)?;
        let used: String = zones.iter().filter(|(id, _)| body.contains(id.as_str())).map(|(_, t)| t.as_str()).collect();
        let whole = format!("BEGIN:VCALENDAR\r\n{head}{used}{body}END:VCALENDAR\r\n");
        let own = crate::ical::parse(&whole, "x", "", "", None).iter().any(|e| e.organizer_email.eq_ignore_ascii_case(me));
        Some((uid, if own { silence(&whole)? } else { whole }))
    }).collect())
}

#[path = "ical_reply.rs"]
pub mod reply;

#[cfg(test)]
#[path = "ical_edit_tests.rs"]
mod tests;
