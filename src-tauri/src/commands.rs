use crate::{auth, discovery, jmap, sanitize};
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub async fn login(app: tauri::AppHandle, email: String, server: Option<String>) -> Result<Vec<jmap::Folder>, String> {
    let url = discovery::server_url(&email, server.as_deref())?;
    let tokens = auth::flow::login(&url, &email, |link| {
        app.opener().open_url(link, None::<&str>).map_err(|e| e.to_string())
    })
    .await?;
    if let Some(refresh) = &tokens.refresh_token {
        auth::token_store::save(&email, refresh)?;
    }
    jmap::list_folders(&url, &tokens.access_token).await
}

#[tauri::command]
pub fn preview_html(html: String, allow_remote: bool) -> String {
    sanitize::clean(&html, allow_remote)
}
