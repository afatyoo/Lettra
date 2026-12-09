//! Pengaturan server untuk akun IMAP/POP3 + SMTP: jenis keamanan, pencarian otomatis
//! (autoconfig, ISPDB, SRV) dan tes koneksi. Sinkronisasi email ada di modul lain.
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    /// TLS sejak awal koneksi (993, 995, 465).
    Tls,
    /// Koneksi biasa lalu ditingkatkan dengan STARTTLS/STLS (143, 110, 587).
    Starttls,
    /// Tanpa enkripsi. Hanya untuk server di jaringan sendiri.
    None,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Imap,
    Pop3,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ServerConf {
    pub host: String,
    pub port: u16,
    pub security: Security,
    pub username: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MailConf {
    pub protocol: Protocol,
    pub incoming: ServerConf,
    pub smtp: ServerConf,
    /// POP3: hapus email di server setelah diunduh. Bawaan: salinan tetap di server.
    #[serde(default)]
    pub pop_delete: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Discovered {
    pub conf: MailConf,
    /// "autoconfig", "ispdb", "srv" atau "guess".
    pub source: String,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TestResult {
    /// None berarti berhasil.
    pub incoming: Option<String>,
    pub smtp: Option<String>,
}

pub fn default_port(protocol: Protocol, security: Security) -> u16 {
    match (protocol, security) {
        (Protocol::Imap, Security::Tls) => 993,
        (Protocol::Imap, _) => 143,
        (Protocol::Pop3, Security::Tls) => 995,
        (Protocol::Pop3, _) => 110,
    }
}

pub fn default_smtp_port(security: Security) -> u16 {
    match security {
        Security::Tls => 465,
        Security::Starttls => 587,
        Security::None => 25,
    }
}

fn valid_host(host: &str) -> bool {
    !host.is_empty() && host.len() <= 253 && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']'))
}

pub fn validate(conf: &MailConf) -> Result<(), String> {
    let (i, o) = (&conf.incoming, &conf.smtp);
    let checks = [
        (!valid_host(i.host.trim()), "Alamat server penerimaan tidak valid"),
        (i.port == 0, "Port server penerimaan tidak valid"),
        (i.username.trim().is_empty(), "Nama pengguna server penerimaan harus diisi"),
        (!valid_host(o.host.trim()), "Alamat server pengiriman tidak valid"),
        (o.port == 0, "Port server pengiriman tidak valid"),
        (o.username.trim().is_empty(), "Nama pengguna server pengiriman harus diisi"),
    ];
    match checks.iter().find(|(bad, _)| *bad) {
        Some((_, msg)) => Err(msg.to_string()),
        None => Ok(()),
    }
}

/// Tebakan bila tidak ada informasi apa pun: mail.<domain> dengan port TLS.
pub fn guess(email: &str, domain: &str) -> MailConf {
    let host = format!("mail.{domain}");
    MailConf {
        protocol: Protocol::Imap,
        incoming: ServerConf { host: host.clone(), port: 993, security: Security::Tls, username: email.to_string() },
        smtp: ServerConf { host, port: 465, security: Security::Tls, username: email.to_string() },
        pop_delete: false,
    }
}

// ---------- autoconfig (format Thunderbird) ----------

#[derive(Deserialize, Debug)]
struct ClientConfig {
    #[serde(rename = "emailProvider")]
    provider: Option<Provider>,
}

#[derive(Deserialize, Debug)]
struct Provider {
    #[serde(rename = "incomingServer", default)]
    incoming: Vec<XmlServer>,
    #[serde(rename = "outgoingServer", default)]
    outgoing: Vec<XmlServer>,
}

#[derive(Deserialize, Debug)]
struct XmlServer {
    #[serde(rename = "@type")]
    kind: String,
    hostname: Option<String>,
    port: Option<u16>,
    #[serde(rename = "socketType")]
    socket_type: Option<String>,
    username: Option<String>,
}

fn fill(template: &str, email: &str) -> String {
    let local = email.split('@').next().unwrap_or(email);
    let domain = email.split('@').nth(1).unwrap_or("");
    template.replace("%EMAILADDRESS%", email).replace("%EMAILLOCALPART%", local).replace("%EMAILDOMAIN%", domain)
}

fn xml_security(s: Option<&str>) -> Option<Security> {
    match s?.to_ascii_uppercase().as_str() {
        "SSL" | "TLS" => Some(Security::Tls),
        "STARTTLS" => Some(Security::Starttls),
        "PLAIN" => Some(Security::None),
        _ => None,
    }
}

fn xml_server(s: &XmlServer, email: &str) -> Option<ServerConf> {
    let host = fill(s.hostname.as_deref()?, email);
    let security = xml_security(s.socket_type.as_deref())?;
    Some(ServerConf {
        host,
        port: s.port?,
        security,
        username: s.username.as_deref().map(|u| fill(u, email)).unwrap_or_else(|| email.to_string()),
    })
}

/// Pilih IMAP (lebih disukai) atau POP3, dan SMTP pertama yang terenkripsi bila ada.
pub fn parse_autoconfig(xml: &str, email: &str) -> Option<MailConf> {
    let cfg: ClientConfig = quick_xml::de::from_str(xml).ok()?;
    let p = cfg.provider?;
    let rank = |s: &ServerConf| match s.security {
        Security::Tls => 0,
        Security::Starttls => 1,
        Security::None => 2,
    };
    let best = |kind: &str, list: &[XmlServer]| {
        let mut v: Vec<ServerConf> = list.iter().filter(|s| s.kind.eq_ignore_ascii_case(kind)).filter_map(|s| xml_server(s, email)).collect();
        v.sort_by_key(rank);
        v.into_iter().next()
    };
    let (protocol, incoming) = match best("imap", &p.incoming) {
        Some(s) => (Protocol::Imap, s),
        None => (Protocol::Pop3, best("pop3", &p.incoming)?),
    };
    Some(MailConf { protocol, incoming, smtp: best("smtp", &p.outgoing)?, pop_delete: false })
}

async fn fetch_xml(url: &str) -> Option<String> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(6)).build().ok()?;
    let res = client.get(url).send().await.ok()?;
    if !res.status().is_success() {
        return None;
    }
    let body = res.text().await.ok()?;
    (body.len() < 200_000).then_some(body)
}

