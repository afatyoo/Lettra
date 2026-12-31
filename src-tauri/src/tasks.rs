//! Tugas: satu tugas disimpan sebagai satu email berisi VCALENDAR dengan satu VTODO.
//! Modul ini murni (tanpa jaringan dan penyimpanan).

use crate::calendar::{Event, Rule};
use crate::pst::encode_word;
use crate::recurrence::{expand, format_local, local_to_utc, parse_local, weekday_code};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, SecondsFormat, Utc, Weekday};
use chrono_tz::Tz;
use mail_parser::{HeaderForm, MessageParser, MimeHeaders};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MAX_TITLE: usize = 200;
/// Tugas tanpa jam dianggap jatuh tempo pukul 09:00 untuk pengingat.
const DATE_ONLY_MINUTES: i64 = 9 * 60;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Task {
    /// Identitas tetap (UID VTODO).
    pub uid: String,
    /// Id email di server, kosong selama belum diunggah.
    pub id: String,
    pub title: String,
    pub notes: String,
    /// "YYYY-MM-DD" atau waktu lokal "YYYY-MM-DDTHH:MM:SS".
    pub due: Option<String>,
    pub start: Option<String>,
    /// Zona IANA, hanya untuk waktu yang memakai jam.
    pub time_zone: Option<String>,
    /// high, normal, low.
    pub priority: String,
    /// todo, doing, done.
    pub status: String,
    pub percent: u32,
    pub completed_at: Option<String>,
    pub list: String,
    pub rule: Option<Rule>,
    /// Menit sebelum jatuh tempo; tanpa jam dihitung dari pukul 09:00 lokal.
    pub alert_minutes: Option<u32>,
    pub parent: Option<String>,
    pub order: i64,
    /// Message-ID email asal, tanpa <>.
    pub email_id: Option<String>,
    pub created: String,
    pub updated: String,
    /// Baris VTODO yang tidak dikenal, disimpan apa adanya (sudah di-unfold).
    pub extra: Vec<String>,
}

// ---------- Waktu ----------

/// Tanggal saja (timed = false, pukul 00:00) atau waktu lokal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct When {
    pub at: NaiveDateTime,
    pub timed: bool,
}

impl When {
    fn format(&self) -> String {
        if self.timed { format_local(self.at) } else { self.at.format("%Y-%m-%d").to_string() }
    }
}

fn matches_shape(s: &str, shape: &str) -> bool {
    s.len() == shape.len() && s.bytes().zip(shape.bytes()).all(|(c, p)| if p == b'0' { c.is_ascii_digit() } else { c == p })
}

fn midnight(d: NaiveDate) -> NaiveDateTime {
    d.and_time(chrono::NaiveTime::MIN)
}

fn parse_when(s: &str) -> Option<When> {
    if matches_shape(s, "0000-00-00") {
        return Some(When { at: midnight(NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?), timed: false });
    }
    matches_shape(s, "0000-00-00T00:00:00").then(|| parse_local(s)).flatten().map(|at| When { at, timed: true })
}

/// Batas akhir pengulangan; tanggal saja berarti sampai akhir hari itu.
fn parse_until(s: &str) -> Option<NaiveDateTime> {
    let w = parse_when(s.trim().trim_end_matches('Z'))?;
    Some(if w.timed { w.at } else { end_of_day(w.at.date()) })
}

fn end_of_day(d: NaiveDate) -> NaiveDateTime {
    midnight(d) + Duration::seconds(86_399)
}

fn parse_stamp(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s.trim()).ok().map(|d| d.with_timezone(&Utc))
}

fn format_stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn zone_of(t: &Task) -> Option<Tz> {
    t.time_zone.as_deref()?.trim().parse().ok()
}

fn machine_zone() -> Option<Tz> {
    iana_time_zone::get_timezone().ok()?.parse().ok()
}

/// Saat jatuh tempo. Tanpa jam: pukul 09:00 di zona komputer ini.
pub fn due_at(t: &Task) -> Option<DateTime<Utc>> {
    due_at_in(t, machine_zone())
}

fn due_at_in(t: &Task, local: Option<Tz>) -> Option<DateTime<Utc>> {
    let due = parse_when(t.due.as_deref()?)?;
    Some(if due.timed {
        local_to_utc(zone_of(t).or(local), due.at)
    } else {
        local_to_utc(local, due.at + Duration::minutes(DATE_ONLY_MINUTES))
    })
}

// ---------- Pemeriksaan ----------

/// Aturan yang bisa dihitung tanpa melewati batas tanggal.
fn rule_ok(r: &Rule) -> bool {
    let max = match r.frequency.as_str() {
        "daily" | "weekly" => 1000,
        "monthly" => 600,
        "yearly" => 50,
        _ => return false,
    };
    r.interval <= max && r.nth.is_none_or(|n| n == -1 || (1..=5).contains(&n))
}

pub fn validate(t: &Task) -> Result<(), String> {
    let title = t.title.trim();
    if title.is_empty() {
        return Err("Judul tugas harus diisi".into());
    }
    if title.chars().count() > MAX_TITLE {
        return Err(format!("Judul paling banyak {MAX_TITLE} karakter"));
    }
    if t.due.as_deref().is_some_and(|d| parse_when(d).is_none()) {
        return Err("Tanggal jatuh tempo tidak valid".into());
    }
    if t.start.as_deref().is_some_and(|d| parse_when(d).is_none()) {
        return Err("Tanggal mulai tidak valid".into());
    }
    if let Some(zone) = t.time_zone.as_deref().filter(|_| zone_of(t).is_none()) {
        return Err(format!("Zona waktu tidak dikenal: {zone}"));
    }
    if let Some(parent) = &t.parent {
        if *parent == t.uid {
            return Err("Tugas tidak bisa menjadi subtugas dirinya sendiri".into());
        }
        if t.rule.is_some() {
            return Err("Subtugas tidak bisa berulang".into());
        }
    }
    if t.rule.as_ref().is_some_and(|r| !rule_ok(r)) {
        return Err("Pilihan pengulangan tidak dikenal".into());
    }
    Ok(())
}

// ---------- Baris iCalendar ----------

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.replace("\r\n", "\n").replace('\r', "\n").chars() {
        match c {
            '\\' | ';' | ',' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Pisahkan nilai TEXT pada koma yang tidak di-escape, sekaligus buka escape-nya.
fn unescape_list(s: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        let last = out.len() - 1;
        match c {
            '\\' => match chars.next() {
                Some('n' | 'N') => out[last].push('\n'),
                Some(other) => out[last].push(other),
                None => out[last].push('\\'),
            },
            ',' => out.push(String::new()),
            c => out[last].push(c),
        }
    }
    out
}

/// Koma tanpa escape dalam teks biasa tetap dianggap bagian teks.
pub(crate) fn unescape(s: &str) -> String {
    unescape_list(s).join(",")
}

/// Lipat baris pada 75 oktet tanpa memotong karakter UTF-8.
fn push_line(out: &mut String, line: &str) {
    let mut used = 0;
    for c in line.chars() {
        if used + c.len_utf8() > 75 {
            out.push_str("\r\n ");
            used = 1;
        }
        out.push(c);
        used += c.len_utf8();
    }
    out.push_str("\r\n");
}

pub(crate) fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        match (line.strip_prefix([' ', '\t']), out.last_mut()) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ => out.push(line.to_string()),
        }
    }
    out.retain(|l| !l.trim().is_empty());
    out
}

pub(crate) struct Prop<'a> {
    pub name: String,
    pub params: Vec<(String, String)>,
    pub value: &'a str,
}

impl Prop<'_> {
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    fn is_parent(&self) -> bool {
        self.name == "RELATED-TO" && self.param("RELTYPE").is_none_or(|r| r.eq_ignore_ascii_case("PARENT"))
    }
}

/// NAMA;PARAM="nilai":isi. Titik dua dan titik koma di dalam kutip diabaikan.
pub(crate) fn split_prop(line: &str) -> Option<Prop<'_>> {
    let mut quoted = false;
    let mut cuts = Vec::new();
    let mut colon = None;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => cuts.push(i),
            ':' if !quoted => {
                colon = Some(i);
                break;
            }
            _ => {}
        }
    }
    let colon = colon?;
    cuts.push(colon);
    let name = &line[..cuts[0]];
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return None;
    }
    let params = cuts
        .windows(2)
        .filter_map(|w| line[w[0] + 1..w[1]].split_once('='))
        .map(|(n, v)| (n.trim().to_ascii_uppercase(), v.trim().trim_matches('"').to_string()))
        .collect();
    Some(Prop { name: name.to_ascii_uppercase(), params, value: &line[colon + 1..] })
}

