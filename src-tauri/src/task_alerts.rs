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
        perform(&handle, p.action_id(), &text("account"), &text("task"), &text("key"));
    });
}

/// Jalankan aksi dari notifikasi. `uid` kosong: notifikasi email atau acara.
fn perform(app: &AppHandle, action: &str, account: &str, uid: &str, base: &str) {
    let Some(step) = step(action) else { return };
    if uid.is_empty() {
        if step == Step::Open {
            crate::desktop::show_main(app);
        }
        return;
    }
    let Ok(a) = crate::commands::named(&app.state::<AppState>(), account) else { return };
    match step {
        Step::Open => {
            // Email yang baru dinotifikasi tidak boleh ikut dibuka saat jendela mendapat fokus.
            let _ = a.db.lock().unwrap_or_else(|p| p.into_inner()).remove_meta("lastNotifiedEmail");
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
    for d in due {
        let title = if many { format!("{} · {}", a.account.email, d.title) } else { d.title.clone() };
        show(app, &a.account.email, &d, &title, &reminders::task_body(&d, now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aksi_notifikasi_dikenali() {
        assert_eq!(step("tap"), Some(Step::Open));
        assert_eq!(step("snooze"), Some(Step::Snooze));
        assert_eq!(step("Mark done"), Some(Step::Done));
        assert_eq!(step("dismiss"), None);
    }
}
