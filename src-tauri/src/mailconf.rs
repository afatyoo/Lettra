//! Pengaturan server untuk akun IMAP/POP3 + SMTP: jenis keamanan, pencarian otomatis
//! (autoconfig, ISPDB, SRV) dan tes koneksi. Sinkronisasi email ada di modul lain.
use lettre::transport::smtp::client::AsyncSmtpConnection;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, ReadBuf};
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
    /// Exchange Web Services. Server penerimaan = host dari `ews_url`; SMTP tidak dipakai.
    Ews,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ServerConf {
    pub host: String,
    pub port: u16,
    pub security: Security,
    pub username: String,
    /// Sertifikat buatan sendiri yang dipercaya pengguna (DER, base64). Hanya sertifikat persis
    /// ini yang diterima selain sertifikat yang sah menurut sistem.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_cert: Option<String>,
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
    /// Alamat EWS lengkap, mis. https://mail.contoh.test/EWS/Exchange.asmx (akun Exchange).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ews_url: Option<String>,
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

fn valid_host(host: &str) -> bool {
    !host.is_empty() && host.len() <= 253 && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']'))
}

pub fn validate(conf: &MailConf) -> Result<(), String> {
    if conf.protocol == Protocol::Ews {
        let ok = conf.ews_url.as_deref().and_then(|u| url::Url::parse(&crate::ews::normalize_url(u)).ok()).map(|u| u.scheme() == "https" && u.host_str().is_some()).unwrap_or(false);
        if !ok {
            return Err("Alamat EWS harus https://".into());
        }
        if conf.incoming.username.trim().is_empty() {
            return Err("Nama pengguna server penerimaan harus diisi".into());
        }
        return Ok(());
    }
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
        incoming: ServerConf { host: host.clone(), port: 993, security: Security::Tls, username: email.to_string(), pinned_cert: None },
        smtp: ServerConf { host, port: 465, security: Security::Tls, username: email.to_string(), pinned_cert: None },
        pop_delete: false,
        ews_url: None,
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
        pinned_cert: None,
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
    Some(MailConf { protocol, incoming, smtp: best("smtp", &p.outgoing)?, pop_delete: false, ews_url: None })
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
    Some(ServerConf { host: target.to_string(), port, security, username: email.to_string(), pinned_cert: None })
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
    Some(MailConf { protocol, incoming, smtp: subs.or(sub)?, pop_delete: false, ews_url: None })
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

/// Terima sertifikat yang sah menurut sistem, atau sertifikat persis yang di-pin pengguna.
#[derive(Debug)]
struct PinnedVerifier {
    inner: Arc<rustls_platform_verifier::Verifier>,
    pin: Option<Vec<u8>>,
    /// Hanya untuk mengambil sertifikat yang mau ditunjukkan: terima apa saja, tanpa mengirim data.
    capture: Option<Arc<std::sync::Mutex<Option<Vec<u8>>>>>,
}

impl rustls::client::danger::ServerCertVerifier for PinnedVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        intermediates: &[rustls::pki_types::CertificateDer<'_>],
        server_name: &rustls::pki_types::ServerName<'_>,
        ocsp: &[u8],
        now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        if let Some(c) = &self.capture {
            *c.lock().unwrap_or_else(|p| p.into_inner()) = Some(end_entity.as_ref().to_vec());
            return Ok(rustls::client::danger::ServerCertVerified::assertion());
        }
        if self.pin.as_deref() == Some(end_entity.as_ref()) {
            return Ok(rustls::client::danger::ServerCertVerified::assertion());
        }
        self.inner.verify_server_cert(end_entity, intermediates, server_name, ocsp, now)
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &rustls::pki_types::CertificateDer<'_>, d: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(m, c, d)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &rustls::pki_types::CertificateDer<'_>, d: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

fn decode_pin(pin: Option<&str>) -> Result<Option<Vec<u8>>, String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    pin.map(|p| STANDARD.decode(p.trim()).map_err(|_| "Sertifikat yang dipercaya rusak".to_string())).transpose()
}

fn connector_with(pin: Option<Vec<u8>>, capture: Option<Arc<std::sync::Mutex<Option<Vec<u8>>>>>) -> Result<tokio_rustls::TlsConnector, String> {
    Ok(tokio_rustls::TlsConnector::from(Arc::new(client_config_with(pin, capture)?)))
}

/// Konfigurasi TLS untuk HTTPS (EWS): sertifikat sistem, atau sertifikat yang di-pin.
pub fn client_config(pin: Option<&str>) -> Result<rustls::ClientConfig, String> {
    client_config_with(decode_pin(pin)?, None)
}

fn client_config_with(pin: Option<Vec<u8>>, capture: Option<Arc<std::sync::Mutex<Option<Vec<u8>>>>>) -> Result<rustls::ClientConfig, String> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let inner = Arc::new(rustls_platform_verifier::Verifier::new(provider.clone()).map_err(|e| e.to_string())?);
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedVerifier { inner, pin, capture }))
        .with_no_client_auth();
    Ok(config)
}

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

