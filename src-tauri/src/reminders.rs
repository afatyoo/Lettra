//! Pengingat acara: hitung pengingat yang jatuh tempo dari cache, tanpa jaringan.

use crate::calendar::{Alert, Occurrence};
use chrono::{DateTime, Duration, Utc};
use std::collections::{HashMap, HashSet};

pub const FIRED_KEY: &str = "firedReminders";
pub const CHECK_KEY: &str = "reminderCheck";
pub const MAX_FIRED: usize = 500;
/// Saat aplikasi baru dibuka, pengingat yang lewat lebih lama dari ini tidak dimunculkan lagi.
pub const CATCH_UP_MINUTES: i64 = 10;

#[derive(Debug, Clone, PartialEq)]
pub struct DueAlert {
    pub key: String,
    pub event_id: String,
    pub title: String,
    pub start_utc: String,
    pub all_day: bool,
}

fn utc(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc))
}

/// Pengingat yang waktunya jatuh di `(last_check, now]` dan belum pernah dimunculkan.
pub fn due_alerts(
    occurrences: &[Occurrence],
    alerts_by_event: &HashMap<String, Vec<Alert>>,
    last_check: DateTime<Utc>,
    now: DateTime<Utc>,
    fired: &HashSet<String>,
) -> Vec<DueAlert> {
    let mut out = Vec::new();
    for occ in occurrences {
        let Some(alerts) = alerts_by_event.get(&occ.event_id) else { continue };
        let Some(start) = utc(&occ.start_utc) else { continue };
        for alert in alerts {
            let when = match &alert.absolute {
                Some(abs) => match utc(abs) {
                    Some(t) => t,
                    None => continue,
                },
                None => start + Duration::seconds(alert.offset_seconds),
            };
            if when <= last_check || when > now {
                continue;
            }
            let key = format!("{}|{}|{}", occ.event_id, occ.local_start, alert.id);
            if fired.contains(&key) {
                continue;
            }
            out.push(DueAlert { key, event_id: occ.event_id.clone(), title: occ.title.clone(), start_utc: occ.start_utc.clone(), all_day: occ.all_day });
        }
    }
    out
}

/// Batas bawah pemeriksaan: tidak lebih jauh dari `CATCH_UP_MINUTES` ke belakang.
pub fn start_from(stored: Option<DateTime<Utc>>, now: DateTime<Utc>) -> DateTime<Utc> {
    let floor = now - Duration::minutes(CATCH_UP_MINUTES);
    match stored {
        Some(t) if t > floor && t <= now => t,
        _ => floor,
    }
}

/// Tambah kunci baru ke daftar yang sudah dimunculkan, simpan paling banyak `MAX_FIRED` yang terakhir.
pub fn remember(mut list: Vec<String>, keys: &[String]) -> Vec<String> {
    list.extend(keys.iter().cloned());
    if list.len() > MAX_FIRED {
        let cut = list.len() - MAX_FIRED;
        list.drain(..cut);
    }
    list
}

