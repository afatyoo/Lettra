//! Ekspansi acara berulang. Server hanya mengembalikan acara induk, jadi
//! kemunculan (occurrence) dihitung di sini, termasuk zona waktu dan DST.

use crate::calendar::{Event, Occurrence, Rule};
use chrono::{DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc, Weekday};
use chrono_tz::Tz;
use std::collections::HashSet;

/// Batas aman jumlah kemunculan yang dibuat sekali panggil.
pub const MAX_OCCURRENCES: usize = 2000;
/// Batas perulangan langkah pencarian, supaya tidak berputar tanpa akhir.
const MAX_STEPS: i64 = 5000;

/// "YYYY-MM-DDTHH:MM:SS" (boleh berakhiran Z) menjadi waktu lokal.
pub fn parse_local(s: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s.trim().trim_end_matches('Z'), "%Y-%m-%dT%H:%M:%S").ok()
}

pub fn format_local(t: NaiveDateTime) -> String {
    t.format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// ISO 8601 sederhana: PnD, PTnH, PTnM, dan gabungannya. Harus lebih dari nol.
pub fn parse_duration(s: &str) -> Option<Duration> {
    let rest = s.trim().strip_prefix('P')?;
    if rest.is_empty() {
        return None;
    }
    let (date_part, time_part) = match rest.split_once('T') {
        Some((d, t)) => (d, Some(t)),
        None => (rest, None),
    };
    let mut minutes: i64 = 0;
    let mut seen = false;
    if !date_part.is_empty() {
        let days: i64 = date_part.strip_suffix('D')?.parse().ok()?;
        minutes += days * 24 * 60;
        seen = true;
    }
    if let Some(time) = time_part {
        if time.is_empty() {
            return None;
        }
        let mut rem = time;
        if let Some(index) = rem.find('H') {
            let hours: i64 = rem[..index].parse().ok()?;
            minutes += hours * 60;
            seen = true;
            rem = &rem[index + 1..];
        }
        if !rem.is_empty() {
            let mins: i64 = rem.strip_suffix('M')?.parse().ok()?;
            minutes += mins;
            seen = true;
        }
    }
    if !seen || minutes <= 0 {
        return None;
    }
    Some(Duration::minutes(minutes))
}

/// Waktu lokal menjadi UTC. Waktu ambigu memakai yang paling awal, waktu yang
/// tidak ada (lompatan DST) digeser satu jam ke depan.
pub fn local_to_utc(tz: Option<Tz>, naive: NaiveDateTime) -> DateTime<Utc> {
    let Some(tz) = tz else {
        return Utc.from_utc_datetime(&naive);
    };
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(dt) => dt.with_timezone(&Utc),
        LocalResult::Ambiguous(a, b) => a.min(b).with_timezone(&Utc),
        LocalResult::None => {
            let shifted = naive + Duration::hours(1);
            match tz.from_local_datetime(&shifted) {
                LocalResult::Single(dt) => dt.with_timezone(&Utc),
                LocalResult::Ambiguous(a, b) => a.min(b).with_timezone(&Utc),
                LocalResult::None => Utc.from_utc_datetime(&naive),
            }
        }
    }
}

pub fn weekday_code(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "mo",
        Weekday::Tue => "tu",
        Weekday::Wed => "we",
        Weekday::Thu => "th",
        Weekday::Fri => "fr",
        Weekday::Sat => "sa",
        Weekday::Sun => "su",
    }
}

fn weekday_from_code(code: &str) -> Option<Weekday> {
    match code.trim().to_lowercase().as_str() {
        "mo" => Some(Weekday::Mon),
        "tu" => Some(Weekday::Tue),
        "we" => Some(Weekday::Wed),
        "th" => Some(Weekday::Thu),
        "fr" => Some(Weekday::Fri),
        "sa" => Some(Weekday::Sat),
        "su" => Some(Weekday::Sun),
        _ => None,
    }
}

fn add_months(start: NaiveDateTime, months: i64) -> Option<NaiveDateTime> {
    let total = start.year() as i64 * 12 + start.month0() as i64 + months;
    let year = total.div_euclid(12) as i32;
    let month = total.rem_euclid(12) as u32 + 1;
    NaiveDate::from_ymd_opt(year, month, start.day())?.and_hms_opt(start.hour(), start.minute(), start.second())
}

