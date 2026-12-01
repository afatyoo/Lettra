use jmap_client::client::{Client, Credentials};
use jmap_client::mailbox::Role;
use url::Url;

#[derive(serde::Serialize, Debug)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub role: Option<String>,
    pub unread: usize,
}

fn role_name(role: Role) -> Option<String> {
    match role {
        Role::None => None,
        Role::Other(s) => Some(s),
        r => Some(format!("{r:?}").to_ascii_lowercase()),
    }
}

pub async fn list_folders(server: &Url, access_token: &str) -> Result<Vec<Folder>, String> {
    let host = server.host_str().ok_or("Alamat server tidak valid")?.to_string();
    let client = Client::new()
        .credentials(Credentials::bearer(access_token))
        .follow_redirects([host])
        .connect(server.as_str().trim_end_matches('/'))
        .await
        .map_err(|e| format!("Gagal tersambung: {e}"))?;
    let mut request = client.build();
    request.get_mailbox();
    let mut response = request.send_get_mailbox().await.map_err(|e| e.to_string())?;
    Ok(response
        .take_list()
        .into_iter()
        .map(|m| Folder {
            id: m.id().unwrap_or_default().to_string(),
            name: m.name().unwrap_or_default().to_string(),
            role: role_name(m.role()),
            unread: m.unread_emails(),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "butuh Stalwart lokal dan LETTRA_TEST_TOKEN"]
    async fn akun_uji_punya_inbox() {
        let token = std::env::var("LETTRA_TEST_TOKEN").expect("set LETTRA_TEST_TOKEN");
        let server = Url::parse("http://127.0.0.1:8080").unwrap();
        let folders = list_folders(&server, &token).await.unwrap();
        assert!(folders.iter().any(|f| f.role.as_deref() == Some("inbox")), "{folders:?}");
    }
}
