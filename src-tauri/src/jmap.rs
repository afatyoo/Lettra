//! Lapisan JMAP minimal. jmap-client memakai URL dari sesi apa adanya, sehingga tidak
//! bisa dipakai ke server development yang mengumumkan hostname lain. Lihat docs/temuan-rencana-1.md.
use crate::discovery::resolve_advertised;
use serde_json::{json, Value};
use std::time::Duration;
use url::Url;

#[derive(serde::Serialize, Debug)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub role: Option<String>,
    pub unread: usize,
}

pub struct Session {
    http: reqwest::Client,
    token: String,
    pub api_url: Url,
    pub account_id: String,
}

impl Session {
    pub async fn connect(server: &Url, access_token: &str) -> Result<Session, String> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        let mut url = server.join("/.well-known/jmap").map_err(|e| e.to_string())?;
        let mut session: Option<Value> = None;
        for _ in 0..3 {
            let r = http.get(url.clone()).bearer_auth(access_token).send().await.map_err(|e| format!("Gagal tersambung: {e}"))?;
            if r.status().is_redirection() {
                let loc = r.headers().get("location").and_then(|v| v.to_str().ok()).ok_or("Redirect tanpa tujuan")?;
                let next = url.join(loc).map_err(|e| e.to_string())?;
                if next.host_str() != server.host_str() {
                    return Err("Server mengalihkan ke host lain".into());
                }
                url = next;
                continue;
            }
            session = Some(r.error_for_status().map_err(|e| format!("Sesi JMAP ditolak: {e}"))?.json().await.map_err(|e| e.to_string())?);
            break;
        }
        let s = session.ok_or("Terlalu banyak redirect")?;
        let api = s["apiUrl"].as_str().ok_or("Sesi tanpa apiUrl")?;
        let account_id = s["primaryAccounts"]["urn:ietf:params:jmap:mail"].as_str().ok_or("Akun tidak punya email")?.to_string();
        Ok(Session { api_url: resolve_advertised(server, api)?, http, token: access_token.to_string(), account_id })
    }

    pub async fn call(&self, method: &str, args: Value) -> Result<Value, String> {
        let body = json!({
            "using": ["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:mail"],
            "methodCalls": [[method, args, "0"]],
        });
        let mut res: Value = self.http.post(self.api_url.clone()).bearer_auth(&self.token).json(&body).send().await
            .and_then(|r| r.error_for_status()).map_err(|e| e.to_string())?
            .json().await.map_err(|e| e.to_string())?;
        let call = res["methodResponses"][0].take();
        if call[0] == "error" {
            return Err(format!("JMAP error: {}", call[1]));
        }
        Ok(call[1].clone())
    }
}

pub fn parse_folders(list: &Value) -> Vec<Folder> {
    list.as_array().into_iter().flatten().map(|m| Folder {
        id: m["id"].as_str().unwrap_or_default().to_string(),
        name: m["name"].as_str().unwrap_or_default().to_string(),
        role: m["role"].as_str().map(str::to_string),
        unread: m["unreadEmails"].as_u64().unwrap_or(0) as usize,
    }).collect()
}

pub async fn list_folders(server: &Url, access_token: &str) -> Result<Vec<Folder>, String> {
    let s = Session::connect(server, access_token).await?;
    let r = s.call("Mailbox/get", json!({ "accountId": s.account_id })).await?;
    Ok(parse_folders(&r["list"]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mengurai_folder() {
        let f = parse_folders(&json!([{"id":"a","name":"Inbox","role":"inbox","unreadEmails":2},{"id":"b","name":"Proyek","role":null}]));
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].role.as_deref(), Some("inbox"));
        assert_eq!(f[0].unread, 2);
        assert_eq!(f[1].role, None);
    }

    #[tokio::test]
    #[ignore = "butuh Stalwart lokal dan LETTRA_TEST_TOKEN"]
    async fn akun_uji_punya_inbox() {
        let token = std::env::var("LETTRA_TEST_TOKEN").expect("set LETTRA_TEST_TOKEN");
        let folders = list_folders(&Url::parse("http://127.0.0.1:8080").unwrap(), &token).await.unwrap();
        assert!(folders.iter().any(|f| f.role.as_deref() == Some("inbox")), "{folders:?}");
    }
}