/// Nama komponen bila baris adalah BEGIN:X atau END:X.
pub(crate) fn marker(line: &str, word: &str) -> Option<String> {
    let p = split_prop(line)?;
    (p.name == word).then(|| p.value.trim().to_ascii_uppercase())
}

pub(crate) fn end_marker(line: &str) -> Option<String> {
    marker(line, "END")
}

// ---------- Nilai iCalendar ----------

pub(crate) fn parse_ics_when(p: &Prop) -> Option<(When, Option<Tz>)> {
    let v = p.value.trim();
    if matches_shape(v, "00000000") {
        return Some((When { at: midnight(NaiveDate::parse_from_str(v, "%Y%m%d").ok()?), timed: false }, None));
    }
    let utc = v.ends_with('Z');
    let body = v.strip_suffix('Z').unwrap_or(v);
    if !matches_shape(body, "00000000T000000") {
        return None;
    }
    let at = NaiveDateTime::parse_from_str(body, "%Y%m%dT%H%M%S").ok()?;
    let zone = if utc { Some(Tz::UTC) } else { p.param("TZID").and_then(|z| z.trim_start_matches('/').parse().ok()) };
    Some((When { at, timed: true }, zone))
}

fn parse_ics_stamp(p: &Prop) -> Option<String> {
    let (w, zone) = parse_ics_when(p)?;
    Some(format_stamp(local_to_utc(zone, w.at)))
}

pub(crate) fn ics_stamp(t: DateTime<Utc>) -> String {
    t.format("%Y%m%dT%H%M%SZ").to_string()
}

fn when_line(name: &str, w: When, zone: Option<Tz>) -> String {
    if !w.timed {
        return format!("{name};VALUE=DATE:{}", w.at.format("%Y%m%d"));
    }
    let v = w.at.format("%Y%m%dT%H%M%S");
    match zone {
        Some(Tz::UTC) => format!("{name}:{v}Z"),
        Some(z) => format!("{name};TZID={}:{v}", z.name()),
        None => format!("{name}:{v}"),
    }
}

/// Durasi RFC 5545 dalam menit (dibulatkan ke bawah), boleh negatif.
pub(crate) fn parse_trigger(s: &str) -> Option<i64> {
    let s = s.trim().to_ascii_uppercase();
    let (sign, rest) = match s.strip_prefix('-') {
        Some(r) => (-1, r),
        None => (1, s.strip_prefix('+').unwrap_or(&s)),
    };
    let rest = rest.strip_prefix('P')?;
    let mut seconds: i64 = 0;
    let mut number = String::new();
    let mut in_time = false;
    let mut seen = false;
    for c in rest.chars() {
        let unit = match (c, in_time) {
            ('0'..='9', _) => {
                number.push(c);
                continue;
            }
            ('T', false) if number.is_empty() => {
                in_time = true;
                continue;
            }
            ('W', false) => 604_800,
            ('D', false) => 86_400,
            ('H', true) => 3600,
            ('M', true) => 60,
            ('S', true) => 1,
            _ => return None,
        };
        seconds = number.parse::<i64>().ok()?.checked_mul(unit)?.checked_add(seconds)?;
        number.clear();
        seen = true;
    }
    (seen && number.is_empty()).then_some((sign * seconds).div_euclid(60))
}

pub(crate) fn format_trigger(minutes: i64) -> String {
    let sign = if minutes < 0 { "-" } else { "" };
    let (h, m) = (minutes.abs() / 60, minutes.abs() % 60);
    match (h, m) {
        (0, m) => format!("{sign}PT{m}M"),
        (h, 0) => format!("{sign}PT{h}H"),
        (h, m) => format!("{sign}PT{h}H{m}M"),
    }
}

/// Jarak titik hitung pengingat dari DUE: 09:00 untuk tugas tanpa jam.
fn alert_base(due: Option<When>) -> i64 {
    if due.is_some_and(|d| !d.timed) { DATE_ONLY_MINUTES } else { 0 }
}

/// Menit sebelum jatuh tempo dari satu VALARM; None bila bentuknya tidak bisa dipakai.
fn parse_alarm(block: &[String], due: Option<When>, start: Option<When>) -> Option<u32> {
    let props: Vec<Prop> = block.iter().filter_map(|l| split_prop(l)).collect();
    let action = props.iter().find(|p| p.name == "ACTION").map(|p| p.value.trim().to_ascii_uppercase());
    if !matches!(action.as_deref(), None | Some("DISPLAY" | "AUDIO")) {
        return None;
    }
    let trigger = props.iter().find(|p| p.name == "TRIGGER")?;
    let mut offset = parse_trigger(trigger.value)?;
    let from_end = trigger.param("RELATED").is_some_and(|r| r.eq_ignore_ascii_case("END"));
    if let (false, Some(d), Some(s)) = (from_end, due, start) {
        offset = offset.checked_sub((d.at - s.at).num_minutes())?;
    }
    u32::try_from(alert_base(due).checked_sub(offset)?).ok()
}

// ---------- RRULE ----------

const DAYS: [Weekday; 7] = [Weekday::Mon, Weekday::Tue, Weekday::Wed, Weekday::Thu, Weekday::Fri, Weekday::Sat, Weekday::Sun];

fn day_code(s: &str) -> Option<String> {
    let low = s.trim().to_ascii_lowercase();
    DAYS.iter().map(|d| weekday_code(*d)).find(|c| *c == low).map(str::to_string)
}

pub(crate) fn rule_to_ics(r: &Rule, due: Option<When>, zone: Option<Tz>) -> Option<String> {
    if !rule_ok(r) {
        return None;
    }
    let mut out = format!("FREQ={}", r.frequency.to_ascii_uppercase());
    if r.interval > 1 {
        out.push_str(&format!(";INTERVAL={}", r.interval));
    }
    if let Some(n) = r.count.filter(|n| *n > 0) {
        out.push_str(&format!(";COUNT={n}"));
    } else if let Some(until) = r.until.as_deref().and_then(parse_until) {
        out.push_str(&match (due.is_some_and(|d| d.timed), zone) {
            (false, _) => format!(";UNTIL={}", until.format("%Y%m%d")),
            (true, Some(z)) => format!(";UNTIL={}", ics_stamp(local_to_utc(Some(z), until))),
            (true, None) => format!(";UNTIL={}", until.format("%Y%m%dT%H%M%S")),
        });
    }
    let days: Vec<String> = r.by_day.iter().filter_map(|d| day_code(d)).map(|d| d.to_ascii_uppercase()).collect();
    let by_month = matches!(r.frequency.as_str(), "monthly" | "yearly");
    match (r.nth, days.as_slice()) {
        (_, []) => {}
        (Some(n), list) if by_month => {
            if let (true, Some(d)) = (r.frequency == "yearly", due) {
                out.push_str(&format!(";BYMONTH={}", d.at.month()));
            }
            match list {
                [day] => out.push_str(&format!(";BYDAY={n}{day}")),
                many => out.push_str(&format!(";BYDAY={};BYSETPOS={n}", many.join(","))),
            }
        }
        (_, list) if r.frequency == "weekly" => out.push_str(&format!(";BYDAY={}", list.join(","))),
        _ => {}
    }
    Some(out)
}