// ---------- SRV (RFC 6186 / 8314) ----------

fn srv_conf(target: &str, port: u16, security: Security, email: &str) -> Option<ServerConf> {
    // Target "." berarti layanan sengaja tidak tersedia.
    if target.is_empty() || target == "." || port == 0 {
        return None;
    }
    Some(ServerConf { host: target.to_string(), port, security, username: email.to_string() })
}

async fn srv_first(name: String, security: Security, email: &str) -> Option<ServerConf> {
    let mut list = crate::discovery::srv_lookup(&name).await;
    list.sort_by_key(|s| s.priority);
    list.iter().find_map(|s| srv_conf(&s.target, s.port, security, email))
}

async fn from_srv(email: &str, domain: &str) -> Option<MailConf> {
    let (imaps, imap, pop3s, pop3, subs, sub) = tokio::join!(
        srv_first(format!("_imaps._tcp.{domain}"), Security::Tls, email),
        srv_first(format!("_imap._tcp.{domain}"), Security::Starttls, email),
        srv_first(format!("_pop3s._tcp.{domain}"), Security::Tls, email),
        srv_first(format!("_pop3._tcp.{domain}"), Security::Starttls, email),
        srv_first(format!("_submissions._tcp.{domain}"), Security::Tls, email),
        srv_first(format!("_submission._tcp.{domain}"), Security::Starttls, email),
    );
    let (protocol, incoming) = match imaps.or(imap) {
        Some(s) => (Protocol::Imap, s),
        None => (Protocol::Pop3, pop3s.or(pop3)?),
    };
    Some(MailConf { protocol, incoming, smtp: subs.or(sub)?, pop_delete: false })
}