fn add_years(start: NaiveDateTime, years: i64) -> Option<NaiveDateTime> {
    NaiveDate::from_ymd_opt(start.year() + years as i32, start.month(), start.day())?
        .and_hms_opt(start.hour(), start.minute(), start.second())
}

fn with_time_of(day: NaiveDate, like: NaiveDateTime) -> NaiveDateTime {
    day.and_hms_opt(like.hour(), like.minute(), like.second()).unwrap_or(like)
}

/// Kemunculan ke-n (n = -1 terakhir) dari hari-hari `wds` dalam bulan yang memuat `first` (tanggal 1).
fn nth_weekday(first: NaiveDate, wds: &[Weekday], n: i32) -> Option<NaiveDate> {
    let days: Vec<NaiveDate> = (0..31)
        .map_while(|i| Some(first + Duration::days(i)).filter(|d| d.month() == first.month()))
        .filter(|d| wds.contains(&d.weekday()))
        .collect();
    if n > 0 {
        days.get(n as usize - 1).copied()
    } else {
        days.last().copied()
    }
}

/// Kumpulkan waktu lokal semua kemunculan satu aturan.
fn collect_rule(rule: &Rule, start: NaiveDateTime, out: &mut Vec<NaiveDateTime>) {
    let interval = rule.interval.max(1) as i64;
    let until = rule.until.as_deref().and_then(parse_local);
    let count = rule.count.filter(|c| *c > 0);
    let by_day: Vec<Weekday> = rule.by_day.iter().filter_map(|c| weekday_from_code(c)).collect();
    let mut pushed: u32 = 0;
    let mut step: i64 = 0;
    let mut produced_any = false;

    while step <= MAX_STEPS {
        if out.len() >= MAX_OCCURRENCES {
            return;
        }
        let mut candidates: Vec<NaiveDateTime> = Vec::new();
        match rule.frequency.as_str() {
            "daily" => candidates.push(start + Duration::days(step * interval)),
            "weekly" => {
                if by_day.is_empty() {
                    candidates.push(start + Duration::weeks(step * interval));
                } else {
                    let offset = start.weekday().num_days_from_monday() as i64;
                    let week_start = with_time_of(start.date() - Duration::days(offset), start);
                    let base = week_start + Duration::weeks(step * interval);
                    for day in &by_day {
                        let candidate = base + Duration::days(day.num_days_from_monday() as i64);
                        if candidate >= start {
                            candidates.push(candidate);
                        }
                    }
                    candidates.sort();
                }
            }
            "monthly" | "yearly" if rule.nth.is_some() && !by_day.is_empty() => {
                let months = if rule.frequency == "monthly" { step * interval } else { step * interval * 12 };
                let first = add_months(with_time_of(start.date().with_day(1).unwrap(), start), months);
                let n = rule.nth.unwrap_or(1);
                if let Some(day) = first.and_then(|f| nth_weekday(f.date(), &by_day, n)) {
                    candidates.push(with_time_of(day, start));
                }
            }
            "monthly" => {
                if let Some(c) = add_months(start, step * interval) {
                    candidates.push(c);
                }
            }
            "yearly" => {
                if let Some(c) = add_years(start, step * interval) {
                    candidates.push(c);
                }
            }
            _ => return,
        }

        let mut hit_until = false;
        for candidate in candidates {
            if candidate < start {
                continue;
            }
            if let Some(limit) = until {
                if candidate > limit {
                    hit_until = true;
                    break;
                }
            }
            out.push(candidate);
            pushed += 1;
            produced_any = true;
            if out.len() >= MAX_OCCURRENCES {
                return;
            }
            if let Some(max) = count {
                if pushed >= max {
                    return;
                }
            }
        }
        if hit_until {
            return;
        }
        // Bulan atau tahun yang tidak punya tanggal itu dilewati; berhenti kalau
        // sudah bergerak lebih jauh dari batas atas yang masuk akal.
        if !produced_any && step > 480 {
            return;
        }
        step += 1;
    }
}