/// None bila ada bagian yang tidak bisa diwakili Rule; barisnya lalu disimpan di extra.
pub(crate) fn rule_from_ics(value: &str, due: Option<When>, zone: Option<Tz>) -> Option<Rule> {
    let mut r = Rule { interval: 1, ..Default::default() };
    let mut days: Vec<(Option<i32>, String)> = Vec::new();
    let mut setpos: Option<i32> = None;
    let mut month: Option<u32> = None;
    let mut month_day: Option<u32> = None;
    for part in value.trim().split(';').filter(|p| !p.is_empty()) {
        let (key, v) = part.split_once('=')?;
        match key.trim().to_ascii_uppercase().as_str() {
            "FREQ" => r.frequency = v.trim().to_ascii_lowercase(),
            "INTERVAL" => r.interval = v.trim().parse().ok().filter(|n| *n > 0)?,
            "COUNT" => r.count = Some(v.trim().parse().ok().filter(|n| *n > 0)?),
            "UNTIL" => {
                let (w, utc) = parse_ics_when(&Prop { name: String::new(), params: vec![], value: v })?;
                let local = match (w.timed, utc, zone) {
                    (false, ..) => end_of_day(w.at.date()),
                    (true, Some(_), Some(z)) => w.at.and_utc().with_timezone(&z).naive_local(),
                    _ => w.at,
                };
                r.until = Some(format_local(local));
            }
            "BYDAY" => {
                for d in v.split(',').map(str::trim) {
                    let cut = d.len().checked_sub(2).filter(|i| d.is_char_boundary(*i))?;
                    let n = if cut == 0 { None } else { Some(d[..cut].parse().ok()?) };
                    let entry = (n, day_code(&d[cut..])?);
                    if !days.contains(&entry) {
                        days.push(entry);
                    }
                }
            }
            "BYSETPOS" => setpos = Some(v.trim().parse().ok()?),
            "BYMONTH" => month = Some(v.trim().parse().ok()?),
            "BYMONTHDAY" => month_day = Some(v.trim().parse().ok()?),
            "WKST" => {}
            _ => return None,
        }
    }
    let prefix = days.iter().find_map(|d| d.0);
    if prefix.is_some() && (days.len() > 1 || setpos.is_some()) {
        return None;
    }
    r.nth = prefix.or(setpos);
    r.by_day = days.into_iter().map(|d| d.1).collect();

    if month_day.is_some() && (!r.by_day.is_empty() || due.map(|d| d.at.day()) != month_day) {
        return None;
    }
    if month.is_some() && due.map(|d| d.at.month()) != month {
        return None;
    }
    let plain = month.is_none() && month_day.is_none();
    match r.frequency.as_str() {
        "daily" if plain && r.nth.is_none() => {
            if !r.by_day.is_empty() {
                // Harian pada hari tertentu sama dengan mingguan pada hari itu.
                if r.interval != 1 {
                    return None;
                }
                r.frequency = "weekly".into();
            }
        }
        "weekly" if plain && r.nth.is_none() => {}
        "monthly" if month.is_none() && r.nth.is_some() != r.by_day.is_empty() => {}
        // Tanpa BYMONTH, "Selasa kedua" berarti dalam setahun, bukan dalam sebulan.
        "yearly" if r.nth.is_some() != r.by_day.is_empty() && (r.nth.is_none() || month.is_some() || due.is_none()) => {}
        _ => return None,
    }
    rule_ok(&r).then_some(r)
}

// ---------- Membaca ----------

/// Blok di dalam VTODO pertama: satu baris properti, atau satu subkomponen utuh.
fn todo_blocks(text: &str) -> Option<Vec<Vec<String>>> {
    let mut lines = unfold(text).into_iter().skip_while(|l| marker(l, "BEGIN").as_deref() != Some("VTODO")).skip(1);
    let mut blocks = Vec::new();
    loop {
        let line = lines.next()?;
        if marker(&line, "END").as_deref() == Some("VTODO") {
            return Some(blocks);
        }
        let mut depth = usize::from(marker(&line, "BEGIN").is_some());
        let mut block = vec![line];
        while depth > 0 {
            let line = lines.next()?;
            if marker(&line, "BEGIN").is_some() {
                depth += 1;
            } else if marker(&line, "END").is_some() {
                depth -= 1;
            }
            block.push(line);
        }
        blocks.push(block);
    }
}

/// Header X- dibaca mentah oleh mail-parser, jadi encoded-word didekode di sini.
fn header(msg: &mail_parser::Message<'_>, name: &'static str) -> Option<String> {
    msg.header_as(name, HeaderForm::Text).first()?.as_text().map(|v| v.trim().to_string())
}

/// None bila email ini bukan tugas Lettra atau VTODO-nya rusak.
pub fn parse_message(raw: &[u8], id: &str) -> Option<Task> {
    let msg = MessageParser::default().parse(raw)?;
    if !header(&msg, "X-Lettra-Type")?.eq_ignore_ascii_case("task") {
        return None;
    }
    let part = msg.parts.iter().find(|p| {
        p.content_type().is_some_and(|c| c.ctype().eq_ignore_ascii_case("text") && c.subtype().is_some_and(|s| s.eq_ignore_ascii_case("calendar")))
    })?;
    let mut t = parse_todo(part.text_contents()?)?;
    t.id = id.to_string();
    if t.uid.is_empty() {
        t.uid = header(&msg, "X-Lettra-Uid")?;
    }
    if t.uid.is_empty() {
        return None;
    }
    if t.title.is_empty() {
        t.title = msg.subject().unwrap_or_default().to_string();
    }
    if t.updated.is_empty() {
        t.updated = msg.date().and_then(|d| DateTime::from_timestamp(d.to_timestamp(), 0)).map(format_stamp).unwrap_or_default();
    }
    if t.created.is_empty() {
        t.created = t.updated.clone();
    }
    Some(t)
}

fn parse_todo(text: &str) -> Option<Task> {
    let blocks = todo_blocks(text)?;
    let find = |name: &str| {
        blocks.iter().filter(|b| b.len() == 1).filter_map(|b| split_prop(&b[0])).find(|p| p.name == name).and_then(|p| parse_ics_when(&p))
    };
    let due = find("DUE");
    let mut start = find("DTSTART");
    let zone = due.and_then(|d| d.1).or(start.and_then(|s| s.1));
    // Satu zona untuk keduanya: mulai yang berzona lain dipindahkan ke zona jatuh tempo.
    if let (Some((w, Some(from))), Some(to)) = (&mut start, zone)
        && *from != to
    {
        w.at = local_to_utc(Some(*from), w.at).with_timezone(&to).naive_local();
    }
    let (due, start) = (due.map(|d| d.0), start.map(|s| s.0));

    let mut t = Task {
        due: due.map(|d| d.format()),
        start: start.map(|s| s.format()),
        time_zone: zone.map(|z| z.name().to_string()),
        priority: "normal".into(),
        ..Default::default()
    };
    let mut status: Option<&str> = None;
    let mut percent: Option<u32> = None;
    let mut stamp = String::new();
    let mut seen: Vec<String> = Vec::new();

    for block in &blocks {
        if block.len() > 1 {
            let alarm = marker(&block[0], "BEGIN").as_deref() == Some("VALARM") && t.alert_minutes.is_none();
            match alarm.then(|| parse_alarm(block, due, start)).flatten() {
                Some(m) => t.alert_minutes = Some(m),
                None => t.extra.extend(block.iter().cloned()),
            }
            continue;
        }
        let Some(p) = split_prop(&block[0]) else { continue };
        if p.name == "RELATED-TO" {
            if !p.is_parent() {
                t.extra.push(block[0].clone());
            } else if t.parent.is_none() {
                t.parent = Some(unescape(p.value)).filter(|v| !v.is_empty());
            }
            continue;
        }
        if seen.contains(&p.name) {
            // Properti kita yang muncul lagi diabaikan; CATEGORIES sisanya disimpan.
            if p.name == "CATEGORIES" {
                t.extra.push(block[0].clone());
            }
            continue;
        }
        let mut known = true;
        match p.name.as_str() {
            "UID" => t.uid = unescape(p.value).trim().to_string(),
            "SUMMARY" => t.title = unescape(p.value),
            "DESCRIPTION" => t.notes = unescape(p.value),
            "DUE" => known = due.is_some(),
            "DTSTART" => known = start.is_some(),
            "PRIORITY" => {
                t.priority = match p.value.trim().parse::<u32>().unwrap_or(0) {
                    1..=4 => "high",
                    6..=9 => "low",
                    _ => "normal",
                }
                .into()
            }
            "STATUS" => {
                status = match p.value.trim().to_ascii_uppercase().as_str() {
                    "COMPLETED" | "CANCELLED" => Some("done"),
                    "IN-PROCESS" => Some("doing"),
                    "NEEDS-ACTION" => Some("todo"),
                    _ => None,
                }
            }
            "PERCENT-COMPLETE" => percent = p.value.trim().parse::<u32>().ok().map(|n| n.min(100)),
            "COMPLETED" => t.completed_at = parse_ics_stamp(&p),
            "CATEGORIES" => {
                let mut names = unescape_list(p.value).into_iter();
                t.list = names.next().unwrap_or_default().trim().to_string();
                let rest: Vec<String> = names.map(|n| escape(&n)).collect();
                if !rest.is_empty() {
                    t.extra.push(format!("CATEGORIES:{}", rest.join(",")));
                }
            }
            "RRULE" => {
                t.rule = rule_from_ics(p.value, due, zone);
                known = t.rule.is_some();
            }
            "X-LETTRA-EMAIL" => t.email_id = Some(bare_id(&unescape(p.value))).filter(|v| !v.is_empty()),
            "X-LETTRA-ORDER" => t.order = p.value.trim().parse().unwrap_or(0),
            "CREATED" => t.created = parse_ics_stamp(&p).unwrap_or_default(),
            "LAST-MODIFIED" => t.updated = parse_ics_stamp(&p).unwrap_or_default(),
            "DTSTAMP" => stamp = parse_ics_stamp(&p).unwrap_or_default(),
            _ => {
                t.extra.push(block[0].clone());
                continue;
            }
        }
        if !known {
            t.extra.push(block[0].clone());
        }
        seen.push(p.name);
    }
    if t.updated.is_empty() {
        t.updated = stamp;
    }
    let finished = t.completed_at.is_some() || percent == Some(100);
    t.status = status.unwrap_or(if finished { "done" } else { "todo" }).into();
    t.percent = percent.unwrap_or(if t.status == "done" { 100 } else { 0 });
    Some(t)
}

