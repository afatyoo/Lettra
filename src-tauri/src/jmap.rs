//! Lapisan JMAP kecil di atas reqwest. Lihat docs/temuan-rencana-1.md soal alasannya.
use crate::discovery::{is_loopback, resolve_advertised};
use serde_json::{json, Value};
use std::time::Duration;
use url::Url;

pub const CORE: &str = "urn:ietf:params:jmap:core";
pub const MAIL: &str = "urn:ietf:params:jmap:mail";
pub const SUBMISSION: &str = "urn:ietf:params:jmap:submission";
pub const CONTACTS: &str = "urn:ietf:params:jmap:contacts";
pub const CALENDARS: &str = "urn:ietf:params:jmap:calendars";
pub const VACATION: &str = "urn:ietf:params:jmap:vacationresponse";
pub const MDN: &str = "urn:ietf:params:jmap:mdn";
pub const SIEVE: &str = "urn:ietf:params:jmap:sieve";
pub const QUOTA: &str = "urn:ietf:params:jmap:quota";

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Server tidak terjangkau atau sedang bermasalah. Boleh diulang.
    Offline(String),
    /// Token ditolak.
    Unauthorized,
    /// JMAP `cannotCalculateChanges`: cache harus disinkron ulang.
    Resync,
    /// Server menolak permintaan. Mengulang tidak akan membantu.
    Rejected(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Offline(m) => write!(f, "Server tidak terjangkau: {m}"),
            Error::Unauthorized => write!(f, "Sesi login berakhir, masuk lagi."),
            Error::Resync => write!(f, "Data perlu disinkron ulang"),
            Error::Rejected(m) => write!(f, "Ditolak server: {m}"),
        }
    }
}

impl From<Error> for String {
    fn from(e: Error) -> String {
        e.to_string()
    }
}

impl From<String> for Error {
    fn from(s: String) -> Error {
        Error::Rejected(s)
    }
}

fn net(e: reqwest::Error) -> Error {
    Error::Offline(e.without_url().to_string())
}

fn check(r: reqwest::Response) -> Result<reqwest::Response, Error> {
    let s = r.status();
    match s.as_u16() {
        200..=299 => Ok(r),
        401 => Err(Error::Unauthorized),
        429 | 500..=599 => Err(Error::Offline(format!("HTTP {s}"))),
        _ => Err(Error::Rejected(format!("HTTP {s}"))),
    }
}

pub struct Session {
    http: reqwest::Client,
    auth: String,
    api_url: Url,
    upload_url: String,
    download_url: String,
    event_url: String,
    server: Url,
    pub account_id: String,
    /// Kapabilitas yang diumumkan server (kunci `capabilities`).
    caps: Vec<String>,
    /// Batas objek per permintaan `set` (`maxObjectsInSet`).
    max_set: usize,
    /// Akun utama per kapabilitas (isi `primaryAccounts`).
    accounts: std::collections::BTreeMap<String, String>,
}

/// Daftar `using` untuk setiap permintaan. Urutannya tetap supaya mudah diuji.
pub fn build_using(caps: &[String]) -> Vec<&'static str> {
    let has = |cap: &str| caps.iter().any(|c| c == cap);
    let mut out = vec![CORE, MAIL, SUBMISSION];
    if has(CONTACTS) {
        out.push(CONTACTS);
    }
    if has(CALENDARS) {
        out.push(CALENDARS);
    }
    if has(VACATION) {
        out.push(VACATION);
    }
    if has(MDN) {
        out.push(MDN);
    }
    if has(SIEVE) {
        out.push(SIEVE);
    }
    if has(QUOTA) {
        out.push(QUOTA);
    }
    out
}

fn client(timeout: Option<Duration>) -> Result<reqwest::Client, Error> {
    let mut b = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none());
    if let Some(t) = timeout {
        b = b.timeout(t);
    }
    b.build().map_err(net)
}

