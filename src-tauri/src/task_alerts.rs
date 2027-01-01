//! Notifikasi pengingat tugas, dengan tombol "Tunda 10 menit" dan "Tandai selesai".
//! Hitungannya ada di `reminders`; di sini hanya bagian yang butuh Tauri.
use crate::account::Active;
use crate::commands::AppState;
use crate::reminders::{self, DueTask};
use chrono::{DateTime, Duration, Utc};
use std::collections::{HashMap, HashSet};
use tauri::{AppHandle, Emitter, Manager};
#[cfg(not(target_os = "macos"))]
use tauri_plugin_notification::{Action, ActionType, NotificationExt};

#[cfg(not(target_os = "macos"))]
const ACTION_TYPE: &str = "lettra-task";
pub const SNOOZE: &str = "snooze";
pub const DONE: &str = "done";

/// Apa yang diminta dari notifikasi tugas.
#[derive(Debug, PartialEq)]
pub enum Step {
    Open,
    Snooze,
    Done,
}

/// Arti satu aksi. macOS bisa mengirim judul tombol, bukan id-nya.
pub fn step(action: &str) -> Option<Step> {
    match action {
        "tap" | "default" => Some(Step::Open),
        SNOOZE | "Tunda 10 menit" | "Snooze 10 minutes" => Some(Step::Snooze),
        DONE | "Tandai selesai" | "Mark done" => Some(Step::Done),
        _ => None,
    }
}

/// Tunda di depan: di macOS klik tombol menu itu sendiri menjalankan aksi pertama.
fn buttons() -> [(&'static str, &'static str); 2] {
    [(SNOOZE, crate::lang::tr("Tunda 10 menit", "Snooze 10 minutes")), (DONE, crate::lang::tr("Tandai selesai", "Mark done"))]
}

#[cfg(not(target_os = "macos"))]
fn register(app: &AppHandle) {
    let actions = buttons().iter().map(|(id, title)| Action::builder(*id, *title).build()).collect();
    let _ = app.notification().register_action_types(vec![ActionType::builder(ACTION_TYPE).actions(actions).build()]);
}

/// Pasang penerima aksi notifikasi. Klik notifikasi email juga memunculkan jendela.
/// Di macOS tidak perlu: jawabannya diterima langsung oleh `mac_notify`.
#[cfg(target_os = "macos")]
pub fn install(_app: &AppHandle) {}

#[cfg(not(target_os = "macos"))]
pub fn install(app: &AppHandle) {
    register(app);
    let handle = app.clone();
    let _ = app.notification().on_action(move |p| {
        let extra = p.notification().map(|n| n.extra().clone()).unwrap_or_default();
        let text = |k: &str| extra.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let (account, uid) = (text("account"), text("task"));
        if uid.is_empty() {
            if step(p.action_id()) == Some(Step::Open) {
                crate::desktop::clicked(&handle, &account, &text("email"));
            }
            return;
        }
        perform(&handle, p.action_id(), &account, &uid, &text("key"));
    });
}