/// Cari pengaturan server: autoconfig milik domain, lalu ISPDB Thunderbird, lalu SRV, lalu tebakan.
/// Ke ISPDB hanya nama domain yang dikirim, bukan alamat email.
pub async fn discover(email: &str) -> Result<Discovered, String> {
    let email = email.trim().to_lowercase();
    let domain = crate::discovery::email_domain(&email)?;
    for url in [
        format!("https://autoconfig.{domain}/mail/config-v1.1.xml"),
        format!("https://{domain}/.well-known/autoconfig/mail/config-v1.1.xml"),
    ] {
        if let Some(conf) = fetch_xml(&url).await.and_then(|x| parse_autoconfig(&x, &email)) {
            return Ok(Discovered { conf, source: "autoconfig".into() });
        }
    }
    if let Some(conf) = fetch_xml(&format!("https://autoconfig.thunderbird.net/v1.1/{domain}")).await.and_then(|x| parse_autoconfig(&x, &email)) {
        return Ok(Discovered { conf, source: "ispdb".into() });
    }
    if let Some(conf) = from_srv(&email, &domain).await {
        return Ok(Discovered { conf, source: "srv".into() });
    }
    Ok(Discovered { conf: guess(&email, &domain), source: "guess".into() })
}

// ---------- koneksi ----------

pub fn tls_connector() -> Result<tokio_rustls::TlsConnector, String> {
    use rustls_platform_verifier::BuilderVerifierExt;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_platform_verifier()
        .map_err(|e| e.to_string())?
        .with_no_client_auth();
    Ok(tokio_rustls::TlsConnector::from(Arc::new(config)))
}

fn server_name(host: &str) -> Result<rustls::pki_types::ServerName<'static>, String> {
    rustls::pki_types::ServerName::try_from(host.trim_matches(|c| c == '[' || c == ']').to_string()).map_err(|_| "Alamat server tidak valid".to_string())
}

const CERT_ERROR: &str = "Sertifikat server tidak dipercaya. Sertifikat buatan sendiri atau nama server tidak cocok.";

fn is_cert_error(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    t.contains("certificate") || t.contains("unknownissuer")
}

/// Ubah error koneksi menjadi pesan yang bisa dipahami pengguna.
fn net_error(e: std::io::Error) -> String {
    let text = e.to_string();
    if is_cert_error(&text) {
        CERT_ERROR.into()
    } else if e.kind() == std::io::ErrorKind::ConnectionRefused {
        "Koneksi ditolak. Periksa alamat dan port server.".into()
    } else {
        format!("Tidak bisa terhubung: {text}")
    }
}

async fn tcp(host: &str, port: u16) -> Result<TcpStream, String> {
    let host = host.trim().trim_matches(|c| c == '[' || c == ']');
    match tokio::time::timeout(TIMEOUT, TcpStream::connect((host, port))).await {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(e)) => Err(net_error(e)),
        Err(_) => Err("Server tidak menjawab (waktu habis). Periksa alamat dan port.".into()),
    }
}

async fn tls<S: AsyncRead + AsyncWrite + Unpin>(host: &str, s: S) -> Result<tokio_rustls::client::TlsStream<S>, String> {
    let name = server_name(host.trim())?;
    match tokio::time::timeout(TIMEOUT, tls_connector()?.connect(name, s)).await {
        Ok(Ok(t)) => Ok(t),
        Ok(Err(e)) => Err(net_error(e)),
        Err(_) => Err("Negosiasi TLS kelamaan".into()),
    }
}

async fn with_timeout<T>(f: impl std::future::Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::time::timeout(TIMEOUT, f).await.map_err(|_| "Server tidak menjawab (waktu habis)".to_string())?
}

// ---------- IMAP ----------

