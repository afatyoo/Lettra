//! Pengingat acara dan tugas: hitung pengingat yang jatuh tempo dari cache, tanpa jaringan.

use crate::calendar::{Alert, Event, Occurrence};
use chrono::{DateTime, Duration, Utc};
use std::collections::{HashMap, HashSet};

pub const FIRED_KEY: &str = "firedReminders";
pub const CHECK_KEY: &str = "reminderCheck";
pub const MAX_FIRED: usize = 500;
/// Pengingat yang lewat lebih lama dari ini hanya dimunculkan bila acaranya belum selesai.
pub const CATCH_UP_MINUTES: i64 = 10;

/// Pengingat terjauh sebelum acara yang masih dicari.
const MAX_EARLY_DAYS: i64 = 400;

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
    let mut out: Vec<DueAlert> = Vec::new();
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
            // Komputer baru bangun atau Lettra baru dibuka: acara yang sudah selesai tidak perlu diingatkan.
            if when < now - Duration::minutes(CATCH_UP_MINUTES) && utc(&occ.end_utc).unwrap_or(start).max(start) <= now {
                continue;
            }
            // Id pengingat sering tetap sama ("a1") walau waktunya diganti, jadi waktunya ikut di kunci.
            let set = alert.absolute.clone().unwrap_or_else(|| alert.offset_seconds.to_string());
            // Kejadian yang dipindah diingatkan lagi. Pengingat pada waktu tertentu hanya sekali untuk seluruh seri.
            let at = match &alert.absolute {
                Some(_) => "",
                None if occ.all_day => &occ.local_start,
                None => &occ.start_utc,
            };
            let key = format!("{}|{at}|{}|{set}", occ.event_id, alert.id);
            if fired.contains(&key) || out.iter().any(|d| d.key == key) {
                continue;
            }
            out.push(DueAlert { key, event_id: occ.event_id.clone(), title: occ.title.clone(), start_utc: occ.start_utc.clone(), all_day: occ.all_day });
        }
    }
    out
}

/// Pengingat yang jatuh tempo dari semua acara di cache.
pub fn due_events(events: &[Event], last_check: DateTime<Utc>, now: DateTime<Utc>, fired: &HashSet<String>) -> Vec<DueAlert> {
    let mut alerts = HashMap::new();
    let mut occurrences = Vec::new();
    let from = now - Duration::minutes(2) - (now - last_check);
    for e in events {
        alerts.insert(e.id.clone(), e.alerts.clone());
        let own = crate::occurrence::own_alerts(e);
        if e.alerts.is_empty() && own.is_empty() {
            continue;
        }
        // Cari acara sejauh pengingat terawalnya; pengingat pada waktu tertentu bisa jauh sebelum acaranya.
        let all = || e.alerts.iter().chain(own.values().flatten());
        let early = all().map(|a| -a.offset_seconds).max().unwrap_or(0).clamp(0, MAX_EARLY_DAYS * 86_400);
        let fixed = all().any(|a| a.absolute.as_deref().and_then(utc).is_some_and(|t| t > last_check && t <= now));
        let ahead = if fixed { Duration::days(MAX_EARLY_DAYS) } else { Duration::seconds(early) };
        occurrences.extend(crate::recurrence::expand(e, from, now + ahead + Duration::days(1)).into_iter().map(|mut o| {
            if own.contains_key(&o.local_start) {
                o.event_id = format!("{}#{}", e.id, o.local_start);
            }
            o
        }));
        alerts.extend(own.into_iter().map(|(key, a)| (format!("{}#{key}", e.id), a)));
    }
    due_alerts(&occurrences, &alerts, last_check, now, fired)
}

/// Batas bawah pemeriksaan acara: sejak Lettra terakhir memeriksa, paling jauh sejauh pengingat terawal (7 hari).
/// Tanpa catatan pemeriksaan (akun baru) atau jam komputer mundur, sama dengan `start_from`.
pub fn catch_up_from(stored: Option<DateTime<Utc>>, now: DateTime<Utc>) -> DateTime<Utc> {
    match stored {
        Some(t) if t <= now => t.max(now - Duration::days(7)),
        _ => start_from(None, now),
    }
}

