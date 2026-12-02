pub mod account;
pub mod auth;
pub mod bulk;
pub mod calendar;
mod commands;
pub mod contacts;
pub mod desktop;
pub mod discovery;
pub mod folders;
pub mod identity;
pub mod jmap;
pub mod mailto;
pub mod labels;
pub mod ops;
pub mod recurrence;
pub mod safe_url;
pub mod search;
mod sanitize;
pub mod store;
pub mod sync;
pub mod vacation;

use tauri::{Emitter, Manager};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
            for arg in argv.iter().skip(1) {
                if let Ok(draft) = mailto::parse_mailto(arg) {
                    let _ = app.emit("compose-mailto", draft);
                }
            }
        }))
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, None))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .manage(commands::AppState::default())
        .invoke_handler(tauri::generate_handler![
            commands::login,
            commands::restore,
            commands::logout,
            commands::snapshot,
            commands::sync_now,
            commands::open_email,
            commands::action,
            commands::send_email,
            commands::outbox_action,
            commands::load_older,
            commands::thread_emails,
            commands::capabilities,
            commands::contacts_list,
            commands::contact_save,
            commands::contact_delete,
            commands::calendars_list,
            commands::calendar_range,
            commands::event_get,
            commands::event_save,
            commands::event_delete,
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
            commands::label_apply,
            commands::search_advanced,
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
            commands::save_draft,
            commands::discard_draft,
            commands::search,
            commands::save_attachment,
            commands::open_link,
            commands::app_version,
            commands::open_notification_settings,
            commands::settings,
            commands::set_setting,
        ])
        .run(tauri::generate_context!())
        .expect("gagal menjalankan Lettra");
}
