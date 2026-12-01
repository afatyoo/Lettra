pub mod auth;
mod commands;
pub mod discovery;
pub mod jmap;
mod sanitize;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![commands::login, commands::preview_html])
        .run(tauri::generate_context!())
        .expect("gagal menjalankan Lettra");
}