impl Session {
    /// `auth` adalah isi header Authorization.
    pub async fn connect(server: &Url, auth: String) -> Result<Session, Error> {
        let http = client(Some(Duration::from_secs(30)))?;
        let mut url = server.join("/.well-known/jmap").map_err(|e| Error::Rejected(e.to_string()))?;
        let mut found: Option<Value> = None;
        for _ in 0..3 {
            let r = http.get(url.clone()).header("authorization", &auth).send().await.map_err(net)?;
            if r.status().is_redirection() {
                let loc = r.headers().get("location").and_then(|v| v.to_str().ok()).ok_or_else(|| Error::Rejected("Redirect tanpa tujuan".into()))?;
                let next = url.join(loc).map_err(|e| Error::Rejected(e.to_string()))?;
                if next.origin() != server.origin() {
                    return Err(Error::Rejected("Server mengalihkan ke alamat lain".into()));
                }
                url = next;
                continue;
            }
            found = Some(check(r)?.json().await.map_err(net)?);
            break;
        }
        let s = found.ok_or_else(|| Error::Rejected("Terlalu banyak redirect".into()))?;
        let text = |k: &str| s[k].as_str().unwrap_or_default().to_string();
        let account_id = s["primaryAccounts"][MAIL].as_str().ok_or_else(|| Error::Rejected("Akun tidak punya email".into()))?.to_string();
        let caps: Vec<String> = s["capabilities"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        let accounts: std::collections::BTreeMap<String, String> = s["primaryAccounts"]
            .as_object()
            .map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|id| (k.clone(), id.to_string()))).collect())
            .unwrap_or_default();
        Ok(Session {
            api_url: resolve_advertised(server, &text("apiUrl"))?,
            upload_url: text("uploadUrl"),
            download_url: text("downloadUrl"),
            event_url: text("eventSourceUrl"),
            server: server.clone(),
            account_id,
            auth,
            http,
            max_set: s["capabilities"][CORE]["maxObjectsInSet"].as_u64().map_or(100, |n| n as usize),
            caps,
            accounts,
        })
    }

    /// Apakah server mengumumkan kapabilitas ini.
    pub fn supports(&self, cap: &str) -> bool {
        self.caps.iter().any(|c| c == cap)
    }

    pub fn max_set(&self) -> usize {
        self.max_set
    }

    /// Akun utama untuk kapabilitas ini, kalau server mengumumkannya.
    pub fn account_for(&self, cap: &str) -> Option<&str> {
        self.accounts.get(cap).map(String::as_str)
    }

    /// Menjalankan beberapa method sekaligus, mengembalikan argumen tiap jawaban berurutan.
    pub async fn request(&self, calls: Value) -> Result<Vec<(String, Value)>, Error> {
        let using = build_using(&self.caps);
        let body = json!({ "using": using, "methodCalls": calls });
        let r = self.http.post(self.api_url.clone()).header("authorization", &self.auth).json(&body).send().await.map_err(net)?;
        let mut res: Value = check(r)?.json().await.map_err(net)?;
        let list = res["methodResponses"].take();
        let mut out = Vec::new();
        for item in list.as_array().cloned().unwrap_or_default() {
            let name = item[0].as_str().unwrap_or_default().to_string();
            if name == "error" {
                return Err(match item[1]["type"].as_str() {
                    Some("cannotCalculateChanges") => Error::Resync,
                    Some("serverUnavailable") | Some("serverFail") => Error::Offline("server sibuk".into()),
                    t => Error::Rejected(format!("{} {}", t.unwrap_or("error"), item[1]["description"].as_str().unwrap_or(""))),
                });
            }
            out.push((name, item[1].clone()));
        }
        Ok(out)
    }

    pub async fn call(&self, method: &str, mut args: Value) -> Result<Value, Error> {
        if args.get("accountId").is_none() {
            args["accountId"] = json!(self.account_id);
        }
        let mut out = self.request(json!([[method, args, "0"]])).await?;
        if out.is_empty() {
            return Err(Error::Rejected("Jawaban server kosong".into()));
        }
        Ok(out.remove(0).1)
    }

    fn expand(&self, template: &str, vars: &[(&str, &str)]) -> Result<Url, Error> {
        let mut s = template.to_string();
        for (k, v) in vars {
            let enc: String = url::form_urlencoded::byte_serialize(v.as_bytes()).collect::<String>().replace('+', "%20");
            s = s.replace(&format!("{{{k}}}"), &enc);
        }
        Ok(resolve_advertised(&self.server, &s)?)
    }

    pub async fn download(&self, blob_id: &str, name: &str, mime: &str) -> Result<Vec<u8>, Error> {
        let url = self.expand(&self.download_url, &[("accountId", &self.account_id), ("blobId", blob_id), ("name", name), ("type", mime)])?;
        let r = self.http.get(url).header("authorization", &self.auth).timeout(Duration::from_secs(300)).send().await.map_err(net)?;
        Ok(check(r)?.bytes().await.map_err(net)?.to_vec())
    }

    pub async fn upload(&self, data: Vec<u8>, mime: &str) -> Result<String, Error> {
        let url = self.expand(&self.upload_url, &[("accountId", &self.account_id)])?;
        let r = self.http.post(url).header("authorization", &self.auth).header("content-type", mime)
            .timeout(Duration::from_secs(300)).body(data).send().await.map_err(net)?;
        let v: Value = check(r)?.json().await.map_err(net)?;
        v["blobId"].as_str().map(str::to_string).ok_or_else(|| Error::Rejected("Upload gagal".into()))
    }

    /// Koneksi EventSource. Dibaca per potongan oleh pemanggil.
    pub async fn events(&self) -> Result<reqwest::Response, Error> {
        let mut types = String::from("Email,Mailbox");
        if self.supports(CONTACTS) {
            types.push_str(",ContactCard");
        }
        if self.supports(CALENDARS) {
            types.push_str(",CalendarEvent");
        }
        let url = self.expand(&self.event_url, &[("types", &types), ("closeafter", "no"), ("ping", "30")])?;
        if !is_loopback(&self.server) && url.scheme() != "https" {
            return Err(Error::Rejected("Push tanpa HTTPS".into()));
        }
        let r = client(None)?.get(url).header("authorization", &self.auth).header("accept", "text/event-stream").send();
        // Ada server yang baru menjawab bersama ping pertama. Lebih lama dari itu dianggap tidak jalan.
        let r = tokio::time::timeout(Duration::from_secs(45), r).await.map_err(|_| Error::Offline("Push tidak dijawab".into()))?.map_err(net)?;
        check(r)
    }

}

