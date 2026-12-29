//! Integrasi desktop: tooltip tray dan pembaca setelan.

use serde_json::Value;
use crate::lang::tr;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

/// Angka pada badge tray; di atas 99 memakai "99+".
pub fn badge_text(unread: u64) -> Option<String> {
    if unread == 0 {
        None
    } else if unread > 99 {
        Some("99+".to_string())
    } else {
        Some(unread.to_string())
    }
}

/// Berkas repo Lettra (apt, dnf, zypper). Kalau ada, update datang dari pengelola paket sistem.
const REPO_FILES: [&str; 4] = ["etc/apt/sources.list.d/lettra.sources", "etc/apt/sources.list.d/lettra.list", "etc/yum.repos.d/lettra.repo", "etc/zypp/repos.d/lettra.repo"];

fn repo_in(root: &std::path::Path) -> bool {
    REPO_FILES.iter().any(|f| root.join(f).is_file())
}

/// AppImage tetap memperbarui dirinya sendiri, karena tidak dipasang oleh pengelola paket.
#[tauri::command]
pub fn updates_from_repo() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("APPIMAGE").is_none() && repo_in(std::path::Path::new("/"))
}

/// Jendela disembunyikan ke tray hanya kalau setelannya `on`.
pub fn should_hide(setting: Option<&str>) -> bool {
    matches!(setting, Some(v) if v == "on")
}

pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn toggle_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let terlihat = window.is_visible().unwrap_or(false);
        if terlihat {
            let _ = window.hide();
        } else {
            let _ = window.show();
            let _ = window.set_focus();
        }
    }
}

/// Menu tray: Buka Lettra, Email baru, dan Keluar, dalam bahasa aktif.
fn tray_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let open = MenuItem::with_id(app, "open", tr("Buka Lettra", "Open Lettra"), true, None::<&str>)?;
    let baru = MenuItem::with_id(app, "new", tr("Email baru", "New email"), true, None::<&str>)?;
    let pisah = PredefinedMenuItem::separator(app)?;
    let keluar = MenuItem::with_id(app, "quit", tr("Keluar", "Quit"), true, None::<&str>)?;
    Menu::with_items(app, &[&open, &baru, &pisah, &keluar])
}

/// Jumlah belum dibaca terakhir, supaya tooltip bisa digambar ulang saat bahasa diganti.
static LAST_UNREAD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Gambar ulang menu dan tooltip tray setelah bahasa diganti.
pub fn relabel_tray(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id("main") {
        if let Ok(menu) = tray_menu(app) { let _ = tray.set_menu(Some(menu)); }
        let _ = tray.set_tooltip(Some(tray_tooltip(LAST_UNREAD.load(std::sync::atomic::Ordering::Relaxed))));
    }
}

/// Ikon tray dengan menu Buka Lettra, Email baru, dan Keluar.
pub fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = tray_menu(app)?;

    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip(tray_tooltip(0))
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main(app),
            "new" => {
                show_main(app);
                let _ = app.emit("compose-new", ());
            }
            "quit" => app.exit(0),
            _ => {}
        });
    if cfg!(target_os = "macos") {
        // Gambar templat: glif hitam transparan, macOS yang mewarnai sesuai tema bilah menu.
        builder = builder.icon(tauri::include_image!("icons/tray.png")).icon_as_template(true);
    } else if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    if cfg!(target_os = "macos") {
        builder = builder.show_menu_on_left_click(true);
    } else {
        builder = builder.show_menu_on_left_click(false).on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                toggle_main(tray.app_handle());
            }
        });
    }
    builder.build(app)?;
    Ok(())
}

/// Perbarui tooltip, judul (macOS), dan badge jumlah belum dibaca.
pub fn update_tray(app: &AppHandle, unread: u64) {
    LAST_UNREAD.store(unread, std::sync::atomic::Ordering::Relaxed);
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(tray_tooltip(unread)));
        #[cfg(target_os = "macos")]
        {
            let judul = badge_text(unread).unwrap_or_default();
            let _ = tray.set_title(Some(judul));
        }
    }
    if let Some(window) = app.get_webview_window("main") {
        let badge = if unread > 0 { Some(unread as i64) } else { None };
        let _ = window.set_badge_count(badge);
    }
}

