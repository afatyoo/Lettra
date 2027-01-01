//! Exchange Web Services (EWS): klien SOAP kecil di atas reqwest, Autodiscover, dan tes login.
//! Target: Exchange on-premise (2010 SP2 sampai Subscription Edition) dan server yang kompatibel
//! seperti Stalwart. Login Basic (username dan password).
use crate::mime::Wrap;
use crate::jmap::Error;
use crate::mailconf::{MailConf, Protocol, Security, ServerConf};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::Serialize;
use std::collections::HashSet;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 30 });
/// Skema yang didukung luas, termasuk Stalwart (Exchange 2010 SP2 sampai 2016).
const VERSION: &str = "Exchange2010_SP2";

/// Klien EWS untuk satu akun.
pub struct Ews {
    http: reqwest::Client,
    url: String,
    username: String,
    password: String,
}

/// Lengkapi alamat: "mail.contoh.test" atau "https://mail.contoh.test" menjadi
/// "https://mail.contoh.test/EWS/Exchange.asmx". Alamat yang sudah punya path dibiarkan.
pub fn normalize_url(input: &str) -> String {
    let t = input.trim().trim_end_matches('/');
    if t.is_empty() {
        return String::new();
    }
    let with_scheme = if t.contains("://") { t.to_string() } else { format!("https://{t}") };
    match url::Url::parse(&with_scheme) {
        Ok(u) if u.path().is_empty() || u.path() == "/" => format!("{}/EWS/Exchange.asmx", with_scheme.trim_end_matches('/')),
        _ => with_scheme,
    }
}

/// Escape teks untuk isi XML.
pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

pub fn envelope(body: &str) -> String {
    format!(
        concat!(
            r#"<?xml version="1.0" encoding="utf-8"?>"#,
            r#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/" "#,
            r#"xmlns:t="http://schemas.microsoft.com/exchange/services/2006/types" "#,
            r#"xmlns:m="http://schemas.microsoft.com/exchange/services/2006/messages">"#,
            r#"<soap:Header><t:RequestServerVersion Version="{}"/></soap:Header>"#,
            r#"<soap:Body>{}</soap:Body></soap:Envelope>"#
        ),
        VERSION, body
    )
}

fn http_client(pin: Option<&str>) -> Result<reqwest::Client, String> {
    let tls = crate::mailconf::client_config(pin)?;
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .connect_timeout(TIMEOUT)
        // Alamat EWS sudah final; jangan ikuti pengalihan (bisa membawa password ke host lain).
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())
}

fn send_error(e: reqwest::Error) -> String {
    let text = format!("{e:?}");
    if text.to_ascii_lowercase().contains("certificate") || text.contains("UnknownIssuer") {
        crate::mailconf::CERT_ERROR.to_string()
    } else if e.is_timeout() {
        "Server tidak menjawab (waktu habis)".to_string()
    } else if e.is_connect() {
        "Tidak bisa terhubung ke server Exchange".to_string()
    } else {
        format!("Tidak bisa terhubung: {e}")
    }
}

impl Ews {
    pub fn new(conf: &MailConf, password: &str) -> Result<Self, String> {
        let url = normalize_url(conf.ews_url.as_deref().ok_or("Alamat EWS belum diisi")?);
        Ok(Ews { http: http_client(conf.incoming.pinned_cert.as_deref())?, url, username: conf.incoming.username.trim().to_string(), password: password.to_string() })
    }

    /// Kirim satu permintaan SOAP. Mengembalikan isi XML jawaban.
    pub async fn call(&self, body: &str) -> Result<String, Error> {
        // Lampiran besar di jaringan lambat butuh waktu: batasnya untuk server yang diam, bukan untuk seluruh pengiriman.
        let silent = |_| Error::Offline("Server tidak menjawab (waktu habis)".into());
        let limit = TIMEOUT + Duration::from_secs(body.len() as u64 / 20_000);
        let request = self
            .http
            .post(&self.url)
            .basic_auth(&self.username, Some(&self.password))
            .header("Content-Type", "text/xml; charset=utf-8")
            .body(envelope(body))
            .send();
        let mut r = tokio::time::timeout(limit, request).await.map_err(silent)?.map_err(|e| Error::Offline(send_error(e)))?;
        let status = r.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(Error::Unauthorized);
        }
        if status == reqwest::StatusCode::FORBIDDEN {
            // 403 tanpa tantangan login: server (atau proxy) menolak alamat ini, bukan password.
            return Err(Error::Rejected("Server menolak akses ke alamat ini (403). Mungkin bukan alamat EWS.".into()));
        }
        if status.is_redirection() {
            return Err(Error::Rejected("Alamat EWS dialihkan server. Periksa alamatnya.".into()));
        }
        let mut data = Vec::new();
        while let Some(part) = tokio::time::timeout(TIMEOUT, r.chunk()).await.map_err(silent)?.map_err(|e| Error::Offline(e.without_url().to_string()))? {
            data.extend_from_slice(&part);
        }
        let text = String::from_utf8_lossy(&data).into_owned();
        if let Some(fault) = first_text(&text, "faultstring") {
            return Err(Error::Rejected(format!("Exchange menolak: {fault}")));
        }
        if !status.is_success() {
            return Err(Error::Offline(format!("Server menjawab HTTP {status}")));
        }
        Ok(text)
    }
}

/// Teks elemen pertama dengan nama lokal ini (tanpa awalan namespace).
pub fn first_text(xml: &str, local: &str) -> Option<String> {
    all_text(xml, local).into_iter().next()
}

/// Semua teks elemen dengan nama lokal ini.
pub fn all_text(xml: &str, local: &str) -> Vec<String> {
    let mut r = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut inside = 0usize;
    let mut buf = String::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == local => {
                inside += 1;
                buf.clear();
            }
            Ok(Event::Text(t)) if inside > 0 => buf.push_str(&t.xml_content(quick_xml::XmlVersion::Implicit1_0)),
            Ok(Event::GeneralRef(g)) if inside > 0 => {
                if let Ok(Some(c)) = g.resolve_char_ref() {
                    buf.push(c);
                    continue;
                }
                let name: &str = g.as_ref();
                buf.push_str(match name {
                    "amp" => "&",
                    "lt" => "<",
                    "gt" => ">",
                    "quot" => "\"",
                    "apos" => "'",
                    _ => "",
                });
            }
            Ok(Event::End(e)) if inside > 0 && e.local_name().as_ref() == local => {
                inside -= 1;
                if inside == 0 {
                    out.push(buf.trim().to_string());
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

/// Nilai atribut `ResponseClass` pertama dan pesan errornya bila bukan Success.
pub fn response_error(xml: &str) -> Option<String> {
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                if let Some(a) = e.attributes().flatten().find(|a| a.key.local_name().as_ref() == "ResponseClass") {
                    let class = a.value.to_string();
                    if class == "Success" {
                        return None;
                    }
                    return Some(first_text(xml, "MessageText").or_else(|| first_text(xml, "ResponseCode")).unwrap_or(class));
                }
            }
            Ok(Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

/// Tes login: ambil folder akar. Error dalam kalimat untuk pengguna.
pub async fn test(conf: &MailConf, password: &str) -> Result<(), String> {
    let ews = Ews::new(conf, password)?;
    let body = r#"<m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape></m:FolderShape><m:FolderIds><t:DistinguishedFolderId Id="msgfolderroot"/></m:FolderIds></m:GetFolder>"#;
    match ews.call(body).await {
        Ok(xml) => match response_error(&xml) {
            None if xml.contains("ResponseClass") => Ok(()),
            None => Err("Jawaban server bukan EWS. Periksa alamatnya.".into()),
            Some(m) => Err(format!("Exchange menolak: {m}")),
        },
        Err(Error::Unauthorized) => Err("Login Exchange ditolak. Periksa nama pengguna dan password.".into()),
        Err(Error::Offline(m)) | Err(Error::Rejected(m)) => Err(m),
        Err(e) => Err(e.to_string()),
    }
}

// ---------- Autodiscover ----------

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct EwsFound {
    pub conf: MailConf,
    /// "autodiscover" bila dari server, "guess" bila tebakan yang lolos tes.
    pub source: String,
}

fn autodiscover_body(email: &str) -> String {
    format!(
        concat!(
            r#"<?xml version="1.0" encoding="utf-8"?>"#,
            r#"<Autodiscover xmlns="http://schemas.microsoft.com/exchange/autodiscover/outlook/requestschema/2006">"#,
            r#"<Request><EMailAddress>{}</EMailAddress>"#,
            r#"<AcceptableResponseSchema>http://schemas.microsoft.com/exchange/autodiscover/outlook/responseschema/2006a</AcceptableResponseSchema>"#,
            r#"</Request></Autodiscover>"#
        ),
        esc(email)
    )
}

/// Alamat EWS dari jawaban Autodiscover POX: `EwsUrl` (EXCH dulu, lalu EXPR).
pub fn parse_autodiscover(xml: &str) -> Option<String> {
    all_text(xml, "EwsUrl").into_iter().find(|u| u.starts_with("https://"))
}

/// Host yang dicoba, hanya di bawah domain email itu sendiri agar password tidak terkirim
/// ke pihak lain.
pub fn candidates(domain: &str, srv: &[String]) -> Vec<String> {
    let mut out = vec![format!("https://autodiscover.{domain}/autodiscover/autodiscover.xml"), format!("https://{domain}/autodiscover/autodiscover.xml")];
    for t in srv {
        let t = t.trim_end_matches('.').to_ascii_lowercase();
        if t == domain || t.ends_with(&format!(".{domain}")) {
            out.push(format!("https://{t}/autodiscover/autodiscover.xml"));
        }
    }
    out.dedup();
    out
}

fn conf_for(url: &str, username: &str) -> Option<MailConf> {
    let host = url::Url::parse(url).ok()?.host_str()?.to_string();
    let server = ServerConf { host, port: 443, security: Security::Tls, username: username.to_string(), pinned_cert: None };
    Some(MailConf { protocol: Protocol::Ews, incoming: server.clone(), smtp: server, pop_delete: false, ews_url: Some(url.to_string()) })
}

/// Cari alamat EWS: Autodiscover (butuh password), lalu tebakan umum yang diuji dengan login.
pub async fn discover(email: &str, password: &str) -> Result<EwsFound, String> {
    let email = email.trim().to_ascii_lowercase();
    let domain = crate::discovery::email_domain(&email)?.to_string();
    let srv: Vec<String> = crate::discovery::srv_lookup(&format!("_autodiscover._tcp.{domain}")).await.into_iter().map(|s| s.target).collect();
    let http = http_client(None)?;
    let mut last_err = None;
    for url in candidates(&domain, &srv) {
        let r = http.post(&url).basic_auth(&email, Some(password)).header("Content-Type", "text/xml; charset=utf-8").timeout(TIMEOUT).body(autodiscover_body(&email)).send().await;
        match r {
            Ok(r) if r.status().is_success() => {
                let text = r.text().await.unwrap_or_default();
                if let Some(ews) = parse_autodiscover(&text) {
                    if let Some(conf) = conf_for(&ews, &email) {
                        // Alamat dari Autodiscover bisa saja tidak bisa dipakai (diblokir proxy): uji dulu.
                        if test(&conf, password).await.is_ok() {
                            return Ok(EwsFound { conf, source: "autodiscover".into() });
                        }
                    }
                }
            }
            Ok(r) if r.status() == reqwest::StatusCode::UNAUTHORIZED => last_err = Some("Login Exchange ditolak. Periksa nama pengguna dan password.".to_string()),
            Ok(_) => {}
            Err(e) => {
                let m = send_error(e);
                if m == crate::mailconf::CERT_ERROR {
                    last_err = Some(m);
                }
            }
        }
    }
    for guess in [format!("https://autodiscover.{domain}/EWS/Exchange.asmx"), format!("https://mail.{domain}/EWS/Exchange.asmx")] {
        if let Some(conf) = conf_for(&guess, &email) {
            if test(&conf, password).await.is_ok() {
                return Ok(EwsFound { conf, source: "guess".into() });
            }
        }
    }
    // Tidak ketemu: kembalikan tebakan pertama agar bisa diperbaiki manual.
    match (last_err, conf_for(&format!("https://mail.{domain}/EWS/Exchange.asmx"), &email)) {
        (Some(e), _) if e != crate::mailconf::CERT_ERROR => Err(e),
        (_, Some(conf)) => Ok(EwsFound { conf, source: "none".into() }),
        _ => Err("Alamat Exchange tidak ditemukan".into()),
    }
}

// ---------- pohon XML ----------

/// Simpul XML sederhana: nama lokal (tanpa awalan), atribut, teks, anak.
#[derive(Debug, Default, Clone)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub text: String,
    pub children: Vec<Node>,
}

impl Node {
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    /// Teks anak langsung, kosong bila tidak ada.
    pub fn text_of(&self, name: &str) -> String {
        self.child(name).map(|c| c.text.trim().to_string()).unwrap_or_default()
    }
    /// Cari turunan pertama (dalam) dengan nama ini.
    pub fn find(&self, name: &str) -> Option<&Node> {
        for c in &self.children {
            if c.name == name {
                return Some(c);
            }
            if let Some(f) = c.find(name) {
                return Some(f);
            }
        }
        None
    }
    /// Semua turunan dengan nama ini, berurutan.
    pub fn find_all<'a>(&'a self, name: &str, out: &mut Vec<&'a Node>) {
        for c in &self.children {
            if c.name == name {
                out.push(c);
            } else {
                c.find_all(name, out);
            }
        }
    }
}

pub fn parse_tree(xml: &str) -> Node {
    fn start(e: &quick_xml::events::BytesStart<'_>) -> Node {
        let attrs = e
            .attributes()
            .flatten()
            .map(|a| (a.key.local_name().as_ref().to_string(), a.value.to_string()))
            .collect();
        Node { name: e.local_name().as_ref().to_string(), attrs, ..Default::default() }
    }
    let mut r = Reader::from_str(xml);
    let mut stack: Vec<Node> = vec![Node::default()];
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => stack.push(start(&e)),
            Ok(Event::Empty(e)) => {
                let n = start(&e);
                if let Some(top) = stack.last_mut() {
                    top.children.push(n);
                }
            }
            Ok(Event::Text(t)) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.xml_content(quick_xml::XmlVersion::Implicit1_0));
                }
            }
            // Server CalDAV biasa membungkus isi kalender dengan CDATA.
            Ok(Event::CData(t)) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.xml_content(quick_xml::XmlVersion::Implicit1_0));
                }
            }
            Ok(Event::GeneralRef(g)) => {
                if let Some(top) = stack.last_mut() {
                    if let Ok(Some(c)) = g.resolve_char_ref() {
                        top.text.push(c);
                    } else {
                        let name: &str = g.as_ref();
                        top.text.push_str(match name {
                            "amp" => "&",
                            "lt" => "<",
                            "gt" => ">",
                            "quot" => "\"",
                            "apos" => "'",
                            _ => "",
                        });
                    }
                }
            }
            Ok(Event::End(_)) => {
                if stack.len() > 1 {
                    let n = stack.pop().unwrap_or_default();
                    if let Some(top) = stack.last_mut() {
                        top.children.push(n);
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    while stack.len() > 1 {
        let n = stack.pop().unwrap_or_default();
        if let Some(top) = stack.last_mut() {
            top.children.push(n);
        }
    }
    stack.pop().unwrap_or_default()
}

/// Pesan respons pertama yang gagal (ResponseClass bukan Success) di pohon jawaban.
fn tree_error(root: &Node) -> Option<String> {
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if let Some(class) = n.attr("ResponseClass") {
            if class != "Success" {
                let m = n.text_of("MessageText");
                return Some(if m.is_empty() { n.text_of("ResponseCode") } else { m });
            }
        }
        stack.extend(n.children.iter());
    }
    None
}

impl Ews {
    /// Panggil dan urai; respons Error menjadi `Rejected`.
    pub async fn tree(&self, body: &str) -> Result<Node, Error> {
        let xml = self.call(body).await?;
        let root = parse_tree(&xml);
        match tree_error(&root) {
            Some(m) => Err(Error::Rejected(format!("Exchange menolak: {m}"))),
            None => Ok(root),
        }
    }
}

fn db(d: &crate::sync::Db) -> std::sync::MutexGuard<'_, crate::store::Store> {
    d.lock().unwrap_or_else(|p| p.into_inner())
}