/// Batas bawah pemeriksaan: tidak lebih jauh dari `CATCH_UP_MINUTES` ke belakang.
pub fn start_from(stored: Option<DateTime<Utc>>, now: DateTime<Utc>) -> DateTime<Utc> {
    let floor = now - Duration::minutes(CATCH_UP_MINUTES);
    match stored {
        Some(t) if t > floor && t <= now => t,
        _ => floor,
    }
}

/// Jendela pemeriksaan pengingat. Setelah Lettra dibuka atau komputer bangun, batas bawahnya ditahan beberapa menit:
/// acara dan tugas yang dibuat di perangkat lain baru tiba setelah sinkron. Yang sudah muncul tidak muncul lagi.
pub struct Window {
    from: DateTime<Utc>,
    seen: DateTime<Utc>,
    hold: DateTime<Utc>,
}

const HOLD_MINUTES: i64 = 5;

impl Window {
    pub fn new(stored: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Window {
        Window { from: catch_up_from(stored, now), seen: now, hold: now + Duration::minutes(HOLD_MINUTES) }
    }

    /// Batas bawah untuk pemeriksaan pada `now`.
    pub fn next(&mut self, now: DateTime<Utc>) -> DateTime<Utc> {
        if now < self.seen || now - self.seen > Duration::minutes(CATCH_UP_MINUTES) {
            *self = Window::new(Some(self.from.max(self.seen)), now);
        }
        let from = self.from;
        self.seen = now;
        if now >= self.hold {
            self.from = now;
        }
        from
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


/// Tugas yang ditunda dari notifikasi: kunci pengingat menjadi waktu munculnya lagi.
pub const SNOOZE_KEY: &str = "taskSnooze";
pub const SNOOZE_MINUTES: i64 = 10;

#[derive(Debug, Clone, PartialEq)]
pub struct DueTask {
    /// Kunci di daftar yang sudah dimunculkan. Memuat tenggat, jadi tenggat baru memasang ulang pengingat.
    pub key: String,
    /// Kunci tanpa tanda tunda, dipakai untuk menunda lagi.
    pub base: String,
    pub uid: String,
    pub title: String,
    pub due: String,
    pub due_at: DateTime<Utc>,
    /// Waktu pengingatnya seharusnya muncul.
    pub when: DateTime<Utc>,
}

/// Kunci pengingat satu tugas. Diawali "task|" supaya tidak pernah sama dengan kunci acara.
pub fn task_key(t: &crate::tasks::Task) -> Option<String> {
    Some(format!("task|{}|{}|{}", t.uid, t.due.as_deref()?, t.alert_minutes?))
}

/// Pengingat tugas yang waktunya jatuh di `(last_check, now]`: tenggat dikurangi menit pengingat,
/// atau waktu tunda yang dipilih dari notifikasi. Tugas selesai dilewati.
pub fn due_tasks(
    tasks: &[crate::tasks::Task],
    last_check: DateTime<Utc>,
    now: DateTime<Utc>,
    fired: &HashSet<String>,
    snoozed: &HashMap<String, DateTime<Utc>>,
) -> Vec<DueTask> {
    let mut out = Vec::new();
    for t in tasks.iter().filter(|t| t.status != "done") {
        let (Some(base), Some(at), Some(alert)) = (task_key(t), crate::tasks::due_at(t), t.alert_minutes) else { continue };
        let mut hits = vec![(at - Duration::minutes(alert as i64), base.clone())];
        if let Some(until) = snoozed.get(&base) {
            hits.push((*until, format!("{base}|{}", until.timestamp())));
        }
        for (when, key) in hits {
            if when <= last_check || when > now || fired.contains(&key) {
                continue;
            }
            out.push(DueTask { key, base: base.clone(), uid: t.uid.clone(), title: t.title.clone(), due: t.due.clone().unwrap_or_default(), due_at: at, when });
        }
    }
    out
}

/// Buang tunda yang sudah lewat lama atau tugasnya sudah tidak ada.
pub fn prune_snoozed(mut snoozed: HashMap<String, DateTime<Utc>>, now: DateTime<Utc>) -> HashMap<String, DateTime<Utc>> {
    snoozed.retain(|_, until| *until > now - Duration::days(1));
    snoozed
}

/// Isi notifikasi tugas: "Tenggat 16:00", atau dengan tanggal bila bukan hari ini.
pub fn task_body(t: &DueTask, now: DateTime<Utc>) -> String {
    task_body_in(t, now, &chrono::Local)
}

fn task_body_in<Z: chrono::TimeZone>(t: &DueTask, now: DateTime<Utc>, zone: &Z) -> String
where
    Z::Offset: std::fmt::Display,
{
    let label = crate::lang::tr("Tenggat", "Due");
    let today = now.with_timezone(zone).date_naive();
    if t.due.contains('T') {
        let at = t.due_at.with_timezone(zone);
        if at.date_naive() == today {
            format!("{label} {}", at.format("%H:%M"))
        } else {
            format!("{label} {}", at.format("%d/%m %H:%M"))
        }
    } else {
        match chrono::NaiveDate::parse_from_str(&t.due, "%Y-%m-%d") {
            Ok(d) if d == today => format!("{label} {}", crate::lang::tr("hari ini", "today")),
            Ok(d) => format!("{label} {}", d.format("%d/%m")),
            Err(_) => label.to_string(),
        }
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
            location: None,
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
        assert_eq!(due[0].key, "e1|2026-12-03T03:00:00Z|a1|-900");
    }

    #[test]
    fn sudah_dimunculkan_tidak_muncul_lagi() {
        let o = [occ("e1", "2026-12-03T03:00:00Z", "2026-12-03T10:00:00")];
        let fired = HashSet::from(["e1|2026-12-03T03:00:00Z|a1|-900".to_string()]);
        let due = due_alerts(&o, &map("e1", vec![offset("a1", -900)]), at("2026-12-03T02:44:00Z"), at("2026-12-03T02:46:00Z"), &fired);
        assert!(due.is_empty());
    }

    #[test]
    fn pengingat_yang_waktunya_diganti_muncul_lagi() {
        let o = [occ("e1", "2026-12-03T03:00:00Z", "2026-12-03T10:00:00")];
        let fired = HashSet::from(["e1|2026-12-03T03:00:00Z|a1|-900".to_string()]);
        let due = due_alerts(&o, &map("e1", vec![offset("a1", -300)]), at("2026-12-03T02:54:30Z"), at("2026-12-03T02:55:00Z"), &fired);
        assert_eq!(due.len(), 1);
    }

    #[test]
    fn sesudah_tidur_hanya_acara_yang_belum_selesai() {
        let mut o = [occ("e1", "2026-12-03T03:00:00Z", "2026-12-03T10:00:00")];
        o[0].end_utc = "2026-12-03T04:00:00Z".into();
        let m = map("e1", vec![offset("a1", -3600)]);
        let last = at("2026-12-02T10:00:00Z");
        let due = |now: &str| due_alerts(&o, &m, last, at(now), &HashSet::new()).len();
        assert_eq!((due("2026-12-03T02:40:00Z"), due("2026-12-03T03:30:00Z"), due("2026-12-03T04:00:00Z")), (1, 1, 0));
    }

    #[test]
    fn acara_diperiksa_sejak_lettra_terakhir_berjalan() {
        let now = at("2026-12-03T10:00:00Z");
        assert_eq!(catch_up_from(Some(at("2026-12-03T06:00:00Z")), now), at("2026-12-03T06:00:00Z"));
        assert_eq!(catch_up_from(Some(at("2026-10-01T00:00:00Z")), now), at("2026-11-26T10:00:00Z"));
        assert_eq!(catch_up_from(None, now), at("2026-12-03T09:50:00Z"));
        assert_eq!(catch_up_from(Some(at("2026-12-03T11:00:00Z")), now), at("2026-12-03T09:50:00Z"));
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
        let ids: Vec<&str> = due.iter().map(|d| d.key.rsplit('|').nth(1).unwrap()).collect();
        assert_eq!(ids, ["a1", "a2", "a3"]);
    }

    #[test]
    fn kemunculan_berulang_punya_kunci_sendiri() {
        let o = [occ("e1", "2026-12-03T03:00:00Z", "2026-12-03T10:00:00"), occ("e1", "2026-12-10T03:00:00Z", "2026-12-10T10:00:00")];
        let fired = HashSet::from(["e1|2026-12-03T03:00:00Z|a1|-900".to_string()]);
        let due = due_alerts(&o, &map("e1", vec![offset("a1", -900)]), at("2026-12-10T02:40:00Z"), at("2026-12-10T02:46:00Z"), &fired);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].key, "e1|2026-12-10T03:00:00Z|a1|-900");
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
    fn jendela_ditahan_setelah_komputer_bangun() {
        let mut w = Window::new(Some(at("2026-12-02T10:00:00Z")), at("2026-12-03T10:00:00Z"));
        assert_eq!(w.next(at("2026-12-03T10:00:00Z")), at("2026-12-02T10:00:00Z"));
        // Tugas dari perangkat lain yang baru tiba lewat sinkron masih terjangkau.
        assert_eq!(w.next(at("2026-12-03T10:02:00Z")), at("2026-12-02T10:00:00Z"));
        assert_eq!(w.next(at("2026-12-03T10:05:00Z")), at("2026-12-02T10:00:00Z"));
        assert_eq!(w.next(at("2026-12-03T10:05:30Z")), at("2026-12-03T10:05:00Z"));
        // Tidur tiga jam, lalu bangun.
        assert_eq!(w.next(at("2026-12-03T13:00:00Z")), at("2026-12-03T10:05:30Z"));
        assert_eq!(w.next(at("2026-12-03T13:01:00Z")), at("2026-12-03T10:05:30Z"));
        // Jam komputer mundur.
        assert_eq!(w.next(at("2026-12-03T09:00:00Z")), at("2026-12-03T08:50:00Z"));
        // Mati lebih dari seminggu, dan akun yang belum pernah diperiksa.
        assert_eq!(Window::new(Some(at("2026-10-01T00:00:00Z")), at("2026-12-10T00:00:00Z")).from, at("2026-12-03T00:00:00Z"));
        assert_eq!(Window::new(None, at("2026-12-10T10:00:00Z")).from, at("2026-12-10T09:50:00Z"));
    }

    #[test]
    fn pengingat_tugas_yang_terlewat_berjam_jam_tetap_muncul() {
        let now = at("2026-12-03T09:00:00Z");
        let mut w = Window::new(Some(at("2026-12-02T12:00:00Z")), now);
        let mut done = tugas("t2", "2026-12-03T10:00:00", Some(0));
        done.status = "done".into();
        let due = due_tasks(&[tugas("t1", "2026-12-03T10:00:00", Some(0)), done], w.next(now), now, &HashSet::new(), &HashMap::new());
        assert_eq!(due.iter().map(|d| (d.uid.as_str(), d.when)).collect::<Vec<_>>(), [("t1", at("2026-12-03T03:00:00Z"))]);
    }

    #[test]
    fn ingat_hanya_500_terakhir() {
        let lama: Vec<String> = (0..499).map(|n| n.to_string()).collect();
        let baru = remember(lama, &["x".into(), "y".into()]);
        assert_eq!(baru.len(), 500);
        assert_eq!(baru[0], "1");
        assert_eq!(baru.last().unwrap(), "y");
    }

    fn tugas(uid: &str, due: &str, alert: Option<u32>) -> crate::tasks::Task {
        crate::tasks::Task { uid: uid.into(), title: format!("Tugas {uid}"), due: Some(due.into()), time_zone: due.contains('T').then(|| "Asia/Jakarta".into()), alert_minutes: alert, status: "todo".into(), ..Default::default() }
    }

    #[test]
    fn pengingat_tugas_jatuh_di_jendela() {
        // 10:00 WIB = 03:00Z, pengingat 15 menit sebelumnya = 02:45Z.
        let t = [tugas("t1", "2026-12-03T10:00:00", Some(15)), tugas("t2", "2026-12-03T10:00:00", None)];
        let due = due_tasks(&t, at("2026-12-03T02:44:00Z"), at("2026-12-03T02:45:30Z"), &HashSet::new(), &HashMap::new());
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].key, "task|t1|2026-12-03T10:00:00|15");
        assert!(due_tasks(&t, at("2026-12-03T02:45:00Z"), at("2026-12-03T02:50:00Z"), &HashSet::new(), &HashMap::new()).is_empty());
    }

