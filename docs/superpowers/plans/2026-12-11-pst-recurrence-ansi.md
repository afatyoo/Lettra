# PST recurring events and ANSI files: implementation plan (Part 1)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Import Outlook recurring appointments from PST files as real recurring events, and open old ANSI PST files.

**Architecture:** A new pure parser `pst_recur.rs` turns the MAPI recurrence blob into Lettra's `Rule` plus deleted dates and modified instances. `EventInput` gains optional full rules and excluded dates so the JMAP and EWS writers can send them. A small `pst_store.rs` wraps the Unicode and ANSI stores of `outlook-pst` behind one enum, so `pst.rs` reads both formats with the same code.

**Tech Stack:** Rust (Tauri 2), `outlook-pst` 1.2, `chrono`, `encoding_rs`, JMAP CalendarEvent, EWS CreateItem.

Spec: `docs/superpowers/specs/2026-12-11-tasks-notes-design.md`, Part 1.

**Deviation from spec, on purpose:** a modified instance (moved time or changed title) is imported as an excluded date on the series plus a separate single event, instead of a JMAP recurrence override. This works the same for JMAP and Exchange (EWS cannot create modified occurrences in CreateItem).

**Repo rules:** do not commit until the user asks. Run every command from `src-tauri/` unless stated.

---

## File map

| File | Change |
|---|---|
| `src-tauri/src/pst_recur.rs` | new: parse recurrence blob ([MS-OXOCAL] 2.2.1.44) |
| `src-tauri/src/calendar.rs` | `Rule.nth`; `EventInput.rules`, `EventInput.excluded`; writer and parser |
| `src-tauri/src/recurrence.rs` | expand monthly and yearly rules with `by_day` + `nth` |
| `src-tauri/src/ews_pim.rs` | EWS `<t:Recurrence>` from a full `Rule` |
| `src-tauri/src/pst.rs` | read 0x8216, `PstEvent.recur`; use `pst_store` |
| `src-tauri/src/pst_store.rs` | new: Unicode/ANSI store enum |
| `src-tauri/src/commands.rs` | `pst_event_input` maps rules; modified instances become events |
| `src-tauri/src/lib.rs` | `pub mod pst_recur; pub mod pst_store;` |
| `src-tauri/Cargo.toml` | `encoding_rs = "0.8"` |

---

### Task 1: Recurrence blob parser

**Files:** Create `src-tauri/src/pst_recur.rs`; modify `src-tauri/src/lib.rs`.

Blob layout (all little endian, times are minutes since 1601-01-01 local time):

```
u16 ReaderVersion (0x3004)   u16 WriterVersion (0x3004)
u16 RecurFrequency  0x200A daily, 0x200B weekly, 0x200C monthly, 0x200D yearly
u16 PatternType     0 day, 1 week, 2 month, 3 month nth, 4 month end
u16 CalendarType    u32 FirstDateTime   u32 Period   u32 SlidingFlag
PatternTypeSpecific:
  week (1):        u32 day mask (Sun 0x01, Mon 0x02 ... Sat 0x40)
  month (2), end (4): u32 day of month
  month nth (3):   u32 day mask, u32 N (1..4, 5 = last)
u32 EndType  0x2021 by date, 0x2022 after N, 0x2023 or 0xFFFFFFFF never
u32 OccurrenceCount   u32 FirstDOW
u32 DeletedInstanceCount, then that many u32 (date at 00:00)
u32 ModifiedInstanceCount, then that many u32
u32 StartDate   u32 EndDate
-- appointment part --
u32 ReaderVersion2  u32 WriterVersion2
u32 StartTimeOffset u32 EndTimeOffset (minutes after midnight)
u16 ExceptionCount, then ExceptionInfo:
  u32 StartDateTime u32 EndDateTime u32 OriginalStartDate u16 OverrideFlags
  0x0001 subject:  u16 len, u16 len2, len2 bytes (ANSI)
  0x0002 u32  0x0004 u32  0x0008 u32
  0x0010 location: u16 len, u16 len2, len2 bytes
  0x0020 u32  0x0040 u32  0x0080 u32  0x0100 u32
```

Period: daily = minutes (divide by 1440), weekly = weeks, monthly = months, yearly = months (divide by 12).