/// Satu kejadian setelah perubahan khususnya diterapkan.
pub(crate) struct One {
    pub title: String,
    pub start: NaiveDateTime,
    pub duration: String,
    pub zone: Option<String>,
    pub all_day: bool,
    pub location: Option<String>,
}

/// Terapkan `recurrenceOverrides` (RFC 8984 4.3.5) pada satu kejadian. Bagian yang tidak disebut mengikuti seri,
/// nilai yang tidak terbaca diabaikan.
pub(crate) fn one(event: &Event, patch: &serde_json::Value, original: NaiveDateTime) -> One {
    let text = |k: &str| patch[k].as_str().map(str::to_string);
    let location = patch.as_object().into_iter().flatten().find_map(|(k, v)| match k.as_str() {
        "locations" => Some(v.as_object().and_then(|m| m.values().next()).and_then(|l| l["name"].as_str()).unwrap_or_default()),
        k if k.starts_with("locations/") && k.ends_with("/name") => v.as_str(),
        k if k.starts_with("locations/") && k.matches('/').count() == 1 => v["name"].as_str(),
        _ => None,
    });
    One {
        title: text("title").unwrap_or_else(|| event.title.clone()),
        start: patch["start"].as_str().and_then(parse_local).unwrap_or(original),
        duration: text("duration").filter(|d| parse_duration(d).is_some()).unwrap_or_else(|| event.duration.clone()),
        zone: if patch["timeZone"].is_null() { event.time_zone.clone() } else { text("timeZone") },
        all_day: patch["showWithoutTime"].as_bool().unwrap_or(event.all_day),
        location: location.map(str::to_string),
    }
}

