//! Balasan otomatis (libur) lewat `VacationResponse`.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const MAX_BODY: usize = 5000;
const MAX_SUBJECT: usize = 200;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Vacation {
    pub enabled: bool,
    #[serde(default)]
    pub from_date: Option<String>,
    #[serde(default)]
    pub to_date: Option<String>,
    pub subject: String,
    pub text_body: String,
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn date(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string).filter(|s| !s.is_empty())
}

/// Ambil balasan otomatis dari jawaban `VacationResponse/get` (objek singletons
/// atau jawaban lengkap yang memuat `list`).
pub fn parse_vacation(v: &Value) -> Vacation {
    let item = if v.get("id").is_some() {
        v.clone()
    } else {
        v["list"].get(0).cloned().unwrap_or(Value::Null)
    };
    Vacation {
        enabled: item["isEnabled"].as_bool().unwrap_or(false),
        from_date: date(&item["fromDate"]),
        to_date: date(&item["toDate"]),
        subject: text(&item["subject"]),
        text_body: text(&item["textBody"]),
    }
}

/// Isi `update` untuk `VacationResponse/set`.
pub fn build_update(v: &Vacation) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("isEnabled".into(), json!(v.enabled));
    obj.insert("subject".into(), if v.subject.trim().is_empty() { Value::Null } else { json!(v.subject.trim()) });
    obj.insert("textBody".into(), if v.text_body.trim().is_empty() { Value::Null } else { json!(v.text_body) });
    obj.insert("fromDate".into(), v.from_date.as_deref().map(|d| json!(d)).unwrap_or(Value::Null));
    obj.insert("toDate".into(), v.to_date.as_deref().map(|d| json!(d)).unwrap_or(Value::Null));
    Value::Object(obj)
}

fn valid_date(s: &str) -> bool {
    s.len() == 20
        && s.ends_with('Z')
        && s.chars().enumerate().all(|(i, c)| match i {
            4 | 7 => c == '-',
            10 => c == 'T',
            13 | 16 => c == ':',
            19 => c == 'Z',
            _ => c.is_ascii_digit(),
        })
}

/// Periksa isian balasan otomatis sebelum dikirim.
pub fn validate(v: &Vacation) -> Result<(), String> {
    if v.subject.chars().count() > MAX_SUBJECT {
        return Err(format!("Subjek paling banyak {MAX_SUBJECT} karakter"));
    }
    if v.enabled {
        let body = v.text_body.trim();
        if body.is_empty() {
            return Err("Isi pesan harus diisi kalau balasan otomatis aktif".into());
        }
        if body.chars().count() > MAX_BODY {
            return Err(format!("Isi pesan paling banyak {MAX_BODY} karakter"));
        }
    }
    for (label, value) in [("Mulai", &v.from_date), ("Selesai", &v.to_date)] {
        if let Some(date) = value.as_deref().filter(|d| !d.is_empty()) {
            if !valid_date(date) {
                return Err(format!("Tanggal {label} tidak valid"));
            }
        }
    }
    if let (Some(from), Some(to)) = (v.from_date.as_deref(), v.to_date.as_deref()) {
        if !from.is_empty() && !to.is_empty() && from >= to {
            return Err("Tanggal selesai harus setelah tanggal mulai".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_semua_kolom() {
        let v = json!({
            "id": "singleton", "isEnabled": true,
            "fromDate": "2026-12-20T00:00:00Z", "toDate": "2026-12-31T23:59:59Z",
            "subject": "Sedang cuti", "textBody": "Kembali 2 Januari"
        });
        let out = parse_vacation(&v);
        assert!(out.enabled);
        assert_eq!(out.from_date.as_deref(), Some("2026-12-20T00:00:00Z"));
        assert_eq!(out.to_date.as_deref(), Some("2026-12-31T23:59:59Z"));
        assert_eq!(out.subject, "Sedang cuti");
        assert_eq!(out.text_body, "Kembali 2 Januari");
    }

    #[test]
    fn parse_kolom_null_menjadi_kosong() {
        let v = json!({ "id": "singleton", "isEnabled": false, "fromDate": null, "toDate": null, "subject": null, "textBody": null });
        let out = parse_vacation(&v);
        assert!(!out.enabled);
        assert!(out.from_date.is_none());
        assert!(out.subject.is_empty());
        assert!(out.text_body.is_empty());
    }

    #[test]
    fn parse_jawaban_berbentuk_list() {
        let v = json!({ "list": [{ "id": "singleton", "isEnabled": true, "subject": "Cuti" }] });
        assert_eq!(parse_vacation(&v).subject, "Cuti");
    }

    #[test]
    fn build_update_mengosongkan_subjek_dan_isi() {
        let v = Vacation { enabled: true, from_date: Some("2026-12-20T00:00:00Z".into()), to_date: None, subject: "  ".into(), text_body: "".into() };
        let out = build_update(&v);
        assert_eq!(out["isEnabled"], true);
        assert!(out["subject"].is_null());
        assert!(out["textBody"].is_null());
        assert_eq!(out["fromDate"], "2026-12-20T00:00:00Z");
        assert!(out["toDate"].is_null());
    }

    #[test]
    fn validasi_balasan_otomatis() {
        let kosong = Vacation::default();
        assert!(validate(&kosong).is_ok(), "nonaktif tanpa isi tetap boleh");

        let aktif = Vacation { enabled: true, ..Default::default() };
        assert!(validate(&aktif).is_err());

        let panjang = Vacation { enabled: true, text_body: "x".repeat(5001), ..Default::default() };
        assert!(validate(&panjang).is_err());

        let tanggal = Vacation {
            enabled: true,
            text_body: "Cuti".into(),
            from_date: Some("20-12-2026".into()),
            ..Default::default()
        };
        assert!(validate(&tanggal).is_err());

        let urutan = Vacation {
            enabled: true,
            text_body: "Cuti".into(),
            from_date: Some("2026-12-31T00:00:00Z".into()),
            to_date: Some("2026-12-20T23:59:59Z".into()),
            ..Default::default()
        };
        assert!(validate(&urutan).is_err());

        let subjek = Vacation { subject: "x".repeat(201), ..Default::default() };
        assert!(validate(&subjek).is_err());
    }
}