- [ ] **Step 1: Write the failing tests** at the bottom of the new file.

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    /// Builds a blob from parts so each test states only what it checks.
    struct B(Vec<u8>);
    impl B {
        fn new() -> B { B(Vec::new()) }
        fn u16(mut self, v: u16) -> B { self.0.extend(v.to_le_bytes()); self }
        fn u32(mut self, v: u32) -> B { self.0.extend(v.to_le_bytes()); self }
    }
    fn mins(y: i32, m: u32, d: u32) -> u32 {
        let base = NaiveDate::from_ymd_opt(1601, 1, 1).unwrap();
        ((NaiveDate::from_ymd_opt(y, m, d).unwrap() - base).num_minutes()) as u32
    }
    /// Header up to and including PatternType + CalendarType, FirstDateTime, Period, SlidingFlag.
    fn head(freq: u16, pattern: u16, period: u32) -> B {
        B::new().u16(0x3004).u16(0x3004).u16(freq).u16(pattern).u16(0).u32(0).u32(period).u32(0)
    }
    /// Tail: end type, count, first DOW, no deleted, no modified, start, end, appointment part, no exceptions.
    fn tail(b: B, end_type: u32, count: u32, end: u32) -> Vec<u8> {
        b.u32(end_type).u32(count).u32(1).u32(0).u32(0).u32(mins(2026, 1, 5)).u32(end)
            .u32(0x3006).u32(0x3009).u32(9 * 60).u32(10 * 60).u16(0).0
    }

    #[test]
    fn weekly_mon_wed_ten_times() {
        let blob = tail(head(0x200B, 1, 1).u32(0x02 | 0x08), 0x2022, 10, 0);
        let r = parse(&blob).unwrap();
        assert_eq!(r.rule.frequency, "weekly");
        assert_eq!(r.rule.interval, 1);
        assert_eq!(r.rule.by_day, vec!["mo", "we"]);
        assert_eq!(r.rule.count, Some(10));
        assert_eq!(r.start_offset, 9 * 60);
    }

    #[test]
    fn every_two_days_until_date() {
        let blob = tail(head(0x200A, 0, 2 * 1440), 0x2021, 0, mins(2026, 3, 1));
        let r = parse(&blob).unwrap();
        assert_eq!((r.rule.frequency.as_str(), r.rule.interval), ("daily", 2));
        assert_eq!(r.rule.until.as_deref(), Some("2026-03-01T23:59:59"));
    }

    #[test]
    fn every_weekday_is_weekly_by_day() {
        let blob = tail(head(0x200A, 1, 1).u32(0x3E), 0x2023, 0, 0);
        let r = parse(&blob).unwrap();
        assert_eq!(r.rule.frequency, "weekly");
        assert_eq!(r.rule.by_day, vec!["mo", "tu", "we", "th", "fr"]);
        assert_eq!((r.rule.count, r.rule.until.clone()), (None, None));
    }

    #[test]
    fn monthly_last_friday() {
        let blob = tail(head(0x200C, 3, 1).u32(0x20).u32(5), 0x2023, 0, 0);
        let r = parse(&blob).unwrap();
        assert_eq!(r.rule.frequency, "monthly");
        assert_eq!(r.rule.by_day, vec!["fr"]);
        assert_eq!(r.rule.nth, Some(-1));
    }

    #[test]
    fn yearly_every_year_by_date() {
        let blob = tail(head(0x200D, 2, 12).u32(17), 0x2023, 0, 0);
        let r = parse(&blob).unwrap();
        assert_eq!((r.rule.frequency.as_str(), r.rule.interval), ("yearly", 1));
        assert!(r.rule.by_day.is_empty());
    }

    #[test]
    fn deleted_and_modified_instances() {
        let b = head(0x200B, 1, 1).u32(0x02).u32(0x2023).u32(0).u32(1)
            .u32(2).u32(mins(2026, 1, 12)).u32(mins(2026, 1, 19))
            .u32(1).u32(mins(2026, 1, 19))
            .u32(mins(2026, 1, 5)).u32(0)
            .u32(0x3006).u32(0x3009).u32(9 * 60).u32(10 * 60)
            .u16(1)
            .u32(mins(2026, 1, 19) + 14 * 60).u32(mins(2026, 1, 19) + 15 * 60).u32(mins(2026, 1, 19) + 9 * 60)
            .u16(0x0001).u16(6).u16(5);
        let mut blob = b.0;
        blob.extend(b"Moved");
        let r = parse(&blob).unwrap();
        assert_eq!(r.deleted, vec![NaiveDate::from_ymd_opt(2026, 1, 12).unwrap(), NaiveDate::from_ymd_opt(2026, 1, 19).unwrap()]);
        assert_eq!(r.modified.len(), 1);
        let m = &r.modified[0];
        assert_eq!(m.start.to_string(), "2026-01-19 14:00:00");
        assert_eq!(m.end.to_string(), "2026-01-19 15:00:00");
        assert_eq!(m.subject.as_deref(), Some("Moved"));
    }

    #[test]
    fn truncated_blob_is_none() {
        assert!(parse(&[0x04, 0x30, 0x04]).is_none());
        let full = tail(head(0x200B, 1, 1).u32(0x02), 0x2022, 3, 0);
        assert!(parse(&full[..full.len() - 9]).is_some(), "missing exceptions still gives the rule");
    }
}
```

- [ ] **Step 2: Register the module and run the tests.**

In `src-tauri/src/lib.rs` next to `pub mod pst;` add `pub mod pst_recur;`.

Run: `cargo test --lib pst_recur`
Expected: compile error, `parse` not found.

- [ ] **Step 3: Write the parser** above the tests.

```rust
//! Membaca pola pengulangan janji temu Outlook (PidLidAppointmentRecur, [MS-OXOCAL] 2.2.1.44)
//! menjadi aturan pengulangan Lettra. Semua waktu di blob adalah waktu lokal, menit sejak 1601.
use crate::calendar::Rule;
use chrono::{Duration, NaiveDate, NaiveDateTime};