pub const CERT_ERROR: &str = "Sertifikat server tidak dipercaya. Sertifikat buatan sendiri atau nama server tidak cocok.";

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

pub(crate) async fn tcp(host: &str, port: u16) -> Result<TcpStream, String> {
    let host = host.trim().trim_matches(|c| c == '[' || c == ']');
    match tokio::time::timeout(TIMEOUT, TcpStream::connect((host, port))).await {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(e)) => Err(net_error(e)),
        Err(_) => Err("Server tidak menjawab (waktu habis). Periksa alamat dan port.".into()),
    }
}

pub(crate) async fn tls<S: AsyncRead + AsyncWrite + Unpin>(host: &str, pin: Option<&str>, s: S) -> Result<tokio_rustls::client::TlsStream<S>, String> {
    let name = server_name(host.trim())?;
    let connector = match decode_pin(pin)? {
        Some(p) => connector_with(Some(p), None)?,
        None => tls_connector()?,
    };
    match tokio::time::timeout(TIMEOUT, connector.connect(name, s)).await {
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
pub type ImapSession = async_imap::Session<Guard>;

/// Lama tanpa satu byte pun bergerak sebelum koneksi IMAP dianggap mati.
const STALL: Duration = Duration::from_secs(60);

#[cfg(test)]
static TEST_STALL_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(test)]
pub fn set_stall(d: Duration) {
    TEST_STALL_MS.store(d.as_millis() as u64, std::sync::atomic::Ordering::SeqCst);
}

fn stall() -> Duration {
    #[cfg(test)]
    if let ms @ 1.. = TEST_STALL_MS.load(std::sync::atomic::Ordering::SeqCst) {
        return Duration::from_millis(ms);
    }
    STALL
}

/// Pesan galat untuk email yang daftar bagiannya bertumpuk terlalu dalam.
pub const TOO_DEEP: &str = "Susunan email terlalu dalam";

/// Kedalaman tanda kurung di jawaban IMAP. Pustaka IMAP mengurainya secara rekursif, jadi email jahat dengan ratusan
/// lapis menghabiskan stack dan menjatuhkan aplikasi. Isi literal dan teks dalam tanda kutip tidak dihitung.
#[derive(Debug, Default)]
struct Depth {
    open: u32,
    quoted: bool,
    escaped: bool,
    /// Sisa byte literal yang sedang lewat.
    literal: u64,
    /// Angka di dalam `{…}` yang mungkin menjadi awal literal.
    size: Option<u64>,
}

impl Depth {
    const MAX: u32 = 40;

    /// `false`: terlalu dalam.
    fn feed(&mut self, mut data: &[u8]) -> bool {
        while let Some((&b, rest)) = data.split_first() {
            if self.literal > 0 {
                let n = self.literal.min(data.len() as u64);
                self.literal -= n;
                data = &data[n as usize..];
                continue;
            }
            data = rest;
            match b {
                b'\n' => {
                    // Setelah literal, jawabannya masih berlanjut.
                    match self.size.take() {
                        Some(n) => self.literal = n,
                        None => self.open = 0,
                    }
                    (self.quoted, self.escaped) = (false, false);
                }
                _ if self.escaped => self.escaped = false,
                b'\\' if self.quoted => self.escaped = true,
                b'"' => (self.quoted, self.size) = (!self.quoted, None),
                _ if self.quoted => {}
                b'{' => self.size = Some(0),
                b'0'..=b'9' => self.size = self.size.map(|n| n.saturating_mul(10).saturating_add((b - b'0').into())),
                b'}' | b'+' | b'\r' => {}
                b'(' => {
                    (self.open, self.size) = (self.open + 1, None);
                    if self.open > Self::MAX {
                        return false;
                    }
                }
                b')' => (self.open, self.size) = (self.open.saturating_sub(1), None),
                _ => self.size = None,
            }
        }
        true
    }
}

/// Penjaga koneksi IMAP. Koneksi yang diam terlalu lama atau ditutup server menjadi error; tanpa ini
/// sinkron bisa menunggu selamanya, dan daftar UID yang terpotong dikira lengkap sehingga email lokal dihapus.
#[derive(Debug)]
pub struct Guard {
    io: Box<dyn Io>,
    limit: Duration,
    timer: Option<Pin<Box<tokio::time::Sleep>>>,
    broken: bool,
    depth: Depth,
}

impl Guard {
    pub fn new(io: Box<dyn Io>) -> Self {
        Guard { io, limit: stall(), timer: None, broken: false, depth: Depth::default() }
    }

    /// Koneksi pernah gagal, jadi tidak boleh dipakai lagi.
    pub fn broken(&self) -> bool {
        self.broken
    }

    /// IDLE memang menunggu lama tanpa data: beri batas sendiri. `None` kembali ke batas biasa.
    pub fn wait_up_to(&mut self, limit: Option<Duration>) {
        self.limit = limit.unwrap_or_else(stall);
        self.timer = None;
    }

    fn watch<T>(&mut self, cx: &mut Context<'_>, got: Poll<std::io::Result<T>>) -> Poll<std::io::Result<T>> {
        match got {
            Poll::Ready(r) => {
                self.timer = None;
                self.broken |= r.is_err();
                Poll::Ready(r)
            }
            Poll::Pending => {
                let limit = self.limit;
                let timer = self.timer.get_or_insert_with(|| Box::pin(tokio::time::sleep(limit)));
                std::task::ready!(timer.as_mut().poll(cx));
                self.timer = None;
                self.broken = true;
                Poll::Ready(Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "Server tidak menjawab (waktu habis)")))
            }
        }
    }
}