/// Aliran koneksi apa pun (TLS atau biasa), supaya sesi IMAP punya satu jenis.
pub trait Io: AsyncRead + AsyncWrite + Unpin + Send + std::fmt::Debug {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + std::fmt::Debug> Io for T {}
pub type ImapSession = async_imap::Session<Box<dyn Io>>;

/// Gagal masuk: `auth` true berarti server menolak nama pengguna atau password.
#[derive(Debug)]
pub struct ConnectError {
    pub auth: bool,
    pub message: String,
}

impl From<String> for ConnectError {
    fn from(message: String) -> Self {
        ConnectError { auth: false, message }
    }
}

async fn imap_login(stream: Box<dyn Io>, user: &str, password: &str, greeted: bool) -> Result<ImapSession, ConnectError> {
    let mut client = async_imap::Client::new(stream);
    if !greeted {
        with_timeout(async { client.read_response().await.map_err(|e| e.to_string())?.ok_or_else(|| "Server IMAP menutup koneksi".to_string()) }).await?;
    }
    match tokio::time::timeout(TIMEOUT, client.login(user, password)).await {
        Err(_) => Err("Server tidak menjawab (waktu habis)".to_string().into()),
        Ok(Ok(s)) => Ok(s),
        Ok(Err((e, _))) => Err(match e {
            // Hanya penolakan kredensial yang berarti password salah; batas koneksi atau server
            // sibuk ([UNAVAILABLE], [LIMIT], [INUSE]) cukup dicoba lagi nanti.
            async_imap::error::Error::No(m) | async_imap::error::Error::Bad(m) => {
                let busy = ["[UNAVAILABLE]", "[LIMIT]", "[INUSE]", "[SERVERBUG]", "[CONTACTADMIN]"].iter().any(|c| m.to_ascii_uppercase().contains(c));
                ConnectError { auth: !busy, message: format!("Login IMAP ditolak: {}", m.trim()) }
            }
            other => format!("Login IMAP gagal: {other}").into(),
        }),
    }
}

pub async fn imap_connect(s: &ServerConf, password: &str) -> Result<ImapSession, ConnectError> {
    let host = s.host.trim();
    let plain = tcp(host, s.port).await?;
    match s.security {
        Security::Tls => imap_login(Box::new(tls(host, plain).await?), &s.username, password, false).await,
        Security::None => imap_login(Box::new(plain), &s.username, password, false).await,
        Security::Starttls => {
            let mut client = async_imap::Client::new(plain);
            with_timeout(async { client.read_response().await.map_err(|e| e.to_string())?.ok_or_else(|| "Server IMAP menutup koneksi".to_string()) }).await?;
            with_timeout(async { client.run_command_and_check_ok("STARTTLS", None).await.map_err(|e| format!("Server tidak mendukung STARTTLS: {e}")) }).await?;
            imap_login(Box::new(tls(host, client.into_inner()).await?), &s.username, password, true).await
        }
    }
}

pub async fn test_imap(s: &ServerConf, password: &str) -> Result<(), String> {
    let mut session = imap_connect(s, password).await.map_err(|e| e.message)?;
    let _ = session.logout().await;
    Ok(())
}

// ---------- POP3 ----------

pub struct Pop3<S> {
    io: BufReader<S>,
}

pub type Pop3Session = Pop3<Box<dyn Io>>;

impl<S: AsyncRead + AsyncWrite + Unpin> Pop3<S> {
    fn new(s: S) -> Self {
        Self { io: BufReader::new(s) }
    }

    async fn line(&mut self) -> Result<String, String> {
        let mut buf = Vec::new();
        let n = with_timeout(async { self.io.read_until(b'\n', &mut buf).await.map_err(|e| e.to_string()) }).await?;
        if n == 0 {
            return Err("Server POP3 menutup koneksi".into());
        }
        Ok(String::from_utf8_lossy(&buf).trim_end().to_string())
    }

    /// Baca satu jawaban; "-ERR" menjadi error berisi pesan server.
    async fn ok(&mut self) -> Result<String, String> {
        let l = self.line().await?;
        match l.strip_prefix("+OK") {
            Some(rest) => Ok(rest.trim().to_string()),
            None => Err(l.strip_prefix("-ERR").map(|m| m.trim().to_string()).unwrap_or(l)),
        }
    }