#[derive(Debug, Clone, PartialEq)]
pub struct Modified {
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    /// Tanggal asli kejadian yang dipindah.
    pub original: NaiveDate,
    pub subject: Option<String>,
    pub location: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Recur {
    pub rule: Rule,
    /// Tanggal kejadian yang dihapus atau dipindah (dikecualikan dari seri).
    pub deleted: Vec<NaiveDate>,
    pub modified: Vec<Modified>,
    /// Menit setelah tengah malam lokal saat acara mulai.
    pub start_offset: u32,
}

struct R<'a>(&'a [u8], usize);
impl R<'_> {
    fn u16(&mut self) -> Option<u16> {
        let b = self.0.get(self.1..self.1 + 2)?;
        self.1 += 2;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        let b = self.0.get(self.1..self.1 + 4)?;
        self.1 += 4;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn bytes(&mut self, n: usize) -> Option<&[u8]> {
        let b = self.0.get(self.1..self.1 + n)?;
        self.1 += n;
        Some(b)
    }
}

fn at(mins: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(1601, 1, 1).unwrap().and_hms_opt(0, 0, 0).unwrap() + Duration::minutes(mins as i64)
}

const DAY_CODES: [&str; 7] = ["su", "mo", "tu", "we", "th", "fr", "sa"];

/// Hari dari bitmask Outlook, diurutkan Senin dulu seperti ditulis di layar.
fn days(mask: u32) -> Vec<String> {
    [1, 2, 3, 4, 5, 6, 0].iter().filter(|i| mask & (1 << *i) != 0).map(|i| DAY_CODES[*i].to_string()).collect()
}

fn text(b: &[u8]) -> String {
    let (s, _, _) = encoding_rs::WINDOWS_1252.decode(b);
    s.into_owned()
}