impl AsyncRead for Guard {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        let (before, room) = (buf.filled().len(), buf.remaining());
        let mut got = Pin::new(&mut self.io).poll_read(cx, buf);
        if matches!(got, Poll::Ready(Ok(()))) && room > 0 && buf.filled().len() == before {
            got = Poll::Ready(Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "Server IMAP menutup koneksi")));
        } else if matches!(got, Poll::Ready(Ok(()))) && !self.depth.feed(&buf.filled()[before..]) {
            got = Poll::Ready(Err(std::io::Error::new(std::io::ErrorKind::InvalidData, TOO_DEEP)));
        }
        self.watch(cx, got)
    }
}

impl AsyncWrite for Guard {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<std::io::Result<usize>> {
        // Setelah satu error, pustaka IMAP bisa menganggap perintah berikutnya selesai tanpa jawaban
        // (folder tampak kosong). Koneksi yang rusak menolak perintah apa pun.
        if self.broken {
            return Poll::Ready(Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "Koneksi IMAP terputus")));
        }
        let got = Pin::new(&mut self.io).poll_write(cx, data);
        self.watch(cx, got)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let got = Pin::new(&mut self.io).poll_flush(cx);
        self.watch(cx, got)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let got = Pin::new(&mut self.io).poll_shutdown(cx);
        self.watch(cx, got)
    }
}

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
    let mut client = async_imap::Client::new(Guard::new(stream));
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
        Security::Tls => imap_login(Box::new(tls(host, s.pinned_cert.as_deref(), plain).await?), &s.username, password, false).await,
        Security::None => imap_login(Box::new(plain), &s.username, password, false).await,
        Security::Starttls => {
            let mut client = async_imap::Client::new(plain);
            with_timeout(async { client.read_response().await.map_err(|e| e.to_string())?.ok_or_else(|| "Server IMAP menutup koneksi".to_string()) }).await?;
            with_timeout(async { client.run_command_and_check_ok("STARTTLS", None).await.map_err(|e| format!("Server tidak mendukung STARTTLS: {e}")) }).await?;
            imap_login(Box::new(tls(host, s.pinned_cert.as_deref(), client.into_inner()).await?), &s.username, password, true).await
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
    pub(crate) fn new(s: S) -> Self {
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
        let mut over = false;
        loop {
            let mut buf = Vec::new();
            let n = with_timeout(async { self.io.read_until(b'\n', &mut buf).await.map_err(|e| e.to_string()) }).await?;
            if n == 0 {
                return Err("Server POP3 menutup koneksi".into());
            }
            if buf == b".\r\n" || buf == b".\n" {
                return if over { Err("Email terlalu besar".into()) } else { Ok(out) };
            }
            if over {
                continue;
            }
            let line = if buf.starts_with(b"..") { &buf[1..] } else { &buf[..] };
            out.extend_from_slice(line);
            if out.len() > max {
                // Sisanya tetap dibaca tanpa disimpan, supaya perintah berikutnya tidak menerima potongan email ini.
                over = true;
                out = Vec::new();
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

    /// Server baru menjalankan DELE setelah QUIT dijawab OK.
    pub async fn quit(&mut self) -> Result<(), String> {
        self.cmd("QUIT").await.map(|_| ())
    }
}

pub async fn pop3_connect(s: &ServerConf, password: &str) -> Result<Pop3Session, ConnectError> {
    let host = s.host.trim();
    let plain = tcp(host, s.port).await?;
    let mut p: Pop3Session = match s.security {
        Security::Tls => {
            let mut p = Pop3::new(Box::new(tls(host, s.pinned_cert.as_deref(), plain).await?) as Box<dyn Io>);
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
            Pop3::new(Box::new(tls(host, s.pinned_cert.as_deref(), p.io.into_inner()).await?) as Box<dyn Io>)
        }
    };
    p.login(&s.username, password).await?;
    Ok(p)
}

pub async fn test_pop3(s: &ServerConf, password: &str) -> Result<(), String> {
    let mut p = pop3_connect(s, password).await.map_err(|e| e.message)?;
    let _ = p.quit().await;
    Ok(())
}

// ---------- sertifikat ----------

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CertInfo {
    /// DER base64, disimpan sebagai `pinned_cert` bila pengguna memercayainya.
    pub der: String,
    /// SHA-256 dalam heksadesimal berpasangan, untuk dicocokkan dengan admin server.
    pub fingerprint: String,
}

pub fn fingerprint(der: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(der).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

async fn read_line<S: AsyncRead + Unpin>(r: &mut BufReader<S>) -> Result<String, String> {
    let mut l = String::new();
    with_timeout(async { r.read_line(&mut l).await.map_err(|e| e.to_string()) }).await?;
    Ok(l)
}

/// Ambil sertifikat server tanpa memeriksanya, untuk ditunjukkan ke pengguna. Tidak ada login.
/// `kind`: "imap", "pop3" atau "smtp" (menentukan cara STARTTLS).
pub async fn fetch_cert(s: &ServerConf, kind: &str) -> Result<CertInfo, String> {
    let host = s.host.trim();
    let plain = tcp(host, s.port).await?;
    let stream = match s.security {
        Security::None => return Err("Server ini tidak memakai enkripsi".into()),
        Security::Tls => plain,
        Security::Starttls => {
            let mut r = BufReader::new(plain);
            read_line(&mut r).await?;
            let cmd: &[u8] = match kind {
                "imap" => b"a1 STARTTLS\r\n",
                "pop3" => b"STLS\r\n",
                _ => {
                    r.get_mut().write_all(b"EHLO lettra\r\n").await.map_err(|e| e.to_string())?;
                    // Baca balasan EHLO sampai baris terakhir ("250 ").
                    loop {
                        let l = read_line(&mut r).await?;
                        if l.is_empty() || l.as_bytes().get(3) != Some(&b'-') {
                            break;
                        }
                    }
                    b"STARTTLS\r\n"
                }
            };
            r.get_mut().write_all(cmd).await.map_err(|e| e.to_string())?;
            loop {
                let l = read_line(&mut r).await?;
                if l.is_empty() {
                    return Err("Server menutup koneksi".into());
                }
                let up = l.to_ascii_uppercase();
                if up.starts_with("A1 OK") || up.starts_with("+OK") || up.starts_with("220") {
                    break;
                }
                if up.starts_with("A1 ") || up.starts_with("-ERR") || up.starts_with('5') || up.starts_with('4') {
                    let m = l.trim();
                    return Err(format!("Server menolak STARTTLS: {m}"));
                }
            }
            r.into_inner()
        }
    };
    let seen = Arc::new(std::sync::Mutex::new(None));
    let name = server_name(host)?;
    let _ = tokio::time::timeout(TIMEOUT, connector_with(None, Some(seen.clone()))?.connect(name, stream)).await;
    let der = seen.lock().unwrap_or_else(|p| p.into_inner()).take().ok_or("Sertifikat server tidak terbaca")?;
    use base64::{Engine, engine::general_purpose::STANDARD};
    Ok(CertInfo { fingerprint: fingerprint(&der), der: STANDARD.encode(&der) })
}

// ---------- SMTP ----------

/// Batas menyambung sampai selesai login. Ada server yang sengaja lambat menyapa.
const SMTP_LOGIN: Duration = Duration::from_secs(if cfg!(test) { 5 } else { 60 });

/// Kegagalan SMTP: `permanent` berarti ditolak server (jangan dicoba ulang otomatis).
#[derive(Debug)]
pub struct SmtpFail {
    pub permanent: bool,
    pub message: String,
}

impl From<String> for SmtpFail {
    fn from(message: String) -> Self {
        SmtpFail { permanent: false, message }
    }
}

/// Galat "client" berarti email ini tidak bisa diterima server sama sekali (misalnya alamat ber-Unicode).
fn smtp_fail(e: lettre::transport::smtp::Error) -> SmtpFail {
    SmtpFail { permanent: e.is_permanent() || e.is_client(), message: e.to_string() }
}

fn login_fail(e: lettre::transport::smtp::Error) -> SmtpFail {
    let f = smtp_fail(e);
    if f.permanent { SmtpFail { message: format!("Login SMTP ditolak: {}", f.message), ..f } } else { f }
}

/// Aliran TLS milik Lettra untuk lettre (lettre butuh trait-nya sendiri).
/// Isian kedua dibaca lebih dulu: lettre selalu menunggu sapaan, padahal setelah STARTTLS server tidak menyapa lagi.
#[derive(Debug)]
struct SmtpTls(tokio_rustls::client::TlsStream<TcpStream>, &'static [u8]);

impl AsyncRead for SmtpTls {
    fn poll_read(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>, buf: &mut tokio::io::ReadBuf<'_>) -> std::task::Poll<std::io::Result<()>> {
        if !self.1.is_empty() {
            let (now, later) = self.1.split_at(self.1.len().min(buf.remaining()));
            buf.put_slice(now);
            self.1 = later;
            return std::task::Poll::Ready(Ok(()));
        }
        std::pin::Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl AsyncWrite for SmtpTls {
    fn poll_write(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>, buf: &[u8]) -> std::task::Poll<std::io::Result<usize>> {
        std::pin::Pin::new(&mut self.0).poll_write(cx, buf)
    }
    fn poll_flush(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

impl lettre::transport::smtp::client::AsyncTokioStream for SmtpTls {
    fn peer_addr(&self) -> std::io::Result<std::net::SocketAddr> {
        self.0.get_ref().0.peer_addr()
    }
}

/// Koneksi SMTP yang sudah login. Server yang diam tidak boleh menahan antrean selamanya.
pub async fn smtp_open(s: &ServerConf, password: &str) -> Result<AsyncSmtpConnection, SmtpFail> {
    let login = async { if s.pinned_cert.is_some() { pinned_login(s, password).await } else { plain_login(s, password).await } };
    tokio::time::timeout(SMTP_LOGIN, login).await.unwrap_or_else(|_| Err("Server SMTP tidak menjawab".to_string().into()))
}

async fn plain_login(s: &ServerConf, password: &str) -> Result<AsyncSmtpConnection, SmtpFail> {
    use lettre::transport::smtp::authentication::{Credentials, DEFAULT_MECHANISMS};
    use lettre::transport::smtp::client::TlsParameters;
    use lettre::transport::smtp::extension::ClientId;
    let (host, me) = (s.host.trim(), ClientId::default());
    let params = || TlsParameters::new(host.to_string()).map_err(|e| format!("Pengaturan SMTP tidak valid: {e}"));
    // Di tahap ini emailnya belum dikirim, jadi kegagalan selain login selalu boleh dicoba lagi.
    let fail = |e: lettre::transport::smtp::Error| SmtpFail { permanent: false, message: if is_cert_error(&e.to_string()) { CERT_ERROR.into() } else { e.to_string() } };
    let wrap = if s.security == Security::Tls { Some(params()?) } else { None };
    let mut c = AsyncSmtpConnection::connect_tokio1((host, s.port), Some(TIMEOUT), &me, wrap, None).await.map_err(fail)?;
    if s.security == Security::Starttls {
        c.starttls(params()?, &me).await.map_err(fail)?;
    }
    c.auth(DEFAULT_MECHANISMS, &Credentials::new(s.username.clone(), password.to_string())).await.map_err(login_fail)?;
    Ok(c)
}

async fn pinned_login(s: &ServerConf, password: &str) -> Result<AsyncSmtpConnection, SmtpFail> {
    use lettre::transport::smtp::authentication::{Credentials, Mechanism};
    use lettre::transport::smtp::extension::ClientId;
    let host = s.host.trim();
    let plain = tcp(host, s.port).await?;
    let plain = match s.security {
        Security::None => return Err("Server ini tidak memakai enkripsi".to_string().into()),
        Security::Tls => plain,
        Security::Starttls => {
            let mut r = BufReader::new(plain);
            let last = |l: &str| l.is_empty() || l.as_bytes().get(3) != Some(&b'-');
            while !last(&read_line(&mut r).await?) {}
            r.get_mut().write_all(b"EHLO lettra\r\n").await.map_err(|e| e.to_string())?;
            while !last(&read_line(&mut r).await?) {}
            r.get_mut().write_all(b"STARTTLS\r\n").await.map_err(|e| e.to_string())?;
            let l = read_line(&mut r).await?;
            if !l.starts_with("220") {
                return Err(format!("Server tidak mendukung STARTTLS: {}", l.trim()).into());
            }
            r.into_inner()
        }
    };
    let stream = tls(host, s.pinned_cert.as_deref(), plain).await?;
    let mut c = AsyncSmtpConnection::connect_with_transport(Box::new(SmtpTls(stream, if s.security == Security::Starttls { b"220 siap\r\n" } else { b"" })), &ClientId::Domain("lettra".into())).await.map_err(smtp_fail)?;
    c.auth(&[Mechanism::Plain, Mechanism::Login], &Credentials::new(s.username.clone(), password.to_string())).await.map_err(login_fail)?;
    Ok(c)
}

/// Serahkan satu email mentah lewat koneksi yang sudah login. Batasnya longgar: server boleh 10 menit memeriksa isi email.
pub async fn smtp_send(c: &mut AsyncSmtpConnection, envelope: &lettre::address::Envelope, raw: &[u8]) -> Result<(), SmtpFail> {
    let limit = Duration::from_secs(600 + raw.len() as u64 / 20_000);
    tokio::time::timeout(limit, c.send(envelope, raw)).await.map_err(|_| "Server SMTP tidak menjawab".to_string())?.map_err(smtp_fail)?;
    let _ = tokio::time::timeout(Duration::from_secs(3), c.quit()).await;
    Ok(())
}

pub async fn test_smtp(s: &ServerConf, password: &str) -> Result<(), String> {
    let mut c = smtp_open(s, password).await.map_err(|e| if e.permanent || e.message == CERT_ERROR || s.pinned_cert.is_some() { e.message } else { format!("SMTP gagal: {}", e.message) })?;
    let _ = tokio::time::timeout(Duration::from_secs(3), c.quit()).await;
    Ok(())
}

/// Tes server penerimaan dan pengiriman bersamaan. Password SMTP sama dengan penerimaan.
pub async fn test(conf: &MailConf, password: &str) -> Result<TestResult, String> {
    validate(conf)?;
    if conf.protocol == Protocol::Ews {
        return Ok(TestResult { incoming: crate::ews::test(conf, password).await.err(), smtp: None });
    }
    let incoming = async {
        match conf.protocol {
            Protocol::Imap => test_imap(&conf.incoming, password).await,
            Protocol::Pop3 => test_pop3(&conf.incoming, password).await,
            Protocol::Ews => Ok(()),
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
        assert_eq!(c.incoming, ServerConf { host: "imap.contoh.test".into(), port: 993, security: Security::Tls, username: "budi".into(), pinned_cert: None });
        assert_eq!(c.smtp, ServerConf { host: "smtp.contoh.test".into(), port: 587, security: Security::Starttls, username: "budi@contoh.test".into(), pinned_cert: None });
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
    fn validasi_server() {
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
        let conf = |port| ServerConf { host: "127.0.0.1".into(), port, security: Security::None, username: "u".into(), pinned_cert: None };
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
        let c = ServerConf { host: "127.0.0.1".into(), port, security: Security::None, username: "u\r\nDELE 1".into(), pinned_cert: None };
        assert_eq!(test_pop3(&c, "p").await.unwrap_err(), "Isian tidak boleh berisi baris baru");
    }

    #[test]
    fn kedalaman_jawaban_imap_dihitung_tanpa_isi_literal() {
        let deep = "(".repeat(200);
        let fed = |parts: &[&str]| {
            let mut d = Depth::default();
            parts.iter().all(|p| d.feed(p.as_bytes()))
        };
        assert!(!fed(&["* 1 FETCH (BODYSTRUCTURE ", &deep[..60], &deep[..60]]));
        // Isi email dan subjek boleh berisi kurung sebanyak apa pun, terpotong di mana pun.
        assert!(fed(&["* 1 FETCH (BODY[] {2", "05}\r", "\n", &deep, "\r\nabc)\r\n* 2 FETCH (X \"a\\\"", &deep, "\")\r\n"]));
        assert!(!fed(&["* 1 FETCH (BODY[] {3}\r\nabc ", &deep]));
        // Kurung yang tidak ditutup di satu baris tidak terbawa ke baris berikutnya.
        assert!(fed(&["* OK (((\r\n"; 90]));
    }

    #[tokio::test]
    async fn port_tertutup_memberi_pesan_jelas() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        let c = ServerConf { host: "127.0.0.1".into(), port, security: Security::None, username: "u".into(), pinned_cert: None };
        assert_eq!(test_imap(&c, "p").await.unwrap_err(), "Koneksi ditolak. Periksa alamat dan port server.");
    }

    /// Uji ke server sungguhan: LETTRA_LIVE_HOST=host cargo test live_ -- --ignored --nocapture
    #[tokio::test]
    #[ignore = "butuh server sungguhan"]
    async fn live_server() {
        let host = std::env::var("LETTRA_LIVE_HOST").unwrap();
        let user = std::env::var("LETTRA_LIVE_USER").unwrap_or_else(|_| "uji@lettra.invalid".into());
        let pass = std::env::var("LETTRA_LIVE_PASS").unwrap_or_else(|_| "salah".into());
        let s = |port, security| ServerConf { host: host.clone(), port, security, username: user.clone(), pinned_cert: None };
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

    /// LETTRA_PIN_HOST=192.168.10.31 cargo test live_pin -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn live_pin() {
        let host = std::env::var("LETTRA_PIN_HOST").unwrap();
        let ports: Vec<(u16, &str)> = std::env::var("LETTRA_PIN_PORTS").map(|p| { let v: Vec<u16> = p.split(',').filter_map(|x| x.parse().ok()).collect(); vec![(v[0], "imap"), (v[1], "smtp")] }).unwrap_or(vec![(993, "imap"), (465, "smtp")]);
        for (port, kind) in ports {
            let mut c = ServerConf { host: host.clone(), port, security: Security::Tls, username: "nobody@lettra.test".into(), pinned_cert: None };
            let before = if kind == "imap" { test_imap(&c, "salah").await } else { test_smtp(&c, "salah").await };
            let cert = fetch_cert(&c, kind).await.unwrap();
            c.pinned_cert = Some(cert.der.clone());
            let after = if kind == "imap" { test_imap(&c, "salah").await } else { test_smtp(&c, "salah").await };
            println!("{kind} {port}\n  sidik jari {}\n  tanpa pin: {before:?}\n  dengan pin: {after:?}", cert.fingerprint);
            assert_eq!(before.unwrap_err(), CERT_ERROR);
            assert_ne!(after.unwrap_err(), CERT_ERROR);
        }
    }
}
