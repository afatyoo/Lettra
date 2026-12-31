//! Tugas (IPM.Task) dan catatan tempel (IPM.StickyNote) dari PST menjadi Task dan NoteInput Lettra.
//! Bahan dibaca di pst.rs; di sini hanya konversi murni supaya bisa diuji tanpa berkas PST.
use crate::notes::NoteInput;
use crate::tasks::Task;
use chrono::{DateTime, Datelike, Duration, NaiveDate, SecondsFormat, Utc};
use chrono_tz::Tz;

const TITLE_MAX: usize = 200;
/// Tugas tanpa jam: pengingat dihitung dari pukul 09:00 lokal, sama dengan tasks.rs.
const DATE_ONLY_MINUTES: i64 = 9 * 60;

/// Isi pesan seperti di MAPI: teks, HTML (byte + charset), atau RTF terkompresi.
#[derive(Debug, Clone, Default)]
pub struct Body {
    pub text: Option<String>,
    pub html: Option<(Vec<u8>, String)>,
    pub rtf: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Default)]
pub struct PstTask {
    pub subject: String,
    pub body: Body,
    pub due: Option<DateTime<Utc>>,
    pub start: Option<DateTime<Utc>>,
    pub status: Option<i32>,
    pub percent: Option<f64>,
    pub complete: bool,
    pub completed: Option<DateTime<Utc>>,
    /// PidLidTaskFRecurring.
    pub recurring: bool,
    pub recur: Option<Vec<u8>>,
    /// PidTagImportance: 0 rendah, 1 normal, 2 tinggi.
    pub importance: Option<i32>,
    pub reminder_set: bool,
    pub reminder: Option<DateTime<Utc>>,
    pub keywords: Vec<String>,
    pub created: Option<DateTime<Utc>>,
    pub modified: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default)]
pub struct PstNote {
    pub subject: String,
    pub body: Body,
    pub keywords: Vec<String>,
    pub created: Option<DateTime<Utc>>,
    pub modified: Option<DateTime<Utc>>,
}

/// Catatan siap simpan, dengan waktu asli.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NoteImport {
    pub input: NoteInput,
    pub created: String,
    pub updated: String,
}

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// Waktu buat dan ubah asli; tidak boleh di masa depan.
fn times(created: Option<DateTime<Utc>>, modified: Option<DateTime<Utc>>, now: DateTime<Utc>) -> (String, String) {
    let updated = modified.or(created).unwrap_or(now).min(now);
    let created = created.unwrap_or(updated).min(updated);
    (stamp(created), stamp(updated))
}

fn html_text(html: &str) -> String {
    mail_parser::decoders::html::html_to_text(html)
}

/// Teks biasa dari isi: teks dulu, lalu HTML, lalu RTF.
pub fn body_text(b: &Body) -> String {
    if let Some(t) = b.text.as_ref().filter(|t| !t.trim().is_empty()) {
        return t.replace("\r\n", "\n");
    }
    if let Some((bytes, cs)) = &b.html {
        let enc = encoding_rs::Encoding::for_label(cs.as_bytes()).unwrap_or(encoding_rs::UTF_8);
        let (s, _, _) = enc.decode(bytes);
        let t = html_text(&s);
        if !t.trim().is_empty() {
            return t;
        }
    }
    if let Some(rtf) = b.rtf.as_ref().and_then(|r| crate::rtf::decompress(r)) {
        return match crate::rtf::convert(&rtf) {
            crate::rtf::Body::Html(h) => html_text(&h),
            crate::rtf::Body::Text(t) => t,
        };
    }
    String::new()
}

/// Tanggal tugas: Outlook menyimpan tanggal lokal sebagai tengah malam UTC, jadi harinya diambil apa adanya.
/// 0x5AE980E0 menit (tahun 4501) berarti tidak ada tanggal.
fn date_of(t: Option<DateTime<Utc>>) -> Option<NaiveDate> {
    t.map(|t| t.date_naive()).filter(|d| d.year() < 4500 && d.year() > 1601)
}

fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Hasil konversi tugas. `recur_lost` = berulang tetapi polanya tidak bisa dipakai.
#[derive(Debug, Clone, PartialEq)]
pub struct Converted {
    pub task: Task,
    pub recur_lost: bool,
}