/// Terima tautan `mailto:` dari OS, simpan sebagai draft tertunda, lalu beri tahu UI.
pub fn deliver_mailto(app: &AppHandle, url: &str) {
    match crate::mailto::parse_mailto(url) {
        Ok(draft) => {
            let state = app.state::<crate::commands::AppState>();
            state.push_mailto(draft);
            show_main(app);
            let _ = app.emit("mailto-pending", ());
        }
        Err(e) => eprintln!("mailto diabaikan: {e}"),
    }
}

/// Teks tooltip tray dalam bahasa aktif.
pub fn tray_tooltip(unread: u64) -> String {
    match (unread, crate::lang::is_english()) {
        (0, false) => "Lettra, tidak ada email baru".to_string(),
        (0, true) => "Lettra, no new mail".to_string(),
        (n, false) => format!("Lettra, {n} belum dibaca"),
        (n, true) => format!("Lettra, {n} unread"),
    }
}

/// Periksa setelan yang ditulis UI. `Ok(false)` berarti kunci tidak dikenal.
pub fn validate_setting(key: &str, value: &str) -> Result<bool, String> {
    let daftar: &[&str] = match key {
        "theme" => &["system", "light", "dark"],
        "density" => &["comfortable", "compact"],
        "syncMinutes" => &["0", "1", "5", "15", "30"],
        "notifications" | "notifyInboxOnly" | "hideOnClose" => &["on", "off"],
        "holdSeconds" => &["0", "10", "20", "30", "60"],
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

/// Notifikasi biasa, tanpa tombol. `email` (akun dan id) dibuka kalau notifikasinya diklik.
pub fn notify(app: &tauri::AppHandle, title: &str, body: &str, email: Option<(&str, &str)>) {
    let (account, id) = email.unwrap_or_default();
    #[cfg(target_os = "macos")]
    {
        let (handle, account, id) = (app.clone(), account.to_string(), id.to_string());
        crate::mac_notify::plain(app, title, body, move || clicked(&handle, &account, &id));
    }
    #[cfg(not(target_os = "macos"))]
    {
        use tauri_plugin_notification::NotificationExt;
        let _ = app.notification().builder().title(title).body(body).extra("account", account).extra("email", id).show();
    }
}

/// Notifikasi biasa diklik: munculkan jendela, lalu buka emailnya kalau ada.
pub fn clicked(app: &AppHandle, account: &str, id: &str) {
    show_main(app);
    if id.is_empty() {
        return;
    }
    if let Some(mailbox) = crate::commands::mailbox_of(&app.state::<crate::commands::AppState>(), account, id) {
        use tauri::Emitter;
        let _ = app.emit("open-email", serde_json::json!({ "account": account, "id": id, "mailboxId": mailbox }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn repo_dikenali_dari_berkasnya() {
        let d = tempfile::tempdir().unwrap();
        assert!(!super::repo_in(d.path()));
        std::fs::create_dir_all(d.path().join("etc/yum.repos.d")).unwrap();
        std::fs::write(d.path().join("etc/yum.repos.d/lettra.repo"), "").unwrap();
        assert!(super::repo_in(d.path()));
    }

    #[test]
    fn tooltip_tray() {
        let _g = crate::lang::TEST_LOCK.lock().unwrap();
        crate::lang::set("id");
        assert_eq!(tray_tooltip(0), "Lettra, tidak ada email baru");
        assert_eq!(tray_tooltip(1), "Lettra, 1 belum dibaca");
        assert_eq!(tray_tooltip(1234), "Lettra, 1234 belum dibaca");
        crate::lang::set("en");
        assert_eq!(tray_tooltip(0), "Lettra, no new mail");
        assert_eq!(tray_tooltip(3), "Lettra, 3 unread");
        crate::lang::set("id");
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

    #[test]
    fn badge_di_atas_sembilan_puluh_sembilan() {
        assert_eq!(badge_text(0), None);
        assert_eq!(badge_text(1).as_deref(), Some("1"));
        assert_eq!(badge_text(99).as_deref(), Some("99"));
        assert_eq!(badge_text(100).as_deref(), Some("99+"));
        assert_eq!(badge_text(1234).as_deref(), Some("99+"));
    }

    #[test]
    fn sembunyikan_hanya_untuk_on() {
        assert!(should_hide(Some("on")));
        assert!(!should_hide(Some("off")));
        assert!(!should_hide(Some("ON")));
        assert!(!should_hide(Some("")));
        assert!(!should_hide(None));
    }
}