// ---------- folder ----------

const ROLES: [(&str, &str); 5] = [("inbox", "inbox"), ("sentitems", "sent"), ("drafts", "drafts"), ("deleteditems", "trash"), ("junkemail", "junk")];

/// Daftar folder email beserta perannya, kedalaman, dan jumlah email.
pub async fn folders(ews: &Ews) -> Result<Vec<crate::store::Mailbox>, Error> {
    use crate::store::Mailbox;
    // Id folder sistem dan akar.
    let ids: String = ROLES.iter().map(|(d, _)| format!(r#"<t:DistinguishedFolderId Id="{d}"/>"#)).collect();
    let body = format!(r#"<m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape></m:FolderShape><m:FolderIds><t:DistinguishedFolderId Id="msgfolderroot"/>{ids}</m:FolderIds></m:GetFolder>"#);
    // Satu pesan respons per folder, berurutan; folder yang tidak ada menjawab Error.
    let xml = ews.call(&body).await?;
    let tree = parse_tree(&xml);
    let mut msgs = Vec::new();
    tree.find_all("GetFolderResponseMessage", &mut msgs);
    let ids: Vec<Option<String>> = msgs.iter().map(|m| m.find("FolderId").and_then(|f| f.attr("Id")).map(str::to_string)).collect();
    let root_id = ids.first().cloned().flatten().ok_or_else(|| Error::Rejected("Folder akar Exchange tidak ditemukan".into()))?;
    let role_ids: Vec<(String, &str)> = ids.iter().skip(1).zip(ROLES.iter().map(|(_, r)| *r)).filter_map(|(id, r)| id.clone().map(|i| (i, r))).collect();

    let body = r#"<m:FindFolder Traversal="Deep"><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties><t:FieldURI FieldURI="folder:DisplayName"/><t:FieldURI FieldURI="folder:FolderClass"/><t:FieldURI FieldURI="folder:ParentFolderId"/><t:FieldURI FieldURI="folder:TotalCount"/><t:FieldURI FieldURI="folder:UnreadCount"/></t:AdditionalProperties></m:FolderShape><m:ParentFolderIds><t:DistinguishedFolderId Id="msgfolderroot"/></m:ParentFolderIds></m:FindFolder>"#;
    let root = ews.tree(body).await?;
    let mut nodes = Vec::new();
    root.find_all("Folder", &mut nodes);
    struct F {
        id: String,
        parent: String,
        name: String,
        total: u64,
        unread: u64,
    }
    let list: Vec<F> = nodes
        .iter()
        .filter(|n| {
            let class = n.text_of("FolderClass");
            class.is_empty() || class.starts_with("IPF.Note")
        })
        .filter_map(|n| {
            Some(F {
                id: n.child("FolderId")?.attr("Id")?.to_string(),
                parent: n.child("ParentFolderId").and_then(|p| p.attr("Id")).unwrap_or_default().to_string(),
                name: n.text_of("DisplayName"),
                total: n.text_of("TotalCount").parse().unwrap_or(0),
                unread: n.text_of("UnreadCount").parse().unwrap_or(0),
            })
        })
        .collect();
    let by_id: std::collections::HashMap<&str, &F> = list.iter().map(|f| (f.id.as_str(), f)).collect();
    let mut out = Vec::new();
    for f in &list {
        // Jalur dari akar untuk urutan dan kedalaman.
        let mut parts = vec![f.name.clone()];
        let mut cur = f.parent.as_str();
        let mut guard = 0;
        while cur != root_id && guard < 20 {
            match by_id.get(cur) {
                Some(p) => {
                    parts.push(p.name.clone());
                    cur = p.parent.as_str();
                }
                None => break,
            }
            guard += 1;
        }
        parts.reverse();
        let role = role_ids.iter().find(|(id, _)| *id == f.id).map(|(_, r)| r.to_string());
        let sort = match role.as_deref() {
            Some("inbox") => 0,
            Some(_) => 1,
            None => 10,
        };
        out.push(Mailbox { id: f.id.clone(), name: f.name.clone(), role, unread: f.unread, total: f.total, sort, depth: (parts.len() - 1) as u32, path: parts.join("/") });
    }
    Ok(out)
}

// ---------- email ----------

pub(crate) const ITEM_PROPS: &str = concat!(
    r#"<t:FieldURI FieldURI="item:Subject"/><t:FieldURI FieldURI="item:DateTimeReceived"/>"#,
    r#"<t:FieldURI FieldURI="item:Size"/><t:FieldURI FieldURI="item:HasAttachments"/>"#,
    r#"<t:FieldURI FieldURI="item:ConversationId"/><t:FieldURI FieldURI="message:From"/>"#,
    r#"<t:FieldURI FieldURI="message:ToRecipients"/><t:FieldURI FieldURI="message:CcRecipients"/>"#,
    r#"<t:FieldURI FieldURI="message:ReplyTo"/><t:FieldURI FieldURI="message:IsRead"/>"#,
    r#"<t:FieldURI FieldURI="message:InternetMessageId"/><t:FieldURI FieldURI="item:ItemClass"/>"#,
    r#"<t:ExtendedFieldURI PropertyTag="0x1090" PropertyType="Integer"/>"#,
    r#"<t:ExtendedFieldURI DistinguishedPropertySetId="InternetHeaders" PropertyName="Content-Type" PropertyType="String"/>"#
);

fn mailboxes_of(n: Option<&Node>) -> Vec<(String, String)> {
    let Some(n) = n else { return Vec::new() };
    let mut out = Vec::new();
    let mut boxes = Vec::new();
    n.find_all("Mailbox", &mut boxes);
    for b in boxes {
        out.push((b.text_of("Name"), b.text_of("EmailAddress")));
    }
    out
}

fn join(list: &[(String, String)]) -> String {
    list.iter()
        // Koma dan titik koma di nama ("Doe, John") dibuang supaya daftar alamat tetap bisa dipisah.
        .map(|(n, e)| if n.is_empty() || n == e { e.clone() } else { format!("{} <{e}>", n.replace([',', ';', '<', '>'], " ")) })
        .collect::<Vec<_>>()
        .join(", ")
}

fn content_type(n: &Node) -> String {
    n.all("ExtendedProperty").find(|e| e.find("ExtendedFieldURI").and_then(|f| f.attr("PropertyName")).is_some_and(|p| p.eq_ignore_ascii_case("Content-Type"))).map(|e| e.text_of("Value")).unwrap_or_default()
}

/// Perlindungan email dari header aslinya, atau dari kelas itemnya (S/MIME) bila headernya tidak disimpan Exchange.
fn wrap_of_item(n: &Node) -> Wrap {
    match (crate::mime::wrap_of(&content_type(n)), n.text_of("ItemClass").to_ascii_lowercase().as_str()) {
        (Wrap::None, "ipm.note.smime.multipartsigned") => Wrap::Signed,
        (Wrap::None, "ipm.note.smime") => Wrap::Encrypted,
        (w, _) => w,
    }
}

/// Email yang tampak berlampiran padahal bisa jadi hanya tanda tangan atau isi terenkripsi: lihat daftar lampirannya.
/// Kegagalan di sini tidak menggagalkan sinkron; paling jauh ikon lampirannya berlebih.
async fn check_seals(ews: &Ews, unsure: &[String], list: &mut [crate::store::Email]) {
    for ids in unsure.chunks(50) {
        let Ok(items) = get_items(ews, ids, r#"<t:FieldURI FieldURI="item:Attachments"/>"#).await else { return };
        for (id, item) in ids.iter().zip(items) {
            let Some(files) = item.find("Attachments") else { continue };
            let wrap = seals_of(files);
            // Seluruh emailnya ada di dalam satu lampiran: hanya isinya yang tahu ada lampiran atau tidak.
            let inside = match packed_size(files) {
                Some(size) if size > PACKED_MAX => true,
                Some(_) => raw(ews, id).await.map_or(true, |mime| crate::mime::raw_has_attachment(&mime)),
                None => false,
            };
            if let Some(m) = list.iter_mut().find(|m| &m.id == id).filter(|_| wrap != Wrap::None) {
                m.has_attachment = inside;
                m.encrypted = wrap == Wrap::Encrypted;
            }
        }
    }
}

/// Di atas ini email bertanda tangan dianggap berlampiran tanpa mengunduhnya, supaya sinkron tidak berat.
const PACKED_MAX: u64 = 256 * 1024;

/// Exchange (juga Stalwart sejak 1.3) menyajikan email bertanda tangan S/MIME sebagai satu lampiran
/// `multipart/signed` berisi seluruh email. Hasilnya ukuran lampiran itu.
fn packed_size(attachments: &Node) -> Option<u64> {
    match attachments.children.as_slice() {
        [f] if f.text_of("ContentType").to_ascii_lowercase().starts_with("multipart/signed") => Some(f.text_of("Size").parse().unwrap_or(0)),
        _ => None,
    }
}

/// `None`: ada lampiran sungguhan. Selain itu, semua lampirannya milik tanda tangan atau enkripsi.
fn seals_of(attachments: &Node) -> Wrap {
    let files: Vec<(String, String)> = attachments.children.iter().map(|f| (f.text_of("ContentType").to_ascii_lowercase(), f.text_of("Name").to_ascii_lowercase())).collect();
    if files.iter().any(|(mime, _)| mime == "application/pgp-encrypted") {
        return Wrap::Encrypted;
    }
    match files.as_slice() {
        [(mime, _)] if ["application/pkcs7-mime", "application/x-pkcs7-mime"].contains(&mime.split(';').next().unwrap_or_default()) => {
            if mime.contains("signed-data") { Wrap::SignedInside } else { Wrap::Encrypted }
        }
        [] => Wrap::None,
        _ if files.iter().all(|(mime, name)| crate::mime::is_seal_part(mime) || name.ends_with(".p7s") || name == "smime.p7m" || name == "signature.asc") => Wrap::Signed,
        _ => Wrap::None,
    }
}

/// Id email berlampiran yang perlu diperiksa: bertanda tangan, atau servernya tidak memberi header Content-Type.
fn unsure_ids<'a>(items: impl Iterator<Item = &'a Node>) -> Vec<String> {
    items
        .filter(|i| i.text_of("HasAttachments") == "true" && (wrap_of_item(i) == Wrap::Signed || content_type(i).is_empty() && wrap_of_item(i) == Wrap::None))
        .filter_map(|i| i.child("ItemId")?.attr("Id").map(str::to_string))
        .collect()
}

/// Email dari elemen `Message` EWS.
pub fn email_of(n: &Node, folder: &str) -> Option<crate::store::Email> {
    let id = n.child("ItemId")?.attr("Id")?.to_string();
    let read = n.text_of("IsRead") == "true";
    // PidTagFlagStatus: 2 = ditandai.
    let flagged = n.all("ExtendedProperty").any(|e| e.text_of("Value") == "2");
    let wrap = wrap_of_item(n);
    let mut keywords = Vec::new();
    if read {
        keywords.push("$seen".to_string());
    }
    if flagged {
        keywords.push("$flagged".to_string());
    }
    let from = mailboxes_of(n.child("From"));
    let (from_name, from_email) = from.first().cloned().unwrap_or_default();
    let conv = n.child("ConversationId").and_then(|c| c.attr("Id")).map(str::to_string);
    let mid = n.text_of("InternetMessageId");
    let thread = match (conv, mid.is_empty()) {
        (Some(c), _) => format!("tc:{c}"),
        (None, false) => format!("t:{}", mid.trim_matches(['<', '>'])),
        _ => format!("t:{id}"),
    };
    let received = chrono::DateTime::parse_from_rfc3339(&n.text_of("DateTimeReceived"))
        .map(|d| d.with_timezone(&chrono::Utc).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into());
    Some(crate::store::Email {
        id,
        thread_id: thread,
        from_name: if from_name.is_empty() { from_email.clone() } else { from_name },
        from_email,
        to: join(&mailboxes_of(n.child("ToRecipients"))),
        cc: join(&mailboxes_of(n.child("CcRecipients"))),
        reply_to: join(&mailboxes_of(n.child("ReplyTo"))),
        subject: n.text_of("Subject"),
        preview: String::new(),
        received_at: received,
        unread: !read,
        flagged,
        has_attachment: n.text_of("HasAttachments") == "true" && !matches!(wrap, Wrap::Encrypted | Wrap::SignedInside),
        encrypted: wrap == Wrap::Encrypted,
        size: n.text_of("Size").parse().unwrap_or(0),
        mailbox_ids: vec![folder.to_string()],
        keywords,
    })
}

/// Halaman perubahan per folder; sisanya menyusul di putaran berikutnya.
const PAGES: usize = 3;
const PAGE_SIZE: usize = 200;

/// Sinkron satu folder dengan SyncFolderItems. Mengembalikan email baru dan apakah masih ada sisa.
pub async fn sync_folder(ews: &Ews, store: &crate::sync::Db, folder: &str) -> Result<(Vec<crate::store::Email>, bool), Error> {
    let key = format!("ews.sync.{folder}");
    let mut state = db(store).meta(&key)?;
    let more_key = format!("ews.more.{folder}");
    // Unduhan awal bisa butuh beberapa putaran; isinya email lama, bukan email masuk.
    let mut first = state.is_none() || db(store).meta(&more_key)?.is_some();
    let mut found = found_ids(&db(store), folder)?;
    let mut fresh = Vec::new();
    let mut more = false;
    for _ in 0..PAGES {
        let body = |state: Option<&str>| format!(
            r#"<m:SyncFolderItems><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>{ITEM_PROPS}</t:AdditionalProperties></m:ItemShape><m:SyncFolderId><t:FolderId Id="{}"/></m:SyncFolderId>{}<m:MaxChangesReturned>{PAGE_SIZE}</m:MaxChangesReturned></m:SyncFolderItems>"#,
            esc(folder),
            state.map(|s| format!("<m:SyncState>{}</m:SyncState>", esc(s))).unwrap_or_default()
        );
        let root = match ews.tree(&body(state.as_deref())).await {
            // Server tidak lagi menerima catatan sinkronnya (misalnya kotak surat dipindah): mulai dari awal.
            Err(Error::Rejected(_)) if state.is_some() => {
                let root = ews.tree(&body(None)).await?;
                first = true;
                found = restart(&db(store), folder)?;
                root
            }
            other => other?,
        };
        let changes = root.find("Changes");
        let mut upserts = Vec::new();
        let mut deletes = Vec::new();
        let mut reads = Vec::new();
        if let Some(c) = changes {
            for ch in &c.children {
                match ch.name.as_str() {
                    "Create" | "Update" => {
                        upserts.extend(ch.children.iter().find_map(|i| email_of(i, folder)));
                    }
                    "Delete" => {
                        if let Some(id) = ch.child("ItemId").and_then(|i| i.attr("Id")) {
                            deletes.push(id.to_string());
                        }
                    }
                    "ReadFlagChange" => {
                        if let Some(id) = ch.child("ItemId").and_then(|i| i.attr("Id")) {
                            reads.push((id.to_string(), ch.text_of("IsRead") == "true"));
                        }
                    }
                    _ => {}
                }
            }
        }
        let unsure = unsure_ids(changes.iter().flat_map(|c| &c.children).flat_map(|ch| &ch.children));
        check_seals(ews, &unsure, &mut upserts).await;
        {
            let mut st = db(store);
            // Status sinkron maju terus, jadi perubahan dari perangkat lain tidak boleh dilewati walau emailnya
            // punya aksi yang belum terkirim: aksinya dipasang lagi di atasnya.
            // Yang sudah dihapus di sini tidak diberitahukan lagi sebagai email baru.
            let gone: HashSet<String> = st.ops()?.iter().filter(|o| o.kind == "destroy").filter_map(|o| o.payload["id"].as_str().map(str::to_string)).collect();
            upserts.retain(|m| !gone.contains(&m.id));
            for m in upserts.iter_mut() {
                let old = st.email(&m.id)?;
                if m.unread && (old.is_none() || found.contains(&m.id)) {
                    fresh.push(m.clone());
                }
                // Label Lettra tidak dikenal Exchange.
                m.keywords.extend(old.into_iter().flat_map(|o| o.keywords).filter(|k| k.starts_with("$label-") || k == crate::receipt::SENT));
            }
            let mut changed = upserts;
            for (id, read) in reads {
                if let Some(mut m) = st.email(&id)? {
                    m.unread = !read;
                    m.keywords.retain(|k| k != "$seen");
                    if read {
                        m.keywords.push("$seen".into());
                    }
                    changed.push(m);
                }
            }
            crate::ops::from_server(&mut st, &changed)?;
            st.delete_emails(&deletes)?;
        }
        let new_state = root.find("SyncState").map(|n| n.text.trim().to_string()).filter(|s| !s.is_empty());
        if let Some(ns) = &new_state {
            db(store).set_meta(&key, ns)?;
        }
        state = new_state;
        let last = root.find("IncludesLastItemInRange").map(|n| n.text.trim() == "true").unwrap_or(true);
        if last {
            more = false;
            break;
        }
        more = true;
    }
    if more {
        db(store).set_meta(&more_key, "1")?;
    } else {
        db(store).remove_meta(&more_key)?;
    }
    if !more && !found.is_empty() {
        settle_found(ews, store, folder, &found).await?;
    }
    // Sync pertama bukan "email masuk" untuk notifikasi.
    Ok((if first { Vec::new() } else { fresh }, more))
}

/// Folder, lalu email tiap folder. `more` = ada folder yang belum selesai.
pub async fn sync(ews: &Ews, store: &crate::sync::Db) -> Result<(Vec<crate::store::Email>, bool), Error> {
    let mut boxes = folders(ews).await?;
    // Folder Tugas dan Catatan tidak disinkron sebagai email.
    let hide = crate::pim_folder::hidden(&db(store));
    boxes.retain(|b| !hide.contains(&b.id));
    let old = db(store).mailboxes()?;
    let mut fresh = Vec::new();
    let mut more = false;
    // Jumlah yang sama belum tentu isinya sama: satu email masuk selagi satu keluar, atau bintang yang berubah.
    // Kotak Masuk selalu diperiksa, folder lain tiap 10 putaran.
    let full = db(store).meta("ews.round")?.and_then(|r| r.parse::<u64>().ok()).unwrap_or(0) % 10 == 0;
    for b in &boxes {
        // Folder tak berubah (jumlah sama) dilewati, kecuali sync-nya belum tuntas.
        let prev = old.iter().find(|o| o.id == b.id);
        // Email hasil pencarian yang belum dipastikan juga membuat folder tetap diperiksa.
        let unfinished = db(store).meta(&format!("ews.more.{}", b.id))?.is_some() || !found_ids(&db(store), &b.id)?.is_empty();
        if !full && !unfinished && b.role.as_deref() != Some("inbox") && prev.map(|p| p.total == b.total && p.unread == b.unread).unwrap_or(false) && db(store).meta(&format!("ews.sync.{}", b.id))?.is_some() {
            continue;
        }
        match sync_folder(ews, store, &b.id).await {
            Ok((new, m)) => {
                fresh.extend(new);
                more |= m;
            }
            Err(Error::Rejected(_)) => {}
            Err(e) => return Err(e),
        }
    }
    let ids: std::collections::HashSet<&str> = boxes.iter().map(|b| b.id.as_str()).collect();
    let mut st = db(store);
    for o in old.iter().filter(|o| !ids.contains(o.id.as_str())) {
        let gone: Vec<String> = st.emails_in(&o.id, 1_000_000)?.into_iter().map(|m| m.id).collect();
        st.delete_emails(&gone)?;
        st.remove_meta(&found_key(&o.id))?;
    }
    st.replace_mailboxes(&boxes)?;
    Ok((fresh, more))
}

// ---------- pencarian ----------

/// Email yang diambil per folder dan seluruhnya dalam satu pencarian.
const FOUND_PER_FOLDER: usize = 100;
const FOUND_MAX: usize = 300;
/// Folder per FindItem. Exchange membatasi jumlah hasil semua folder dalam satu permintaan (bawaan 1000).
const FIND_FOLDERS: usize = 5;

/// Restriction dan QueryString untuk filter pencarian (folder dipilih terpisah). None: tidak bisa dinyatakan ke server.
/// `plain`: untuk server yang menolak isi email dan properti MAPI di Restriction (Stalwart). Kata bebasnya lewat
/// QueryString; Exchange sendiri tidak menerima keduanya sekaligus.
pub fn search_query(f: &crate::search::SearchFilter, plain: bool) -> Option<(String, String)> {
    let uri = |v: &str| format!(r#"<t:FieldURI FieldURI="{v}"/>"#);
    let tag = |v: &str| format!(r#"<t:ExtendedFieldURI PropertyTag="{v}" PropertyType="String"/>"#);
    let contains = |field: &String, v: &str| format!(r#"<t:Contains ContainmentMode="Substring" ContainmentComparison="IgnoreCase">{field}<t:Constant Value="{}"/></t:Contains>"#, esc(v));
    let any = |fields: &[String], v: &str| format!("<t:Or>{}</t:Or>", fields.iter().map(|x| contains(x, v)).collect::<String>());
    let compare = |op: &str, field: &str, v: &str| format!(r#"<t:{op}>{field}<t:FieldURIOrConstant><t:Constant Value="{v}"/></t:FieldURIOrConstant></t:{op}>"#);
    let clean = |v: &str| v.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_string();
    let field = |v: &Option<String>| v.as_deref().map(clean).filter(|v| !v.is_empty());

    let mut from = vec![uri("message:From")];
    let to = if plain {
        vec![uri("message:ToRecipients"), uri("message:CcRecipients")]
    } else {
        // Nama dan alamat SMTP pengirim: `From` milik pengguna internal bisa berisi alamat Exchange lama.
        from.extend([tag("0x0042"), tag("0x5D02")]);
        // Exchange tidak bisa mencari di daftar penerima. DisplayTo dan DisplayCc berisi nama penerima,
        // atau alamatnya bila tanpa nama.
        vec![tag("0x0E04"), tag("0x0E03")]
    };
    let mut all = Vec::new();
    let mut query = Vec::new();
    let text = clean(&f.text);
    for w in text.split_whitespace().take(10) {
        if !plain {
            let fields: Vec<String> = [uri("item:Subject"), uri("item:Body")].into_iter().chain(from.iter().cloned()).chain(to.iter().cloned()).collect();
            all.push(any(&fields, w));
        } else if w.chars().all(char::is_alphanumeric) {
            // Huruf kecil, supaya AND, OR, dan NOT dibaca sebagai kata biasa.
            query.push(w.to_lowercase());
        } else if w.chars().any(char::is_alphanumeric) {
            query.push(format!("\"{}\"", w.replace('"', " ").trim()));
        }
    }
    if plain && !text.is_empty() && query.is_empty() {
        return None;
    }
    all.extend(field(&f.from).map(|v| any(&from, &v)));
    all.extend(field(&f.to).map(|v| any(&to, &v)));
    all.extend(field(&f.subject).map(|v| contains(&uri("item:Subject"), &v)));
    if f.has_attachment {
        all.push(compare("IsEqualTo", &uri("item:HasAttachments"), "true"));
    }
    if f.unread {
        all.push(compare("IsEqualTo", &uri("message:IsRead"), "false"));
    }
    if f.flagged {
        all.push(compare("IsEqualTo", r#"<t:ExtendedFieldURI PropertyTag="0x1090" PropertyType="Integer"/>"#, "2"));
    }
    for (op, day) in [("IsGreaterThanOrEqualTo", &f.after), ("IsLessThan", &f.before)] {
        if let Some(d) = field(day) {
            let d = chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()?;
            all.push(compare(op, &uri("item:DateTimeReceived"), &crate::search::date_utc(&d.format("%Y-%m-%d").to_string())));
        }
    }
    // Label Lettra hanya ada di komputer ini.
    if field(&f.label).is_some() {
        return None;
    }
    if let Some(kb) = f.min_size_kb.filter(|kb| *kb > 0) {
        all.push(compare("IsGreaterThanOrEqualTo", &uri("item:Size"), &kb.saturating_mul(1024).min(i32::MAX as u64).to_string()));
    }
    let restriction = match all.len() {
        0 if query.is_empty() => return None,
        0 => String::new(),
        1 => format!("<m:Restriction>{}</m:Restriction>", all[0]),
        _ => format!("<m:Restriction><t:And>{}</t:And></m:Restriction>", all.concat()),
    };
    let query = if query.is_empty() { String::new() } else { format!("<m:QueryString>{}</m:QueryString>", esc(&query.join(" "))) };
    Some((restriction, query))
}

fn search_body((restriction, query): &(String, String), folders: &[String]) -> String {
    let parents: String = folders.iter().map(|f| format!(r#"<t:FolderId Id="{}"/>"#, esc(f))).collect();
    format!(
        r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties><t:FieldURI FieldURI="item:DateTimeReceived"/></t:AdditionalProperties></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="{FOUND_PER_FOLDER}" Offset="0" BasePoint="Beginning"/>{restriction}<m:SortOrder><t:FieldOrder Order="Descending"><t:FieldURI FieldURI="item:DateTimeReceived"/></t:FieldOrder></m:SortOrder><m:ParentFolderIds>{parents}</m:ParentFolderIds>{query}</m:FindItem>"#
    )
}

/// Satu hasil FindItem: waktu diterima, folder, id item.
type Hit = (String, String, String);

/// Hasil FindItem tiap folder, berurutan sesuai permintaan. Folder yang ditolak: (kode, pesan).
fn search_hits(root: &Node, folders: &[String]) -> Vec<Result<Vec<Hit>, (String, String)>> {
    let mut msgs = Vec::new();
    root.find_all("FindItemResponseMessage", &mut msgs);
    msgs.iter()
        .zip(folders)
        .map(|(m, folder)| {
            if m.attr("ResponseClass") != Some("Success") {
                return Err((m.text_of("ResponseCode"), m.text_of("MessageText")));
            }
            let items = m.find("Items").map(|i| i.children.as_slice()).unwrap_or_default();
            Ok(items.iter().filter_map(|i| Some((i.text_of("DateTimeReceived"), folder.clone(), i.child("ItemId")?.attr("Id")?.to_string()))).collect())
        })
        .collect()
}

/// GetItem untuk beberapa email. Satu pesan respons per id, berurutan.
async fn get_items(ews: &Ews, ids: &[String], props: &str) -> Result<Vec<Node>, Error> {
    let body = format!(r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>{props}</t:AdditionalProperties></m:ItemShape><m:ItemIds>{}</m:ItemIds></m:GetItem>"#, item_ids(ids));
    let root = parse_tree(&ews.call(&body).await?);
    let mut msgs = Vec::new();
    root.find_all("GetItemResponseMessage", &mut msgs);
    if msgs.len() != ids.len() {
        return Err(Error::Rejected("Jawaban Exchange tidak lengkap".into()));
    }
    Ok(msgs.into_iter().cloned().collect())
}

/// Cari di server, termasuk isi email dan email yang belum ada di cache.
/// `stale` diperiksa di antara permintaan: pencarian yang sudah diganti kata lain berhenti.
pub async fn search(ews: &Ews, store: &crate::sync::Db, f: &crate::search::SearchFilter, stale: impl Fn() -> bool) -> Result<Vec<crate::store::Email>, Error> {
    let Some(mut query) = search_query(f, false) else { return Ok(Vec::new()) };
    let order = crate::find_mail::search_folders(&db(store), f)?;
    let (mut hits, mut searched, mut refused, mut plain) = (Vec::new(), 0, None, false);
    for chunk in order.chunks(FIND_FOLDERS) {
        let answers = loop {
            if stale() {
                return Ok(Vec::new());
            }
            let answers = match ews.call(&search_body(&query, chunk)).await {
                Ok(xml) => search_hits(&parse_tree(&xml), chunk),
                Err(Error::Rejected(m)) => {
                    refused = Some(m);
                    break Vec::new();
                }
                Err(e) => return Err(e),
            };
            let unsupported = answers.iter().any(|a| matches!(a, Err((code, _)) if code == "ErrorUnsupportedPathForQuery"));
            match search_query(f, true) {
                Some(q) if unsupported && !plain => (query, plain) = (q, true),
                _ => break answers,
            }
        };
        for a in answers {
            match a {
                Ok(list) => {
                    searched += 1;
                    hits.extend(list);
                }
                Err((code, m)) => refused = Some(format!("Exchange menolak: {}", if m.is_empty() { code } else { m })),
            }
        }
    }
    if let (0, Some(m)) = (searched, refused) {
        return Err(Error::Rejected(m));
    }
    let (mut found, missing) = {
        let st = db(store);
        // Email yang sudah dihapus di sini tapi antreannya belum terkirim tidak dimunculkan lagi.
        let pending: HashSet<String> = st.ops()?.iter().filter_map(|o| o.payload["id"].as_str().map(str::to_string)).collect();
        hits.sort_by(|a, b| b.0.cmp(&a.0));
        let (mut found, mut missing) = (Vec::new(), Vec::new());
        for (_, folder, id) in hits {
            if found.len() + missing.len() == FOUND_MAX {
                break;
            }
            match st.email(&id)? {
                Some(m) => found.push(m),
                None if pending.contains(&id) => {}
                None => missing.push((folder, id)),
            }
        }
        (found, missing)
    };
    for chunk in missing.chunks(FOUND_PER_FOLDER) {
        if stale() {
            return Ok(Vec::new());
        }
        let ids: Vec<String> = chunk.iter().map(|(_, id)| id.clone()).collect();
        // Email yang baru saja hilang dari server menjawab Error dan dilewati.
        let items = get_items(ews, &ids, ITEM_PROPS).await?;
        let mut list: Vec<_> = items.iter().zip(chunk).filter_map(|(m, (folder, _))| m.child("Items")?.children.iter().find_map(|i| email_of(i, folder))).collect();
        let unsure = unsure_ids(items.iter().filter_map(|m| m.child("Items")).flat_map(|i| &i.children));
        check_seals(ews, &unsure, &mut list).await;
        cache_found(store, &list)?;
        found.extend(list);
    }
    found.sort_by(|a, b| b.received_at.cmp(&a.received_at));
    Ok(found)
}

fn found_key(folder: &str) -> String {
    format!("ews.found.{folder}")
}

/// Id email yang masuk cache lewat pencarian dan belum dipastikan oleh sinkron.
fn found_ids(st: &crate::store::Store, folder: &str) -> Result<HashSet<String>, Error> {
    Ok(st.meta(&found_key(folder))?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
}

/// Lupakan catatan sinkron folder ini. Penghapusan selama itu tidak akan dikabarkan, jadi semua email
/// yang sudah di cache ikut dipastikan setelah sinkron ulangnya tuntas.
fn restart(st: &crate::store::Store, folder: &str) -> Result<HashSet<String>, Error> {
    let ids: HashSet<String> = st.emails_in(folder, 1_000_000)?.into_iter().map(|m| m.id).collect();
    st.set_meta(&found_key(folder), &serde_json::to_string(&ids).unwrap_or_default())?;
    st.remove_meta(&format!("ews.sync.{folder}"))?;
    Ok(ids)
}

/// Simpan email hasil pencarian yang belum ada di cache. Id-nya dicatat: SyncFolderItems tidak mengabarkan
/// penghapusan email yang belum pernah ia sebut, jadi email itu bisa tertinggal di cache selamanya.
pub(crate) fn cache_found(store: &crate::sync::Db, list: &[crate::store::Email]) -> Result<(), Error> {
    let mut st = db(store);
    for m in list {
        // Sinkron bisa lebih dulu menyimpannya, lengkap dengan label lokal.
        let (None, Some(folder)) = (st.email(&m.id)?, m.mailbox_ids.first()) else { continue };
        let mut ids = found_ids(&st, folder)?;
        ids.insert(m.id.clone());
        st.set_meta(&found_key(folder), &serde_json::to_string(&ids).unwrap_or_default())?;
        st.upsert_emails(std::slice::from_ref(m))?;
    }
    Ok(())
}

/// Setelah sinkron folder tuntas, periksa email yang ditemukan sebelum sinkron itu dimulai. Yang masih ada
/// sudah tercakup SyncState, jadi penghapusannya kelak dikabarkan; yang hilang dibuang dari cache.
async fn settle_found(ews: &Ews, store: &crate::sync::Db, folder: &str, found: &HashSet<String>) -> Result<(), Error> {
    let ids: Vec<String> = found.iter().cloned().collect();
    let mut unsure = HashSet::new();
    for chunk in ids.chunks(FOUND_PER_FOLDER) {
        // Pemeriksaan yang gagal diulang di putaran berikutnya, tanpa menggagalkan sinkronnya.
        let Ok(items) = get_items(ews, chunk, r#"<t:FieldURI FieldURI="item:ParentFolderId"/>"#).await else {
            unsure.extend(chunk.iter().cloned());
            continue;
        };
        let mut st = db(store);
        let boxes = st.mailboxes()?;
        let mut gone = Vec::new();
        for (m, id) in items.iter().zip(chunk) {
            if m.attr("ResponseClass") == Some("Success") {
                let parent = m.find("ParentFolderId").and_then(|p| p.attr("Id")).unwrap_or(folder);
                let moved = parent != folder && boxes.iter().any(|b| b.id == parent);
                if moved && st.email(id)?.is_some_and(|e| e.mailbox_ids.iter().any(|b| b == folder)) {
                    gone.push(id.clone());
                }
            } else if m.text_of("ResponseCode") == "ErrorItemNotFound" {
                gone.push(id.clone());
            } else {
                unsure.insert(id.clone());
            }
        }
        st.delete_emails(&gone)?;
    }
    let st = db(store);
    // Pencarian yang berjalan selama sinkron bisa menambah catatan baru.
    let keep: HashSet<String> = found_ids(&st, folder)?.into_iter().filter(|id| !found.contains(id) || unsure.contains(id)).collect();
    if keep.is_empty() {
        st.remove_meta(&found_key(folder))?;
    } else {
        st.set_meta(&found_key(folder), &serde_json::to_string(&keep).unwrap_or_default())?;
    }
    Ok(())
}

/// Email mentah (MIME) dari Exchange.
pub async fn raw(ews: &Ews, id: &str) -> Result<Vec<u8>, Error> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let body = format!(r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:IncludeMimeContent>true</t:IncludeMimeContent></m:ItemShape><m:ItemIds><t:ItemId Id="{}"/></m:ItemIds></m:GetItem>"#, esc(id));
    let root = ews.tree(&body).await?;
    let mime = root.find("MimeContent").map(|n| n.text.replace(['\r', '\n', ' '], "")).ok_or_else(|| Error::Rejected("Email tidak ditemukan".into()))?;
    STANDARD.decode(mime).map_err(|_| Error::Rejected("Isi email tidak bisa dibaca".into()))
}

/// Isi email: dari cache, atau diunduh lalu disimpan.
pub async fn body(ews: &Ews, store: &crate::sync::Db, id: &str) -> Result<crate::store::Body, Error> {
    if let Some(b) = db(store).body(id)? {
        return Ok(b);
    }
    let bytes = raw(ews, id).await?;
    let b = crate::mime::body_from(&bytes, &format!("ews:{id}:")).ok_or_else(|| Error::Rejected("Isi email tidak bisa dibaca".into()))?;
    let mut st = db(store);
    st.set_body(id, &b)?;
    if let Some(mut m) = st.email(id)? {
        if m.preview.is_empty() {
            m.preview = crate::mime::preview_of(&b.text);
            st.upsert_emails(&[m])?;
        }
    }
    Ok(b)
}

/// Lampiran dari blob id `ews:<item id>:<nomor>`.
pub async fn attachment(ews: &Ews, blob_id: &str) -> Result<(String, String, Vec<u8>), Error> {
    let gone = || Error::Rejected("Lampiran tidak ditemukan".into());
    let rest = blob_id.strip_prefix("ews:").ok_or_else(gone)?;
    let (id, n) = rest.rsplit_once(':').ok_or_else(gone)?;
    let index: usize = n.parse().map_err(|_| gone())?;
    let bytes = raw(ews, id).await?;
    crate::mime::attachment(&bytes, index).ok_or_else(gone)
}

// ---------- aksi (Tahap C) ----------

fn item_ids(ids: &[String]) -> String {
    ids.iter().map(|i| format!(r#"<t:ItemId Id="{}"/>"#, esc(i))).collect()
}

/// Folder tujuan: id folder, atau id folder sesuai peran ("junk", "inbox", ...).
fn folder_by_role(store: &crate::sync::Db, role: &str) -> Result<String, Error> {
    db(store).mailbox_by_role(role)?.map(|m| m.id).ok_or_else(|| Error::Rejected("Folder tujuan tidak ada".into()))
}

/// Ubah status baca atau bendera satu/lebih email.
pub async fn set_flags(ews: &Ews, ids: &[String], field: &str, on: bool) -> Result<(), Error> {
    if ids.is_empty() {
        return Ok(());
    }
    let change = match field {
        "seen" => format!(r#"<t:SetItemField><t:FieldURI FieldURI="message:IsRead"/><t:Message><t:IsRead>{on}</t:IsRead></t:Message></t:SetItemField>"#),
        _ => format!(
            r#"<t:SetItemField><t:ExtendedFieldURI PropertyTag="0x1090" PropertyType="Integer"/><t:Message><t:ExtendedProperty><t:ExtendedFieldURI PropertyTag="0x1090" PropertyType="Integer"/><t:Value>{}</t:Value></t:ExtendedProperty></t:Message></t:SetItemField>"#,
            if on { 2 } else { 0 }
        ),
    };
    let changes: String = ids.iter().map(|i| format!(r#"<t:ItemChange><t:ItemId Id="{}"/><t:Updates>{change}</t:Updates></t:ItemChange>"#, esc(i))).collect();
    let body = format!(r#"<m:UpdateItem ConflictResolution="AlwaysOverwrite" MessageDisposition="SaveOnly"><m:ItemChanges>{changes}</m:ItemChanges></m:UpdateItem>"#);
    ews.tree(&body).await.map(|_| ())
}

/// Pindahkan satu email. Exchange memberinya id baru, jadi cache dan antrean ikut memakainya.
async fn move_item(ews: &Ews, store: &crate::sync::Db, id: &str, folder: &str) -> Result<Option<String>, Error> {
    let body = format!(r#"<m:MoveItem><m:ToFolderId><t:FolderId Id="{}"/></m:ToFolderId><m:ItemIds>{}</m:ItemIds></m:MoveItem>"#, esc(folder), item_ids(&[id.to_string()]));
    let root = ews.tree(&body).await?;
    let new = root.find("ItemId").and_then(|i| i.attr("Id")).filter(|n| !n.is_empty() && *n != id).map(str::to_string);
    if let Some(new) = &new {
        db(store).rename_email(id, new)?;
    }
    Ok(new)
}

/// Hapus permanen (sama seperti expunge di IMAP).
pub async fn delete_items(ews: &Ews, ids: &[String]) -> Result<(), Error> {
    if ids.is_empty() {
        return Ok(());
    }
    for chunk in ids.chunks(100) {
        let body = format!(r#"<m:DeleteItem DeleteType="HardDelete"><m:ItemIds>{}</m:ItemIds></m:DeleteItem>"#, item_ids(chunk));
        match ews.tree(&body).await {
            Ok(_) => {}
            // Sudah tidak ada di server: anggap beres.
            Err(Error::Rejected(m)) if m.contains("ErrorItemNotFound") || m.to_ascii_lowercase().contains("not found") => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Jalankan satu aksi dari antrean. Mengembalikan id baru emailnya bila berubah.
pub async fn execute(ews: &Ews, store: &crate::sync::Db, op: &crate::store::Op) -> Result<Option<String>, Error> {
    let id = op.payload["id"].as_str().unwrap_or_default().to_string();
    if id.is_empty() {
        return Ok(None);
    }
    let on = op.payload["value"].as_bool().unwrap_or(false);
    let ids = vec![id];
    match op.kind.as_str() {
        "seen" => set_flags(ews, &ids, "seen", on).await?,
        "flag" => set_flags(ews, &ids, "flag", on).await?,
        // Label Lettra tidak punya padanan di EWS 2010: cukup lokal.
        "label" => {}
        "junk" => {
            let spam = op.payload["value"].as_bool().unwrap_or(true);
            let target = folder_by_role(store, if spam { "junk" } else { "inbox" })?;
            return move_item(ews, store, &ids[0], &target).await;
        }
        "move" => {
            let target = op.payload["mailbox"].as_str().unwrap_or_default();
            if target.is_empty() {
                return Err(Error::Rejected("Pilih folder tujuan".into()));
            }
            return move_item(ews, store, &ids[0], target).await;
        }
        "destroy" => delete_items(ews, &ids).await?,
        other => return Err(Error::Rejected(format!("Aksi tidak dikenal: {other}"))),
    }
    Ok(None)
}

/// Lampiran untuk email keluar: data dari antrean, atau diambil dari email Exchange lain.
async fn files(ews: &Ews, o: &crate::ops::Outgoing) -> Result<Vec<(String, String, Vec<u8>, Option<String>)>, Error> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut out = Vec::new();
    for a in &o.attachments {
        let data = if a.has_data() {
            STANDARD.decode(a.data.as_bytes()).map_err(|_| Error::Rejected(format!("Lampiran rusak: {}", a.name)))?
        } else if let Some(blob) = a.blob_id.as_deref().filter(|b| b.starts_with("ews:")) {
            attachment(ews, blob).await?.2
        } else {
            return Err(Error::Rejected(format!("Lampiran tidak ditemukan: {}", a.name)));
        };
        out.push((a.name.clone(), a.mime.clone(), data, a.cid.clone()));
    }
    Ok(out)
}

/// Bcc tidak ada di header MIME, jadi Exchange harus diberi tahu terpisah.
fn bcc_xml(bcc: &str) -> Result<String, Error> {
    let list: String = crate::ops::parse_addresses(bcc)?.iter().filter_map(|a| a["email"].as_str().map(|e| format!("<t:Mailbox><t:EmailAddress>{}</t:EmailAddress></t:Mailbox>", esc(e)))).collect();
    Ok(if list.is_empty() { list } else { format!("<t:BccRecipients>{list}</t:BccRecipients>") })
}

/// Buat item dari MIME. `send` = kirim dan simpan salinan di Terkirim; selain itu simpan saja.
async fn create_mime(ews: &Ews, raw: &[u8], bcc: &str, folder: &str, send: bool) -> Result<Option<String>, Error> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (disp, saved) = if send {
        ("SendAndSaveCopy", r#"<m:SavedItemFolderId><t:DistinguishedFolderId Id="sentitems"/></m:SavedItemFolderId>"#.to_string())
    } else {
        ("SaveOnly", format!(r#"<m:SavedItemFolderId><t:FolderId Id="{}"/></m:SavedItemFolderId>"#, esc(folder)))
    };
    let extra = if send { "" } else { r#"<t:ExtendedProperty><t:ExtendedFieldURI PropertyTag="0x0E07" PropertyType="Integer"/><t:Value>9</t:Value></t:ExtendedProperty>"# };
    let bcc = bcc_xml(bcc)?;
    let body = format!(
        r#"<m:CreateItem MessageDisposition="{disp}">{saved}<m:Items><t:Message><t:MimeContent CharacterSet="UTF-8">{}</t:MimeContent>{extra}{bcc}</t:Message></m:Items></m:CreateItem>"#,
        STANDARD.encode(raw)
    );
    let root = ews.tree(&body).await?;
    Ok(root.find("ItemId").and_then(|n| n.attr("Id")).map(str::to_string))
}

pub async fn send_mime(ews: &Ews, raw: &[u8]) -> Result<(), Error> {
    create_mime(ews, raw, "", "", true).await.map(|_| ())
}

/// Ukuran kotak surat dan batasnya. Kosong bila server tidak memberikannya.
pub async fn quota(ews: &Ews) -> Result<Vec<crate::quota::QuotaInfo>, Error> {
    let body = r#"<m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties><t:ExtendedFieldURI PropertyTag="0x0E08" PropertyType="Long"/><t:ExtendedFieldURI PropertyTag="0x666A" PropertyType="Integer"/><t:ExtendedFieldURI PropertyTag="0x666E" PropertyType="Integer"/></t:AdditionalProperties></m:FolderShape><m:FolderIds><t:DistinguishedFolderId Id="root"/></m:FolderIds></m:GetFolder>"#;
    match ews.tree(body).await {
        Ok(root) => Ok(quota_of(&root)),
        Err(Error::Rejected(_)) => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn quota_of(root: &Node) -> Vec<crate::quota::QuotaInfo> {
    let mut props = Vec::new();
    root.find_all("ExtendedProperty", &mut props);
    let value = |tag: u32| {
        props.iter().find(|p| {
            let t = p.child("ExtendedFieldURI").and_then(|u| u.attr("PropertyTag")).unwrap_or_default().to_ascii_lowercase();
            u32::from_str_radix(t.trim_start_matches("0x"), 16) == Ok(tag)
        }).and_then(|p| p.text_of("Value").parse::<u64>().ok())
    };
    // Batas dalam KB: berhenti menerima dan mengirim, atau hanya berhenti mengirim.
    let limit = value(0x666A).or_else(|| value(0x666E)).filter(|n| *n > 0).map(|kb| kb * 1024);
    value(0x0E08).map(|used| crate::quota::QuotaInfo { used, limit, name: "Penyimpanan".into() }).into_iter().collect()
}

/// Kirim satu email dari antrean lewat EWS.
pub async fn send_queued(ews: &Ews, store: &crate::sync::Db, op: &crate::store::Op) -> Result<(), Error> {
    let o: crate::ops::Outgoing = serde_json::from_value(op.payload.clone()).map_err(|e| Error::Rejected(e.to_string()))?;
    let email = op.payload["account"].as_str().unwrap_or_default().to_string();
    let files = files(ews, &o).await?;
    let raw = crate::crypt::seal::apply_global(crate::smtp::build(crate::smtp::sender(store, &email)?, &o, &files)?.formatted(), &o, &email)?;
    if already_sent(ews, store, &o.message_id).await? {
        return Ok(());
    }
    if !crate::outbox::begin(store, op)? {
        return Ok(());
    }
    let result = create_mime(ews, &raw, &o.bcc, "", true).await;
    crate::outbox::end(store, op, &result)?;
    result.map(|_| ())
}

/// Email dengan Message-ID ini sudah ada di Terkirim. Exchange menyimpannya di sana bersamaan dengan pengiriman.
async fn already_sent(ews: &Ews, store: &crate::sync::Db, message_id: &str) -> Result<bool, Error> {
    let Some(sent) = db(store).mailbox_by_role("sent")?.map(|m| m.id) else { return Ok(false) };
    let body = format!(
        r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties><t:FieldURI FieldURI="message:InternetMessageId"/></t:AdditionalProperties></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="10" Offset="0" BasePoint="Beginning"/>{}<m:ParentFolderIds><t:FolderId Id="{}"/></m:ParentFolderIds></m:FindItem>"#,
        crate::find_mail::ews_restriction(message_id),
        esc(&sent)
    );
    match ews.tree(&body).await {
        Ok(root) => Ok(has_message_id(&root, message_id)),
        // Pencarian yang ditolak tidak boleh menahan pengiriman.
        Err(Error::Rejected(_)) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Server bisa saja mengabaikan pembatas pencarian, jadi Message-ID diperiksa lagi.
fn has_message_id(root: &Node, message_id: &str) -> bool {
    let mut items = Vec::new();
    root.find_all("Message", &mut items);
    items.iter().any(|n| crate::find_mail::normalize(&n.text_of("InternetMessageId")) == crate::find_mail::normalize(message_id))
}

/// Simpan draft di folder Draft, ganti yang lama. Mengembalikan id item baru.
pub async fn save_draft(ews: &Ews, store: &crate::sync::Db, email: &str, o: &crate::ops::Outgoing, replace: Option<&str>) -> Result<String, Error> {
    let drafts = folder_by_role(store, "drafts").map_err(|_| Error::Rejected("Folder Draft tidak ada".into()))?;
    let files = files(ews, o).await?;
    let draft = crate::smtp::with_recipient(o, email);
    let message = crate::smtp::build(crate::smtp::sender(store, email)?, &draft, &files)?;
    let id = create_mime(ews, &message.formatted(), &o.bcc, &drafts, false).await?.ok_or_else(|| Error::Rejected("Draft gagal disimpan".into()))?;
    if let Some(old) = replace {
        // Draft barunya sudah tersimpan. Kalau ini dianggap gagal, setiap simpan otomatis menambah satu salinan lagi.
        if delete_items(ews, &[old.to_string()]).await.is_ok() {
            db(store).delete_emails(&[old.to_string()])?;
        }
    }
    Ok(id)
}

/// Tandai semua email di folder sudah dibaca (id dari cache lokal).
pub async fn mark_all_read(ews: &Ews, ids: &[String]) -> Result<(), Error> {
    for chunk in ids.chunks(100) {
        set_flags(ews, chunk, "seen", true).await?;
    }
    Ok(())
}

/// Keadaan folder di server sebelum dihapus: (kosong tanpa subfolder, sudah di dalam Sampah).
pub async fn folder_state(ews: &Ews, id: &str) -> Result<(bool, bool), Error> {
    let body = format!(
        r#"<m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties><t:FieldURI FieldURI="folder:TotalCount"/><t:FieldURI FieldURI="folder:ChildFolderCount"/><t:FieldURI FieldURI="folder:ParentFolderId"/></t:AdditionalProperties></m:FolderShape><m:FolderIds><t:FolderId Id="{}"/><t:DistinguishedFolderId Id="deleteditems"/></m:FolderIds></m:GetFolder>"#,
        esc(id)
    );
    Ok(read_state(&ews.tree(&body).await?))
}

/// Jumlah yang tidak terbaca dianggap berisi, supaya tidak ada email yang ikut terhapus.
fn read_state(root: &Node) -> (bool, bool) {
    let mut msgs = Vec::new();
    root.find_all("GetFolderResponseMessage", &mut msgs);
    let zero = |name: &str| msgs.first().and_then(|m| m.find(name)).is_some_and(|n| n.text.trim() == "0");
    let parent = msgs.first().and_then(|m| m.find("ParentFolderId")).and_then(|n| n.attr("Id"));
    let trash = msgs.get(1).and_then(|m| m.find("FolderId")).and_then(|n| n.attr("Id"));
    (zero("TotalCount") && zero("ChildFolderCount"), parent.is_some() && parent == trash)
}

/// Buat, ganti nama, atau hapus folder (folder baru di bawah akar).
pub async fn folder_op(ews: &Ews, store: &crate::sync::Db, op: &str, id: &str, name: &str) -> Result<String, Error> {
    let name = esc(name.trim());
    let body = match op {
        "create" => format!(r#"<m:CreateFolder><m:ParentFolderId><t:DistinguishedFolderId Id="msgfolderroot"/></m:ParentFolderId><m:Folders><t:Folder><t:FolderClass>IPF.Note</t:FolderClass><t:DisplayName>{name}</t:DisplayName></t:Folder></m:Folders></m:CreateFolder>"#),
        "rename" => format!(r#"<m:UpdateFolder><m:FolderChanges><t:FolderChange><t:FolderId Id="{}"/><t:Updates><t:SetFolderField><t:FieldURI FieldURI="folder:DisplayName"/><t:Folder><t:DisplayName>{name}</t:DisplayName></t:Folder></t:SetFolderField></t:Updates></t:FolderChange></m:FolderChanges></m:UpdateFolder>"#, esc(id)),
        // "purge": folder yang sudah ada di Sampah. Selain itu dipindah ke Sampah supaya masih bisa dikembalikan.
        _ => format!(r#"<m:DeleteFolder DeleteType="{}"><m:FolderIds><t:FolderId Id="{}"/></m:FolderIds></m:DeleteFolder>"#, if op == "purge" { "HardDelete" } else { "MoveToDeletedItems" }, esc(id)),
    };
    let root = ews.tree(&body).await?;
    let new_id = if op == "create" { root.find("FolderId").and_then(|n| n.attr("Id")).unwrap_or_default().to_string() } else { id.to_string() };
    sync(ews, store).await?;
    Ok(new_id)
}

/// Buat folder email di bawah `parent` (atau di akar kotak surat), tanpa sync ulang.
pub async fn create_child(ews: &Ews, parent: Option<&str>, name: &str) -> Result<String, Error> {
    let parent = match parent {
        Some(p) => format!(r#"<t:FolderId Id="{}"/>"#, esc(p)),
        None => r#"<t:DistinguishedFolderId Id="msgfolderroot"/>"#.to_string(),
    };
    let body = format!(r#"<m:CreateFolder><m:ParentFolderId>{parent}</m:ParentFolderId><m:Folders><t:Folder><t:FolderClass>IPF.Note</t:FolderClass><t:DisplayName>{}</t:DisplayName></t:Folder></m:Folders></m:CreateFolder>"#, esc(name.trim()));
    let root = ews.tree(&body).await?;
    root.find("FolderId").and_then(|n| n.attr("Id")).map(str::to_string).ok_or_else(|| Error::Rejected("Server tidak mengembalikan folder baru".into()))
}

/// Elemen Message dari MIME untuk disimpan sebagai email yang sudah terkirim (bukan draft).
fn import_item(raw: &[u8], seen: bool, flagged: bool) -> String {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut item = format!(r#"<t:Message><t:MimeContent CharacterSet="UTF-8">{}</t:MimeContent><t:ExtendedProperty><t:ExtendedFieldURI PropertyTag="0x0E07" PropertyType="Integer"/><t:Value>{}</t:Value></t:ExtendedProperty>"#, STANDARD.encode(raw), if seen { 1 } else { 0 });
    if flagged {
        item.push_str(r#"<t:ExtendedProperty><t:ExtendedFieldURI PropertyTag="0x1090" PropertyType="Integer"/><t:Value>2</t:Value></t:ExtendedProperty>"#);
    }
    item.push_str("</t:Message>");
    item
}

fn import_body(folder: &str, items: &str) -> String {
    format!(r#"<m:CreateItem MessageDisposition="SaveOnly"><m:SavedItemFolderId><t:FolderId Id="{}"/></m:SavedItemFolderId><m:Items>{items}</m:Items></m:CreateItem>"#, esc(folder))
}

/// Simpan satu pesan (sudah dibaca) ke folder. Mengembalikan id itemnya.
pub async fn import_one(ews: &Ews, folder: &str, raw: &[u8]) -> Result<String, Error> {
    let root = ews.tree(&import_body(folder, &import_item(raw, true, false))).await?;
    root.find("ItemId").and_then(|n| n.attr("Id")).map(str::to_string).ok_or_else(|| Error::Rejected("Server tidak mengembalikan id pesan".into()))
}

/// Simpan beberapa email impor sekaligus dalam satu CreateItem. Mengembalikan (berhasil, galat pertama).
pub async fn import_batch(ews: &Ews, folder: &str, list: &[crate::pst::PstMail]) -> Result<(usize, Option<String>), Error> {
    let items: String = list.iter().map(|m| import_item(&m.raw, m.seen, m.flagged)).collect();
    let body = import_body(folder, &items);
    let xml = ews.call(&body).await?;
    let ok = xml.matches(r#"ResponseClass="Success""#).count();
    let first = (ok < list.len()).then(|| first_text(&xml, "MessageText").unwrap_or_else(|| "Exchange menolak sebagian email".into()));
    Ok((ok, first))
}

/// Kirim antrean aksi.
pub async fn flush(ews: &Ews, store: &crate::sync::Db) -> Result<Vec<String>, Error> {
    let queued = crate::ops::ready(&db(store))?;
    if queued.is_empty() {
        return Ok(Vec::new());
    }
    let mut problems = Vec::new();
    let mut renamed: std::collections::HashMap<String, String> = Default::default();
    for mut op in queued {
        let mut id = op.payload["id"].as_str().unwrap_or_default().to_string();
        // Dipindahkan lebih dari sekali: ikuti sampai id terakhirnya.
        while let Some(new) = renamed.get(&id) {
            id = new.clone();
            op.rename(&id);
        }
        let result = if crate::ops::EMAIL_KINDS.contains(&op.kind.as_str()) {
            execute(ews, store, &op).await
        } else if crate::ops::PIM_KINDS.contains(&op.kind.as_str()) {
            db(store).set_meta("ews.pim.dirty", "1")?;
            crate::ews_pim::execute(ews, store, &op).await.map(|_| None)
        } else {
            Err(Error::Rejected("Belum tersedia untuk akun Exchange".into()))
        };
        match result {
            Ok(new) => {
                db(store).delete_op(op.id)?;
                if let Some(new) = new {
                    renamed.remove(&new);
                    renamed.insert(id, new);
                }
            }
            Err(Error::Rejected(m)) => {
                problems.push(format!("Perubahan pada \"{}\" ditolak server: {m}", crate::ops::subject_of(store, &id)));
                let mut st = db(store);
                if crate::ops::EMAIL_KINDS.contains(&op.kind.as_str()) && !crate::ops::undo_local(&mut st, &op)? {
                    // Folder asalnya tidak diketahui, jadi semua folder diambil ulang.
                    for b in st.mailboxes()? {
                        restart(&st, &b.id)?;
                    }
                }
                st.delete_op(op.id)?;
            }
            Err(other) => return Err(other),
        }
    }
    Ok(problems)
}

/// Satu putaran untuk akun Exchange.
pub async fn refresh(store: &crate::sync::Db, conf: &MailConf, password: &str) -> Result<(Vec<String>, Vec<crate::store::Email>, bool), Error> {
    let ews = Ews::new(conf, password).map_err(Error::Rejected)?;
    let problems = flush(&ews, store).await?;
    let (fresh, more) = sync(&ews, store).await?;
    // Kontak dan kalender: tiap 5 putaran, atau segera setelah ada perubahan dari Lettra.
    let round: u64 = db(store).meta("ews.round")?.and_then(|r| r.parse().ok()).unwrap_or(0);
    db(store).set_meta("ews.round", &(round + 1).to_string())?;
    let dirty = db(store).meta("ews.pim.dirty")?.is_some();
    if dirty || round % 5 == 0 {
        crate::ews_pim::sync(&ews, store).await?;
        db(store).remove_meta("ews.pim.dirty")?;
    }
    Ok((problems, fresh, more))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn koma_di_nama_tidak_memecah_daftar_alamat() {
        let list = join(&[("Doe, John".into(), "john@x.test".into()), (String::new(), "ani@x.test".into())]);
        assert_eq!(list, "Doe  John <john@x.test>, ani@x.test");
        assert_eq!(crate::ops::parse_addresses(&list).unwrap().len(), 2);
        let list = join(&[("Budi; PT Maju".into(), "budi@x.test".into())]);
        assert_eq!(crate::ops::parse_addresses(&list).unwrap().len(), 1, "{list}");
    }

    /// Exchange tiruan: `reply` memberi isi XML untuk tiap permintaan. Mengembalikan juga daftar permintaannya.
    async fn fake(reply: impl Fn(&str) -> String + Send + 'static) -> (Ews, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/ews", l.local_addr().unwrap());
        let log: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
        let seen = log.clone();
        tokio::spawn(async move {
            while let Ok((mut c, _)) = l.accept().await {
                let (mut raw, mut buf) = (Vec::new(), [0u8; 65536]);
                loop {
                    let n = c.read(&mut buf).await.unwrap_or(0);
                    raw.extend_from_slice(&buf[..n]);
                    if n == 0 || String::from_utf8_lossy(&raw).contains("</soap:Envelope>") || String::from_utf8_lossy(&raw).contains("</s:Envelope>") {
                        break;
                    }
                }
                let body = String::from_utf8_lossy(&raw).to_string();
                let out = reply(&body);
                seen.lock().unwrap().push(body);
                let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).as_bytes()).await;
            }
        });
        (Ews { http: reqwest::Client::builder().no_proxy().build().unwrap(), url, username: "u".into(), password: "p".into() }, log)
    }

    #[tokio::test]
    async fn perubahan_dari_perangkat_lain_tidak_hilang_selama_aksi_menunggu() {
        let (ews, _) = fake(|_| r#"<r xmlns:m="m" xmlns:t="t"><m:SyncFolderItemsResponseMessage ResponseClass="Success"><m:SyncState>S2</m:SyncState><m:IncludesLastItemInRange>true</m:IncludesLastItemInRange><m:Changes><t:ReadFlagChange><t:ItemId Id="a"/><t:IsRead>true</t:IsRead></t:ReadFlagChange><t:ReadFlagChange><t:ItemId Id="b"/><t:IsRead>true</t:IsRead></t:ReadFlagChange></m:Changes></m:SyncFolderItemsResponseMessage></r>"#.into()).await;
        let mut st = crate::store::Store::memory().unwrap();
        let mail = |id: &str| crate::store::Email { id: id.into(), mailbox_ids: vec!["in".into()], unread: true, ..Default::default() };
        st.upsert_emails(&[mail("a"), mail("b")]).unwrap();
        crate::ops::queue_email(&mut st, "move", serde_json::json!({ "id": "a", "mailbox": "arsip" }), true).unwrap();
        crate::ops::queue_email(&mut st, "seen", serde_json::json!({ "id": "b", "value": false }), false).unwrap();
        let d: crate::sync::Db = std::sync::Mutex::new(st);
        sync_folder(&ews, &d, "in").await.unwrap();
        let a = db(&d).email("a").unwrap().unwrap();
        assert_eq!((a.unread, a.mailbox_ids), (false, vec!["arsip".to_string()]));
        assert!(db(&d).email("b").unwrap().unwrap().unread, "aksi sendiri yang belum terkirim tetap berlaku");
    }

    #[tokio::test]
    async fn draft_exchange_tidak_menambah_diri_sendiri_dan_tidak_gagal_karena_draft_lama() {
        let (ews, log) = fake(|cmd| {
            if cmd.contains("DeleteItem") {
                r#"<r xmlns:m="m"><m:DeleteItemResponseMessage ResponseClass="Error"><m:MessageText>terkunci</m:MessageText><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:DeleteItemResponseMessage></r>"#.into()
            } else {
                r#"<r xmlns:m="m" xmlns:t="t"><m:CreateItemResponseMessage ResponseClass="Success"><m:Items><t:Message><t:ItemId Id="baru"/></t:Message></m:Items></m:CreateItemResponseMessage></r>"#.into()
            }
        })
        .await;
        let mut st = crate::store::Store::memory().unwrap();
        st.replace_mailboxes(&[crate::store::Mailbox { id: "d".into(), name: "Draft".into(), role: Some("drafts".into()), ..Default::default() }]).unwrap();
        let d: crate::sync::Db = std::sync::Mutex::new(st);
        let o = crate::ops::Outgoing { cc: "ani@x.test".into(), text: "x".into(), message_id: "m@x.test".into(), ..Default::default() };
        // Draft barunya sudah tersimpan, jadi jawabannya harus id baru.
        assert_eq!(save_draft(&ews, &d, "saya@x.test", &o, Some("lama")).await.unwrap(), "baru");
        use base64::{Engine, engine::general_purpose::STANDARD};
        let sent = log.lock().unwrap()[0].clone();
        let mime = sent.split_once(r#"CharacterSet="UTF-8">"#).unwrap().1.split_once('<').unwrap().0;
        let mail = crate::mime::email_from(&STANDARD.decode(mime).unwrap(), "x", "d", "", 0, vec![]);
        assert_eq!((mail.to.as_str(), mail.cc.as_str()), ("", "ani@x.test"));
    }

    #[test]
    fn folder_berisi_tidak_dianggap_kosong() {
        let state = |total: &str, children: &str, parent: &str| {
            read_state(&parse_tree(&format!(
                r#"<r xmlns:m="m" xmlns:t="t"><m:GetFolderResponseMessage ResponseClass="Success"><m:Folders><t:Folder><t:FolderId Id="f"/><t:ParentFolderId Id="{parent}"/>{total}{children}</t:Folder></m:Folders></m:GetFolderResponseMessage><m:GetFolderResponseMessage ResponseClass="Success"><m:Folders><t:Folder><t:FolderId Id="sampah"/><t:ParentFolderId Id="akar"/><t:TotalCount>9</t:TotalCount></t:Folder></m:Folders></m:GetFolderResponseMessage></r>"#
            )))
        };
        let (t0, c0) = ("<t:TotalCount>0</t:TotalCount>", "<t:ChildFolderCount>0</t:ChildFolderCount>");
        assert_eq!(state(t0, c0, "akar"), (true, false));
        assert_eq!(state(t0, c0, "sampah"), (true, true));
        assert_eq!(state("<t:TotalCount>1</t:TotalCount>", c0, "akar"), (false, false));
        assert_eq!(state(t0, "<t:ChildFolderCount>2</t:ChildFolderCount>", "akar"), (false, false));
        assert_eq!(state("", c0, "akar"), (false, false));
    }

    /// Exchange tiruan. `reply` memberi isi jawaban; jawabannya dikirim sepotong demi sepotong selama `slow`.
    async fn fake_slow(slow: Duration, reply: impl Fn(&str) -> String + Send + Sync + 'static) -> (Ews, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/EWS/Exchange.asmx", l.local_addr().unwrap());
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (seen, reply) = (log.clone(), std::sync::Arc::new(reply));
        tokio::spawn(async move {
            while let Ok((c, _)) = l.accept().await {
                let (seen, reply) = (seen.clone(), reply.clone());
                tokio::spawn(async move {
                    let mut s = BufReader::new(c);
                    loop {
                        let (mut len, mut line) = (0, String::new());
                        while s.read_line(&mut line).await.unwrap_or(0) > 0 && line != "\r\n" {
                            if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                                len = n.trim().parse().unwrap();
                            }
                            line.clear();
                        }
                        let mut body = vec![0; len];
                        if line.is_empty() || s.read_exact(&mut body).await.is_err() {
                            return;
                        }
                        let body = String::from_utf8(body).unwrap();
                        let out = format!(r#"<r xmlns:m="m" xmlns:t="t">{}</r>"#, reply(&body));
                        seen.lock().unwrap().push(body);
                        let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", out.len()).as_bytes()).await;
                        for part in out.as_bytes().chunks(out.len() / 4 + 1) {
                            tokio::time::sleep(slow / 4).await;
                            let _ = s.write_all(part).await;
                            let _ = s.flush().await;
                        }
                    }
                });
            }
        });
        (Ews { http: http_client(None).unwrap(), url, username: "u".into(), password: "p".into() }, log)
    }

    fn with_folders() -> crate::sync::Db {
        let mut st = crate::store::Store::memory().unwrap();
        let folder = |id: &str| crate::store::Mailbox { id: id.into(), name: id.into(), role: Some(id.into()), unread: 0, total: 0, sort: 0, depth: 0, path: String::new() };
        st.replace_mailboxes(&[folder("drafts"), folder("sent")]).unwrap();
        std::sync::Mutex::new(st)
    }

    #[tokio::test]
    async fn draft_lama_yang_gagal_dihapus_tidak_menggandakan_draft() {
        let (ews, log) = fake_slow(Duration::ZERO, |b| {
            if b.contains("DeleteItem") { r#"<m:DeleteItemResponseMessage ResponseClass="Error"><m:MessageText>ditolak</m:MessageText><m:ResponseCode>ErrorAccessDenied</m:ResponseCode></m:DeleteItemResponseMessage>"#.into() } else { r#"<t:ItemId Id="baru"/>"#.into() }
        }).await;
        let o = crate::ops::Outgoing { cc: "sari@contoh.test".into(), message_id: "a@x".into(), ..Default::default() };
        assert_eq!(save_draft(&ews, &with_folders(), "budi@contoh.test", &o, Some("lama")).await, Ok("baru".into()));
        use base64::{Engine, engine::general_purpose::STANDARD};
        let sent = log.lock().unwrap()[0].clone();
        let mime = sent.split("UTF-8\">").nth(1).unwrap().split('<').next().unwrap();
        let mime = String::from_utf8(STANDARD.decode(mime).unwrap()).unwrap();
        assert!(!mime.contains("\nTo:"), "alamat sendiri tidak ikut jadi penerima: {mime}");
    }

    #[tokio::test]
    async fn unduhan_besar_yang_terus_berjalan_tidak_diputus() {
        let (ews, _) = fake_slow(Duration::from_secs(4), |_| "<t:MimeContent>SGFp</t:MimeContent>".into()).await;
        assert_eq!(raw(&ews, "x").await, Ok(b"Hai".to_vec()));
    }

    #[tokio::test]
    async fn email_yang_jawabannya_hilang_tidak_dikirim_dua_kali() {
        // Exchange menerima emailnya, tetapi jawabannya tidak pernah sampai. Folder Terkirim belum memuatnya.
        let (ews, log) = fake_slow(Duration::ZERO, |b| {
            if b.contains("CreateItem") { std::thread::sleep(Duration::from_secs(4)) }
            String::new()
        }).await;
        let store = with_folders();
        let id = crate::ops::queue_send(&db(&store), "budi@contoh.test", crate::ops::Outgoing { to: "sari@contoh.test".into(), text: "Halo".into(), ..Default::default() }).unwrap();
        for _ in 0..3 {
            crate::outbox::run_due(&store, |op| { let (ews, store) = (&ews, &store); async move { send_queued(ews, store, &op).await } }).await;
        }
        assert_eq!(log.lock().unwrap().iter().filter(|b| b.contains("CreateItem")).count(), 1);
        assert!(db(&store).ops().unwrap().into_iter().find(|o| o.id == id).unwrap().error.is_some());
    }

    #[test]
    fn bcc_disebut_terpisah_dari_mime() {
        assert_eq!(bcc_xml(" ").unwrap(), "");
        assert_eq!(bcc_xml("A & B <a@contoh.test>, b@contoh.test").unwrap(), "<t:BccRecipients><t:Mailbox><t:EmailAddress>a@contoh.test</t:EmailAddress></t:Mailbox><t:Mailbox><t:EmailAddress>b@contoh.test</t:EmailAddress></t:Mailbox></t:BccRecipients>");
    }

    #[test]
    fn email_terkirim_dikenali_dari_message_id() {
        let found = |id: &str| has_message_id(&parse_tree(&format!(r#"<r xmlns:t="t"><t:Message><t:InternetMessageId>{id}</t:InternetMessageId></t:Message></r>"#)), "a@x.test");
        assert!(found("&lt;a@x.test&gt;"));
        assert!(!found("&lt;lain@x.test&gt;"), "server yang mengabaikan pembatas tidak dianggap sudah mengirim");
        assert!(!found(""));
    }

    #[test]
    fn kuota_dari_folder_akar() {
        let p = |tag: &str, v: &str| format!(r#"<t:ExtendedProperty><t:ExtendedFieldURI PropertyTag="{tag}" PropertyType="Long"/><t:Value>{v}</t:Value></t:ExtendedProperty>"#);
        let xml = |inner: String| parse_tree(&format!(r#"<r xmlns:t="t"><t:Folder>{inner}</t:Folder></r>"#));
        let q = quota_of(&xml(p("0xe08", "5000") + &p("0x666a", "2048")));
        assert_eq!((q[0].used, q[0].limit), (5000, Some(2048 * 1024)));
        assert_eq!(quota_of(&xml(p("0xe08", "5000")))[0].limit, None);
        assert!(quota_of(&xml(String::new())).is_empty());
    }

    #[test]
    fn amplop_soap_dan_escape() {
        let e = envelope("<m:X/>");
        assert!(e.contains(r#"Version="Exchange2010_SP2""#) && e.contains("<soap:Body><m:X/></soap:Body>"));
        assert_eq!(esc(r#"a<b>&"c'"#), "a&lt;b&gt;&amp;&quot;c&apos;");
    }

    #[test]
    fn jawaban_sukses_dan_gagal_dikenali() {
        let ok = r#"<s:Envelope xmlns:s="x"><s:Body><m:GetFolderResponse xmlns:m="m"><m:ResponseMessages><m:GetFolderResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode></m:GetFolderResponseMessage></m:ResponseMessages></m:GetFolderResponse></s:Body></s:Envelope>"#;
        assert_eq!(response_error(ok), None);
        let bad = r#"<m:R xmlns:m="m"><m:GetFolderResponseMessage ResponseClass="Error"><m:MessageText>Folder &amp; tidak ada</m:MessageText><m:ResponseCode>ErrorFolderNotFound</m:ResponseCode></m:GetFolderResponseMessage></m:R>"#;
        assert_eq!(response_error(bad).as_deref(), Some("Folder & tidak ada"));
    }

    #[test]
    fn autodiscover_mengambil_ews_https() {
        let xml = r#"<Autodiscover><Response><Account><Protocol><Type>EXCH</Type><EwsUrl>https://mail.contoh.test/EWS/Exchange.asmx</EwsUrl></Protocol></Account></Response></Autodiscover>"#;
        assert_eq!(parse_autodiscover(xml).as_deref(), Some("https://mail.contoh.test/EWS/Exchange.asmx"));
        assert_eq!(parse_autodiscover("<EwsUrl>http://x/EWS</EwsUrl>"), None);
    }

    #[test]
    fn srv_di_luar_domain_tidak_dicoba() {
        let c = candidates("contoh.test", &["ex.contoh.test.".into(), "jahat.test".into()]);
        assert!(c.iter().any(|u| u.contains("ex.contoh.test")));
        assert!(!c.iter().any(|u| u.contains("jahat.test")));
    }

    #[test]
    fn validasi_ews() {
        let mut c = conf_for("https://mail.contoh.test/EWS/Exchange.asmx", "a@contoh.test").unwrap();
        assert!(crate::mailconf::validate(&c).is_ok());
        c.ews_url = Some("http://mail.contoh.test/EWS".into());
        assert!(crate::mailconf::validate(&c).is_err());
    }

    /// LETTRA_EWS_EMAIL=halo@vaulty.id cargo test live_ews_wrong_password -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_ews_wrong_password() {
        let email = std::env::var("LETTRA_EWS_EMAIL").unwrap();
        let conf = conf_for("https://autodiscover.vaulty.id/EWS/Exchange.asmx", &email).unwrap();
        println!("tes: {:?}", test(&conf, "password-salah-sengaja").await);
        println!("discover: {:?}", discover(&email, "password-salah-sengaja").await.map(|f| (f.source, f.conf.ews_url)));
    }

    #[test]
    fn email_terenkripsi_dan_bertanda_tangan_dikenali() {
        let one = |extra: &str| {
            let n = parse_tree(&format!(r#"<t:Message xmlns:t="t"><t:ItemId Id="A"/><t:HasAttachments>true</t:HasAttachments>{extra}</t:Message>"#));
            let n = if n.name == "Message" { n } else { n.find("Message").unwrap().clone() };
            (email_of(&n, "F").map(|m| (m.encrypted, m.has_attachment, m.flagged)).unwrap(), unsure_ids(std::iter::once(&n)).len())
        };
        let header = |v: &str| format!(r#"<t:ExtendedProperty><t:ExtendedFieldURI DistinguishedPropertySetId="InternetHeaders" PropertyName="Content-Type" PropertyType="String"/><t:Value>{v}</t:Value></t:ExtendedProperty>"#);
        assert_eq!(one(&header("multipart/encrypted; boundary=b")), ((true, false, false), 0));
        assert_eq!(one(&header("multipart/signed; boundary=b")), ((false, true, false), 1));
        assert_eq!(one("<t:ItemClass>IPM.Note.SMIME</t:ItemClass>"), ((true, false, false), 0));
        assert_eq!(one("<t:ItemClass>IPM.Note.SMIME.MultipartSigned</t:ItemClass>"), ((false, true, false), 1));
        assert_eq!(one("<t:ItemClass>IPM.Note</t:ItemClass>"), ((false, true, false), 1), "tanpa header: diperiksa");
        assert_eq!(one(&header("multipart/mixed; boundary=b")), ((false, true, false), 0));
        let files = |l: &[(&str, &str)]| {
            let x: String = l.iter().map(|(n, c)| format!("<t:FileAttachment><t:Name>{n}</t:Name><t:ContentType>{c}</t:ContentType></t:FileAttachment>")).collect();
            seals_of(parse_tree(&format!(r#"<r xmlns:t="t"><t:Attachments>{x}</t:Attachments></r>"#)).find("Attachments").unwrap())
        };
        assert_eq!(files(&[("signature.asc", "application/pgp-signature")]), Wrap::Signed);
        assert_eq!(files(&[("a.pdf", "application/pdf"), ("signature.asc", "application/pgp-signature")]), Wrap::None);
        assert_eq!(files(&[("", "application/pgp-encrypted"), ("encrypted.asc", "application/octet-stream")]), Wrap::Encrypted);
        assert_eq!(files(&[("smime.p7m", "application/pkcs7-mime")]), Wrap::Encrypted);
        assert_eq!(files(&[("kunci.asc", "application/pgp-keys")]), Wrap::None);
        assert_eq!(files(&[("smime.p7m", "multipart/signed")]), Wrap::Signed);
        let packed = |x: &str| packed_size(parse_tree(&format!(r#"<r xmlns:t="t"><t:Attachments>{x}</t:Attachments></r>"#)).find("Attachments").unwrap());
        let one = r#"<t:FileAttachment><t:Name>smime.p7m</t:Name><t:ContentType>multipart/signed</t:ContentType><t:Size>3192</t:Size></t:FileAttachment>"#;
        assert_eq!(packed(one), Some(3192));
        assert_eq!(packed(&one.repeat(2)), None);
        assert_eq!(packed(&one.replace("multipart/signed", "application/pkcs7-signature")), None);
    }

    #[test]
    fn pohon_xml_dan_email_dari_sync() {
        let xml = r#"<s:Envelope xmlns:s="s" xmlns:t="t" xmlns:m="m"><s:Body><m:SyncFolderItemsResponse><m:ResponseMessages><m:SyncFolderItemsResponseMessage ResponseClass="Success"><m:SyncState>ST1</m:SyncState><m:IncludesLastItemInRange>true</m:IncludesLastItemInRange><m:Changes><t:Create><t:Message><t:ItemId Id="AAA=" ChangeKey="CK"/><t:Subject>Halo &amp; apa kabar</t:Subject><t:DateTimeReceived>2026-12-10T03:04:05Z</t:DateTimeReceived><t:Size>1234</t:Size><t:HasAttachments>true</t:HasAttachments><t:From><t:Mailbox><t:Name>Budi</t:Name><t:EmailAddress>budi@contoh.test</t:EmailAddress></t:Mailbox></t:From><t:ToRecipients><t:Mailbox><t:EmailAddress>a@contoh.test</t:EmailAddress></t:Mailbox></t:ToRecipients><t:IsRead>false</t:IsRead><t:ExtendedProperty><t:ExtendedFieldURI PropertyTag="0x1090" PropertyType="Integer"/><t:Value>2</t:Value></t:ExtendedProperty></t:Message></t:Create><t:Delete><t:ItemId Id="BBB="/></t:Delete></m:Changes></m:SyncFolderItemsResponseMessage></m:ResponseMessages></m:SyncFolderItemsResponse></s:Body></s:Envelope>"#;
        let root = parse_tree(xml);
        assert!(tree_error(&root).is_none());
        assert_eq!(root.find("SyncState").unwrap().text, "ST1");
        let ch = root.find("Changes").unwrap();
        let m = ch.child("Create").unwrap().children.iter().find_map(|i| email_of(i, "F1")).unwrap();
        assert_eq!(m.id, "AAA=");
        assert_eq!(m.subject, "Halo & apa kabar");
        assert_eq!(m.from_name, "Budi");
        assert_eq!(m.to, "a@contoh.test");
        assert!(m.unread && m.flagged && m.has_attachment);
        assert_eq!(m.received_at, "2026-12-10T03:04:05Z");
        assert_eq!(m.mailbox_ids, vec!["F1".to_string()]);
        assert_eq!(ch.child("Delete").unwrap().child("ItemId").unwrap().attr("Id"), Some("BBB="));
    }

    #[test]
    fn pembatas_pencarian() {
        use crate::search::SearchFilter;
        let q = |f: SearchFilter| search_query(&f, false);
        let one = |xml: &str| Some((format!("<m:Restriction>{xml}</m:Restriction>"), String::new()));
        let cmp = |op: &str, field: &str, v: &str| format!(r#"<t:{op}>{field}<t:FieldURIOrConstant><t:Constant Value="{v}"/></t:FieldURIOrConstant></t:{op}>"#);
        let has = |field: &str, v: &str| format!(r#"<t:Contains ContainmentMode="Substring" ContainmentComparison="IgnoreCase">{field}<t:Constant Value="{v}"/></t:Contains>"#);
        let uri = |v: &str| format!(r#"<t:FieldURI FieldURI="{v}"/>"#);
        let tag = |v: &str| format!(r#"<t:ExtendedFieldURI PropertyTag="{v}" PropertyType="String"/>"#);
        // Isian tidak bisa menyelipkan XML lain.
        let f = SearchFilter { subject: Some("a\r\n\"/><b>&'".into()), ..Default::default() };
        assert_eq!(q(f), one(&has(&uri("item:Subject"), "a  &quot;/&gt;&lt;b&gt;&amp;&apos;")));
        let from = |v: &str| format!("{}{}{}", has(&uri("message:From"), v), has(&tag("0x0042"), v), has(&tag("0x5D02"), v));
        let to = |v: &str| format!("{}{}", has(&tag("0x0E04"), v), has(&tag("0x0E03"), v));
        assert_eq!(q(SearchFilter { from: Some("budi".into()), ..Default::default() }), one(&format!("<t:Or>{}</t:Or>", from("budi"))));
        assert_eq!(q(SearchFilter { to: Some("ani".into()), ..Default::default() }), one(&format!("<t:Or>{}</t:Or>", to("ani"))));
        // Tiap kata harus ada, di bagian mana pun.
        let word = |v: &str| format!("<t:Or>{}{}{}{}</t:Or>", has(&uri("item:Subject"), v), has(&uri("item:Body"), v), from(v), to(v));
        assert_eq!(q(SearchFilter { text: "rapat  <idé>".into(), ..Default::default() }), one(&format!("<t:And>{}{}</t:And>", word("rapat"), word("&lt;idé&gt;"))));
        assert_eq!(q(SearchFilter { has_attachment: true, ..Default::default() }), one(&cmp("IsEqualTo", &uri("item:HasAttachments"), "true")));
        assert_eq!(q(SearchFilter { unread: true, ..Default::default() }), one(&cmp("IsEqualTo", &uri("message:IsRead"), "false")));
        assert_eq!(q(SearchFilter { flagged: true, ..Default::default() }), one(&cmp("IsEqualTo", r#"<t:ExtendedFieldURI PropertyTag="0x1090" PropertyType="Integer"/>"#, "2")));
        assert_eq!(q(SearchFilter { after: Some("2026-11-01".into()), ..Default::default() }), one(&cmp("IsGreaterThanOrEqualTo", &uri("item:DateTimeReceived"), &crate::search::date_utc("2026-11-01"))));
        assert_eq!(q(SearchFilter { before: Some("2026-12-09".into()), ..Default::default() }), one(&cmp("IsLessThan", &uri("item:DateTimeReceived"), &crate::search::date_utc("2026-12-09"))));
        assert_eq!(q(SearchFilter { min_size_kb: Some(2), ..Default::default() }), one(&cmp("IsGreaterThanOrEqualTo", &uri("item:Size"), "2048")));
        assert_eq!(q(SearchFilter::default()), None);
        assert_eq!(q(SearchFilter { before: Some("besok\"/>".into()), ..Default::default() }), None);
        assert_eq!(q(SearchFilter { text: "rapat".into(), label: Some("proyek".into()), ..Default::default() }), None);
    }

    #[test]
    fn pencarian_untuk_server_tanpa_pembatas_isi() {
        use crate::search::SearchFilter;
        let q = |text: &str| search_query(&SearchFilter { text: text.into(), ..Default::default() }, true).map(|q| q.1);
        assert_eq!(q("Rapat OR idé").as_deref(), Some("<m:QueryString>rapat or idé</m:QueryString>"));
        assert_eq!(q(r#"subject:x a"b -c & <d>"#).as_deref(), Some("<m:QueryString>&quot;subject:x&quot; &quot;a b&quot; &quot;-c&quot; &quot;&lt;d&gt;&quot;</m:QueryString>"));
        assert_eq!(q("( &"), None);
        let (r, s) = search_query(&SearchFilter { text: "rapat".into(), from: Some("budi".into()), to: Some("ani".into()), ..Default::default() }, true).unwrap();
        assert!(!r.contains("ExtendedFieldURI") && !r.contains("item:Body") && r.contains("message:From") && r.contains("message:CcRecipients"), "{r}");
        assert_eq!(s, "<m:QueryString>rapat</m:QueryString>");
    }

    #[test]
    fn hasil_pencarian_per_folder() {
        let body = search_body(&("<r/>".into(), "<q/>".into()), &["F&1".into(), "F2".into()]);
        // Urutan elemen ditentukan skema EWS.
        let at = |v: &str| body.find(v).unwrap_or_else(|| panic!("{v}: {body}"));
        assert!(at("<m:IndexedPageItemView") < at("<r/>") && at("<r/>") < at("<m:SortOrder>") && at("</m:SortOrder>") < at(r#"<t:FolderId Id="F&amp;1"/><t:FolderId Id="F2"/>"#) && at("</m:ParentFolderIds>") < at("<q/>"));
        let xml = r#"<r><FindItemResponseMessage ResponseClass="Success"><RootFolder><Items><Message><ItemId Id="a"/><DateTimeReceived>2026-01-02T00:00:00Z</DateTimeReceived></Message><MeetingRequest><ItemId Id="b"/><DateTimeReceived>2026-01-01T00:00:00Z</DateTimeReceived></MeetingRequest></Items></RootFolder></FindItemResponseMessage><FindItemResponseMessage ResponseClass="Error"><MessageText>Tidak boleh</MessageText><ResponseCode>ErrorAccessDenied</ResponseCode></FindItemResponseMessage><FindItemResponseMessage ResponseClass="Success"><RootFolder><Items/></RootFolder></FindItemResponseMessage></r>"#;
        let hits = search_hits(&parse_tree(xml), &["F1".into(), "F2".into(), "F3".into()]);
        let hit = |at: &str, id: &str| (at.to_string(), "F1".to_string(), id.to_string());
        assert_eq!(hits, [Ok(vec![hit("2026-01-02T00:00:00Z", "a"), hit("2026-01-01T00:00:00Z", "b")]), Err(("ErrorAccessDenied".into(), "Tidak boleh".into())), Ok(vec![])]);
    }

    #[test]
    fn respons_error_di_pohon() {
        let root = parse_tree(r#"<R><M ResponseClass="Error"><MessageText>Tidak boleh</MessageText></M></R>"#);
        assert_eq!(tree_error(&root).as_deref(), Some("Tidak boleh"));
    }

    #[test]
    fn hostname_saja_dilengkapi() {
        assert_eq!(normalize_url("mail.contoh.test"), "https://mail.contoh.test/EWS/Exchange.asmx");
        assert_eq!(normalize_url("https://mail.contoh.test/"), "https://mail.contoh.test/EWS/Exchange.asmx");
        assert_eq!(normalize_url("https://x.test/ews/exchange.asmx"), "https://x.test/ews/exchange.asmx");
        assert_eq!(normalize_url("http://x.test"), "http://x.test/EWS/Exchange.asmx");
    }
}