    #[test]
    fn tugas_selesai_dan_yang_sudah_muncul_dilewati() {
        let mut t = tugas("t1", "2026-12-03T10:00:00", Some(0));
        let fired = HashSet::from(["task|t1|2026-12-03T10:00:00|0".to_string()]);
        assert!(due_tasks(&[t.clone()], at("2026-12-03T02:59:00Z"), at("2026-12-03T03:00:00Z"), &fired, &HashMap::new()).is_empty());
        t.status = "done".into();
        assert!(due_tasks(&[t], at("2026-12-03T02:59:00Z"), at("2026-12-03T03:00:00Z"), &HashSet::new(), &HashMap::new()).is_empty());
    }

    #[test]
    fn tenggat_baru_memasang_ulang_dan_kunci_acara_tidak_bentrok() {
        let fired = HashSet::from(["task|t1|2026-12-03T10:00:00|0".to_string()]);
        let t = tugas("t1", "2026-12-04T10:00:00", Some(0));
        let due = due_tasks(&[t], at("2026-12-04T02:59:00Z"), at("2026-12-04T03:00:00Z"), &fired, &HashMap::new());
        assert_eq!(due.len(), 1);
        // Acara dengan id yang kebetulan sama dengan uid tugas tetap punya kunci sendiri.
        let o = [occ("t1", "2026-12-04T03:00:00Z", "2026-12-04T10:00:00")];
        let ev = due_alerts(&o, &map("t1", vec![offset("a1", 0)]), at("2026-12-04T02:59:00Z"), at("2026-12-04T03:00:00Z"), &fired);
        assert_ne!(ev[0].key, due[0].key);
    }