/// Semua kemunculan sebuah acara yang beririsan dengan jendela `[from, to)`.
pub fn expand(event: &Event, from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<Occurrence> {
    let machine = if event.all_day { iana_time_zone::get_timezone().ok().and_then(|z| z.parse().ok()) } else { None };
    expand_in(event, from, to, machine)
}

/// `machine`: zona komputer. Acara seharian adalah tanggal, bukan saat: 24 Desember tetap 24 Desember di
/// mana pun dilihat, jadi dihitung dari tengah malam setempat.
pub(crate) fn expand_in(event: &Event, from: DateTime<Utc>, to: DateTime<Utc>, machine: Option<Tz>) -> Vec<Occurrence> {
    let Some(start_local) = parse_local(&event.start) else {
        return Vec::new();
    };
    if parse_duration(&event.duration).is_none() {
        return Vec::new();
    }

    let mut locals: Vec<NaiveDateTime> = Vec::new();
    if event.rules.is_empty() {
        locals.push(start_local);
    } else {
        for rule in &event.rules {
            collect_rule(rule, start_local, &mut locals);
        }
    }
    // Kunci di luar aturan adalah kejadian tambahan (RDATE).
    let known: HashSet<NaiveDateTime> = locals.iter().copied().collect();
    let extra = event.overrides.as_object().into_iter().flatten().filter_map(|(k, _)| parse_local(k));
    locals.extend(extra.filter(|k| !known.contains(k)).collect::<HashSet<_>>());

    let excluded: HashSet<&str> = event.excluded.iter().map(String::as_str).collect();
    let recurring = !event.rules.is_empty() || locals.len() > 1;
    let mut out = Vec::new();
    for original in locals {
        let key = format_local(original);
        if excluded.contains(key.as_str()) || event.overrides[&key]["excluded"].as_bool() == Some(true) {
            continue;
        }
        let one = one(event, &event.overrides[&key], original);
        let own = one.zone.as_deref().and_then(|name| name.parse::<Tz>().ok());
        let tz = if one.all_day && one.start.time() == chrono::NaiveTime::MIN { machine.or(own) } else { own };
        let Some(length) = parse_duration(&one.duration) else { continue };
        let begin = local_to_utc(tz, one.start);
        // Hari pergantian DST tidak tepat 24 jam.
        let end = if one.all_day { local_to_utc(tz, one.start + length) } else { begin + length };
        let overlaps = begin < to && end > from;
        let point_inside = begin == end && begin >= from && begin < to;
        if !overlaps && !point_inside {
            continue;
        }
        out.push(Occurrence {
            event_id: event.id.clone(),
            calendar_id: event.calendar_id.clone(),
            title: one.title,
            start_utc: begin.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            end_utc: end.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            all_day: one.all_day,
            color: None,
            recurring,
            local_start: key,
            location: one.location,
        });
    }
    out.sort_by(|a, b| a.start_utc.cmp(&b.start_utc));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::{Event, Rule};
    use chrono::TimeZone;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn event(start: &str, duration: &str, tz: Option<&str>, rules: Vec<Rule>) -> Event {
        Event {
            id: "e1".into(),
            uid: "u".into(),
            calendar_id: "c".into(),
            title: "Rapat".into(),
            description: String::new(),
            location: String::new(),
            start: start.into(),
            time_zone: tz.map(str::to_string),
            duration: duration.into(),
            all_day: false,
            rules,
            excluded: Vec::new(),
            overrides: serde_json::Value::Null,
            ..Default::default()
        }
    }

    fn weekly(by_day: &[&str], count: Option<u32>) -> Rule {
        Rule {
            frequency: "weekly".into(),
            interval: 1,
            count,
            until: None,
            by_day: by_day.iter().map(|s| s.to_string()).collect(),
            nth: None,
        }
    }

    #[test]
    fn all_day_stays_on_its_date_in_every_zone() {
        let run = |own: Option<&str>, machine: Tz| {
            let mut e = event("2026-12-24T00:00:00", "P1D", own, vec![]);
            e.all_day = true;
            let o = expand_in(&e, at("2026-12-01T00:00:00Z"), at("2027-01-01T00:00:00Z"), Some(machine)).remove(0);
            let local = |s: &str| at(s).with_timezone(&machine).naive_local().to_string();
            (local(&o.start_utc), local(&o.end_utc))
        };
        for own in [None, Some("Asia/Jakarta")] {
            for machine in [chrono_tz::Asia::Jakarta, chrono_tz::America::New_York, chrono_tz::UTC] {
                assert_eq!(run(own, machine), ("2026-12-24 00:00:00".to_string(), "2026-12-25 00:00:00".to_string()), "{own:?} {machine}");
            }
        }
        // Hari berakhirnya DST panjangnya 25 jam.
        let mut e = event("2026-11-01T00:00:00", "P1D", None, vec![]);
        e.all_day = true;
        let o = expand_in(&e, at("2026-10-01T00:00:00Z"), at("2026-12-01T00:00:00Z"), Some(chrono_tz::America::New_York)).remove(0);
        assert_eq!((o.start_utc.as_str(), o.end_utc.as_str()), ("2026-11-01T04:00:00Z", "2026-11-02T05:00:00Z"));
    }

    #[test]
    fn satu_acara_di_dalam_di_luar_dan_menyeberang_jendela() {
        let e = event("2026-12-03T10:00:00", "PT1H", Some("Asia/Jakarta"), vec![]);
        let inside = expand(&e, at("2026-12-03T00:00:00Z"), at("2026-12-04T00:00:00Z"));
        assert_eq!(inside.len(), 1);
        assert_eq!(inside[0].start_utc, "2026-12-03T03:00:00Z");

        assert!(expand(&e, at("2026-12-05T00:00:00Z"), at("2026-12-06T00:00:00Z")).is_empty());
        // 02:30Z-04:30Z menutup acara 03:00Z-04:00Z
        let straddle = expand(&e, at("2026-12-03T02:30:00Z"), at("2026-12-03T04:30:00Z"));
        assert_eq!(straddle.len(), 1);
    }

    #[test]
    fn harian_selang_dua_dengan_hitungan_lima() {
        let e = event(
            "2026-12-01T08:00:00",
            "PT30M",
            None,
            vec![Rule { frequency: "daily".into(), interval: 2, count: Some(5), until: None, by_day: vec![], nth: None }],
        );
        let out = expand(&e, at("2026-12-01T00:00:00Z"), at("2026-12-31T00:00:00Z"));
        let days: Vec<String> = out.iter().map(|o| o.local_start.clone()).collect();
        assert_eq!(days, [
            "2026-12-01T08:00:00",
            "2026-12-03T08:00:00",
            "2026-12-05T08:00:00",
            "2026-12-07T08:00:00",
            "2026-12-09T08:00:00",
        ]);
    }

    #[test]
    fn mingguan_tanpa_byday_memakai_hari_mulai() {
        // 2026-12-01 adalah Selasa.
        let e = event("2026-12-01T09:00:00", "PT1H", None, vec![weekly(&[], Some(3))]);
        let out = expand(&e, at("2026-12-01T00:00:00Z"), at("2026-12-31T00:00:00Z"));
        let days: Vec<String> = out.iter().map(|o| o.local_start[..10].to_string()).collect();
        assert_eq!(days, ["2026-12-01", "2026-12-08", "2026-12-15"]);
    }

    #[test]
    fn mingguan_dengan_byday_senin_dan_rabu() {
        // Mulai Selasa 1 Des 2026; Senin berikutnya 7 Des, Rabu 2 Des.
        let e = event("2026-12-01T09:00:00", "PT1H", None, vec![weekly(&["mo", "we"], Some(4))]);
        let out = expand(&e, at("2026-12-01T00:00:00Z"), at("2026-12-31T00:00:00Z"));
        let days: Vec<String> = out.iter().map(|o| o.local_start[..10].to_string()).collect();
        assert_eq!(days, ["2026-12-02", "2026-12-07", "2026-12-09", "2026-12-14"]);
    }

    #[test]
    fn bulanan_tanggal_31_melewati_bulan_pendek() {
        let e = event(
            "2026-01-31T09:00:00",
            "PT1H",
            None,
            vec![Rule { frequency: "monthly".into(), interval: 1, count: Some(4), until: None, by_day: vec![], nth: None }],
        );
        let out = expand(&e, at("2026-01-01T00:00:00Z"), at("2027-01-01T00:00:00Z"));
        let days: Vec<String> = out.iter().map(|o| o.local_start[..10].to_string()).collect();
        // Februari, April, Juni, September, November dilewati.
        assert_eq!(days, ["2026-01-31", "2026-03-31", "2026-05-31", "2026-07-31"]);
    }

    #[test]
    fn tahunan_29_februari_hanya_tahun_kabisat() {
        let e = event(
            "2028-02-29T09:00:00",
            "PT1H",
            None,
            vec![Rule { frequency: "yearly".into(), interval: 1, count: Some(2), until: None, by_day: vec![], nth: None }],
        );
        let out = expand(&e, at("2028-01-01T00:00:00Z"), at("2035-01-01T00:00:00Z"));
        let days: Vec<String> = out.iter().map(|o| o.local_start[..10].to_string()).collect();
        assert_eq!(days, ["2028-02-29", "2032-02-29"]);
    }

    #[test]
    fn until_ikut_dihitung_dan_count_termasuk_yang_pertama() {
        let mut rule = weekly(&[], None);
        rule.until = Some("2026-12-15T09:00:00".into());
        let e = event("2026-12-01T09:00:00", "PT1H", None, vec![rule]);
        let out = expand(&e, at("2026-12-01T00:00:00Z"), at("2027-01-31T00:00:00Z"));
        let days: Vec<String> = out.iter().map(|o| o.local_start[..10].to_string()).collect();
        assert_eq!(days, ["2026-12-01", "2026-12-08", "2026-12-15"]);
    }

    #[test]
    fn satu_kejadian_dipindah_diganti_dan_ditambah() {
        let mut e = event("2026-12-01T09:00:00", "PT1H", Some("Asia/Jakarta"), vec![weekly(&[], Some(4))]);
        e.overrides = serde_json::json!({
            "2026-12-08T09:00:00": { "start": "2026-12-09T13:00:00", "duration": "PT30M", "title": "Pindah", "locations/1/name": "Ruang 9" },
            "2026-12-15T09:00:00": { "title": "Judul saja", "start": "rusak" },
            "2026-12-22T09:00:00": { "excluded": true },
            "2026-12-30T10:00:00": {},
        });
        let run = |e: &Event, from: &str, to: &str| {
            expand(e, at(from), at(to)).into_iter().map(|o| (o.title, o.start_utc, o.end_utc, o.local_start, o.location)).collect::<Vec<_>>()
        };
        let row = |t: &str, s: &str, f: &str, k: &str, l: Option<&str>| (t.to_string(), s.to_string(), f.to_string(), k.to_string(), l.map(str::to_string));
        assert_eq!(
            run(&e, "2026-12-01T00:00:00Z", "2027-01-31T00:00:00Z"),
            [
                row("Rapat", "2026-12-01T02:00:00Z", "2026-12-01T03:00:00Z", "2026-12-01T09:00:00", None),
                row("Pindah", "2026-12-09T06:00:00Z", "2026-12-09T06:30:00Z", "2026-12-08T09:00:00", Some("Ruang 9")),
                row("Judul saja", "2026-12-15T02:00:00Z", "2026-12-15T03:00:00Z", "2026-12-15T09:00:00", None),
                row("Rapat", "2026-12-30T03:00:00Z", "2026-12-30T04:00:00Z", "2026-12-30T10:00:00", None),
            ]
        );
        // Dipindah ke luar atau ke dalam rentang yang sedang dilihat.
        assert!(run(&e, "2026-12-08T00:00:00Z", "2026-12-09T00:00:00Z").is_empty());
        assert_eq!(run(&e, "2026-12-09T00:00:00Z", "2026-12-10T00:00:00Z").len(), 1);
        // Zona sendiri untuk satu kejadian.
        e.overrides = serde_json::json!({ "2026-12-08T09:00:00": { "timeZone": "Asia/Tokyo" } });
        assert_eq!(run(&e, "2026-12-08T00:00:00Z", "2026-12-09T00:00:00Z")[0].1, "2026-12-08T00:00:00Z");
    }

    #[test]
    fn excluded_menghapus_satu_kemunculan() {
        let mut e = event("2026-12-01T09:00:00", "PT1H", None, vec![weekly(&[], Some(3))]);
        e.excluded = vec!["2026-12-08T09:00:00".into()];
        let out = expand(&e, at("2026-12-01T00:00:00Z"), at("2027-01-31T00:00:00Z"));
        let days: Vec<String> = out.iter().map(|o| o.local_start[..10].to_string()).collect();
        assert_eq!(days, ["2026-12-01", "2026-12-15"]);
    }

    #[test]
    fn mingguan_amsterdam_ikut_perubahan_dst() {
        // 29 Maret 2026: Amsterdam beralih dari +1 ke +2.
        let e = event("2026-03-22T09:00:00", "PT1H", Some("Europe/Amsterdam"), vec![weekly(&[], Some(3))]);
        let out = expand(&e, at("2026-03-20T00:00:00Z"), at("2026-04-10T00:00:00Z"));
        let utc: Vec<String> = out.iter().map(|o| o.start_utc.clone()).collect();
        assert_eq!(utc, [
            "2026-03-22T08:00:00Z",
            "2026-03-29T07:00:00Z",
            "2026-04-05T07:00:00Z",
        ]);
    }

    #[test]
    fn waktu_ambigu_di_new_york_memakai_yang_paling_awal() {
        // 1 November 2026 01:30 lokal terjadi dua kali; yang awal adalah 05:30Z.
        let e = event("2026-11-01T01:30:00", "PT30M", Some("America/New_York"), vec![]);
        let out = expand(&e, at("2026-11-01T00:00:00Z"), at("2026-11-02T00:00:00Z"));
        assert_eq!(out[0].start_utc, "2026-11-01T05:30:00Z");
    }

    #[test]
    fn waktu_yang_tidak_ada_di_new_york_digeser_satu_jam() {
        // 8 Maret 2026 02:30 tidak ada; digeser menjadi 03:30 EDT = 07:30Z.
        let e = event("2026-03-08T02:30:00", "PT30M", Some("America/New_York"), vec![]);
        let out = expand(&e, at("2026-03-08T00:00:00Z"), at("2026-03-09T00:00:00Z"));
        assert_eq!(out[0].start_utc, "2026-03-08T07:30:00Z");
    }

    #[test]
    fn acara_sepanjang_hari_dan_tanpa_zona() {
        let mut allday = event("2026-12-03T00:00:00", "P1D", Some("Asia/Jakarta"), vec![]);
        allday.all_day = true;
        let out = expand_in(&allday, at("2026-12-02T00:00:00Z"), at("2026-12-05T00:00:00Z"), Some(chrono_tz::Asia::Jakarta));
        assert!(out[0].all_day);
        assert_eq!(out[0].start_utc, "2026-12-02T17:00:00Z");
        assert_eq!(out[0].end_utc, "2026-12-03T17:00:00Z");

        let floating = event("2026-12-03T00:00:00", "P2D", None, vec![]);
        let out = expand_in(&floating, at("2026-12-01T00:00:00Z"), at("2026-12-10T00:00:00Z"), Some(chrono_tz::Asia::Jakarta));
        assert_eq!(out[0].start_utc, "2026-12-03T00:00:00Z");
        assert_eq!(out[0].end_utc, "2026-12-05T00:00:00Z");
    }

    #[test]
    fn batas_dua_ribu_kemunculan() {
        let e = event(
            "2000-01-01T09:00:00",
            "PT1H",
            None,
            vec![Rule { frequency: "daily".into(), interval: 1, count: None, until: None, by_day: vec![], nth: None }],
        );
        let out = expand(&e, at("1999-01-01T00:00:00Z"), at("2100-01-01T00:00:00Z"));
        assert_eq!(out.len(), MAX_OCCURRENCES);
    }

    #[test]
    fn durasi_iso_dikenali() {
        assert_eq!(parse_duration("P1D"), Some(Duration::days(1)));
        assert_eq!(parse_duration("PT1H30M"), Some(Duration::minutes(90)));
        assert_eq!(parse_duration("PT45M"), Some(Duration::minutes(45)));
        assert_eq!(parse_duration("P1DT2H"), Some(Duration::minutes(26 * 60)));
        assert_eq!(parse_duration("PT0M"), None);
        assert_eq!(parse_duration("P"), None);
        assert_eq!(parse_duration("1H"), None);
    }

    #[test]
    fn zona_tidak_dikenal_dianggap_tanpa_zona() {
        let e = event("2026-12-03T10:00:00", "PT1H", Some("Bukan/Zona"), vec![]);
        let out = expand(&e, at("2026-12-03T00:00:00Z"), at("2026-12-04T00:00:00Z"));
        assert_eq!(out[0].start_utc, "2026-12-03T10:00:00Z");
    }

    #[test]
    fn monthly_second_tuesday_and_last_friday() {
        let start = parse_local("2026-01-13T09:00:00").unwrap();
        let rule = Rule { frequency: "monthly".into(), interval: 1, count: Some(3), until: None, by_day: vec!["tu".into()], nth: Some(2) };
        let mut out = Vec::new();
        collect_rule(&rule, start, &mut out);
        let s: Vec<String> = out.iter().map(|t| t.format("%Y-%m-%d").to_string()).collect();
        assert_eq!(s, ["2026-01-13", "2026-02-10", "2026-03-10"]);

        let start = parse_local("2026-01-30T09:00:00").unwrap();
        let rule = Rule { frequency: "monthly".into(), interval: 1, count: Some(3), until: None, by_day: vec!["fr".into()], nth: Some(-1) };
        let mut out = Vec::new();
        collect_rule(&rule, start, &mut out);
        let s: Vec<String> = out.iter().map(|t| t.format("%Y-%m-%d").to_string()).collect();
        assert_eq!(s, ["2026-01-30", "2026-02-27", "2026-03-27"]);
    }

    #[test]
    fn last_weekday_of_month() {
        let start = parse_local("2026-01-30T09:00:00").unwrap();
        let rule = Rule { frequency: "monthly".into(), interval: 1, count: Some(3), until: None, by_day: ["mo", "tu", "we", "th", "fr"].map(String::from).to_vec(), nth: Some(-1) };
        let mut out = Vec::new();
        collect_rule(&rule, start, &mut out);
        let s: Vec<String> = out.iter().map(|t| t.format("%Y-%m-%d").to_string()).collect();
        assert_eq!(s, ["2026-01-30", "2026-02-27", "2026-03-31"]);
    }

    #[test]
    fn waktu_lokal_dihitung_dari_zona() {
        let _ = chrono::Utc.timestamp_opt(0, 0);
        assert_eq!(format_local(parse_local("2026-12-03T10:00:00").unwrap()), "2026-12-03T10:00:00");
        assert_eq!(weekday_code(Weekday::Mon), "mo");
    }
}