    pub async fn cmd(&mut self, c: &str) -> Result<String, String> {
        if c.contains('\r') || c.contains('\n') {
            return Err("Isian tidak boleh berisi baris baru".into());
        }
        let w = self.io.get_mut();
        with_timeout(async { w.write_all(format!("{c}\r\n").as_bytes()).await.map_err(|e| e.to_string()) }).await?;
        self.ok().await
    }

    /// Jawaban banyak baris sampai baris ".", dengan titik pembuka yang digandakan dikembalikan.
    pub async fn multiline(&mut self, c: &str, max: usize) -> Result<Vec<u8>, String> {
        self.cmd(c).await?;
        let mut out = Vec::new();
        loop {
            let mut buf = Vec::new();
            let n = with_timeout(async { self.io.read_until(b'\n', &mut buf).await.map_err(|e| e.to_string()) }).await?;
            if n == 0 {
                return Err("Server POP3 menutup koneksi".into());
            }
            if buf == b".\r\n" || buf == b".\n" {
                return Ok(out);
            }
            let line = if buf.starts_with(b"..") { &buf[1..] } else { &buf[..] };
            out.extend_from_slice(line);
            if out.len() > max {
                return Err("Email terlalu besar".into());
            }
        }
    }

    async fn login(&mut self, user: &str, password: &str) -> Result<(), ConnectError> {
        if [user, password].iter().any(|v| v.contains('\r') || v.contains('\n')) {
            return Err("Isian tidak boleh berisi baris baru".to_string().into());
        }
        let refused = |m: String| ConnectError { auth: true, message: format!("Login POP3 ditolak: {m}") };
        self.cmd(&format!("USER {user}")).await.map_err(refused)?;
        self.cmd(&format!("PASS {password}")).await.map_err(refused)?;
        Ok(())
    }

    pub async fn quit(&mut self) {
        let _ = self.cmd("QUIT").await;
    }
}

pub async fn pop3_connect(s: &ServerConf, password: &str) -> Result<Pop3Session, ConnectError> {
    let host = s.host.trim();
    let plain = tcp(host, s.port).await?;
    let mut p: Pop3Session = match s.security {
        Security::Tls => {
            let mut p = Pop3::new(Box::new(tls(host, plain).await?) as Box<dyn Io>);
            p.ok().await?;
            p
        }
        Security::None => {
            let mut p = Pop3::new(Box::new(plain) as Box<dyn Io>);
            p.ok().await?;
            p
        }
        Security::Starttls => {
            let mut p = Pop3::new(plain);
            p.ok().await?;
            p.cmd("STLS").await.map_err(|m| format!("Server tidak mendukung STLS: {m}"))?;
            Pop3::new(Box::new(tls(host, p.io.into_inner()).await?) as Box<dyn Io>)
        }
    };
    p.login(&s.username, password).await?;
    Ok(p)
}

pub async fn test_pop3(s: &ServerConf, password: &str) -> Result<(), String> {
    let mut p = pop3_connect(s, password).await.map_err(|e| e.message)?;
    p.quit().await;
    Ok(())
}

// ---------- SMTP ----------

pub fn smtp_transport(s: &ServerConf, password: &str) -> Result<lettre::AsyncSmtpTransport<lettre::Tokio1Executor>, String> {
    use lettre::transport::smtp::authentication::Credentials;
    use lettre::{AsyncSmtpTransport, Tokio1Executor};
    let host = s.host.trim();
    let builder = match s.security {
        Security::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(host),
        Security::Starttls => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host),
        Security::None => Ok(AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host)),
    }
    .map_err(|e| format!("Pengaturan SMTP tidak valid: {e}"))?;
    Ok(builder.port(s.port).timeout(Some(TIMEOUT)).credentials(Credentials::new(s.username.clone(), password.to_string())).build())
}

pub async fn test_smtp(s: &ServerConf, password: &str) -> Result<(), String> {
    let t = smtp_transport(s, password)?;
    match t.test_connection().await {
        Ok(true) => Ok(()),
        Ok(false) => Err("Server SMTP tidak menjawab".into()),
        Err(e) if is_cert_error(&e.to_string()) => Err(CERT_ERROR.into()),
        Err(e) if e.is_permanent() => Err(format!("Login SMTP ditolak: {e}")),
        Err(e) => Err(format!("SMTP gagal: {e}")),
    }
}