/// Id acara atau kontak menurut uid. Server yang tidak bisa mencari uid dianggap belum punya.
pub async fn id_by_uid(s: &Session, kind: &str, account: &str, uid: &str) -> Result<Option<String>, Error> {
    let id = match s.call(&format!("{kind}/query"), json!({ "accountId": account, "filter": { "uid": uid } })).await {
        Ok(r) => r["ids"][0].as_str().map(str::to_string),
        Err(Error::Rejected(_)) => None,
        Err(e) => return Err(e),
    };
    let Some(id) = id else { return Ok(None) };
    // Server yang mengabaikan saringannya bisa menjawab dengan item lain.
    let r = s.call(&format!("{kind}/get"), json!({ "accountId": account, "ids": [id], "properties": ["id", "uid"] })).await?;
    Ok((r["list"][0]["uid"] == uid).then_some(id))
}

/// Id yang diberikan server untuk objek yang baru dibuat. Jawaban `set` berbentuk
/// `created: {"<kunci dari klien>": {"id": "<id server>", ...}}`: kunci bukan id.
pub fn created_id(response: &Value, key: &str) -> Option<String> {
    response["created"][key]["id"].as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::{build_using, created_id, CALENDARS, CONTACTS, CORE, MAIL, MDN, SUBMISSION, VACATION};
    use serde_json::json;

    fn caps(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn server_lengkap_memakai_semua_kapabilitas() {
        let using = build_using(&caps(&[CORE, MAIL, SUBMISSION, CONTACTS, CALENDARS, VACATION]));
        assert_eq!(using, vec![CORE, MAIL, SUBMISSION, CONTACTS, CALENDARS, VACATION]);
    }

    #[test]
    fn sieve_dan_kuota_hanya_kalau_didukung() {
        use super::{MDN, QUOTA, SIEVE};
        let tanpa = build_using(&caps(&[CORE, MAIL, SUBMISSION, MDN]));
        assert!(!tanpa.contains(&SIEVE));
        assert!(!tanpa.contains(&QUOTA));

        let dengan = build_using(&caps(&[CORE, MAIL, SUBMISSION, MDN, SIEVE, QUOTA]));
        assert_eq!(dengan, vec![CORE, MAIL, SUBMISSION, MDN, SIEVE, QUOTA]);
    }

    #[test]
    fn server_email_saja_tetap_seperti_sebelumnya() {
        let using = build_using(&caps(&[CORE, MAIL, SUBMISSION]));
        assert_eq!(using, vec![CORE, MAIL, SUBMISSION]);
    }

    #[test]
    fn urutan_tidak_berubah_walau_kapabilitas_diberi_acak() {
        let a = build_using(&caps(&[VACATION, CONTACTS, MAIL, CORE, SUBMISSION]));
        let b = build_using(&caps(&[CONTACTS, VACATION, SUBMISSION, CORE, MAIL]));
        assert_eq!(a, b);
        assert_eq!(a, vec![CORE, MAIL, SUBMISSION, CONTACTS, VACATION]);
    }

    #[test]
    fn id_objek_baru_diambil_dari_isi_bukan_dari_kunci() {
        let r = json!({ "accountId": "c", "created": { "c": { "id": "b", "uid": "urn:uuid:1" } } });
        assert_eq!(created_id(&r, "c").as_deref(), Some("b"));
        assert_eq!(created_id(&r, "x"), None);
        let ditolak = json!({ "notCreated": { "c": { "type": "invalidProperties" } } });
        assert_eq!(created_id(&ditolak, "c"), None);
    }

    #[test]
    fn mdn_dipakai_hanya_kalau_server_mendukung() {
        let dengan = build_using(&caps(&[CORE, MAIL, SUBMISSION, MDN]));
        assert_eq!(dengan, vec![CORE, MAIL, SUBMISSION, MDN]);
        let tanpa = build_using(&caps(&[CORE, MAIL, SUBMISSION]));
        assert!(!tanpa.contains(&MDN));
    }
}