pub fn task_from(p: &PstTask, zone: Option<Tz>, now: DateTime<Utc>) -> Converted {
    let full = one_line(&p.subject);
    let mut notes = body_text(&p.body).trim_end().to_string();
    let title: String = if full.is_empty() { "(tanpa judul)".into() } else { full.chars().take(TITLE_MAX).collect() };
    if full.chars().count() > TITLE_MAX {
        // Judul kepanjangan: utuhnya disimpan di awal catatan supaya tidak hilang.
        notes = if notes.is_empty() { full.clone() } else { format!("{full}\n\n{notes}") };
    }
    let percent = p.percent.filter(|x| x.is_finite()).map(|x| (x * 100.0).round().clamp(0.0, 100.0) as u32).unwrap_or(0);
    let done = p.complete || p.status == Some(2) || percent >= 100;
    let status = if done {
        "done"
    } else {
        match p.status {
            Some(1) | Some(3) => "doing",
            _ if percent > 0 => "doing",
            _ => "todo",
        }
    };
    let (created, updated) = times(p.created, p.modified, now);
    let mut due = date_of(p.due);
    let start = date_of(p.start);
    let mut recur_lost = false;
    let mut rule = None;
    if !done && (p.recurring || p.recur.is_some()) {
        match p.recur.as_deref().and_then(crate::pst_recur::parse_task) {
            Some((r, _)) => {
                // Pengulangan butuh tenggat; Outlook selalu mengisinya, cadangannya tanggal mulai.
                due = due.or(start);
                if due.is_some() { rule = Some(r) } else { recur_lost = true }
            }
            None => recur_lost = true,
        }
    }
    let alert_minutes = match (p.reminder_set && !done, due, p.reminder) {
        (true, Some(d), Some(at)) => {
            let base = crate::recurrence::local_to_utc(zone, d.and_hms_opt(0, 0, 0).unwrap_or_default() + Duration::minutes(DATE_ONLY_MINUTES));
            Some((base - at).num_minutes().clamp(0, u32::MAX as i64) as u32)
        }
        _ => None,
    };
    let mut names = p.keywords.iter().map(|k| one_line(k)).filter(|k| !k.is_empty());
    let list = names.next().unwrap_or_default();
    // Tugas hanya punya satu daftar; kategori lainnya ditulis di catatan supaya tidak hilang.
    let more = names.collect::<Vec<_>>().join(", ");
    if !more.is_empty() {
        let line = format!("{}: {more}", crate::lang::tr("Kategori lain", "Other categories"));
        notes = if notes.is_empty() { line } else { format!("{notes}\n\n{line}") };
    }
    let fmt = |d: NaiveDate| d.format("%Y-%m-%d").to_string();
    let mut task = Task {
        title,
        notes,
        due: due.map(fmt),
        start: start.map(fmt),
        priority: match p.importance {
            Some(2) => "high",
            Some(0) => "low",
            _ => "normal",
        }
        .into(),
        status: status.into(),
        percent: if done { 100 } else { percent.min(99) },
        completed_at: done.then(|| stamp(p.completed.filter(|c| *c <= now).or(p.modified).unwrap_or(now).min(now))),
        list,
        rule,
        alert_minutes,
        created,
        updated,
        ..Default::default()
    };
    if task.rule.is_some() && crate::tasks::validate(&task).is_err() {
        task.rule = None;
        recur_lost = true;
    }
    Converted { task, recur_lost }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Label catatan: tanpa koma dan karakter kendali, paling banyak 50 karakter dan 50 label.
fn labels(keywords: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for k in keywords {
        let l: String = one_line(&k.replace(',', " ")).chars().take(50).collect();
        let l = l.trim().to_string();
        if !l.is_empty() && !out.contains(&l) && out.len() < 50 {
            out.push(l);
        }
    }
    out
}

/// Catatan tempel menjadi catatan; None bila kosong sama sekali.
pub fn note_from(p: &PstNote, now: DateTime<Utc>) -> Option<NoteImport> {
    let mut text = body_text(&p.body);
    if text.trim().is_empty() {
        text = p.subject.clone();
    }
    let lines: Vec<&str> = text.lines().collect();
    let first = lines.iter().position(|l| !l.trim().is_empty())?;
    let last = lines.iter().rposition(|l| !l.trim().is_empty())?;
    let html: String = lines[first..=last]
        .iter()
        .map(|l| {
            let l = l.trim_end().replace('\t', "    ");
            if l.is_empty() { "<div><br></div>".to_string() } else { format!("<div>{}</div>", escape(&l).replace("  ", "&nbsp; ")) }
        })
        .collect();
    let (created, updated) = times(p.created, p.modified, now);
    Some(NoteImport { input: NoteInput { uid: None, html, labels: labels(&p.keywords), pinned: false, files: vec![], base: None }, created, updated })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn utc(y: i32, m: u32, d: u32, h: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, h, 0, 0).unwrap()
    }
    fn now() -> DateTime<Utc> {
        utc(2026, 12, 20, 3)
    }
    fn jakarta() -> Option<Tz> {
        Some("Asia/Jakarta".parse().unwrap())
    }
    fn text(s: &str) -> Body {
        Body { text: Some(s.into()), ..Default::default() }
    }

    #[test]
    fn task_dates_keep_the_local_day() {
        // Tenggat 15 Jan disimpan sebagai 2026-01-15T00:00Z, mulai 10 Jan.
        let p = PstTask { subject: "Laporan".into(), due: Some(utc(2026, 1, 15, 0)), start: Some(utc(2026, 1, 10, 0)), ..Default::default() };
        let c = task_from(&p, jakarta(), now());
        assert_eq!((c.task.due.as_deref(), c.task.start.as_deref()), (Some("2026-01-15"), Some("2026-01-10")));
        assert_eq!((c.task.status.as_str(), c.task.priority.as_str(), c.task.percent), ("todo", "normal", 0));
        assert!(crate::tasks::validate(&c.task).is_ok());
    }

    #[test]
    fn no_date_sentinel_and_empty_subject() {
        let none = DateTime::<Utc>::from_timestamp((0x5AE9_80E0i64 * 60) - 11_644_473_600, 0);
        let p = PstTask { due: none, ..Default::default() };
        let c = task_from(&p, None, now());
        assert_eq!((c.task.due, c.task.title.as_str()), (None, "(tanpa judul)"));
    }

    #[test]
    fn status_percent_priority_and_list() {
        let p = PstTask { subject: "A".into(), status: Some(1), percent: Some(0.25), importance: Some(2), keywords: vec!["".into(), "Kantor".into(), "Rumah".into()], ..Default::default() };
        let t = task_from(&p, None, now()).task;
        assert_eq!((t.status.as_str(), t.percent, t.priority.as_str(), t.list.as_str()), ("doing", 25, "high", "Kantor"));
        assert!(t.notes.ends_with(": Rumah"), "{}", t.notes);
        let one = PstTask { subject: "A".into(), body: text("isi"), keywords: vec!["Kantor".into()], ..Default::default() };
        assert_eq!(task_from(&one, None, now()).task.notes, "isi");
        let p = PstTask { status: Some(3), importance: Some(0), ..Default::default() };
        let t = task_from(&p, None, now()).task;
        assert_eq!((t.status.as_str(), t.priority.as_str()), ("doing", "low"));
        assert_eq!(task_from(&PstTask { status: Some(4), ..Default::default() }, None, now()).task.status, "todo");
    }

    #[test]
    fn completed_task_keeps_date_and_drops_repeat_and_alert() {
        let blob = weekly_blob();
        let p = PstTask {
            subject: "Selesai".into(),
            complete: true,
            completed: Some(utc(2026, 2, 1, 17)),
            due: Some(utc(2026, 2, 2, 0)),
            recurring: true,
            recur: Some(blob),
            reminder_set: true,
            reminder: Some(utc(2026, 2, 2, 1)),
            ..Default::default()
        };
        let c = task_from(&p, None, now());
        assert_eq!((c.task.status.as_str(), c.task.percent), ("done", 100));
        assert_eq!(c.task.completed_at.as_deref(), Some("2026-02-01T17:00:00Z"));
        assert!(c.task.rule.is_none() && c.task.alert_minutes.is_none() && !c.recur_lost);
    }

    fn weekly_blob() -> Vec<u8> {
        let mut b = Vec::new();
        for v in [0x3004u16, 0x3004, 0x200B, 1, 0] {
            b.extend(v.to_le_bytes());
        }
        // FirstDateTime, Period, SlidingFlag, hari (Senin), EndType tanpa akhir, count, first DOW, deleted, modified, start, end.
        for v in [0u32, 1, 0, 0x02, 0x2023, 0, 1, 0, 0, 0, 0x5AE9_80DF] {
            b.extend(v.to_le_bytes());
        }
        b
    }

    #[test]
    fn recurring_task_gets_rule_or_is_marked_lost() {
        let p = PstTask { subject: "Rapat".into(), due: Some(utc(2026, 1, 5, 0)), recurring: true, recur: Some(weekly_blob()), ..Default::default() };
        let c = task_from(&p, None, now());
        let r = c.task.rule.clone().unwrap();
        assert_eq!((r.frequency.as_str(), r.by_day.clone()), ("weekly", vec!["mo".to_string()]));
        assert!(!c.recur_lost);
        let bad = PstTask { recur: Some(vec![1, 2, 3]), recurring: true, due: Some(utc(2026, 1, 5, 0)), ..Default::default() };
        let c = task_from(&bad, None, now());
        assert!(c.task.rule.is_none() && c.recur_lost);
        // Tanpa tenggat dan mulai, aturan tidak bisa dipakai.
        let c = task_from(&PstTask { recur: Some(weekly_blob()), recurring: true, ..Default::default() }, None, now());
        assert!(c.task.rule.is_none() && c.recur_lost);
    }

    #[test]
    fn reminder_becomes_minutes_before_nine() {
        // Tenggat 15 Jan, pengingat 14 Jan 08:00 WIB = 01:00Z; jam 09:00 WIB tanggal 15 = 02:00Z.
        let p = PstTask { due: Some(utc(2026, 1, 15, 0)), reminder_set: true, reminder: Some(utc(2026, 1, 14, 1)), ..Default::default() };
        assert_eq!(task_from(&p, jakarta(), now()).task.alert_minutes, Some(24 * 60 + 60));
        // Pengingat sesudah 09:00 di hari tenggat jadi tepat 09:00.
        let late = PstTask { reminder: Some(utc(2026, 1, 15, 9)), ..p.clone() };
        assert_eq!(task_from(&late, jakarta(), now()).task.alert_minutes, Some(0));
        let off = PstTask { reminder_set: false, ..p };
        assert_eq!(task_from(&off, jakarta(), now()).task.alert_minutes, None);
    }

    #[test]
    fn long_title_is_kept_in_notes_and_times_are_original() {
        let long = "x".repeat(250);
        let p = PstTask { subject: format!("{long}\r\n"), body: text("isi"), created: Some(utc(2020, 1, 1, 0)), modified: Some(utc(2021, 1, 1, 0)), ..Default::default() };
        let t = task_from(&p, None, now()).task;
        assert_eq!(t.title.chars().count(), 200);
        assert_eq!(t.notes, format!("{long}\n\nisi"));
        assert_eq!((t.created.as_str(), t.updated.as_str()), ("2020-01-01T00:00:00Z", "2021-01-01T00:00:00Z"));
    }

    #[test]
    fn body_falls_back_to_html() {
        let b = Body { html: Some((b"<p>Halo <b>dunia</b></p>".to_vec(), "utf-8".into())), ..Default::default() };
        assert!(body_text(&b).contains("Halo dunia"));
        let b = Body { text: Some("  ".into()), html: Some((vec![b'<', b'p', b'>', 0xE9, b'<', b'/', b'p', b'>'], "windows-1252".into())), ..Default::default() };
        assert_eq!(body_text(&b).trim(), "é");
    }

    #[test]
    fn sticky_note_becomes_escaped_note() {
        let p = PstNote {
            subject: "abaikan".into(),
            body: text("\r\nBelanja <besok>\r\n\r\nkopi & gula\r\n\r\n"),
            keywords: vec!["Rumah".into(), "a,b".into(), "Rumah".into()],
            created: Some(utc(2024, 5, 1, 0)),
            modified: Some(utc(2024, 6, 1, 0)),
        };
        let n = note_from(&p, now()).unwrap();
        assert_eq!(n.input.html, "<div>Belanja &lt;besok&gt;</div><div><br></div><div>kopi &amp; gula</div>");
        assert_eq!(n.input.labels, vec!["Rumah", "a b"]);
        assert_eq!((n.created.as_str(), n.updated.as_str()), ("2024-05-01T00:00:00Z", "2024-06-01T00:00:00Z"));
        let raw = crate::notes::build_message(&n.input, "u1", &n.created, &n.updated, "me@x.test", None).unwrap();
        let note = crate::notes::parse_message(&raw, "", false).unwrap();
        assert_eq!(note.title, "Belanja <besok>");
        assert_eq!(note.created, "2024-05-01T00:00:00Z");
        assert_eq!(note.labels, vec!["Rumah", "a b"]);
    }

    #[test]
    fn empty_note_is_none_and_subject_is_fallback() {
        assert!(note_from(&PstNote::default(), now()).is_none());
        let n = note_from(&PstNote { subject: "Judul saja".into(), ..Default::default() }, now()).unwrap();
        assert_eq!(n.input.html, "<div>Judul saja</div>");
        // Waktu di masa depan dipotong ke sekarang.
        let f = note_from(&PstNote { subject: "x".into(), modified: Some(utc(2030, 1, 1, 0)), ..Default::default() }, now()).unwrap();
        assert_eq!(f.updated, "2026-12-20T03:00:00Z");
    }
}
