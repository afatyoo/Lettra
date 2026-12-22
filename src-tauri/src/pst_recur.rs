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
    /// Tanggal lokal awal seri (StartDate di blob).
    pub start_date: NaiveDate,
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
    parse_full(blob).map(|(r, _, _)| r)
}

/// Pengulangan tugas (PidLidTaskRecurrence, [MS-OXOTASK] 2.2.2.2.15): RecurrencePattern saja,
/// tanpa bagian janji temu. Jumlah kejadian Outlook dihitung dari awal seri, jadi diganti
/// tanggal kejadian terakhir (EndDate) supaya tugas yang sedang berjalan tidak kelebihan.
/// Mengembalikan (aturan, tugas regenerasi "N hari setelah selesai").
pub fn parse_task(blob: &[u8]) -> Option<(Rule, bool)> {
    let (recur, end_date, sliding) = parse_full(blob)?;
    let mut rule = recur.rule;
    if rule.count.is_some() && end_date != NO_END && end_date != NO_END + 1 {
        rule.count = None;
        rule.until = Some(format!("{}T23:59:59", at(end_date).date().format("%Y-%m-%d")));
    }
    Some((rule, sliding))
}

/// EndDate untuk seri tanpa akhir.
const NO_END: u32 = 0x5AE9_80DF;

fn parse_full(blob: &[u8]) -> Option<(Recur, u32, bool)> {
    let mut r = R(blob, 0);
    r.u16()?;
    r.u16()?;
    let freq = r.u16()?;
    let pattern = r.u16()?;
    r.u16()?;
    r.u32()?;
    let period = r.u32()?;
    let sliding = r.u32()? != 0;
    let (mut by_day, mut nth) = (Vec::new(), None);
    match pattern {
        1 => by_day = days(r.u32()?),
        2 => {
            r.u32()?;
        }
        4 => {
            // Hari terakhir bulan: hari terakhir dari ketujuh hari.
            r.u32()?;
            by_day = days(0x7F);
            nth = Some(-1);
        }
        3 => {
            by_day = days(r.u32()?);
            let n = r.u32()?;
            nth = Some(match n {
                1..=4 => n as i32,
                5 => -1,
                _ => return None,
            });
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
    let start_date = at(r.u32()?).date();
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
    let mut out = Recur { rule, deleted, modified: Vec::new(), start_offset: 0, start_date };
    // Bagian janji temu boleh hilang atau terpotong: aturan tetap dipakai.
    let _ = (|| -> Option<()> {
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
    Some((out, end_date, sliding))
}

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
    fn month_end_is_last_of_all_days() {
        let blob = tail(head(0x200C, 4, 1).u32(31), 0x2023, 0, 0);
        let r = parse(&blob).unwrap();
        assert_eq!(r.rule.frequency, "monthly");
        assert_eq!(r.rule.by_day.len(), 7);
        assert_eq!(r.rule.nth, Some(-1));
    }

    #[test]
    fn nth_out_of_range_is_none() {
        assert!(parse(&tail(head(0x200C, 3, 1).u32(0x20).u32(0), 0x2023, 0, 0)).is_none());
        assert!(parse(&tail(head(0x200C, 3, 1).u32(0x20).u32(6), 0x2023, 0, 0)).is_none());
    }

    /// Blob tugas: RecurrencePattern saja, berhenti tepat setelah EndDate.
    #[allow(clippy::too_many_arguments)]
    fn task_blob(freq: u16, pattern: u16, period: u32, sliding: u32, extra: Option<u32>, end_type: u32, count: u32, end: u32) -> Vec<u8> {
        let mut b = B::new().u16(0x3004).u16(0x3004).u16(freq).u16(pattern).u16(0).u32(0).u32(period).u32(sliding);
        if let Some(x) = extra {
            b = b.u32(x);
        }
        b.u32(end_type).u32(count).u32(1).u32(0).u32(0).u32(mins(2026, 1, 5)).u32(end).0
    }

    #[test]
    fn bare_task_pattern_weekly_with_count_becomes_until() {
        let blob = task_blob(0x200B, 1, 1, 0, Some(0x02), 0x2022, 10, mins(2026, 3, 9));
        let (rule, sliding) = parse_task(&blob).unwrap();
        assert!(!sliding);
        assert_eq!((rule.frequency.as_str(), rule.by_day.clone()), ("weekly", vec!["mo".to_string()]));
        assert_eq!((rule.count, rule.until.as_deref()), (None, Some("2026-03-09T23:59:59")));
    }

    #[test]
    fn bare_task_pattern_without_end_and_sliding_flag() {
        let blob = task_blob(0x200A, 0, 3 * 1440, 1, None, 0x2023, 0, NO_END);
        let (rule, sliding) = parse_task(&blob).unwrap();
        assert!(sliding);
        assert_eq!((rule.frequency.as_str(), rule.interval, rule.until), ("daily", 3, None));
        assert!(parse_task(&blob[..blob.len() - 2]).is_none());
    }

    #[test]
    fn truncated_blob_is_none() {
        assert!(parse(&[0x04, 0x30, 0x04]).is_none());
        let full = tail(head(0x200B, 1, 1).u32(0x02), 0x2022, 3, 0);
        assert!(parse(&full[..full.len() - 9]).is_some(), "missing exceptions still gives the rule");
    }
}
