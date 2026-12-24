pub mod account;
pub mod accounts;
pub mod auth;
pub mod bulk;
pub mod calendar;
pub(crate) mod commands;
pub mod contact_tools;
pub mod contacts;
mod dav;
mod dav_events;
pub mod desktop;
pub mod discovery;
pub mod ews;
pub mod ews_pim;
pub mod find_mail;
pub mod folders;
mod ical;
mod ical_edit;
pub mod identity;
pub mod invitation;
pub mod jmap;
pub mod mail_remote;
pub mod imap;
mod imap_invite;
pub mod mailconf;
mod managesieve;
pub mod mime;
pub mod mailto;
pub mod label_clear;
pub mod label_rules;
pub mod labels;
pub mod lang;
pub mod notes;
pub mod ops;
pub mod outbox;
pub mod pim_folder;
pub mod pim_sync;
#[cfg(test)]
mod pim_live_tests;
#[cfg(test)]
mod imap_fault_tests;
pub mod pop3;
pub mod pst;
pub mod pst_recur;
pub mod pst_store;
pub mod pst_items;
pub mod windows_zones;
pub mod quota;
pub mod recurrence;
pub mod rtf;
mod receipt;
pub mod reminders;
mod rules;
pub mod sieve;
pub mod crypt;
pub mod smtp;
pub mod sieve_remote;
pub mod safe_url;
pub mod search;
mod sanitize;
pub mod store;
pub mod snooze;
pub mod sync;
pub mod tasks;
#[cfg(target_os = "macos")]
mod mac_notify;
pub mod task_alerts;
pub mod vacation;
mod vcard;

use tauri::Manager;

/// WebKitGTK dengan driver NVIDIA sering hanya menampilkan jendela kosong lewat jalur DMABUF.
/// Dimatikan khusus di komputer itu, dan pilihan pengguna di environment tetap menang.
#[cfg(target_os = "linux")]
fn webkit_workaround() {
    const KEY: &str = "WEBKIT_DISABLE_DMABUF_RENDERER";
    if std::env::var_os(KEY).is_none() && std::path::Path::new("/proc/driver/nvidia/version").exists() {
        // SAFETY: dipanggil paling awal di `run`, sebelum ada thread lain.
        unsafe { std::env::set_var(KEY, "1") };
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    webkit_workaround();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
            for arg in argv.iter().skip(1) {
                desktop::deliver_mailto(app, arg);
            }
        }))
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, None))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .manage(commands::AppState::default())
        .invoke_handler(tauri::generate_handler![
            commands::login,
            crypt::commands::crypt_keys,
            crypt::commands::crypt_generate,
            crypt::commands::crypt_import,
            crypt::commands::crypt_delete,
            crypt::commands::crypt_export,
            crypt::commands::crypt_save_sender,
            crypt::commands::crypt_check,
            commands::mail_discover,
            commands::mail_test,
            commands::mail_add,
            commands::mail_ews_discover,
            commands::mail_cert,
            commands::mail_password,
            commands::set_lang,
            commands::restore,
            commands::logout,
            commands::accounts_list,
            commands::account_switch,
            commands::account_add,
            commands::account_remove,
            commands::snapshot,
            commands::unified_inbox,
            commands::sync_now,
            commands::open_email,
            commands::action,
            commands::send_email,
            commands::outbox_action,
            commands::outbox_send_now,
            commands::outbox_unsent,
            commands::load_older,
            commands::folder_opened,
            commands::thread_emails,
            commands::capabilities,
            commands::contacts_list,
            commands::contact_save,
            commands::contact_delete,
            commands::tasks_list,
            commands::task_save,
            commands::task_delete,
            commands::task_toggle,
            commands::task_lists_rename,
            commands::notes_list,
            commands::note_get,
            commands::note_save,
            commands::note_delete,
            commands::note_labels_rename,
            commands::email_open_by_message_id,
            commands::calendars_list,
            commands::calendar_range,
            commands::event_get,
            commands::event_save,
            commands::event_delete,
            commands::dav_status,
            commands::dav_configure,
            commands::dav_allow,
            commands::invitation_respond,
            commands::contacts_import_vcf,
            commands::contacts_export_vcf,
            commands::contacts_duplicates,
            commands::contacts_merge,
            commands::import_ics_data,
            commands::pst_pick,
            commands::pst_scan,
            commands::pst_cancel,
            commands::pst_import,
            commands::vacation_get,
            commands::vacation_set,
            commands::folder_create,
            commands::folder_rename,
            commands::folder_delete,
            commands::action_bulk,
            commands::mark_folder_read,
            commands::empty_folder,
            commands::identities,
            commands::identity_update,
            commands::undo_send,
            commands::send_receipt,
            commands::labels,
            commands::label_save,
            commands::label_rename,
            commands::label_delete,
            commands::label_uses,
            commands::label_apply,
            commands::snooze,
            commands::snooze_undo,
            commands::search_advanced,
            commands::search_server,
            commands::saved_searches,
            commands::saved_search_save,
            commands::saved_search_delete,
            commands::unsubscribe,
            commands::save_eml,
            commands::email_source,
            commands::save_all_attachments,
            commands::attachment_preview,
            commands::trusted_senders,
            commands::trust_sender,
            commands::autostart_get,
            commands::autostart_set,
            commands::take_pending_mailto,
            commands::sieve_get,
            commands::sieve_save,
            commands::sieve_block_sender,
            commands::quota,
            commands::save_draft,
            commands::discard_draft,
            commands::save_attachment,
            commands::open_link,
            commands::app_version,
            commands::open_notification_settings,
            commands::notification_permission,
            commands::settings,
            commands::set_setting,
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            if let Ok(dir) = app.path().app_data_dir() {
                crypt::ring::init(&dir);
            }
            task_alerts::install(&handle);
            #[cfg(target_os = "macos")]
            mac_notify::ask();
            if let Err(e) = desktop::build_tray(&handle) {
                eprintln!("tray tidak dibuat: {e}");
            }
            // Tautan mailto dari argumen peluncuran (Windows dan Linux).
            for arg in std::env::args().skip(1) {
                if arg.to_ascii_lowercase().starts_with("mailto:") {
                    desktop::deliver_mailto(&handle, &arg);
                }
            }
            // Tautan yang membuka aplikasi, lalu tautan berikutnya.
            use tauri_plugin_deep_link::DeepLinkExt;
            match app.deep_link().get_current() {
                Ok(Some(urls)) => {
                    for url in urls {
                        desktop::deliver_mailto(&handle, url.as_str());
                    }
                }
                Ok(None) => {}
                Err(e) => eprintln!("deep link tidak terbaca: {e}"),
            }
            let untuk_url = handle.clone();
            app.deep_link().on_open_url(move |event| {
                for url in event.urls() {
                    desktop::deliver_mailto(&untuk_url, url.as_str());
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::CloseRequested { api, .. } => {
                if window.label() == "main" && commands::hide_on_close(&window.state::<commands::AppState>()) {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
            tauri::WindowEvent::Focused(true) => {
                if window.label() == "main" {
                    if let Some((id, mailbox_id)) = commands::take_recent_notification(&window.state::<commands::AppState>()) {
                        use tauri::Emitter;
                        let _ = window.emit("open-email", serde_json::json!({ "id": id, "mailboxId": mailbox_id }));
                    }
                }
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("gagal menjalankan Lettra")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { has_visible_windows, .. } = event {
                if !has_visible_windows {
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}
