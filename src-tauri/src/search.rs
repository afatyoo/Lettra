//! Filter pencarian lanjutan menjadi bentuk JMAP.

use crate::store::Mailbox;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchFilter {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub has_attachment: bool,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub flagged: bool,
    #[serde(default)]
    pub before: Option<String>,
    #[serde(default)]
    pub after: Option<String>,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub min_size_kb: Option<u64>,
}

/// Awal hari itu menurut zona waktu komputer, dalam UTC.
pub(crate) fn date_utc(date: &str) -> String {
    day_start(&chrono::Local, date)
}

fn day_start<T: chrono::TimeZone>(zone: &T, date: &str) -> String {
    let date = date.trim();
    let start = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok().and_then(|d| {
        // Di sebagian zona pukul 00.00 tidak ada pada hari jam dimajukan.
        (0..4).find_map(|h| zone.from_local_datetime(&d.and_hms_opt(h, 0, 0)?).earliest())
    });
    match start {
        Some(at) => at.to_utc().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        None => format!("{date}T00:00:00Z"),
    }
}

/// Bentuk filter JMAP untuk `Email/query`.
pub fn build_filter(f: &SearchFilter, mailboxes: &[Mailbox]) -> Result<Value, String> {
    let mut conditions: Vec<Value> = Vec::new();
    let text = f.text.trim();
    if !text.is_empty() {
        conditions.push(json!({ "text": text }));
    }
    for (key, value) in [("from", &f.from), ("to", &f.to), ("subject", &f.subject)] {
        if let Some(v) = value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            conditions.push(json!({ key: v }));
        }
    }
    if let Some(folder) = f.folder.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        let found = mailboxes
            .iter()
            .find(|m| is_folder(m, folder))
            .ok_or_else(|| format!("Folder tidak ditemukan: {folder}"))?;
        conditions.push(json!({ "inMailbox": found.id }));
    }
    if let Some(label) = f.label.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        conditions.push(json!({ "hasKeyword": format!("$label-{label}") }));
    }
    if f.has_attachment {
        conditions.push(json!({ "hasAttachment": true }));
    }
    if f.unread {
        conditions.push(json!({ "notKeyword": "$seen" }));
    }
    if f.flagged {
        conditions.push(json!({ "hasKeyword": "$flagged" }));
    }
    if let Some(after) = f.after.as_deref().filter(|v| !v.is_empty()) {
        conditions.push(json!({ "after": date_utc(after) }));
    }
    if let Some(before) = f.before.as_deref().filter(|v| !v.is_empty()) {
        conditions.push(json!({ "before": date_utc(before) }));
    }
    if let Some(size) = f.min_size_kb.filter(|s| *s > 0) {
        conditions.push(json!({ "minSize": size * 1024 }));
    }
    if conditions.is_empty() {
        return Err("Isi kata kunci atau pilih satu filter".into());
    }
    if conditions.len() == 1 {
        return Ok(conditions.remove(0));
    }
    Ok(json!({ "operator": "AND", "conditions": conditions }))
}

/// Cocok dengan `in:` menurut peran atau nama folder.
pub fn is_folder(m: &Mailbox, wanted: &str) -> bool {
    m.role.as_deref() == Some(wanted) || m.name.eq_ignore_ascii_case(wanted)
}

