//! Integrasi desktop: tooltip tray dan pembaca setelan.

use serde_json::Value;

/// Teks tooltip tray dalam bahasa Indonesia.
pub fn tray_tooltip(unread: u64) -> String {
    if unread == 0 {
        "Lettra, tidak ada email baru".to_string()
    } else {
        format!("Lettra, {unread} belum dibaca")
    }
}

/// Periksa setelan yang ditulis UI. `Ok(false)` berarti kunci tidak dikenal.
pub fn validate_setting(key: &str, value: &str) -> Result<bool, String> {
    let daftar: &[&str] = match key {
        "theme" => &["system", "light", "dark"],
        "density" => &["comfortable", "compact"],
        "syncMinutes" => &["0", "1", "5", "15", "30"],
        "notifications" | "notifyInboxOnly" | "hideOnClose" => &["on", "off"],
        "signature" | "holdSeconds" => return Ok(false),
        _ => return Ok(false),
    };
    if daftar.contains(&value) {
        Ok(true)
    } else {
        Err(format!("Nilai setelan {key} tidak dikenal: {value}"))
    }
}

/// Pilih email baru yang layak memunculkan notifikasi.
pub fn notify_filter(fresh: &[Value], inbox_only: bool, inbox_id: &str, sparse: &[&str]) -> Vec<String> {
    fresh
        .iter()
        .filter(|m| m["unread"].as_bool() == Some(true))
        .filter(|m| {
            let ids: Vec<&str> = m["mailboxIds"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).collect();
            if inbox_only {
                return ids.contains(&inbox_id);
            }
            ids.iter().any(|id| !sparse.contains(id))
        })
        .filter_map(|m| m["id"].as_str().map(str::to_string))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tooltip_tray() {
        assert_eq!(tray_tooltip(0), "Lettra, tidak ada email baru");
        assert_eq!(tray_tooltip(1), "Lettra, 1 belum dibaca");
        assert_eq!(tray_tooltip(1234), "Lettra, 1234 belum dibaca");
    }

    #[test]
    fn validasi_setelan() {
        assert_eq!(validate_setting("theme", "dark"), Ok(true));
        assert_eq!(validate_setting("density", "compact"), Ok(true));
        assert_eq!(validate_setting("syncMinutes", "0"), Ok(true));
        assert_eq!(validate_setting("notifications", "off"), Ok(true));
        assert!(validate_setting("theme", "ungu").is_err());
        assert!(validate_setting("syncMinutes", "7").is_err());
        assert_eq!(validate_setting("signature", "Salam"), Ok(false));
        assert_eq!(validate_setting("lain", "x"), Ok(false));
    }

    #[test]
    fn filter_notifikasi() {
        let fresh = vec![
            json!({ "id": "a", "unread": true, "mailboxIds": ["inbox"] }),
            json!({ "id": "b", "unread": true, "mailboxIds": ["arsip"] }),
            json!({ "id": "c", "unread": false, "mailboxIds": ["inbox"] }),
            json!({ "id": "d", "unread": true, "mailboxIds": ["sampah"] }),
        ];
        assert_eq!(notify_filter(&fresh, true, "inbox", &["sampah"]), ["a"]);
        assert_eq!(notify_filter(&fresh, false, "inbox", &["sampah", "arsip"]), ["a"]);
        assert_eq!(notify_filter(&fresh, false, "inbox", &["sampah"]), ["a", "b"]);
    }
}