fn bare_id(s: &str) -> String {
    s.trim().trim_start_matches('<').trim_end_matches('>').trim().to_string()
}

// ---------- Menulis ----------

/// Baris extra yang aman ditulis: seimbang, tanpa karakter kontrol, dan tidak menimpa `taken`.
fn clean_extra(extra: &[String], taken: &[&str]) -> Vec<String> {
    let usable = |l: &String| !l.chars().any(|c| c.is_control() && c != '\t') && split_prop(l).is_some();
    let lines: Vec<&String> = extra.iter().filter(|l| usable(l)).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if marker(lines[i], "BEGIN").is_some() {
            if let Some(n) = component_len(&lines[i..]) {
                out.extend(lines[i..i + n].iter().map(|l| l.to_string()));
                i += n;
                continue;
            }
        } else if split_prop(lines[i]).is_some_and(|p| p.name != "END" && !p.is_parent() && !taken.contains(&p.name.as_str())) {
            out.push(lines[i].clone());
        }
        i += 1;
    }
    out
}

/// Panjang subkomponen utuh di awal `lines`, atau None bila tidak seimbang.
fn component_len(lines: &[&String]) -> Option<usize> {
    let mut stack: Vec<String> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if let Some(name) = marker(line, "BEGIN") {
            if matches!(name.as_str(), "VTODO" | "VEVENT" | "VCALENDAR") {
                return None;
            }
            stack.push(name);
        } else if let Some(name) = marker(line, "END") {
            if stack.pop()? != name {
                return None;
            }
            if stack.is_empty() {
                return Some(i + 1);
            }
        }
    }
    None
}

fn build_ics(t: &Task, updated: DateTime<Utc>) -> String {
    let due = t.due.as_deref().and_then(parse_when);
    let start = t.start.as_deref().and_then(parse_when);
    let zone = zone_of(t);
    let mut props: Vec<String> = vec![
        format!("UID:{}", escape(&t.uid)),
        format!("DTSTAMP:{}", ics_stamp(updated)),
        format!("LAST-MODIFIED:{}", ics_stamp(updated)),
        format!("SUMMARY:{}", escape(&t.title)),
    ];
    if let Some(c) = parse_stamp(&t.created) {
        props.push(format!("CREATED:{}", ics_stamp(c)));
    }
    if !t.notes.is_empty() {
        props.push(format!("DESCRIPTION:{}", escape(&t.notes)));
    }
    if let Some(s) = start {
        props.push(when_line("DTSTART", s, zone));
    }
    if let Some(d) = due {
        props.push(when_line("DUE", d, zone));
    }
    props.push(format!("PRIORITY:{}", match t.priority.as_str() {
        "high" => 1,
        "low" => 9,
        _ => 5,
    }));
    props.push(format!("STATUS:{}", match t.status.as_str() {
        "done" => "COMPLETED",
        "doing" => "IN-PROCESS",
        _ => "NEEDS-ACTION",
    }));
    props.push(format!("PERCENT-COMPLETE:{}", t.percent.min(100)));
    if let Some(c) = t.completed_at.as_deref().and_then(parse_stamp) {
        props.push(format!("COMPLETED:{}", ics_stamp(c)));
    }
    if let Some(r) = t.rule.as_ref().and_then(|r| rule_to_ics(r, due, zone)) {
        props.push(format!("RRULE:{r}"));
    }
    // CATEGORIES pertama selalu nama daftar, jadi yang kosong ditulis bila ada kategori lain.
    let more = t.extra.iter().any(|l| split_prop(l).is_some_and(|p| p.name == "CATEGORIES"));
    if !t.list.is_empty() || more {
        props.push(format!("CATEGORIES:{}", escape(&t.list)));
    }
    if let Some(p) = t.parent.as_deref().filter(|p| !p.is_empty()) {
        props.push(format!("RELATED-TO;RELTYPE=PARENT:{}", escape(p)));
    }
    if let Some(e) = t.email_id.as_deref().map(bare_id).filter(|e| !e.is_empty()) {
        props.push(format!("X-LETTRA-EMAIL:{}", escape(&e)));
    }
    props.push(format!("X-LETTRA-ORDER:{}", t.order));

    let mut taken: Vec<&str> = props.iter().filter_map(|l| l.split([':', ';']).next()).filter(|n| *n != "CATEGORIES").collect();
    if due.is_some() {
        // DUE dan DURATION tidak boleh bersamaan.
        taken.push("DURATION");
    }
    let extra = clean_extra(&t.extra, &taken);

    let mut out = String::new();
    for l in ["BEGIN:VCALENDAR", "VERSION:2.0", "PRODID:-//Lettra//Tasks//EN", "BEGIN:VTODO"] {
        push_line(&mut out, l);
    }
    // Properti harus mendahului subkomponen.
    let cut = extra.iter().position(|l| marker(l, "BEGIN").is_some()).unwrap_or(extra.len());
    for l in props.iter().chain(&extra[..cut]) {
        push_line(&mut out, l);
    }
    if let Some(m) = t.alert_minutes {
        let trigger = format!("TRIGGER;RELATED=END:{}", format_trigger(alert_base(due) - i64::from(m)));
        for l in ["BEGIN:VALARM", "ACTION:DISPLAY", &format!("DESCRIPTION:{}", escape(&t.title)), &trigger, "END:VALARM"] {
            push_line(&mut out, l);
        }
    }
    for l in &extra[cut..] {
        push_line(&mut out, l);
    }
    push_line(&mut out, "END:VTODO");
    push_line(&mut out, "END:VCALENDAR");
    out
}

/// Nilai header satu baris: karakter kontrol menjadi spasi, lalu RFC 2047 bila perlu.
fn header_text(s: &str) -> String {
    let flat: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let flat = flat.trim();
    if flat.contains("=?") || (flat.is_ascii() && flat.len() > 900) {
        // encode_word membiarkan ASCII apa adanya, padahal pembaca akan mendekodenya.
        return flat
            .chars()
            .collect::<Vec<_>>()
            .chunks(11)
            .map(|c| format!("=?UTF-8?B?{}?=", STANDARD.encode(c.iter().collect::<String>())))
            .collect::<Vec<_>>()
            .join("\r\n ");
    }
    encode_word(flat)
}

/// "a@b" atau "Nama <a@b>" menjadi nilai header From.
fn from_header(from: &str) -> String {
    let (name, addr) = match from.rsplit_once('<') {
        Some((n, a)) => (n.trim().trim_matches('"'), a),
        None => ("", from),
    };
    let addr: String = addr.chars().filter(|c| c.is_ascii_graphic() && !"<>,;:\"()[]\\".contains(*c)).collect();
    let addr = if addr.contains('@') { addr } else { "lettra@localhost".into() };
    let name: String = name.chars().filter(|c| !c.is_control() && !"\"\\".contains(*c)).collect();
    if name.is_empty() {
        return format!("<{addr}>");
    }
    if name.is_ascii() && !name.contains("=?") { format!("\"{name}\" <{addr}>") } else { format!("{} <{addr}>", header_text(&name)) }
}