    #[test]
    fn tunda_memunculkan_lagi_sekali() {
        let t = [tugas("t1", "2026-12-03T10:00:00", Some(0))];
        let base = "task|t1|2026-12-03T10:00:00|0".to_string();
        let snooze = HashMap::from([(base.clone(), at("2026-12-03T03:10:00Z"))]);
        let fired = HashSet::from([base]);
        let due = due_tasks(&t, at("2026-12-03T03:09:30Z"), at("2026-12-03T03:10:00Z"), &fired, &snooze);
        assert_eq!(due.len(), 1);
        assert!(due[0].key.ends_with(&at("2026-12-03T03:10:00Z").timestamp().to_string()));
        let mut fired2 = fired.clone();
        fired2.insert(due[0].key.clone());
        assert!(due_tasks(&t, at("2026-12-03T03:09:30Z"), at("2026-12-03T03:10:00Z"), &fired2, &snooze).is_empty());
        assert!(prune_snoozed(snooze, at("2026-12-05T00:00:00Z")).is_empty());
    }

    #[test]
    fn isi_notifikasi_tugas() {
        let _g = crate::lang::TEST_LOCK.lock().unwrap();
        crate::lang::set("id");
        let z = chrono::FixedOffset::east_opt(7 * 3600).unwrap();
        let mk = |due: &str, at_: &str| DueTask { key: String::new(), base: String::new(), uid: "u".into(), title: "x".into(), due: due.into(), due_at: at(at_), when: at(at_) };
        let now = at("2026-12-03T01:00:00Z");
        assert_eq!(task_body_in(&mk("2026-12-03T16:00:00", "2026-12-03T09:00:00Z"), now, &z), "Tenggat 16:00");
        assert_eq!(task_body_in(&mk("2026-12-04T16:00:00", "2026-12-04T09:00:00Z"), now, &z), "Tenggat 04/12 16:00");
        assert_eq!(task_body_in(&mk("2026-12-03", "2026-12-03T02:00:00Z"), now, &z), "Tenggat hari ini");
        crate::lang::set("en");
        assert_eq!(task_body_in(&mk("2026-12-05", "2026-12-05T02:00:00Z"), now, &z), "Due 05/12");
        crate::lang::set("id");
    }
}