/// Isi notifikasi: "Mulai 10:00" atau "Hari ini" untuk acara seharian.
pub fn body(alert: &DueAlert) -> String {
    if alert.all_day {
        return crate::lang::tr("Hari ini", "Today").into();
    }
    match utc(&alert.start_utc) {
        Some(t) => format!("{} {}", crate::lang::tr("Mulai", "Starts"), t.with_timezone(&chrono::Local).format("%H:%M")),
        None => crate::lang::tr("Segera dimulai", "Starting soon").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        utc(s).unwrap()
    }

    fn occ(id: &str, start: &str, local: &str) -> Occurrence {
        Occurrence {
            event_id: id.into(),
            calendar_id: "c".into(),
            title: format!("Acara {id}"),
            start_utc: start.into(),
            end_utc: start.into(),
            all_day: false,
            color: None,
            recurring: false,
            local_start: local.into(),
        }
    }

    fn offset(id: &str, secs: i64) -> Alert {
        Alert { id: id.into(), offset_seconds: secs, absolute: None }
    }

    fn map(id: &str, alerts: Vec<Alert>) -> HashMap<String, Vec<Alert>> {
        HashMap::from([(id.to_string(), alerts)])
    }

    #[test]
    fn pengingat_di_dalam_jendela_muncul() {
        let o = [occ("e1", "2026-12-03T03:00:00Z", "2026-12-03T10:00:00")];
        let due = due_alerts(&o, &map("e1", vec![offset("a1", -900)]), at("2026-12-03T02:44:00Z"), at("2026-12-03T02:45:30Z"), &HashSet::new());
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].key, "e1|2026-12-03T10:00:00|a1");
    }

    #[test]
    fn sudah_dimunculkan_tidak_muncul_lagi() {
        let o = [occ("e1", "2026-12-03T03:00:00Z", "2026-12-03T10:00:00")];
        let fired = HashSet::from(["e1|2026-12-03T10:00:00|a1".to_string()]);
        let due = due_alerts(&o, &map("e1", vec![offset("a1", -900)]), at("2026-12-03T02:44:00Z"), at("2026-12-03T02:46:00Z"), &fired);
        assert!(due.is_empty());
    }

    #[test]
    fn sebelum_last_check_dan_setelah_now_dilewati() {
        let o = [occ("e1", "2026-12-03T03:00:00Z", "2026-12-03T10:00:00")];
        let m = map("e1", vec![offset("a1", -900)]);
        assert!(due_alerts(&o, &m, at("2026-12-03T02:45:00Z"), at("2026-12-03T02:50:00Z"), &HashSet::new()).is_empty(), "tepat di last_check tidak dihitung lagi");
        assert!(due_alerts(&o, &m, at("2026-12-03T02:30:00Z"), at("2026-12-03T02:44:59Z"), &HashSet::new()).is_empty());
    }

    #[test]
    fn acara_seharian_dan_isi_notifikasi() {
        let _g = crate::lang::TEST_LOCK.lock().unwrap();
        crate::lang::set("id");
        let mut o = occ("e1", "2026-12-02T17:00:00Z", "2026-12-03T00:00:00");
        o.all_day = true;
        let due = due_alerts(&[o], &map("e1", vec![offset("a1", 0)]), at("2026-12-02T16:59:00Z"), at("2026-12-02T17:00:00Z"), &HashSet::new());
        assert_eq!(due.len(), 1);
        assert_eq!(body(&due[0]), "Hari ini");
    }

    #[test]
    fn beberapa_pengingat_dan_mutlak() {
        let o = [occ("e1", "2026-12-03T03:00:00Z", "2026-12-03T10:00:00")];
        let alerts = vec![offset("a1", -600), offset("a2", -300), Alert { id: "a3".into(), offset_seconds: 0, absolute: Some("2026-12-03T02:56:00Z".into()) }, offset("a4", -3600)];
        let due = due_alerts(&o, &map("e1", alerts), at("2026-12-03T02:49:00Z"), at("2026-12-03T02:57:00Z"), &HashSet::new());
        let ids: Vec<&str> = due.iter().map(|d| d.key.rsplit('|').next().unwrap()).collect();
        assert_eq!(ids, ["a1", "a2", "a3"]);
    }

    #[test]
    fn kemunculan_berulang_punya_kunci_sendiri() {
        let o = [occ("e1", "2026-12-03T03:00:00Z", "2026-12-03T10:00:00"), occ("e1", "2026-12-10T03:00:00Z", "2026-12-10T10:00:00")];
        let fired = HashSet::from(["e1|2026-12-03T10:00:00|a1".to_string()]);
        let due = due_alerts(&o, &map("e1", vec![offset("a1", -900)]), at("2026-12-10T02:40:00Z"), at("2026-12-10T02:46:00Z"), &fired);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].key, "e1|2026-12-10T10:00:00|a1");
    }

    #[test]
    fn acara_tanpa_pengingat_dilewati() {
        let o = [occ("e2", "2026-12-03T03:00:00Z", "2026-12-03T10:00:00")];
        assert!(due_alerts(&o, &map("e1", vec![offset("a1", 0)]), at("2026-12-03T02:00:00Z"), at("2026-12-03T04:00:00Z"), &HashSet::new()).is_empty());
    }

    #[test]
    fn mulai_dari_dibatasi_sepuluh_menit() {
        let now = at("2026-12-03T10:00:00Z");
        assert_eq!(start_from(None, now), at("2026-12-03T09:50:00Z"));
        assert_eq!(start_from(Some(at("2026-12-03T06:00:00Z")), now), at("2026-12-03T09:50:00Z"));
        assert_eq!(start_from(Some(at("2026-12-03T09:59:30Z")), now), at("2026-12-03T09:59:30Z"));
        assert_eq!(start_from(Some(at("2026-12-03T11:00:00Z")), now), at("2026-12-03T09:50:00Z"), "jam mundur");
    }

    #[test]
    fn ingat_hanya_500_terakhir() {
        let lama: Vec<String> = (0..499).map(|n| n.to_string()).collect();
        let baru = remember(lama, &["x".into(), "y".into()]);
        assert_eq!(baru.len(), 500);
        assert_eq!(baru[0], "1");
        assert_eq!(baru.last().unwrap(), "y");
    }
}