/// Ringkasan yang terbaca di aplikasi email lain, dalam bahasa antarmuka.
fn summary(t: &Task) -> String {
    use crate::lang::tr;
    let mut out = format!("{}: {}\n", tr("Tugas", "Task"), t.title);
    if let Some(d) = t.due.as_deref().and_then(parse_when) {
        out.push_str(&format!("{}: {}", tr("Jatuh tempo", "Due"), d.at.format(if d.timed { "%Y-%m-%d %H:%M" } else { "%Y-%m-%d" })));
        if let (true, Some(z)) = (d.timed, zone_of(t)) {
            out.push_str(&format!(" ({})", z.name()));
        }
        out.push('\n');
    }
    out.push_str(match t.status.as_str() {
        "done" => tr("Status: selesai\n", "Status: done\n"),
        "doing" => tr("Status: sedang dikerjakan\n", "Status: in progress\n"),
        _ => tr("Status: belum selesai\n", "Status: not done\n"),
    });
    if !t.notes.is_empty() {
        out.push_str(&format!("\n{}\n", t.notes));
    }
    out.replace("\r\n", "\n").replace('\n', "\r\n")
}

fn b64_part(ctype: &str, text: &str) -> String {
    let mut out = format!("Content-Type: {ctype}\r\nContent-Transfer-Encoding: base64\r\n\r\n");
    for chunk in STANDARD.encode(text).as_bytes().chunks(76) {
        out.extend(chunk.iter().map(|b| *b as char));
        out.push_str("\r\n");
    }
    out
}