/// Jalankan aksi dari notifikasi tugas.
fn perform(app: &AppHandle, action: &str, account: &str, uid: &str, base: &str) {
    let Some(step) = step(action) else { return };
    let Ok(a) = crate::commands::named(&app.state::<AppState>(), account) else { return };
    match step {
        Step::Open => {
            crate::desktop::show_main(app);
            let _ = app.emit("open-task", serde_json::json!({ "account": account, "uid": uid }));
        }
        Step::Snooze => snooze(&a, base, Utc::now()),
        Step::Done => {
            if crate::pim_sync::task_toggle(&a, uid, true).is_ok() {
                crate::commands::pim_changed(app, a);
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn show(app: &AppHandle, account: &str, d: &DueTask, title: &str, body: &str) {
    let (handle, account, uid, base) = (app.clone(), account.to_string(), d.uid.clone(), d.base.clone());
    crate::mac_notify::with_actions(app, title, body, &buttons(), move |action| perform(&handle, action, &account, &uid, &base));
}

#[cfg(not(target_os = "macos"))]
fn show(app: &AppHandle, account: &str, d: &DueTask, title: &str, body: &str) {
    register(app);
    let _ = app.notification().builder().title(title).body(body).action_type_id(ACTION_TYPE).extra("account", account).extra("task", &d.uid).extra("key", &d.base).show();
}

fn snoozed(a: &Active) -> HashMap<String, DateTime<Utc>> {
    let raw = a.db.lock().unwrap_or_else(|p| p.into_inner()).meta(reminders::SNOOZE_KEY).ok().flatten();
    let map: HashMap<String, String> = raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default();
    map.into_iter().filter_map(|(k, v)| Some((k, DateTime::parse_from_rfc3339(&v).ok()?.with_timezone(&Utc)))).collect()
}

fn snooze(a: &Active, base: &str, now: DateTime<Utc>) {
    if base.is_empty() {
        return;
    }
    let mut map = reminders::prune_snoozed(snoozed(a), now);
    map.insert(base.to_string(), now + Duration::minutes(reminders::SNOOZE_MINUTES));
    let _ = a.db.lock().unwrap_or_else(|p| p.into_inner()).set_meta(reminders::SNOOZE_KEY, &serde_json::to_string(&map.iter().map(|(k, v)| (k.clone(), v.to_rfc3339())).collect::<HashMap<_, _>>()).unwrap_or_default());
}

/// Setelah komputer lama mati, pengingat yang terlewat bisa banyak: lebih dari tiga cukup satu notifikasi.
fn split_late(due: Vec<DueTask>, now: DateTime<Utc>) -> (Vec<DueTask>, Vec<DueTask>) {
    let (late, fresh): (Vec<_>, Vec<_>) = due.into_iter().partition(|d| d.when < now - Duration::minutes(reminders::CATCH_UP_MINUTES));
    if late.len() > 3 { (late, fresh) } else { (Vec::new(), [late, fresh].concat()) }
}

fn missed(late: &[DueTask]) -> (String, String) {
    let n = late.len();
    let title = if crate::lang::is_english() { format!("{n} tasks passed their reminder") } else { format!("{n} tugas melewati pengingatnya") };
    let mut names = late.iter().take(3).map(|d| d.title.as_str()).collect::<Vec<_>>().join("\n");
    if n > 3 {
        names.push_str(&format!("\n{} {}", crate::lang::tr("dan lainnya:", "and more:"), n - 3));
    }
    (title, names)
}

/// Satu putaran pengingat tugas, memakai daftar "sudah dimunculkan" yang sama dengan acara.
pub fn check(app: &AppHandle, a: &Active, last_check: DateTime<Utc>, now: DateTime<Utc>) {
    let Ok(tasks) = crate::pim_sync::tasks(a) else { return };
    let snoozed = snoozed(a);
    let due: Vec<DueTask> = {
        let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        let list: Vec<String> = db.meta(reminders::FIRED_KEY).ok().flatten().and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default();
        let fired: HashSet<String> = list.iter().cloned().collect();
        let due = reminders::due_tasks(&tasks, last_check, now, &fired, &snoozed);
        if due.is_empty() {
            return;
        }
        let keys: Vec<String> = due.iter().map(|d| d.key.clone()).collect();
        let _ = db.set_meta(reminders::FIRED_KEY, &serde_json::to_string(&reminders::remember(list, &keys)).unwrap_or_default());
        due
    };
    if !crate::commands::setting_on(a, "notifications", true) {
        return;
    }
    let many = crate::commands::account_count(app) > 1;
    let (late, due) = split_late(due, now);
    if !late.is_empty() {
        let (title, body) = missed(&late);
        let title = if many { format!("{} · {title}", a.account.email) } else { title };
        crate::desktop::notify(app, &title, &body, None);
    }
    for d in due {
        let title = if many { format!("{} · {}", a.account.email, d.title) } else { d.title.clone() };
        show(app, &a.account.email, &d, &title, &reminders::task_body(&d, now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banyak_pengingat_terlewat_jadi_satu_notifikasi() {
        let now = Utc::now();
        let mk = |n: i64, ago: i64| DueTask { key: String::new(), base: String::new(), uid: n.to_string(), title: format!("T{n}"), due: String::new(), due_at: now, when: now - Duration::minutes(ago) };
        let (late, due) = split_late((0..3).map(|n| mk(n, 300)).chain([mk(9, 1)]).collect(), now);
        assert_eq!((late.len(), due.len()), (0, 4));
        let (late, due) = split_late((0..5).map(|n| mk(n, 300)).chain([mk(9, 1)]).collect(), now);
        assert_eq!((late.len(), due.len()), (5, 1));
        assert!(missed(&late).1.starts_with("T0\nT1\nT2\n"));
    }

    #[test]
    fn aksi_notifikasi_dikenali() {
        assert_eq!(step("tap"), Some(Step::Open));
        assert_eq!(step("snooze"), Some(Step::Snooze));
        assert_eq!(step("Mark done"), Some(Step::Done));
        assert_eq!(step("dismiss"), None);
    }
}