pub fn parse(blob: &[u8]) -> Option<Recur> {
    let mut r = R(blob, 0);
    r.u16()?;
    r.u16()?;
    let freq = r.u16()?;
    let pattern = r.u16()?;
    r.u16()?;
    r.u32()?;
    let period = r.u32()?;
    r.u32()?;
    let (mut by_day, mut nth) = (Vec::new(), None);
    match pattern {
        1 => by_day = days(r.u32()?),
        2 | 4 => {
            r.u32()?;
        }
        3 => {
            by_day = days(r.u32()?);
            let n = r.u32()?;
            nth = Some(if n >= 5 { -1 } else { n as i32 });
        }
        _ => {}
    }
    let end_type = r.u32()?;
    let count = r.u32()?;
    r.u32()?;
    let deleted: Vec<NaiveDate> = (0..r.u32()?).map(|_| r.u32().map(|m| at(m).date())).collect::<Option<_>>()?;
    let modified_count = r.u32()?;
    for _ in 0..modified_count {
        r.u32()?;
    }
    r.u32()?;
    let end_date = r.u32()?;
    let (frequency, interval) = match (freq, pattern) {
        (0x200A, 1) => ("weekly", 1),
        (0x200A, _) => ("daily", (period / 1440).max(1)),
        (0x200B, _) => ("weekly", period.max(1)),
        (0x200C, _) => ("monthly", period.max(1)),
        (0x200D, _) => ("yearly", (period / 12).max(1)),
        _ => return None,
    };
    let rule = Rule {
        frequency: frequency.into(),
        interval,
        count: (end_type == 0x2022 && count > 0).then_some(count),
        until: (end_type == 0x2021).then(|| format!("{}T23:59:59", at(end_date).date().format("%Y-%m-%d"))),
        by_day,
        nth,
    };
    let mut out = Recur { rule, deleted, modified: Vec::new(), start_offset: 0 };
    // Bagian janji temu boleh hilang atau terpotong: aturan tetap dipakai.
    let appointment = (|| -> Option<()> {
        r.u32()?;
        r.u32()?;
        out.start_offset = r.u32()?;
        r.u32()?;
        for _ in 0..r.u16()? {
            let start = at(r.u32()?);
            let end = at(r.u32()?);
            let original = at(r.u32()?).date();
            let flags = r.u16()?;
            let mut m = Modified { start, end, original, subject: None, location: None };
            for bit in 0..9u16 {
                if flags & (1 << bit) == 0 {
                    continue;
                }
                match bit {
                    0 | 4 => {
                        r.u16()?;
                        let n = r.u16()? as usize;
                        let s = text(r.bytes(n)?);
                        if bit == 0 { m.subject = Some(s) } else { m.location = Some(s) }
                    }
                    _ => {
                        r.u32()?;
                    }
                }
            }
            out.modified.push(m);
        }
        Some(())
    })();
    let _ = appointment;
    Some(out)
}
```

Add `encoding_rs = "0.8"` under `[dependencies]` in `src-tauri/Cargo.toml`.

- [ ] **Step 4: Run the tests.** The test file uses `Rule.nth`, added in Task 2; do Task 2 Step 3 (the field only) first if it fails to compile on `nth`.

Run: `cargo test --lib pst_recur`
Expected: 7 passed.

---

### Task 2: `Rule.nth` and monthly/yearly nth-weekday expansion

**Files:** Modify `src-tauri/src/calendar.rs` (struct `Rule` line 39, `parse_event` line 260, `rules_json` line 324), `src-tauri/src/recurrence.rs` (`collect_rule`, monthly and yearly arms).

- [ ] **Step 1: Failing tests** in `src-tauri/src/recurrence.rs` test module.

```rust
#[test]
fn monthly_second_tuesday_and_last_friday() {
    use crate::recurrence::parse_local;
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
```

And in `src-tauri/src/calendar.rs` tests:

```rust
#[test]
fn nth_rule_round_trips_through_jmap_json() {
    let mut input = sample_input();
    input.rules = Some(vec![Rule { frequency: "monthly".into(), interval: 1, count: None, until: None, by_day: vec!["fr".into()], nth: Some(-1) }]);
    input.excluded = vec!["2026-02-27T09:00:00".into()];
    let v = build_create(&input, "");
    assert_eq!(v["recurrenceRules"][0]["byDay"][0], json!({ "@type": "NDay", "day": "fr", "nthOfPeriod": -1 }));
    assert_eq!(v["recurrenceOverrides"]["2026-02-27T09:00:00"]["excluded"], json!(true));
    let e = parse_event(&v);
    assert_eq!(e.rules[0].nth, Some(-1));
    assert_eq!(e.excluded, vec!["2026-02-27T09:00:00"]);
}
```

If the calendar tests have no `sample_input()` helper, add one that returns the `EventInput` already used by the nearest existing `build_create` test (copy its literal).

- [ ] **Step 2: Run, expect failure.** `cargo test --lib calendar recurrence` → compile errors on `nth`, `rules`, `excluded`.

- [ ] **Step 3: Implement.**

`Rule`: add

```rust
    /// Kemunculan ke-n dari hari di by_day dalam bulan (1..4, -1 = terakhir). Hanya bulanan dan tahunan.
    #[serde(default)]
    pub nth: Option<i32>,
```

Every existing `Rule { .. }` literal in the crate gets `nth: None` (find them with `grep -rn "Rule {" src`).

`parse_event`: `nth: r["byDay"][0]["nthOfPeriod"].as_i64().map(|n| n as i32),`.

`EventInput`: add

```rust
    /// Aturan lengkap (dari impor). Bila ada, menggantikan `repeat` dan `repeat_count`.
    #[serde(default)]
    pub rules: Option<Vec<Rule>>,
    /// Kejadian yang dikecualikan, waktu lokal awal kejadian "YYYY-MM-DDTHH:MM:SS".
    #[serde(default)]
    pub excluded: Vec<String>,
```

`rules_json`:

```rust
fn rules_json(input: &EventInput) -> Value {
    if let Some(rules) = &input.rules {
        return Value::Array(rules.iter().map(rule_json).collect());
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

fn rule_json(r: &Rule) -> Value {
    let mut v = json!({ "@type": "RecurrenceRule", "frequency": r.frequency, "interval": r.interval.max(1) });
    if let Some(c) = r.count { v["count"] = json!(c); }
    if let Some(u) = &r.until { v["until"] = json!(u); }
    if !r.by_day.is_empty() {
        v["byDay"] = Value::Array(r.by_day.iter().map(|d| {
            let mut day = json!({ "@type": "NDay", "day": d });
            if let Some(n) = r.nth { day["nthOfPeriod"] = json!(n); }
            day
        }).collect());
    }
    v
}
```

`base_fields`, after the `recurrenceRules` insert:

```rust
    if !input.excluded.is_empty() {
        let o: serde_json::Map<String, Value> = input.excluded.iter().map(|k| (k.clone(), json!({ "excluded": true }))).collect();
        obj.insert("recurrenceOverrides".into(), Value::Object(o));
    }
```

`recurrence.rs`, `collect_rule`: replace the monthly and yearly arms.

```rust
            "monthly" | "yearly" if rule.nth.is_some() && !by_day.is_empty() => {
                let months = if rule.frequency == "monthly" { step * interval } else { step * interval * 12 };
                if let Some(first) = add_months(with_time_of(start.date().with_day(1).unwrap(), start), months) {
                    if let Some(day) = nth_weekday(first.date(), by_day[0], rule.nth.unwrap()) {
                        candidates.push(with_time_of(day, start));
                    }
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
```

and the helper:

```rust
/// Hari `wd` ke-n dalam bulan yang memuat `first` (tanggal 1). n = -1 berarti yang terakhir.
fn nth_weekday(first: NaiveDate, wd: Weekday, n: i32) -> Option<NaiveDate> {
    let shift = (wd.num_days_from_monday() as i64 - first.weekday().num_days_from_monday() as i64).rem_euclid(7);
    let first_hit = first + Duration::days(shift);
    if n > 0 {
        let d = first_hit + Duration::weeks((n - 1) as i64);
        return (d.month() == first.month()).then_some(d);
    }
    let mut d = first_hit;
    while (d + Duration::weeks(1)).month() == first.month() {
        d += Duration::weeks(1);
    }
    Some(d)
}
```

Add `use chrono::Datelike;` if missing.

- [ ] **Step 4: Run.** `cargo test --lib` → all pass (previous count + 2).

---

### Task 3: EWS recurrence from a full rule

**Files:** Modify `src-tauri/src/ews_pim.rs` function `recurrence` (line 264).

- [ ] **Step 1: Failing test** in the `ews_pim` tests module.

```rust
#[test]
fn ews_recurrence_from_full_rules() {
    use crate::calendar::Rule;
    let start = crate::recurrence::parse_local("2026-01-30T09:00:00").unwrap();
    let mut input: crate::calendar::EventInput = serde_json::from_value(serde_json::json!({
        "calendarId": "c", "title": "x", "start": "2026-01-30T09:00:00", "duration": "PT1H", "allDay": false, "repeat": "none"
    })).unwrap();
    input.rules = Some(vec![Rule { frequency: "monthly".into(), interval: 1, count: Some(4), until: None, by_day: vec!["fr".into()], nth: Some(-1) }]);
    let x = recurrence(&input, start);
    assert!(x.contains("<t:RelativeMonthlyRecurrence><t:Interval>1</t:Interval><t:DaysOfWeek>Friday</t:DaysOfWeek><t:DayOfWeekIndex>Last</t:DayOfWeekIndex></t:RelativeMonthlyRecurrence>"), "{x}");
    assert!(x.contains("<t:NumberOfOccurrences>4</t:NumberOfOccurrences>"));

    input.rules = Some(vec![Rule { frequency: "weekly".into(), interval: 2, count: None, until: Some("2026-06-30T23:59:59".into()), by_day: vec!["mo".into(), "we".into()], nth: None }]);
    let x = recurrence(&input, start);
    assert!(x.contains("<t:WeeklyRecurrence><t:Interval>2</t:Interval><t:DaysOfWeek>Monday Wednesday</t:DaysOfWeek></t:WeeklyRecurrence>"), "{x}");
    assert!(x.contains("<t:EndDateRecurrence><t:StartDate>2026-01-30</t:StartDate><t:EndDate>2026-06-30</t:EndDate></t:EndDateRecurrence>"));
}
```

- [ ] **Step 2: Run, expect failure.** `cargo test --lib ews_recurrence_from_full_rules`

- [ ] **Step 3: Implement.** At the top of `recurrence`:

```rust
    if let Some(rule) = input.rules.as_ref().and_then(|r| r.first()) {
        return full_recurrence(rule, start);
    }
```

and add:

```rust
fn day_name(code: &str) -> Option<&'static str> {
    ["mo", "tu", "we", "th", "fr", "sa", "su"].iter().position(|c| *c == code).map(|i| DAYS[i])
}

fn full_recurrence(rule: &crate::calendar::Rule, start: NaiveDateTime) -> String {
    use chrono::Datelike;
    let n = rule.interval.max(1);
    let days = || rule.by_day.iter().filter_map(|d| day_name(d)).collect::<Vec<_>>().join(" ");
    let index = |nth: i32| ["First", "Second", "Third", "Fourth"].get((nth - 1) as usize).copied().unwrap_or("Last");
    let pattern = match (rule.frequency.as_str(), rule.nth) {
        ("daily", _) => format!("<t:DailyRecurrence><t:Interval>{n}</t:Interval></t:DailyRecurrence>"),
        ("weekly", _) => {
            let d = if rule.by_day.is_empty() { DAYS[start.weekday().num_days_from_monday() as usize].to_string() } else { days() };
            format!("<t:WeeklyRecurrence><t:Interval>{n}</t:Interval><t:DaysOfWeek>{d}</t:DaysOfWeek></t:WeeklyRecurrence>")
        }
        ("monthly", Some(k)) if !rule.by_day.is_empty() => format!("<t:RelativeMonthlyRecurrence><t:Interval>{n}</t:Interval><t:DaysOfWeek>{}</t:DaysOfWeek><t:DayOfWeekIndex>{}</t:DayOfWeekIndex></t:RelativeMonthlyRecurrence>", days(), index(k)),
        ("monthly", _) => format!("<t:AbsoluteMonthlyRecurrence><t:Interval>{n}</t:Interval><t:DayOfMonth>{}</t:DayOfMonth></t:AbsoluteMonthlyRecurrence>", start.day()),
        ("yearly", Some(k)) if !rule.by_day.is_empty() => format!("<t:RelativeYearlyRecurrence><t:DaysOfWeek>{}</t:DaysOfWeek><t:DayOfWeekIndex>{}</t:DayOfWeekIndex><t:Month>{}</t:Month></t:RelativeYearlyRecurrence>", days(), index(k), MONTHS[start.month0() as usize]),
        ("yearly", _) => format!("<t:AbsoluteYearlyRecurrence><t:DayOfMonth>{}</t:DayOfMonth><t:Month>{}</t:Month></t:AbsoluteYearlyRecurrence>", start.day(), MONTHS[start.month0() as usize]),
        _ => return String::new(),
    };
    let date = start.format("%Y-%m-%d");
    let range = match (rule.count, rule.until.as_deref()) {
        (Some(c), _) => format!("<t:NumberedRecurrence><t:StartDate>{date}</t:StartDate><t:NumberOfOccurrences>{c}</t:NumberOfOccurrences></t:NumberedRecurrence>"),
        (None, Some(u)) => format!("<t:EndDateRecurrence><t:StartDate>{date}</t:StartDate><t:EndDate>{}</t:EndDate></t:EndDateRecurrence>", &u[..10.min(u.len())]),
        _ => format!("<t:NoEndRecurrence><t:StartDate>{date}</t:StartDate></t:NoEndRecurrence>"),
    };
    format!("<t:Recurrence>{pattern}{range}</t:Recurrence>")
}
```

Excluded dates on EWS: after CreateItem returns the series id, delete each excluded occurrence. In `ews_pim::save_event` (the function that calls `recurrence`), after a successful create when `!input.excluded.is_empty()`: fetch the series with `GetItem` for `calendar:ModifiedOccurrences`-free approach is not needed; instead send one `DeleteItem` per excluded date using `<t:OccurrenceItemId RecurringMasterId="{id}" InstanceIndex="{i}"/>`, where `i` is the 1-based position of that date in `crate::recurrence::expand` of the local event. Compute the index with:

```rust
let ev = crate::calendar::local_event(input, &id, None);
let all = crate::recurrence::expand(&Event { excluded: vec![], ..ev }, far_past, far_future);
let index = |key: &str| all.iter().position(|o| o.start == key).map(|p| p + 1);
```

Write a unit test for the index helper (pure function `occurrence_indexes(input) -> Vec<usize>`) and keep the network call untested, like the existing EWS writers.

- [ ] **Step 4: Run.** `cargo test --lib` → all pass.

---

### Task 4: Read recurrence from PST and convert

**Files:** Modify `src-tauri/src/pst.rs` (`PstEvent`, `read_events`), `src-tauri/src/commands.rs` (`pst_event_input`, `pst_import_pim` event branch, `pst_tests`).

- [ ] **Step 1: Failing test** in `commands.rs` `pst_tests`.

```rust
#[test]
fn recurring_pst_event_becomes_rule_and_exceptions() {
    use chrono::{NaiveDate, TimeZone, Utc};
    let recur = crate::pst_recur::Recur {
        rule: crate::calendar::Rule { frequency: "weekly".into(), interval: 1, count: Some(5), until: None, by_day: vec!["mo".into()], nth: None },
        deleted: vec![NaiveDate::from_ymd_opt(2026, 1, 12).unwrap(), NaiveDate::from_ymd_opt(2026, 1, 19).unwrap()],
        modified: vec![crate::pst_recur::Modified {
            start: NaiveDate::from_ymd_opt(2026, 1, 19).unwrap().and_hms_opt(14, 0, 0).unwrap(),
            end: NaiveDate::from_ymd_opt(2026, 1, 19).unwrap().and_hms_opt(15, 0, 0).unwrap(),
            original: NaiveDate::from_ymd_opt(2026, 1, 19).unwrap(),
            subject: Some("Moved".into()),
            location: None,
        }],
        start_offset: 9 * 60,
    };
    // Series starts Monday 5 Jan 2026 09:00 local, stored in PST as 02:00 UTC (UTC+7).
    let e = crate::pst::PstEvent {
        title: "Standup".into(),
        start: Some(Utc.with_ymd_and_hms(2026, 1, 5, 2, 0, 0).unwrap()),
        end: Some(Utc.with_ymd_and_hms(2026, 1, 5, 3, 0, 0).unwrap()),
        recur: Some(recur),
        ..Default::default()
    };
    let list = pst_event_inputs(&e, "cal", "me@x");
    assert_eq!(list.len(), 2, "series plus the moved occurrence");
    let series = &list[0];
    assert_eq!(series.rules.as_ref().unwrap()[0].by_day, vec!["mo"]);
    assert_eq!(series.excluded, vec!["2026-01-12T02:00:00", "2026-01-19T02:00:00"]);
    let moved = &list[1];
    assert_eq!(moved.title, "Moved");
    assert_eq!(moved.start, "2026-01-19T07:00:00");
    assert_eq!(moved.duration, "PT60M");
    assert!(moved.rules.is_none());
}
```

- [ ] **Step 2: Run, expect failure.** `cargo test --lib recurring_pst_event` → `pst_event_inputs` and `PstEvent.recur` missing.

- [ ] **Step 3: Implement.**

`pst.rs`: add to `PstEvent` (keep `Default` derive):

```rust
    pub recur: Option<crate::pst_recur::Recur>,
```

`PstEvent` must derive `Default`; `Recur` does not need `Default` because the field is an `Option`. In `read_events` add `let recur_id = named.id(PSETID_APPOINTMENT, 0x8216);` and in the pushed struct:

```rust
            recur: recur_id.and_then(|i| match p.get(i) {
                Some(PropertyValue::Binary(b)) => crate::pst_recur::parse(b.buffer()),
                _ => None,
            }),
```

Also record whether the item was flagged recurring (`PidLidRecurring`, LID 0x8223, Boolean) but the blob failed to parse: add `pub recur_unreadable: bool` to `PstEvent`, set it to `recurring && recur.is_none()`.

`commands.rs`: rename `pst_event_input` to `pst_event_inputs` returning `Vec<EventInput>`. Keep the existing body as the inner `one(...)` builder and add:

```rust
pub fn pst_event_inputs(e: &crate::pst::PstEvent, calendar_id: &str, organizer: &str) -> Vec<EventInput> {
    let Some(mut series) = pst_event_input(e, calendar_id, organizer) else { return vec![] };
    let Some(recur) = &e.recur else { return vec![series] };
    let start = e.start.expect("pst_event_input checked start");
    // Selisih waktu lokal Outlook terhadap UTC, dihitung dari awal seri.
    let offset = local_offset(start, recur.start_offset);
    let local_time = (start.naive_utc() + offset).time();
    series.rules = Some(vec![recur.rule.clone()]);
    series.excluded = recur.deleted.iter().map(|d| crate::recurrence::format_local(d.and_time(local_time) - offset)).collect();
    let mut out = vec![series];
    for m in &recur.modified {
        let single = crate::pst::PstEvent {
            title: m.subject.clone().unwrap_or_else(|| e.title.clone()),
            location: m.location.clone().unwrap_or_else(|| e.location.clone()),
            description: e.description.clone(),
            start: Some(chrono::Utc.from_utc_datetime(&(m.start - offset))),
            end: Some(chrono::Utc.from_utc_datetime(&(m.end - offset))),
            all_day: e.all_day,
            recur: None,
            recur_unreadable: false,
        };
        out.extend(pst_event_input(&single, calendar_id, organizer));
    }
    out
}
```

Add the offset helper next to it:

```rust
fn local_offset(start: chrono::DateTime<chrono::Utc>, start_offset: u32) -> chrono::Duration {
    let utc_minutes = (start.time().num_seconds_from_midnight() / 60) as i64;
    let mut diff = start_offset as i64 - utc_minutes;
    // Zona waktu berada di -12..+14 jam; bawa selisih ke rentang itu.
    if diff > 14 * 60 { diff -= 24 * 60 }
    if diff < -12 * 60 { diff += 24 * 60 }
    chrono::Duration::minutes(diff)
}
```

Excluded keys are the deleted date at the series' local start time, minus the offset, formatted as UTC local strings because PST events are written with `timeZone: "UTC"`.

In `pst_import_pim`, the event loop iterates `pst_event_inputs(e, ...)` instead of one input; when the list is empty count a failure as today. When `e.recur_unreadable`, push the error "Pengulangan acara tidak terbaca, diimpor sebagai satu kejadian" once via `first.get_or_insert` but still count the event as imported. Add that string with its English text to `src/locales/errors.ts`: `["Pengulangan acara tidak terbaca, diimpor sebagai satu kejadian", "Event repeat could not be read; imported as a single occurrence"]`.

- [ ] **Step 4: Run.** `cargo test --lib` → all pass. Then `npx tsc --noEmit` and `npx vitest run` from the repo root → clean, 247 passed.

---

### Task 5: ANSI PST through one store enum

**Files:** Create `src-tauri/src/pst_store.rs`; modify `src-tauri/src/pst.rs` (`open`, `sub_folders`, `walk`, `all_folders`, `Named::load`, `items`, attachment reading at line ~406 and message reading at line ~479, `text`).

- [ ] **Step 1: Failing test** in `pst.rs` tests.

```rust
#[test]
fn string8_uses_code_page() {
    // "Grüße" in Windows-1252
    let bytes = [0x47, 0x72, 0xFC, 0xDF, 0x65];
    assert_eq!(decode8(&bytes, Some(1252)), "Grüße");
    // Cyrillic "Да" in Windows-1251
    assert_eq!(decode8(&[0xC4, 0xE0], Some(1251)), "Да");
    assert_eq!(decode8(&[0x41, 0x00, 0x00], None), "A");
}
```

- [ ] **Step 2: Run, expect failure.** `cargo test --lib string8_uses_code_page`

- [ ] **Step 3: Implement.**

`pst_store.rs`:

```rust
//! Satu pintu untuk dua format PST: Unicode (Outlook 2003 ke atas) dan ANSI (97-2002).
use outlook_pst::messaging::attachment::{AnsiAttachment, Attachment, UnicodeAttachment};
use outlook_pst::messaging::message::{AnsiMessage, Message, UnicodeMessage};
use outlook_pst::messaging::store::{AnsiStore, EntryId, Store, UnicodeStore};
use outlook_pst::ndb::node_id::NodeId;
use outlook_pst::{AnsiPstFile, UnicodePstFile};
use std::path::Path;
use std::rc::Rc;

#[derive(Clone)]
pub enum PstStore {
    Unicode(Rc<UnicodeStore>),
    Ansi(Rc<AnsiStore>),
}

#[derive(Clone)]
pub enum PstMessage {
    Unicode(Rc<UnicodeMessage>),
    Ansi(Rc<AnsiMessage>),
}

impl PstStore {
    pub fn open(path: &Path) -> Result<PstStore, String> {
        let e = |e: std::io::Error| format!("Berkas PST tidak bisa dibaca: {e}");
        match UnicodePstFile::open(path) {
            Ok(f) => Ok(PstStore::Unicode(UnicodeStore::read(Rc::new(f)).map_err(e)?)),
            Err(first) => match AnsiPstFile::open(path) {
                Ok(f) => Ok(PstStore::Ansi(AnsiStore::read(Rc::new(f)).map_err(e)?)),
                Err(_) => Err(e(first)),
            },
        }
    }
    pub fn ansi(&self) -> bool {
        matches!(self, PstStore::Ansi(_))
    }
    pub fn store(&self) -> Rc<dyn Store> {
        match self {
            PstStore::Unicode(s) => s.clone(),
            PstStore::Ansi(s) => s.clone(),
        }
    }
    pub fn message(&self, eid: &EntryId) -> std::io::Result<PstMessage> {
        match self {
            PstStore::Unicode(s) => UnicodeMessage::read(s.clone(), eid, None).map(PstMessage::Unicode),
            PstStore::Ansi(s) => AnsiMessage::read(s.clone(), eid, None).map(PstMessage::Ansi),
        }
    }
}

impl PstMessage {
    pub fn message(&self) -> Rc<dyn Message> {
        match self {
            PstMessage::Unicode(m) => m.clone(),
            PstMessage::Ansi(m) => m.clone(),
        }
    }
    pub fn attachment(&self, id: NodeId) -> std::io::Result<Rc<dyn Attachment>> {
        Ok(match self {
            PstMessage::Unicode(m) => UnicodeAttachment::read(m.clone(), id, None)?,
            PstMessage::Ansi(m) => AnsiAttachment::read(m.clone(), id, None)?,
        })
    }
}
```

Check the exact import paths (`EntryId` location, `AnsiStore::read` signature) against `~/.cargo/registry/src/*/outlook-pst-1.2.0/src/messaging/` before compiling and adjust; the Unicode calls already used in `pst.rs` show the matching Unicode forms.

`pst.rs`:
- `open` returns `PstStore` via `PstStore::open`; delete the "ANSI not supported" branch and its string in `src/locales/errors.ts`.
- Functions taking `&Rc<UnicodeStore>` take `&PstStore`; inside, use `store.store()` where a `dyn Store` is needed, `store.message(&eid)` where `UnicodeMessage::read` was called, and `msg.attachment(node)` where `UnicodeAttachment::read` was called. Closures that took `&Rc<UnicodeMessage>` take `&PstMessage` and call `.message().properties()`.
- Text decoding:

```rust
/// Teks 8-bit (PST ANSI) memakai code page pesan; tanpa itu Windows-1252.
pub fn decode8(b: &[u8], cp: Option<i32>) -> String {
    let label = charset(cp.or(Some(1252)));
    let enc = encoding_rs::Encoding::for_label(label.as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252);
    let (s, _, _) = enc.decode(b);
    s.trim_end_matches('\0').to_string()
}
```

In `text`, the `String8` arm becomes `PropertyValue::String8(x) => decode8(x.buffer(), None)`. Where a message's code page is known (property 0x3FFD, falling back to 0x3FDE), call a new `text_cp(v, cp)` that passes it; use it for subject (0x0037), body (0x1000), sender and recipient names. Keep `text` for the rest.

- [ ] **Step 4: Run.** `cargo test --lib` → matches what Outlook shows.

- [ ] **Step 5: ANSI real-file check (needs the user's sample).** When the user provides an ANSI PST at `~/Downloads/<name>.pst`: `LETTRA_PST=... cargo test --lib real_file -- --ignored --nocapture` → folders listed, messages read, subjects readable. Until then, report this step as not run.

---

### Task 6: Real-file check, full suite, clippy

- [ ] **Step 1:** `LETTRA_PST=path/to/backup-calendar.pst cargo test --lib real_file -- --ignored --nocapture` → matches what Outlook shows.
- [ ] **Step 2:** Ask the user for a PST with a recurring meeting (weekly with one deleted and one moved occurrence) and run the same command on it; print `recur` in the `real_file` test output for calendar folders.
- [ ] **Step 3:** `cargo test --lib`, `cargo clippy --lib` (no new warnings in `pst_recur.rs`, `pst_store.rs`, `pst.rs`, `calendar.rs`, `recurrence.rs`, `ews_pim.rs`), and from the repo root `npx tsc --noEmit`, `npx vitest run`.
- [ ] **Step 4:** Update `README.md` limits line: drop "old ANSI files" and "recurring events come in as a single occurrence"; keep "tasks or notes" until Part 4.

## Known limits after Part 1

- Editing an imported recurring event in Lettra's event form saves it with the form's simple repeat (frequency only), so a rule like "last Friday of the month" and its excluded dates are lost on save. Only the importer sends full rules. Making the form keep unknown rules is a follow-up.
- The local-to-UTC offset is taken from the series start only. DST changes inside a series are followed only when the machine's time zone matches that offset; otherwise a fixed Etc/GMT zone is used (a half-hour zone with no match falls back to UTC with weekly days shifted, and monthly/yearly series become single occurrences).
- Hijri and other non-Gregorian calendar types are imported as single occurrences.