pub fn build_message(t: &Task, from: &str) -> Vec<u8> {
    let updated = parse_stamp(&t.updated).unwrap_or_else(Utc::now);
    let ics = build_ics(t, updated);
    let hash: String = Sha256::digest(ics.as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect();
    let boundary = format!("----=_LettraTask_{hash}");
    let subject: String = t.title.chars().take(MAX_TITLE).collect();
    let mut out = format!(
        "From: {}\r\nSubject: {}\r\nDate: {}\r\nMessage-ID: <{hash}@lettra.local>\r\nX-Lettra-Type: task\r\nX-Lettra-Uid: {}\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n",
        from_header(from),
        header_text(&subject),
        updated.to_rfc2822(),
        header_text(&t.uid),
    );
    for part in [b64_part("text/plain; charset=utf-8", &summary(t)), b64_part("text/calendar; charset=utf-8", &ics)] {
        out.push_str(&format!("--{boundary}\r\n{part}\r\n"));
    }
    out.push_str(&format!("--{boundary}--\r\n"));
    out.into_bytes()
}

// ---------- Pengulangan ----------

/// Kemunculan sesudah `from`, dan apakah daftar terpotong oleh batas aman expand.
fn occurrences(rule: &Rule, from: NaiveDateTime) -> (Vec<NaiveDateTime>, bool) {
    let last = end_of_day(NaiveDate::from_ymd_opt(9999, 12, 31).unwrap_or(from.date()));
    let until = rule.until.as_deref().and_then(parse_until).map_or(last, |u| u.min(last));
    // Hitungan dijaga pemanggil, supaya tanggal awal yang di luar pola tidak mengacaukannya.
    let rule = Rule { count: None, until: Some(format_local(until)), ..rule.clone() };
    let event = Event { start: format_local(from), duration: "PT1M".into(), rules: vec![rule], ..Default::default() };
    let found = expand(&event, from.and_utc(), last.and_utc() + Duration::days(1));
    let capped = found.len() >= crate::recurrence::MAX_OCCURRENCES - 1;
    (found.iter().filter_map(|o| parse_local(&o.local_start)).filter(|at| *at > from).collect(), capped)
}

/// Tugas berikutnya dari tugas berulang yang baru selesai; None bila aturannya sudah habis.
pub fn next_task(done: &Task, new_uid: &str, now: DateTime<Utc>) -> Option<Task> {
    next_task_in(done, new_uid, now, machine_zone())
}

fn next_task_in(done: &Task, new_uid: &str, now: DateTime<Utc>, local: Option<Tz>) -> Option<Task> {
    let rule = done.rule.as_ref().filter(|r| rule_ok(r))?;
    let due = match done.due.as_deref() {
        Some(d) => Some(parse_when(d)?),
        None => None,
    };
    let zone = if due.is_some_and(|d| d.timed) { zone_of(done).or(local) } else { local };
    let today = now.with_timezone(&zone.unwrap_or(Tz::UTC)).date_naive();
    // Tenggatnya dikosongkan: pengulangan dihitung dari hari ini.
    let due = due.unwrap_or(When { at: midnight(today), timed: false });
    let count = rule.count.filter(|n| *n > 0);

    // Kemunculan yang terlewat ikut memakai jatah COUNT, sama seperti di kalender.
    let mut used: u32 = 0;
    let mut cursor = due.at;
    let mut rounds = 0;
    let next = 'search: loop {
        // Cukup untuk harian selama 270 tahun; tanggal rusak tidak boleh membuat macet.
        rounds += 1;
        if rounds > 50 {
            return None;
        }
        let (found, capped) = occurrences(rule, cursor);
        for at in &found {
            used += 1;
            if count.is_some_and(|n| used >= n) {
                return None;
            }
            if at.date() > today {
                break 'search *at;
            }
        }
        cursor = *found.last().filter(|_| capped)?;
    };

    let start = done.start.as_deref().and_then(parse_when).map(|s| When { at: next - (due.at - s.at), timed: s.timed });
    let stamp = format_stamp(now);
    Some(Task {
        uid: new_uid.to_string(),
        id: String::new(),
        due: Some(When { at: next, timed: due.timed }.format()),
        start: start.map(|s| s.format()),
        status: "todo".into(),
        percent: 0,
        completed_at: None,
        rule: Some(Rule { count: count.map(|n| n - used), ..rule.clone() }),
        created: stamp.clone(),
        updated: stamp,
        // Nomor revisi milik tugas lama.
        extra: done.extra.iter().filter(|l| !split_prop(l).is_some_and(|p| matches!(p.name.as_str(), "SEQUENCE" | "RECURRENCE-ID"))).cloned().collect(),
        ..done.clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FROM: &str = "tyo@example.com";

    fn at(s: &str) -> DateTime<Utc> {
        parse_stamp(s).unwrap()
    }

    fn rule(freq: &str, days: &[&str], nth: Option<i32>) -> Rule {
        Rule { frequency: freq.into(), interval: 1, count: None, until: None, by_day: days.iter().map(|d| d.to_string()).collect(), nth }
    }

    fn base() -> Task {
        Task {
            uid: "u-1".into(),
            id: "m1".into(),
            title: "Kirim laporan".into(),
            priority: "normal".into(),
            status: "todo".into(),
            created: "2026-12-01T01:02:03Z".into(),
            updated: "2026-12-02T04:05:06Z".into(),
            ..Default::default()
        }
    }

    fn full() -> Task {
        Task {
            notes: "Baris satu\nBaris; dua, \\tiga \"kutip\"\n\té 日本語 🎉".into(),
            title: "Rapat, é; \\n 日本".into(),
            due: Some("2026-12-31T17:30:00".into()),
            start: Some("2026-12-30T08:00:00".into()),
            time_zone: Some("Asia/Jakarta".into()),
            priority: "high".into(),
            status: "doing".into(),
            percent: 40,
            completed_at: Some("2026-12-05T06:07:08Z".into()),
            list: "Kerja, Kantor".into(),
            rule: Some(Rule { interval: 2, until: Some("2027-06-30T23:59:59".into()), ..rule("weekly", &["mo", "we"], None) }),
            alert_minutes: Some(95),
            parent: Some("induk;1".into()),
            order: -7,
            email_id: Some("abc,def@example.com".into()),
            extra: vec![
                "X-LAIN;X-P=\"a:b;c\":nilai: satu".into(),
                "ATTENDEE;CN=\"Budi; B\":mailto:budi@example.com".into(),
                "BEGIN:VALARM".into(),
                "ACTION:EMAIL".into(),
                "TRIGGER:-PT1H".into(),
                "END:VALARM".into(),
            ],
            ..base()
        }
    }

    fn round(t: &Task) -> Task {
        parse_message(&build_message(t, FROM), &t.id).expect("tugas terbaca")
    }

    fn ics(t: &Task) -> String {
        build_ics(t, at("2026-12-02T04:05:06Z"))
    }

    fn todo(lines: &str) -> Task {
        parse_todo(&format!("BEGIN:VCALENDAR\nBEGIN:VTODO\nUID:x\n{lines}\nEND:VTODO\nEND:VCALENDAR\n")).unwrap()
    }

    #[test]
    fn round_trip_minimal_and_full() {
        assert_eq!(round(&base()), base());
        assert_eq!(round(&full()), full());
    }

    #[test]
    fn message_headers_and_structure() {
        let _g = crate::lang::TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let raw = String::from_utf8(build_message(&full(), FROM)).unwrap();
        assert!(raw.is_ascii());
        assert!(!raw.replace("\r\n", "").contains(['\r', '\n']));
        assert!(raw.lines().all(|l| l.len() <= 200));
        let msg = MessageParser::default().parse(raw.as_bytes()).unwrap();
        assert_eq!(msg.subject(), Some(full().title.as_str()));
        assert_eq!(header(&msg, "X-Lettra-Type").as_deref(), Some("task"));
        assert_eq!(header(&msg, "X-Lettra-Uid").as_deref(), Some("u-1"));
        assert_eq!(msg.date().unwrap().to_timestamp(), at("2026-12-02T04:05:06Z").timestamp());
        assert!(msg.message_id().unwrap().ends_with("@lettra.local"));
        assert_eq!(msg.from().unwrap().first().unwrap().address(), Some(FROM));
        assert!(msg.content_type().unwrap().subtype() == Some("mixed"));
        assert!(msg.body_text(0).unwrap().contains("Jatuh tempo: 2026-12-31 17:30 (Asia/Jakarta)"));
        // Ringkasan untuk aplikasi email lain mengikuti bahasa Lettra; tugasnya sendiri tidak berubah.
        crate::lang::set("en");
        let raw_en = build_message(&full(), FROM);
        crate::lang::set("id");
        let en = MessageParser::default().parse(&raw_en).unwrap().body_text(0).unwrap().to_string();
        assert!(en.starts_with("Task: ") && en.contains("Due: 2026-12-31 17:30 (Asia/Jakarta)") && en.contains("Status: "), "{en}");
        assert!(!en.contains("Tugas") && !en.contains("Jatuh tempo") && !en.contains("sedang"), "{en}");
        assert_eq!(parse_message(&raw_en, &full().id), Some(full()));
        let mut newer = full();
        newer.notes.push('x');
        assert_ne!(build_message(&newer, FROM), build_message(&full(), FROM));
    }

    #[test]
    fn header_injection_is_neutralised() {
        let mut t = base();
        t.title = "Halo\r\nBcc: korban@example.com\r\n\r\nisi".into();
        t.uid = "u\r\nX-Jahat: 1".into();
        t.notes = "a\r\nEND:VTODO\r\nBEGIN:VEVENT".into();
        t.list = "x\r\nUID:lain".into();
        t.parent = Some("p\nUID:lain".into());
        t.email_id = Some("<e\nUID:lain@x>".into());
        t.time_zone = Some("Asia/Jakarta\r\nUID:lain".into());
        let raw = build_message(&t, "Nama\r\nBcc: c@x.com <a@b.com>\r\nCc: d@x.com");
        let msg = MessageParser::default().parse(&raw).unwrap();
        assert!(msg.bcc().is_none() && msg.cc().is_none());
        assert!(msg.header("X-Jahat").is_none());
        let text = ics(&t);
        assert_eq!(text.matches("\r\nUID:").count(), 1);
        assert_eq!(text.matches("\r\nEND:VTODO").count(), 1);
        assert!(!text.contains("\r\nBEGIN:VEVENT"));
        let back = parse_message(&raw, "").unwrap();
        assert_eq!(back.title, "Halo\nBcc: korban@example.com\n\nisi");
        assert_eq!(back.notes, "a\nEND:VTODO\nBEGIN:VEVENT");
    }

    #[test]
    fn extra_cannot_break_structure_or_override() {
        let mut t = base();
        t.extra = [
            "END:VTODO", "UID:lain", "summary:lain", "X-A:1\r\nUID:lain", " lipat:1", "tanpa titik dua",
            "BEGIN:VALARM", "X-B:2", "BEGIN:VTODO", "END:VTODO", "RELATED-TO:lain", "RELATED-TO;RELTYPE=CHILD:anak",
            "BEGIN:X-C", "X-D:1", "END:X-C", "BEGIN:X-E",
        ]
        .map(String::from)
        .to_vec();
        let back = round(&t);
        assert_eq!(back.extra, ["X-B:2", "RELATED-TO;RELTYPE=CHILD:anak", "BEGIN:X-C", "X-D:1", "END:X-C"]);
        assert_eq!(Task { extra: t.extra.clone(), ..back }, t);
    }

    #[test]
    fn encoded_word_lookalikes_survive() {
        let mut t = base();
        t.uid = "=?UTF-8?B?QUJD?=".into();
        t.title = "=?UTF-8?Q?palsu?=".into();
        let raw = build_message(&t, FROM);
        let msg = MessageParser::default().parse(&raw).unwrap();
        assert_eq!(header(&msg, "X-Lettra-Uid").as_deref(), Some(t.uid.as_str()));
        assert_eq!(msg.subject(), Some(t.title.as_str()));
        t.uid = "é".repeat(400);
        let raw = build_message(&t, FROM);
        assert_eq!(header(&MessageParser::default().parse(&raw).unwrap(), "X-Lettra-Uid").as_deref(), Some(t.uid.as_str()));
    }

    #[test]
    fn from_header_forms() {
        assert_eq!(from_header("a@b.c"), "<a@b.c>");
        assert_eq!(from_header("Budi, S \"X\" <a@b.c>"), "\"Budi, S X\" <a@b.c>");
        assert!(from_header("Bé <a@b.c>").starts_with("=?UTF-8?B?"));
        assert_eq!(from_header(""), "<lettra@localhost>");
    }

    #[test]
    fn folding_respects_octets_and_utf8() {
        let mut t = base();
        t.notes = "é日🎉a".repeat(200);
        let text = ics(&t);
        assert!(text.split("\r\n").all(|l| l.len() <= 75));
        assert_eq!(round(&t), t);
        assert_eq!(todo("SUMMARY:sa\r\n tu\n\t dua").title, "satu dua");
    }

    #[test]
    fn due_forms() {
        let t = todo("DUE;VALUE=DATE:20261231");
        assert_eq!((t.due.as_deref(), t.time_zone.as_deref()), (Some("2026-12-31"), None));
        let t = todo("DUE;X=\"a:b;c\";TZID=\"Europe/Amsterdam\":20261231T100000");
        assert_eq!((t.due.as_deref(), t.time_zone.as_deref()), (Some("2026-12-31T10:00:00"), Some("Europe/Amsterdam")));
        let t = todo("DUE:20261231T100000Z");
        assert_eq!(t.time_zone.as_deref(), Some("UTC"));
        assert!(ics(&t).contains("DUE:20261231T100000Z"));
        let t = todo("DUE:20261231T100000");
        assert_eq!((t.due.as_deref(), t.time_zone), (Some("2026-12-31T10:00:00"), None));
        let t = todo("DTSTART:20261231T020000Z\nDUE;TZID=Asia/Jakarta:20261231T100000");
        assert_eq!(t.start.as_deref(), Some("2026-12-31T09:00:00"));
        // Nilai rusak tidak hilang.
        let t = todo("DUE:20261341");
        assert_eq!((t.due.clone(), t.extra.as_slice()), (None, &["DUE:20261341".to_string()][..]));
        assert!(ics(&t).contains("DUE:20261341"));
        let mixed = Task { start: Some("2026-12-01".into()), due: Some("2026-12-02T08:00:00".into()), ..base() };
        assert_eq!(round(&mixed), mixed);
    }

    #[test]
    fn status_priority_percent() {
        for (n, p) in [(0, "normal"), (1, "high"), (4, "high"), (5, "normal"), (6, "low"), (9, "low"), (77, "normal")] {
            assert_eq!(todo(&format!("PRIORITY:{n}")).priority, p);
        }
        for s in ["todo", "doing", "done"] {
            let t = Task { status: s.into(), percent: 30, ..base() };
            assert_eq!(round(&t), t);
        }
        assert_eq!(todo("COMPLETED:20261201T000000Z").status, "done");
        assert_eq!(todo("PERCENT-COMPLETE:900").percent, 100);
        let t = todo("");
        assert_eq!((t.status.as_str(), t.priority.as_str(), t.percent), ("todo", "normal", 0));
    }

    #[test]
    fn categories_keep_the_rest() {
        let t = todo("CATEGORIES:Kerja,B\\,c\nCATEGORIES:D");
        assert_eq!(t.list, "Kerja");
        assert_eq!(t.extra, ["CATEGORIES:B\\,c", "CATEGORIES:D"]);
        let mut t = Task { extra: t.extra, ..base() };
        assert_eq!(round(&t), t);
        t.list = "Pribadi".into();
        assert_eq!(round(&t), t);
    }

    #[test]
    fn alerts_round_trip() {
        for due in [None, Some("2026-12-31"), Some("2026-12-31T10:00:00")] {
            for m in [0, 15, 540, 600, 1440, 10080, u32::MAX] {
                let t = Task { due: due.map(String::from), alert_minutes: Some(m), ..base() };
                assert_eq!(round(&t), t, "{due:?} {m}");
            }
        }
        let t = Task { due: Some("2026-12-31".into()), alert_minutes: Some(15), ..base() };
        assert!(ics(&t).contains("TRIGGER;RELATED=END:PT8H45M"));
    }

    #[test]
    fn foreign_alarms() {
        let alarm = |trigger: &str| format!("BEGIN:VALARM\nACTION:DISPLAY\n{trigger}\nEND:VALARM");
        let due = "DUE:20261231T100000\n";
        let t = todo(&format!("{due}{}", alarm("TRIGGER:-P1DT2H")));
        assert_eq!(t.alert_minutes, Some(26 * 60));
        // RELATED=START dihitung dari DTSTART.
        let t = todo(&format!("DTSTART:20261231T090000\n{due}{}", alarm("TRIGGER:-PT15M")));
        assert_eq!(t.alert_minutes, Some(75));
        // Sesudah jatuh tempo dan waktu mutlak disimpan apa adanya.
        for bad in ["TRIGGER;RELATED=END:PT5M", "TRIGGER;VALUE=DATE-TIME:20261231T000000Z", "X-TANPA:1"] {
            let t = todo(&format!("{due}{}", alarm(bad)));
            assert_eq!((t.alert_minutes, t.extra.len()), (None, 4), "{bad}");
        }
        let t = todo(&format!("{due}{}\n{}", alarm("TRIGGER:-PT5M"), alarm("TRIGGER:-PT9M")));
        assert_eq!((t.alert_minutes, t.extra.len()), (Some(5), 4));
    }

    #[test]
    fn trigger_durations() {
        for (s, m) in [("-PT15M", -15), ("+P1W", 10080), ("P1DT1H1M", 1501), ("PT0S", 0), ("-PT90S", -2), ("-pt1h", -60)] {
            assert_eq!(parse_trigger(s), Some(m), "{s}");
        }
        for s in ["", "P", "PT", "15M", "P1", "PT1D", "P1H", "PT99999999999999999999M", "P9223372036854775807W", "PT1HT1M"] {
            assert_eq!(parse_trigger(s), None, "{s}");
        }
    }

    #[test]
    fn rules_round_trip() {
        let many = ["mo", "tu", "we", "th", "fr"];
        for (due, r, text) in [
            ("2026-12-08", rule("monthly", &["tu"], Some(2)), "FREQ=MONTHLY;BYDAY=2TU"),
            ("2026-12-25", rule("monthly", &["fr"], Some(-1)), "FREQ=MONTHLY;BYDAY=-1FR"),
            ("2026-12-31", rule("monthly", &many, Some(-1)), "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1"),
            ("2026-12-25", rule("yearly", &["fr"], Some(-1)), "FREQ=YEARLY;BYMONTH=12;BYDAY=-1FR"),
            ("2026-12-25", rule("yearly", &[], None), "FREQ=YEARLY"),
            ("2026-12-25", Rule { interval: 3, count: Some(4), ..rule("daily", &[], None) }, "FREQ=DAILY;INTERVAL=3;COUNT=4"),
            ("2026-12-25", Rule { until: Some("2027-01-31T23:59:59".into()), ..rule("weekly", &["fr"], None) }, "FREQ=WEEKLY;UNTIL=20270131;BYDAY=FR"),
        ] {
            let t = Task { due: Some(due.into()), rule: Some(r), ..base() };
            assert!(ics(&t).contains(&format!("\r\nRRULE:{text}\r\n")), "{text}: {}", ics(&t));
            assert_eq!(round(&t), t);
        }
        // Dengan zona, UNTIL ditulis dalam UTC.
        assert!(ics(&full()).replace("\r\n ", "").contains("UNTIL=20270630T165959Z"));
    }

    #[test]
    fn foreign_rules() {
        let get = |r: &str| todo(&format!("DUE;VALUE=DATE:20261208\nRRULE:{r}"));
        assert_eq!(get("FREQ=DAILY;BYDAY=MO,FR").rule, Some(rule("weekly", &["mo", "fr"], None)));
        assert_eq!(get("FREQ=MONTHLY;BYDAY=TU;BYSETPOS=2").rule, Some(rule("monthly", &["tu"], Some(2))));
        assert_eq!(get("FREQ=MONTHLY;BYMONTHDAY=8;WKST=MO").rule, Some(rule("monthly", &[], None)));
        for r in [
            "FREQ=HOURLY", "FREQ=MONTHLY;BYMONTHDAY=9", "FREQ=MONTHLY;BYDAY=MO", "FREQ=MONTHLY;BYDAY=1MO,3MO", "FREQ=YEARLY;BYDAY=2TU",
            "FREQ=DAILY;INTERVAL=0", "FREQ=DAILY;INTERVAL=4000000000", "FREQ=DAILY;COUNT=0", "FREQ=WEEKLY;BYDAY=é", "FREQ=WEEKLY;BYDAY=", "BYDAY=MO", "x",
        ] {
            let t = get(r);
            assert_eq!(t.rule, None, "{r}");
            assert_eq!(t.extra, [format!("RRULE:{r}")]);
            assert!(ics(&t).contains(&format!("RRULE:{r}")));
        }
    }

    #[test]
    fn not_a_task() {
        assert!(parse_message(b"", "").is_none());
        assert!(parse_message(b"Subject: Halo\r\n\r\nisi", "").is_none());
        assert!(parse_message(b"X-Lettra-Type: task\r\nX-Lettra-Uid: a\r\n\r\nisi", "").is_none());
        let raw = String::from_utf8(build_message(&base(), FROM)).unwrap();
        assert!(parse_message(raw.replace("X-Lettra-Type: task", "X-Lettra-Type: note").as_bytes(), "").is_none());
        assert!(parse_message(raw.replace("X-Lettra-Type: task\r\n", "").as_bytes(), "").is_none());
        let broken = b"X-Lettra-Type: task\r\nContent-Type: text/calendar\r\n\r\nBEGIN:VTODO\r\nUID:a\r\n";
        assert!(parse_message(broken, "").is_none());
    }

    #[test]
    fn header_fallbacks() {
        let raw = b"X-Lettra-Type: Task\r\nX-Lettra-Uid: dari-header\r\nSubject: Judul\r\nDate: Wed, 2 Dec 2026 04:05:06 +0000\r\nContent-Type: text/calendar\r\n\r\nBEGIN:VTODO\r\nEND:VTODO\r\n";
        let t = parse_message(raw, "z").unwrap();
        assert_eq!((t.uid.as_str(), t.title.as_str(), t.id.as_str()), ("dari-header", "Judul", "z"));
        assert_eq!((t.updated.as_str(), t.created.as_str()), ("2026-12-02T04:05:06Z", "2026-12-02T04:05:06Z"));
    }

    #[test]
    fn malformed_input_never_panics() {
        let text = ics(&full());
        for i in 0..text.len() {
            if text.is_char_boundary(i) {
                let _ = parse_todo(&format!("{}\r\nEND:VTODO", &text[..i]));
                let _ = parse_todo(&text[i..]);
            }
        }
        let raw = build_message(&full(), FROM);
        for i in 0..raw.len() {
            let _ = parse_message(&raw[..i], "");
            let mut bad = raw.clone();
            bad[i] ^= 0x55;
            let _ = parse_message(&bad, "");
        }
        for line in [
            "DUE", "DUE:", "DUE;:", ";:", "\":", "DUE;TZID=\":20261231T100000", "DUE:99999999T999999Z", "DUE:00000000", "RRULE:", "RRULE:FREQ",
            "RRULE:FREQ=WEEKLY;UNTIL=é", "SUMMARY:\\", "CATEGORIES:,,\\", "BEGIN:VALARM", "END:VALARM", "X-LETTRA-ORDER:99999999999999999999",
        ] {
            let _ = parse_todo(&format!("BEGIN:VTODO\n{line}\nEND:VTODO"));
        }
        let t = Task { due: Some("é".into()), start: Some("2026-02-30".into()), updated: "x".into(), time_zone: Some("".into()), rule: Some(rule("x", &["é"], Some(0))), ..Default::default() };
        assert!(!build_message(&t, "").is_empty());
        assert!(next_task(&t, "n", Utc::now()).is_none());
    }

    #[test]
    fn validation() {
        assert_eq!(validate(&full()), Err("Subtugas tidak bisa berulang".into()));
        assert_eq!(validate(&Task { parent: None, ..full() }), Ok(()));
        let err = |t: Task| validate(&t).unwrap_err();
        assert_eq!(err(Task { title: " \n".into(), ..base() }), "Judul tugas harus diisi");
        assert!(validate(&Task { title: "é".repeat(200), ..base() }).is_ok());
        assert_eq!(err(Task { title: "é".repeat(201), ..base() }), "Judul paling banyak 200 karakter");
        for bad in ["", "2026-2-3", "2026-02-30", "2026-12-01T10:00", "2026-12-01T10:00:00Z", "2026-12-01T25:00:00", "+026-12-01"] {
            assert_eq!(err(Task { due: Some(bad.into()), ..base() }), "Tanggal jatuh tempo tidak valid");
            assert_eq!(err(Task { start: Some(bad.into()), ..base() }), "Tanggal mulai tidak valid");
        }
        assert_eq!(err(Task { time_zone: Some("Bukan/Zona".into()), ..base() }), "Zona waktu tidak dikenal: Bukan/Zona");
        assert_eq!(err(Task { parent: Some("u-1".into()), ..base() }), "Tugas tidak bisa menjadi subtugas dirinya sendiri");
        assert_eq!(err(Task { rule: Some(rule("hourly", &[], None)), ..base() }), "Pilihan pengulangan tidak dikenal");
    }

    #[test]
    fn due_instant() {
        let jkt = Some(Tz::Asia__Jakarta);
        let mut t = Task { due: Some("2026-12-31".into()), ..base() };
        assert_eq!(due_at_in(&t, jkt), Some(at("2026-12-31T02:00:00Z")));
        t.due = Some("2026-12-31T10:00:00".into());
        assert_eq!(due_at_in(&t, jkt), Some(at("2026-12-31T03:00:00Z")));
        t.time_zone = Some("Europe/Amsterdam".into());
        assert_eq!(due_at_in(&t, jkt), Some(at("2026-12-31T09:00:00Z")));
        assert_eq!(due_at(&t), Some(at("2026-12-31T09:00:00Z")));
        assert_eq!(due_at(&base()), None);
    }

    fn step(due: &str, r: Rule, now: &str) -> Option<Task> {
        next_task_in(&Task { due: Some(due.into()), rule: Some(r), ..base() }, "n", at(now), Some(Tz::Asia__Jakarta))
    }

    fn step_due(due: &str, r: Rule, now: &str) -> Option<String> {
        step(due, r, now).and_then(|t| t.due)
    }

    #[test]
    fn next_keeps_and_resets() {
        let done = Task { status: "done".into(), percent: 100, parent: None, extra: vec!["SEQUENCE:3".into(), "X-A:1".into()], ..full() };
        let n = next_task(&done, "baru", at("2026-12-31T11:00:00Z")).unwrap();
        // Dua mingguan Senin dan Rabu dari Kamis 31 Des: Senin 11 Jan.
        assert_eq!(n.due.as_deref(), Some("2027-01-11T17:30:00"));
        assert_eq!(n.start.as_deref(), Some("2027-01-10T08:00:00"));
        assert_eq!((n.uid.as_str(), n.id.as_str(), n.status.as_str(), n.percent), ("baru", "", "todo", 0));
        assert_eq!((n.completed_at.clone(), n.extra.clone()), (None, vec!["X-A:1".to_string()]));
        assert_eq!((n.created.as_str(), n.updated.as_str()), ("2026-12-31T11:00:00Z", "2026-12-31T11:00:00Z"));
        assert_eq!(
            (&n.list, &n.notes, &n.rule, n.alert_minutes, &n.email_id, &n.time_zone),
            (&done.list, &done.notes, &done.rule, done.alert_minutes, &done.email_id, &done.time_zone)
        );
    }

    #[test]
    fn next_dates() {
        let early = "2026-01-01T00:00:00Z";
        assert_eq!(step_due("2026-01-13", rule("monthly", &["tu"], Some(2)), early).as_deref(), Some("2026-02-10"));
        assert_eq!(step_due("2026-01-30", rule("monthly", &["fr"], Some(-1)), early).as_deref(), Some("2026-02-27"));
        assert_eq!(step_due("2026-01-31", rule("monthly", &[], None), early).as_deref(), Some("2026-03-31"));
        assert_eq!(step_due("2028-02-29", rule("yearly", &[], None), early).as_deref(), Some("2032-02-29"));
        assert_eq!(step_due("2026-01-05T08:00:00", rule("daily", &[], None), early).as_deref(), Some("2026-01-06T08:00:00"));
        assert!(step("2026-01-05", rule("daily", &[], None), early).unwrap().start.is_none());
        assert!(next_task(&base(), "n", at(early)).is_none());
        // Tanpa tenggat dihitung dari hari ini di zona komputer (07:00 WIB tanggal 1).
        let undated = Task { rule: Some(rule("daily", &[], None)), ..base() };
        assert_eq!(next_task_in(&undated, "n", at(early), Some(Tz::Asia__Jakarta)).and_then(|t| t.due).as_deref(), Some("2026-01-02"));
    }

    #[test]
    fn next_skips_overdue_by_local_day() {
        // 18:00Z = 01:00 tanggal 21 di Jakarta.
        assert_eq!(step_due("2026-12-01", rule("daily", &[], None), "2026-12-20T18:00:00Z").as_deref(), Some("2026-12-22"));
        assert_eq!(step_due("2026-12-01", rule("weekly", &[], None), "2026-12-20T00:00:00Z").as_deref(), Some("2026-12-22"));
        let two = Rule { interval: 2, ..rule("weekly", &[], None) };
        assert_eq!(step_due("2026-12-01", two, "2026-12-20T00:00:00Z").as_deref(), Some("2026-12-29"));
        // Lebih dari 2000 kemunculan terlewat.
        assert_eq!(step_due("2006-12-01", rule("daily", &[], None), "2026-12-20T00:00:00Z").as_deref(), Some("2026-12-21"));
    }

    #[test]
    fn next_count_and_until() {
        let daily = |count: Option<u32>, until: Option<&str>| Rule { count, until: until.map(String::from), ..rule("daily", &[], None) };
        let now = "2026-12-01T00:00:00Z";
        assert_eq!(step("2026-12-01", daily(Some(3), None), now).unwrap().rule.unwrap().count, Some(2));
        assert!(step("2026-12-01", daily(Some(1), None), now).is_none());
        // Dua kemunculan terlewat ikut dihitung.
        assert_eq!(step("2026-12-01", daily(Some(5), None), "2026-12-03T00:00:00Z").unwrap().rule.unwrap().count, Some(2));
        assert!(step("2026-12-01", daily(Some(3), None), "2026-12-10T00:00:00Z").is_none());
        for until in ["2026-12-02", "2026-12-02T23:59:59"] {
            assert_eq!(step_due("2026-12-01T10:00:00", daily(None, Some(until)), now).as_deref(), Some("2026-12-02T10:00:00"));
            assert!(step("2026-12-02T10:00:00", daily(None, Some(until)), now).is_none());
        }
    }

    #[test]
    fn next_extreme_rules_do_not_panic() {
        for freq in ["daily", "weekly", "monthly", "yearly"] {
            for interval in [0, 50, 1000, u32::MAX] {
                for nth in [None, Some(5), Some(i32::MAX)] {
                    for due in ["9999-12-31", "0000-01-01", "2026-12-29"] {
                        let _ = step(due, Rule { interval, ..rule(freq, &["tu"], nth) }, "2026-12-20T00:00:00Z");
                    }
                }
            }
        }
    }
}