/// Pencarian di cache untuk akun IMAP/POP3 (tanpa query JMAP). Teks dicari di pengirim,
/// penerima, subjek, dan pratinjau.
pub fn matches_local(f: &SearchFilter, m: &crate::store::Email, mailboxes: &[Mailbox]) -> bool {
    let has = |hay: &str, needle: &Option<String>| match needle.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(n) => hay.to_lowercase().contains(&n.to_lowercase()),
        None => true,
    };
    let from = format!("{} {}", m.from_name, m.from_email);
    let to = format!("{} {}", m.to, m.cc);
    let text = f.text.trim().to_lowercase();
    if !text.is_empty() && ![&from, &to, &m.subject, &m.preview].iter().any(|h| h.to_lowercase().contains(&text)) {
        return false;
    }
    if !has(&from, &f.from) || !has(&to, &f.to) || !has(&m.subject, &f.subject) {
        return false;
    }
    if (f.has_attachment && !m.has_attachment) || (f.unread && !m.unread) || (f.flagged && !m.flagged) {
        return false;
    }
    // Tanpa bagian zona: keduanya selalu UTC.
    let at = m.received_at.get(..19).unwrap_or("");
    let day = |d: &Option<String>| d.as_deref().map(str::trim).filter(|d| !d.is_empty()).map(date_utc);
    if day(&f.after).is_some_and(|d| at < d.trim_end_matches('Z')) || day(&f.before).is_some_and(|d| at >= d.trim_end_matches('Z')) {
        return false;
    }
    if let Some(folder) = f.folder.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        let ok = mailboxes.iter().filter(|b| is_folder(b, folder)).any(|b| m.mailbox_ids.contains(&b.id));
        if !ok {
            return false;
        }
    }
    if let Some(label) = f.label.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        if !m.keywords.iter().any(|k| k == &format!("$label-{label}")) {
            return false;
        }
    }
    f.min_size_kb.map(|kb| m.size >= kb * 1024).unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Mailbox;

    fn boxes() -> Vec<Mailbox> {
        vec![
            Mailbox { id: "inbox".into(), name: "Kotak Masuk".into(), role: Some("inbox".into()), unread: 0, total: 0, sort: 0, ..Default::default() },
            Mailbox { id: "sent1".into(), name: "Sent Items".into(), role: Some("sent".into()), unread: 0, total: 0, sort: 1, ..Default::default() },
        ]
    }

    #[test]
    fn filter_kosong_ditolak() {
        assert!(build_filter(&SearchFilter::default(), &boxes()).is_err());
    }

    #[test]
    fn satu_kondisi_tanpa_operator() {
        let f = SearchFilter { text: "rapat".into(), ..Default::default() };
        assert_eq!(build_filter(&f, &boxes()).unwrap(), json!({ "text": "rapat" }));
    }

    #[test]
    fn beberapa_kondisi_digabung_and() {
        let f = SearchFilter { text: "rapat".into(), unread: true, has_attachment: true, ..Default::default() };
        let v = build_filter(&f, &boxes()).unwrap();
        assert_eq!(v["operator"], "AND");
        assert_eq!(v["conditions"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn folder_menurut_role_atau_nama() {
        let by_role = SearchFilter { folder: Some("sent".into()), ..Default::default() };
        assert_eq!(build_filter(&by_role, &boxes()).unwrap(), json!({ "inMailbox": "sent1" }));
        let by_name = SearchFilter { folder: Some("sent items".into()), ..Default::default() };
        assert_eq!(build_filter(&by_name, &boxes()).unwrap(), json!({ "inMailbox": "sent1" }));
        let hilang = SearchFilter { folder: Some("arsip".into()), ..Default::default() };
        assert!(build_filter(&hilang, &boxes()).is_err());
    }

    #[test]
    fn tanggal_dan_label_dan_ukuran() {
        let f = SearchFilter {
            after: Some("2026-11-01".into()),
            before: Some("2026-12-01".into()),
            label: Some("proyek".into()),
            min_size_kb: Some(2),
            ..Default::default()
        };
        let v = build_filter(&f, &boxes()).unwrap();
        let text = v.to_string();
        assert!(text.contains(&date_utc("2026-11-01")), "{text}");
        assert!(text.contains(&date_utc("2026-12-01")), "{text}");
        assert!(text.contains("$label-proyek"), "{text}");
        assert!(text.contains("2048"), "{text}");
    }

    #[test]
    fn hari_mengikuti_zona_waktu_komputer() {
        let wib = chrono::FixedOffset::east_opt(7 * 3600).unwrap();
        assert_eq!(day_start(&wib, " 2026-12-01 "), "2026-11-30T17:00:00Z");
        assert_eq!(day_start(&chrono::Utc, "2026-12-01"), "2026-12-01T00:00:00Z");
        // Tengah malam dilewati saat jam dimajukan.
        assert_eq!(day_start(&chrono_tz::Africa::Cairo, "2026-04-24"), "2026-04-23T22:00:00Z");
        let after = SearchFilter { after: Some("2026-12-01".into()), ..Default::default() };
        let before = SearchFilter { before: Some("2026-12-01".into()), ..Default::default() };
        let start = chrono::DateTime::parse_from_rfc3339(&date_utc("2026-12-01")).unwrap().to_utc();
        let mail = |at: chrono::DateTime<chrono::Utc>| crate::store::Email { received_at: at.format("%Y-%m-%dT%H:%M:%SZ").to_string(), ..Default::default() };
        let (first, last) = (mail(start), mail(start - chrono::Duration::seconds(1)));
        assert!(matches_local(&after, &first, &[]) && !matches_local(&after, &last, &[]));
        assert!(!matches_local(&before, &first, &[]) && matches_local(&before, &last, &[]));
    }

    #[test]
    fn kriteria_imap() {
        let c = |f: SearchFilter| crate::imap::search_criteria(&f, false);
        assert_eq!(c(SearchFilter { text: "rapat  \"besok\"".into(), ..Default::default() }).unwrap(), r#"TEXT "rapat" TEXT "\"besok\"""#);
        // Isian tidak bisa menyelipkan perintah lain.
        assert_eq!(c(SearchFilter { subject: Some("a\r\nA1 LOGOUT".into()), ..Default::default() }).unwrap(), r#"SUBJECT "a  A1 LOGOUT""#);
        assert_eq!(c(SearchFilter { label: Some("a) ALL".into()), ..Default::default() }), None);
        assert_eq!(c(SearchFilter { text: "idé".into(), ..Default::default() }).unwrap(), r#"CHARSET UTF-8 TEXT "idé""#);
        let f = SearchFilter { text: "idé\r\nx rapat".into(), ..Default::default() };
        assert_eq!(crate::imap::search_criteria(&f, true).unwrap(), "CHARSET UTF-8 TEXT {4+}\r\nidé TEXT \"x\" TEXT \"rapat\"");
        let f = SearchFilter { from: Some("budi".into()), to: Some("ani".into()), unread: true, flagged: true, has_attachment: true, after: Some("2026-11-01".into()), before: Some("2026-12-09".into()), label: Some("proyek".into()), min_size_kb: Some(2), ..Default::default() };
        assert_eq!(c(f).unwrap(), r#"FROM "budi" OR TO "ani" CC "ani" HEADER Content-Type "multipart/mixed" UNSEEN FLAGGED SINCE 1-Nov-2026 BEFORE 9-Dec-2026 KEYWORD $label-proyek LARGER 2047"#);
        assert_eq!(c(SearchFilter::default()), None);
    }
}