/// Tes server penerimaan dan pengiriman bersamaan. Password SMTP sama dengan penerimaan.
pub async fn test(conf: &MailConf, password: &str) -> Result<TestResult, String> {
    validate(conf)?;
    let incoming = async {
        match conf.protocol {
            Protocol::Imap => test_imap(&conf.incoming, password).await,
            Protocol::Pop3 => test_pop3(&conf.incoming, password).await,
        }
    };
    let (a, b) = tokio::join!(incoming, test_smtp(&conf.smtp, password));
    Ok(TestResult { incoming: a.err(), smtp: b.err() })
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0"?>
<clientConfig version="1.1">
  <emailProvider id="contoh.test">
    <domain>contoh.test</domain>
    <incomingServer type="pop3"><hostname>pop.contoh.test</hostname><port>995</port><socketType>SSL</socketType><username>%EMAILADDRESS%</username></incomingServer>
    <incomingServer type="imap"><hostname>imap.contoh.test</hostname><port>143</port><socketType>STARTTLS</socketType><username>%EMAILLOCALPART%</username></incomingServer>
    <incomingServer type="imap"><hostname>imap.contoh.test</hostname><port>993</port><socketType>SSL</socketType><username>%EMAILLOCALPART%</username></incomingServer>
    <outgoingServer type="smtp"><hostname>smtp.%EMAILDOMAIN%</hostname><port>587</port><socketType>STARTTLS</socketType><username>%EMAILADDRESS%</username></outgoingServer>
  </emailProvider>
</clientConfig>"#;

    #[test]
    fn autoconfig_memilih_imap_tls_dan_mengisi_placeholder() {
        let c = parse_autoconfig(XML, "budi@contoh.test").unwrap();
        assert_eq!(c.protocol, Protocol::Imap);
        assert_eq!(c.incoming, ServerConf { host: "imap.contoh.test".into(), port: 993, security: Security::Tls, username: "budi".into() });
        assert_eq!(c.smtp, ServerConf { host: "smtp.contoh.test".into(), port: 587, security: Security::Starttls, username: "budi@contoh.test".into() });
    }

    #[test]
    fn autoconfig_tanpa_imap_memakai_pop3_dan_isi_rusak_ditolak() {
        let pop = XML.replace("type=\"imap\"", "type=\"x\"");
        assert_eq!(parse_autoconfig(&pop, "a@contoh.test").unwrap().protocol, Protocol::Pop3);
        assert!(parse_autoconfig("<bukan xml", "a@contoh.test").is_none());
        let tanpa_smtp = XML.replace("type=\"smtp\"", "type=\"x\"");
        assert!(parse_autoconfig(&tanpa_smtp, "a@contoh.test").is_none());
    }

    #[test]
    fn srv_titik_berarti_tidak_tersedia() {
        assert!(srv_conf(".", 993, Security::Tls, "a@b.c").is_none());
        assert!(srv_conf("imap.b.c", 0, Security::Tls, "a@b.c").is_none());
        assert_eq!(srv_conf("imap.b.c", 993, Security::Tls, "a@b.c").unwrap().host, "imap.b.c");
    }

    #[test]
    fn port_bawaan_dan_validasi() {
        assert_eq!(default_port(Protocol::Imap, Security::Tls), 993);
        assert_eq!(default_port(Protocol::Imap, Security::Starttls), 143);
        assert_eq!(default_port(Protocol::Pop3, Security::Tls), 995);
        assert_eq!(default_port(Protocol::Pop3, Security::None), 110);
        assert_eq!(default_smtp_port(Security::Tls), 465);
        assert_eq!(default_smtp_port(Security::Starttls), 587);
        let mut c = guess("a@b.test", "b.test");
        assert!(validate(&c).is_ok());
        c.smtp.host = "bad host".into();
        assert_eq!(validate(&c).unwrap_err(), "Alamat server pengiriman tidak valid");
        c.smtp.host = "ok.test".into();
        c.incoming.username = " ".into();
        assert_eq!(validate(&c).unwrap_err(), "Nama pengguna server penerimaan harus diisi");
    }

    #[test]
    fn serde_memakai_nama_huruf_kecil() {
        let j = serde_json::to_value(guess("a@b.test", "b.test")).unwrap();
        assert_eq!(j["protocol"], "imap");
        assert_eq!(j["incoming"]["security"], "tls");
    }

    /// Server POP3 tiruan: STLS tidak diuji di sini, hanya alur USER/PASS dan pesan -ERR.
    #[tokio::test]
    async fn pop3_login_berhasil_dan_ditolak() {
        async fn server(ok: bool) -> u16 {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = l.local_addr().unwrap().port();
            tokio::spawn(async move {
                let (s, _) = l.accept().await.unwrap();
                let (r, mut w) = tokio::io::split(s);
                let mut r = BufReader::new(r);
                w.write_all(b"+OK siap\r\n").await.unwrap();
                let mut line = String::new();
                while r.read_line(&mut line).await.unwrap() > 0 {
                    let reply: &[u8] = if line.starts_with("PASS") && !ok { b"-ERR [AUTH] salah\r\n" } else { b"+OK\r\n" };
                    w.write_all(reply).await.unwrap();
                    if line.starts_with("QUIT") {
                        break;
                    }
                    line.clear();
                }
            });
            port
        }
        let conf = |port| ServerConf { host: "127.0.0.1".into(), port, security: Security::None, username: "u".into() };
        assert!(test_pop3(&conf(server(true).await), "p").await.is_ok());
        let e = test_pop3(&conf(server(false).await), "p").await.unwrap_err();
        assert_eq!(e, "Login POP3 ditolak: [AUTH] salah");
    }

    #[tokio::test]
    async fn pop3_menolak_baris_baru_di_isian() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            s.write_all(b"+OK\r\n").await.unwrap();
            tokio::time::sleep(Duration::from_secs(1)).await;
        });
        let c = ServerConf { host: "127.0.0.1".into(), port, security: Security::None, username: "u\r\nDELE 1".into() };
        assert_eq!(test_pop3(&c, "p").await.unwrap_err(), "Isian tidak boleh berisi baris baru");
    }

    #[tokio::test]
    async fn port_tertutup_memberi_pesan_jelas() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        let c = ServerConf { host: "127.0.0.1".into(), port, security: Security::None, username: "u".into() };
        assert_eq!(test_imap(&c, "p").await.unwrap_err(), "Koneksi ditolak. Periksa alamat dan port server.");
    }

    /// Uji ke server sungguhan: LETTRA_LIVE_HOST=host cargo test live_ -- --ignored --nocapture
    #[tokio::test]
    #[ignore = "butuh server sungguhan"]
    async fn live_server() {
        let host = std::env::var("LETTRA_LIVE_HOST").unwrap();
        let user = std::env::var("LETTRA_LIVE_USER").unwrap_or_else(|_| "uji@lettra.invalid".into());
        let pass = std::env::var("LETTRA_LIVE_PASS").unwrap_or_else(|_| "salah".into());
        let s = |port, security| ServerConf { host: host.clone(), port, security, username: user.clone() };
        for (name, port, sec) in [("imap", 993, Security::Tls), ("imap", 143, Security::Starttls), ("pop3", 995, Security::Tls), ("pop3", 110, Security::Starttls)] {
            let r = if name == "imap" { test_imap(&s(port, sec), &pass).await } else { test_pop3(&s(port, sec), &pass).await };
            println!("{name} {port}: {r:?}");
        }
        for (port, sec) in [(465, Security::Tls), (587, Security::Starttls)] {
            println!("smtp {port}: {:?}", test_smtp(&s(port, sec), &pass).await);
        }
    }

    #[tokio::test]
    #[ignore = "butuh internet"]
    async fn live_discover() {
        for email in ["someone@gmail.com", "someone@fastmail.com", "someone@excellent.co.id"] {
            println!("{email}: {:?}", discover(email).await);
        }
    }
}
