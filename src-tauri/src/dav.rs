//! Kontak dan kalender akun IMAP lewat CardDAV dan CalDAV: pencarian server, sinkron, dan kirim perubahan kontak.
//! Perubahan acara dikirim dari `dav_events.rs`.
//! Password email hanya dikirim ke server milik akun itu, atau host yang sudah disetujui pengguna.
use crate::account::Active;
use crate::auth::token_store;
use crate::calendar::Calendar;
use crate::contacts::{Contact, ContactInput};
use crate::discovery::{email_domain, is_loopback, srv_lookup};
use crate::ews::{esc, parse_tree, Node};
use crate::jmap::Error;
use crate::store::Store;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;
use url::Url;

const STATE: &str = "dav";
const TIMEOUT: Duration = Duration::from_secs(30);
/// Pencarian server tidak boleh menahan sinkron email lama-lama.
const DISCOVERY: Duration = Duration::from_secs(25);
const BATCH: usize = 50;
const EVERY: u64 = 5;
const NS: &str = r#"xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav" xmlns:a="urn:ietf:params:xml:ns:carddav" xmlns:s="http://calendarserver.org/ns/" xmlns:i="http://apple.com/ns/ical/""#;

pub const READ_ONLY: &str = "Kalender di server ini hanya bisa dibaca";
const CONTACTS_READ_ONLY: &str = "Buku alamat di server ini hanya bisa dibaca";
pub(crate) const VCARD: &str = "text/vcard";
pub(crate) const ICS: &str = "text/calendar";
/// Buku alamat untuk kontak baru; kosong bila tidak ada yang boleh ditulis.
pub(crate) const WRITE_BOOK: &str = "dav.book";

/// Hasil pencarian dan pilihan pengguna, disimpan di cache akun.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DavState {
    pub calendar: Option<String>,
    pub contacts: Option<String>,
    /// Alamat yang diisi pengguna.
    pub url: Option<String>,
    /// Nama pengguna terpisah; password-nya di keychain.
    pub username: Option<String>,
    /// Host di luar domain email yang sudah disetujui.
    pub hosts: Vec<String>,
    /// Alamat yang ditemukan di host lain dan menunggu persetujuan.
    pub ask: Option<String>,
    /// Server menolak nama pengguna atau password.
    pub refused: bool,
    /// Terakhir dicari (RFC 3339).
    pub checked: Option<String>,
}

pub(crate) fn db(a: &Active) -> std::sync::MutexGuard<'_, Store> {
    a.db.lock().unwrap_or_else(|p| p.into_inner())
}

fn load<T: Default + for<'de> Deserialize<'de>>(a: &Active, key: &str) -> Result<T, String> {
    Ok(db(a).meta(key)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
}

fn save<T: Serialize>(a: &Active, key: &str, v: &T) -> Result<(), String> {
    db(a).set_meta(key, &serde_json::to_string(v).map_err(|e| e.to_string())?)
}

pub fn state(a: &Active) -> DavState {
    load(a, STATE).unwrap_or_default()
}

/// Nama entri keychain untuk password terpisah.
pub fn secret_name(email: &str) -> String {
    format!("{email}#dav")
}

/// Simpan setelan manual. Alamat yang diketik pengguna sendiri berarti host itu disetujui.
/// `password` None: password yang tersimpan tetap dipakai.
pub fn configure(a: &Active, url: &str, username: &str, password: Option<&str>) -> Result<(), String> {
    let mut next = DavState::default();
    if !url.trim().is_empty() {
        let text = url.trim();
        let u: Url = if text.contains("://") { text.to_string() } else { format!("https://{text}") }.parse().map_err(|_| "Alamat server tidak valid".to_string())?;
        if !(u.scheme() == "https" || is_loopback(&u)) || u.host_str().is_none() {
            return Err("Alamat server harus memakai https".into());
        }
        if !u.username().is_empty() || u.password().is_some() {
            return Err("Jangan tulis password di alamat server".into());
        }
        next.hosts = vec![host(&u)];
        next.url = Some(u.to_string());
    }
    let name = secret_name(&a.account.email);
    match (username.trim(), password.filter(|p| !p.is_empty())) {
        ("", _) => {
            let _ = token_store::delete(&name);
        }
        (user, Some(p)) => {
            token_store::save(&name, p)?;
            next.username = Some(user.into());
        }
        (user, None) if state(a).username.as_deref() == Some(user) => next.username = Some(user.into()),
        _ => return Err("Isi password untuk nama pengguna ini".into()),
    }
    save(a, STATE, &next)
}

/// Setujui host yang ditemukan. `expected` = alamat yang dilihat pengguna, supaya yang disetujui tidak bisa berganti.
pub fn allow(a: &Active, expected: &str) -> Result<(), String> {
    let mut st = state(a);
    let Some(ask) = st.ask.take().filter(|u| u == expected) else { return Err("Alamat ini sudah berubah, coba lagi".into()) };
    let u: Url = ask.parse().map_err(|_| "Alamat server tidak valid".to_string())?;
    st.hosts.push(host(&u));
    st.checked = None;
    save(a, STATE, &st)
}

fn host(u: &Url) -> String {
    u.host_str().unwrap_or_default().trim_end_matches('.').to_ascii_lowercase()
}

// ---------- HTTP ----------

pub(crate) enum Fail {
    /// Tidak ada DAV di alamat ini.
    Missing,
    /// Password akan terkirim ke host yang belum disetujui.
    Host(Url),
    Net(Error),
}

impl From<Fail> for Error {
    fn from(f: Fail) -> Error {
        match f {
            Fail::Missing => Error::Rejected("Kalender atau kontak tidak ditemukan di server".into()),
            Fail::Host(u) => Error::Rejected(format!("Host {} belum disetujui", host(&u))),
            Fail::Net(e) => e,
        }
    }
}

pub struct Dav {
    http: reqwest::Client,
    user: String,
    password: String,
    /// Host server email dan domain email.
    mail_host: String,
    domain: String,
    allowed: Vec<String>,
}

/// Password boleh dikirim ke host server email, domain email, subdomainnya, atau host yang disetujui; selalu HTTPS.
fn trusted(u: &Url, mail_host: &str, domain: &str, allowed: &[String]) -> bool {
    let h = host(u);
    (u.scheme() == "https" || is_loopback(u))
        && !h.is_empty()
        && (h == mail_host || (!domain.is_empty() && (h == domain || h.ends_with(&format!(".{domain}")))) || allowed.contains(&h))
}

impl Dav {
    pub fn new(a: &Active, st: &DavState) -> Result<Self, Error> {
        let conf = a.mail().ok_or_else(|| Error::Rejected("Bukan akun IMAP".into()))?;
        let (user, password) = match &st.username {
            Some(u) => (u.clone(), token_store::load(&secret_name(&a.account.email))?.ok_or(Error::Unauthorized)?),
            None => (conf.incoming.username.trim().to_string(), a.password()?),
        };
        let http = reqwest::Client::builder()
            .tls_backend_preconfigured(crate::mailconf::client_config(conf.incoming.pinned_cert.as_deref())?)
            .connect_timeout(Duration::from_secs(6))
            .timeout(TIMEOUT)
            // Pengalihan diikuti sendiri, setelah host tujuannya diperiksa.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| Error::Offline(e.to_string()))?;
        Ok(Dav { http, user, password, mail_host: conf.incoming.host.trim().to_ascii_lowercase(), domain: email_domain(&a.account.email).unwrap_or_default(), allowed: st.hosts.clone() })
    }

    /// Kirim satu permintaan dan ikuti pengalihan. Status selain yang ditangani di sini diserahkan ke pemanggil.
    pub(crate) async fn send(&self, method: &str, url: &Url, headers: &[(&str, &str)], body: String) -> Result<(Url, reqwest::Response), Fail> {
        let mut url = url.clone();
        for _ in 0..5 {
            if !trusted(&url, &self.mail_host, &self.domain, &self.allowed) {
                return Err(if url.scheme() == "https" { Fail::Host(url) } else { Fail::Missing });
            }
            let r = self.http.request(reqwest::Method::from_bytes(method.as_bytes()).map_err(|_| Fail::Missing)?, url.clone()).basic_auth(&self.user, Some(&self.password));
            let r = headers.iter().fold(r, |r, (k, v)| r.header(*k, *v)).body(body.clone()).send().await.map_err(|e| Fail::Net(Error::Offline(e.to_string())))?;
            let status = r.status();
            if status.is_redirection() {
                let to = r.headers().get("location").and_then(|l| l.to_str().ok()).and_then(|l| url.join(l).ok()).ok_or(Fail::Missing)?;
                let mut to = to;
                // Server di belakang proxy sering menyebut http untuk dirinya sendiri.
                if to.scheme() == "http" && url.scheme() == "https" && host(&to) == host(&url) {
                    let _ = to.set_scheme("https");
                }
                let _ = (to.set_username(""), to.set_password(None));
                url = to;
                continue;
            }
            if status == reqwest::StatusCode::UNAUTHORIZED {
                return Err(Fail::Net(Error::Unauthorized));
            }
            // Saat menulis, ini berarti server tidak bisa menerima isi atau perintah itu, atau kuotanya penuh; diulang pun sama.
            let writing = matches!(method, "PUT" | "DELETE" | "MOVE") && matches!(status.as_u16(), 500 | 501 | 507);
            if (status.is_server_error() && !writing) || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                return Err(Fail::Net(Error::Offline(format!("Server menjawab HTTP {status}"))));
            }
            return Ok((url, r));
        }
        Err(Fail::Missing)
    }

    async fn request(&self, method: &str, url: &Url, depth: &str, body: String) -> Result<(Url, Node), Fail> {
        let (url, r) = self.send(method, url, &[("Depth", depth), ("Content-Type", "application/xml; charset=utf-8")], body).await?;
        if r.status().as_u16() != 207 {
            return Err(Fail::Missing);
        }
        let text = r.text().await.map_err(|e| Fail::Net(Error::Offline(e.to_string())))?;
        multistatus(&text).map(|n| (url, n)).ok_or_else(|| Fail::Net(Error::Offline("Jawaban server terpotong".into())))
    }

    async fn propfind(&self, url: &Url, depth: &str, props: &str) -> Result<(Url, Node), Fail> {
        self.request("PROPFIND", url, depth, format!(r#"<?xml version="1.0" encoding="utf-8"?><d:propfind {NS}><d:prop>{props}</d:prop></d:propfind>"#)).await
    }

    /// Folder utama satu layanan (`calendar-home-set` atau `addressbook-home-set`), mulai dari satu alamat.
    async fn home(&self, start: &Url, set: &str, prefix: &str) -> Result<Url, Fail> {
        let props = format!("<d:current-user-principal/><{prefix}:{set}/>");
        let link = |n: &Node, name: &str, base: &Url| n.find(name).and_then(|p| p.find("href")).and_then(|h| base.join(h.text.trim()).ok());
        let (at, n) = self.propfind(start, "0", &props).await?;
        let found = match link(&n, set, &at) {
            Some(u) => u,
            None => {
                let principal = link(&n, "current-user-principal", &at).ok_or(Fail::Missing)?;
                let (at, n) = self.propfind(&principal, "0", &props).await?;
                link(&n, set, &at).ok_or(Fail::Missing)?
            }
        };
        if !trusted(&found, &self.mail_host, &self.domain, &self.allowed) {
            return Err(Fail::Host(found));
        }
        Ok(found)
    }
}

impl Dav {
    /// Alamat email pemilik akun menurut server, termasuk alias (RFC 6638 2.4.1).
    pub(crate) async fn addresses(&self, home: &Url) -> Option<Vec<String>> {
        let (at, n) = self.propfind(home, "0", "<d:current-user-principal/>").await.ok()?;
        let principal = at.join(n.find("current-user-principal")?.find("href")?.text.trim()).ok()?;
        let (_, n) = self.propfind(&principal, "0", "<c:calendar-user-address-set/>").await.ok()?;
        Some(n.find("calendar-user-address-set")?.all("href").map(|h| crate::ical::mail_of(&h.text)).filter(|m| m.contains('@')).collect())
    }
}

/// Jawaban 207 yang utuh. Daftar yang terpotong tidak boleh dianggap lengkap: itemnya akan terhapus dari cache.
fn multistatus(text: &str) -> Option<Node> {
    let whole = text.trim_end().ends_with('>') && text.trim_end().rsplit("</").next().is_some_and(|t| t.trim_end_matches('>').rsplit(':').next().is_some_and(|n| n.trim() == "multistatus"));
    let empty = text.contains("multistatus") && text.trim_end().ends_with("/>");
    (whole || empty).then(|| parse_tree(text)).and_then(|n| n.find("multistatus").cloned())
}

/// Properti yang berhasil (propstat 200) dari satu `response`.
fn props(r: &Node) -> Vec<&Node> {
    r.all("propstat").filter(|p| p.text_of("status").contains(" 200")).filter_map(|p| p.child("prop")).collect()
}

fn prop(r: &Node, name: &str) -> Option<String> {
    props(r).iter().find_map(|p| p.child(name)).map(|n| n.text.trim().to_string()).filter(|t| !t.is_empty())
}

fn is_a(r: &Node, kind: &str) -> bool {
    props(r).iter().any(|p| p.child("resourcetype").is_some_and(|t| t.child(kind).is_some()))
}

/// Path tanpa host, supaya id-nya tetap sama entah server menulis alamat penuh atau tidak.
fn path_of(base: &Url, href: &str) -> Option<String> {
    base.join(href.trim()).ok().filter(|u| host(u) == host(base)).map(|u| u.path().to_string())
}

fn plain(path: &str) -> String {
    let b = path.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| path.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---------- Pencarian ----------

async fn starts(st: &DavState, dav: &Dav, service: &str) -> Vec<Url> {
    let known = |base: &str| format!("{}/.well-known/{service}", base.trim_end_matches('/')).parse::<Url>().ok();
    if let Some(u) = &st.url {
        let own: Option<Url> = u.parse().ok();
        let root = own.as_ref().map(|u| u.origin().ascii_serialization());
        return [own, root.and_then(|r| known(&r))].into_iter().flatten().collect();
    }
    let mut srv = srv_lookup(&format!("_{service}s._tcp.{}", dav.domain)).await;
    srv.sort_by_key(|s| s.priority);
    let mut out: Vec<Url> = srv.iter().filter(|s| !matches!(s.target.trim(), "" | ".")).filter_map(|s| known(&format!("https://{}:{}", s.target.trim_end_matches('.'), s.port))).collect();
    out.extend([&dav.mail_host, &dav.domain].into_iter().filter(|h| !h.is_empty()).filter_map(|h| known(&format!("https://{h}"))));
    let mut seen = HashSet::new();
    out.retain(|u| seen.insert(u.to_string()));
    out
}

async fn find(st: &DavState, dav: &Dav, service: &str, set: &str, prefix: &str) -> Result<Url, Fail> {
    let mut worst = Fail::Missing;
    for u in starts(st, dav, service).await {
        match dav.home(&u, set, prefix).await {
            Ok(found) => return Ok(found),
            // Yang bisa ditindaklanjuti pengguna lebih berguna daripada "tidak ada".
            Err(Fail::Missing) => {}
            Err(e) => {
                if matches!(worst, Fail::Missing | Fail::Net(Error::Offline(_))) {
                    worst = e;
                }
            }
        }
    }
    Err(worst)
}

/// Cari kedua layanan. Galat jaringan tidak dicatat sebagai "tidak ada", jadi dicoba lagi nanti.
async fn discover(a: &Active) -> Result<DavState, Error> {
    let mut st = state(a);
    let before = st.clone();
    let dav = Dav::new(a, &st)?;
    let both = async { tokio::join!(find(&st, &dav, "caldav", "calendar-home-set", "c"), find(&st, &dav, "carddav", "addressbook-home-set", "a")) };
    let (cal, card) = tokio::time::timeout(DISCOVERY, both).await.map_err(|_| Error::Offline("Pencarian server kalender kelamaan".into()))?;
    (st.ask, st.refused) = (None, false);
    let mut offline = false;
    let mut take = |r: Result<Url, Fail>| match r {
        Ok(u) => Some(u.to_string()),
        Err(Fail::Host(u)) => {
            st.ask.get_or_insert(u.to_string());
            None
        }
        Err(Fail::Net(Error::Unauthorized)) => {
            st.refused = true;
            None
        }
        Err(Fail::Net(_)) => {
            offline = true;
            None
        }
        Err(Fail::Missing) => None,
    };
    let (cal, card) = (take(cal), take(card));
    st.calendar = cal.or(st.calendar);
    st.contacts = card.or(st.contacts);
    if !offline || st.calendar.is_some() || st.contacts.is_some() {
        st.checked = Some(chrono::Utc::now().to_rfc3339());
    }
    // Setelan diganti pengguna selama pencarian: hasil ini milik setelan lama.
    if state(a) != before {
        return Err(Error::Offline("Setelan kalender baru saja diganti".into()));
    }
    save(a, STATE, &st)?;
    Ok(st)
}

// ---------- Sinkron ----------

#[derive(Serialize, Deserialize, Default)]
pub(crate) struct Collection {
    /// ctag dan sync-token terakhir; sama berarti tidak ada yang berubah.
    pub sig: String,
    pub items: BTreeMap<String, String>,
}

pub(crate) type Cache = BTreeMap<String, Collection>;

pub(crate) struct Service {
    pub key: &'static str,
    kind: &'static str,
    report: &'static str,
    data: &'static str,
    /// Awalan namespace di `NS`.
    ns: &'static str,
}

pub(crate) const CAL: Service = Service { key: "dav.cal", kind: "calendar", report: "calendar-multiget", data: "calendar-data", ns: "c" };
const CARD: Service = Service { key: "dav.card", kind: "addressbook", report: "addressbook-multiget", data: "address-data", ns: "a" };

struct Found {
    path: String,
    name: String,
    color: Option<String>,
    sig: String,
    /// Isinya boleh ditambah dan diubah.
    write: bool,
}

/// Server yang tidak menyebut hak akses dianggap mengizinkan; penolakan ditangani saat menulis.
fn writable(r: &Node) -> bool {
    let Some(set) = props(r).iter().find_map(|p| p.child("current-user-privilege-set")).cloned() else { return true };
    let allowed = set.all("privilege").any(|p| ["all", "write", "write-content"].iter().any(|k| p.child(k).is_some()));
    allowed
}

async fn collections(dav: &Dav, home: &Url, s: &Service) -> Result<(Url, Vec<Found>), Error> {
    let (at, n) = dav.propfind(home, "1", "<d:resourcetype/><d:displayname/><d:current-user-privilege-set/><d:sync-token/><s:getctag/><i:calendar-color/><c:supported-calendar-component-set/>").await?;
    let list = n
        .all("response")
        .filter(|r| is_a(r, s.kind))
        .filter(|r| {
            let comps: Vec<&Node> = props(r).iter().filter_map(|p| p.child("supported-calendar-component-set")).flat_map(|c| c.all("comp")).collect();
            comps.is_empty() || comps.iter().any(|c| c.attr("name") == Some("VEVENT"))
        })
        .filter_map(|r| {
            let path = path_of(&at, &r.text_of("href"))?;
            let last = plain(path.trim_end_matches('/')).rsplit('/').next().unwrap_or_default().to_string();
            let color = prop(r, "calendar-color").and_then(|c| c.get(..7).map(str::to_string)).filter(|c| c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()));
            let sig = [prop(r, "getctag"), prop(r, "sync-token")].into_iter().flatten().collect::<Vec<_>>().join(" ");
            let write = writable(r);
            // Hak yang berubah membuat isinya dibaca ulang.
            let sig = if sig.is_empty() || write { sig } else { format!("{sig} ro") };
            Some(Found { write, name: prop(r, "displayname").unwrap_or(last), color, sig, path })
        })
        .collect();
    Ok((at, list))
}

/// Tarik perubahan satu koleksi. `put` menerima (path, etag, isi) yang baru atau berubah dan `drop` path yang
/// diganti atau hilang; keduanya dijalankan per bagian supaya koleksi besar tidak mulai dari awal bila terputus.
async fn pull(dav: &Dav, a: &Active, base: &Url, s: &Service, f: &Found, cache: &mut Cache, apply: &impl Fn(&mut Store, &[String], &[(String, String, String)]) -> Result<(), String>) -> Result<(), Error> {
    let old = cache.entry(f.path.clone()).or_default();
    if !f.sig.is_empty() && old.sig == f.sig {
        return Ok(());
    }
    let at = base.join(&f.path).map_err(|_| Error::Rejected("Alamat server tidak valid".into()))?;
    let (at, n) = dav.propfind(&at, "1", "<d:getetag/><d:resourcetype/>").await?;
    let now: BTreeMap<String, String> = n
        .all("response")
        .filter(|r| !is_a(r, "collection") && !props(r).is_empty())
        .filter_map(|r| Some((path_of(&at, &r.text_of("href"))?, prop(r, "getetag").unwrap_or_default())))
        .filter(|(p, _)| *p != f.path)
        .collect();
    let gone: Vec<String> = old.items.keys().filter(|p| !now.contains_key(*p)).cloned().collect();
    apply(&mut db(a), &gone, &[])?;
    old.items.retain(|p, _| now.contains_key(p));
    let changed: Vec<&String> = now.iter().filter(|(p, tag)| tag.is_empty() || old.items.get(*p) != Some(tag)).map(|(p, _)| p).collect();
    for part in changed.chunks(BATCH) {
        let hrefs: String = part.iter().map(|p| format!("<d:href>{}</d:href>", esc(p))).collect();
        let body = format!(r#"<?xml version="1.0" encoding="utf-8"?><{0}:{1} {NS}><d:prop><d:getetag/><{0}:{2}/></d:prop>{hrefs}</{0}:{1}>"#, s.ns, s.report, s.data);
        let (at, n) = dav.request("REPORT", &at, "1", body).await?;
        let asked: HashMap<String, &String> = part.iter().map(|p| (plain(p), *p)).collect();
        let got: Vec<(String, String, String)> = n
            .all("response")
            .filter_map(|r| {
                let path = asked.get(&plain(&path_of(&at, &r.text_of("href"))?))?.to_string();
                Some((path, prop(r, "getetag").unwrap_or_default(), prop(r, s.data)?))
            })
            .collect();
        let paths: Vec<String> = got.iter().map(|g| g.0.clone()).collect();
        apply(&mut db(a), &paths, &got)?;
        for (path, tag, _) in got {
            old.items.insert(path, tag);
        }
    }
    // Item yang tidak ikut terkirim diminta lagi di putaran berikutnya.
    old.sig = if old.items.len() == now.len() { f.sig.clone() } else { String::new() };
    Ok(())
}

async fn service(dav: &Dav, a: &Active, home: &str, s: &Service, listed: impl Fn(&mut Store, &[Found]) -> Result<(), String>, apply: impl Fn(&mut Store, &str, bool, &[String], &[(String, String, String)]) -> Result<(), String>) -> Result<(), Error> {
    let home: Url = home.parse().map_err(|_| Error::Rejected("Alamat server tidak valid".into()))?;
    let (base, list) = collections(dav, &home, s).await?;
    let mut cache: Cache = load(a, s.key)?;
    let lost: Vec<String> = cache.keys().filter(|p| !list.iter().any(|f| f.path == **p)).cloned().collect();
    for p in lost {
        if let Some(c) = cache.remove(&p) {
            apply(&mut db(a), &p, false, &c.items.into_keys().collect::<Vec<_>>(), &[])?;
        }
    }
    listed(&mut db(a), &list)?;
    let mut result = Ok(());
    for f in &list {
        result = pull(dav, a, &base, s, f, &mut cache, &|st: &mut Store, gone: &[String], got: &[(String, String, String)]| apply(st, &f.path, f.write, gone, got)).await;
        if result.is_err() {
            break;
        }
    }
    save(a, s.key, &cache)?;
    result
}

fn put_contacts(st: &mut Store, book: &str, write: bool, gone: &[String], got: &[(String, String, String)]) -> Result<(), String> {
    // Kontak yang baru saja diubah pengguna dan belum terkirim tidak ditimpa isi server.
    let waiting: HashSet<String> = st.ops()?.iter().filter(|o| o.kind.starts_with("contact_")).flat_map(|o| touched(&o.payload)).collect();
    let gone: Vec<String> = gone.iter().filter(|p| !waiting.contains(*p)).cloned().collect();
    st.delete_contacts(&gone)?;
    let list = got.iter().filter(|(path, _, _)| !waiting.contains(path)).filter_map(|(path, _, text)| crate::vcard::parse(text, path, book));
    st.upsert_contacts(&list.map(|c| Contact { read_only: !write, ..c }).collect::<Vec<_>>())
}

// ---------- Kirim perubahan kontak ----------

/// Id kontak di cache yang disentuh satu aksi.
fn touched(p: &serde_json::Value) -> Vec<String> {
    let one = ["id", "tempId"].into_iter().filter_map(|k| p[k].as_str());
    one.chain(p["alsoDelete"].as_array().into_iter().flatten().filter_map(|v| v.as_str())).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

/// Lupakan perubahan lokal yang ditolak atau dibatalkan, supaya isi server diambil lagi.
pub fn forget(st: &mut Store, p: &serde_json::Value) -> Result<(), String> {
    let ids = touched(p);
    st.delete_contacts(&ids)?;
    let mut cache: Cache = st.meta(CARD.key)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    for c in cache.values_mut() {
        c.items.retain(|path, _| !ids.contains(path));
        c.sig.clear();
    }
    st.set_meta(CARD.key, &serde_json::to_string(&cache).map_err(|e| e.to_string())?)?;
    st.set_meta("dav.round", "0")
}

pub fn contacts_writable(a: &Active) -> bool {
    db(a).meta(WRITE_BOOK).ok().flatten().is_some_and(|b| !b.is_empty())
}

/// UID tetap untuk satu kontak baru, supaya pengiriman yang diulang tidak membuat dua kontak.
pub(crate) fn new_uid(a: &Active, temp: &str) -> String {
    uid_for(&a.account.email, temp)
}

pub(crate) fn uid_for(account: &str, temp: &str) -> String {
    use sha2::{Digest, Sha256};
    let h: String = Sha256::digest(format!("{account}|{temp}")).iter().take(16).map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-5{}-a{}-{}", &h[..8], &h[8..12], &h[13..16], &h[17..20], &h[20..32])
}

pub(crate) struct Got {
    pub text: String,
    pub tag: Option<String>,
}

const CONTACT_GONE: &str = "Kontak ini sudah dihapus di server";

fn refused(status: reqwest::StatusCode, kind: &str) -> Error {
    Error::Rejected(match (status.as_u16(), kind == VCARD) {
        (403 | 405, true) => CONTACTS_READ_ONLY.into(),
        (403 | 405, false) => "Server tidak mengizinkan perubahan ini".into(),
        (404 | 410, true) => CONTACT_GONE.into(),
        (404 | 410, false) => "Acara ini sudah dihapus di server".into(),
        _ => format!("Server menjawab HTTP {status}"),
    })
}

pub(crate) async fn fetch(dav: &Dav, url: &Url, kind: &str) -> Result<Got, Error> {
    let (_, r) = dav.send("GET", url, &[("Accept", kind)], String::new()).await?;
    if !r.status().is_success() {
        return Err(refused(r.status(), kind));
    }
    // Hanya etag kuat yang bisa dipakai di If-Match.
    let tag = r.headers().get("etag").and_then(|t| t.to_str().ok()).filter(|t| t.starts_with('"')).map(str::to_string);
    let text = r.text().await.map_err(|e| Error::Offline(e.to_string()))?;
    Ok(Got { text, tag })
}

/// `Ok(false)`: isi di server sudah berubah lebih dulu.
pub(crate) async fn put(dav: &Dav, url: &Url, kind: &str, guard: (&str, Option<&str>), text: String) -> Result<bool, Error> {
    let content = format!("{kind}; charset=utf-8");
    let mut headers = vec![("Content-Type", content.as_str())];
    headers.extend(guard.1.map(|v| (guard.0, v)));
    let (_, r) = dav.send("PUT", url, &headers, text).await?;
    match r.status() {
        s if s.is_success() => Ok(true),
        reqwest::StatusCode::PRECONDITION_FAILED => Ok(false),
        s => Err(refused(s, kind)),
    }
}

pub(crate) async fn erase(dav: &Dav, url: &Url, kind: &str, headers: &[(&str, &str)]) -> Result<(), Error> {
    let (_, r) = dav.send("DELETE", url, headers, String::new()).await?;
    match r.status() {
        s if s.is_success() || matches!(s.as_u16(), 404 | 410) => Ok(()),
        s => Err(refused(s, kind)),
    }
}

/// UID dan alamat berkas untuk kontak baru.
fn new_contact(a: &Active, temp: &str) -> Result<(String, String), Error> {
    let book = db(a).meta(WRITE_BOOK)?.filter(|b| !b.is_empty()).ok_or_else(|| Error::Rejected(CONTACTS_READ_ONLY.into()))?;
    let uid = new_uid(a, temp);
    let path = format!("{}/{uid}.vcf", book.trim_end_matches('/'));
    Ok((uid, path))
}

/// Simpan satu kontak; hasilnya path dan isi yang sekarang ada di server.
async fn save_contact(a: &Active, dav: &Dav, base: &Url, p: &serde_json::Value) -> Result<(String, String), Error> {
    let input: ContactInput = serde_json::from_value(p.clone()).map_err(|e| Error::Rejected(e.to_string()))?;
    let at = |path: &str| base.join(path).map_err(|_| Error::Rejected("Alamat server tidak valid".into()));
    let mut before: Option<Contact> = serde_json::from_value(p["before"].clone()).ok();
    let path = match input.id.as_deref().filter(|i| !i.is_empty()) {
        Some(id) => id.to_string(),
        None => {
            let (uid, path) = new_contact(a, p["tempId"].as_str().unwrap_or_default())?;
            let text = match p["raw"].as_str() {
                Some(raw) => crate::vcard::with_uid(raw, &uid),
                None => crate::vcard::create(&input, &uid),
            };
            if put(dav, &at(&path)?, VCARD, ("If-None-Match", Some("*")), text.clone()).await? {
                return Ok((path, text));
            }
            // Sudah sampai pada percobaan sebelumnya, tapi jawabannya hilang. Isinya mungkin sudah disunting lagi.
            before = None;
            path
        }
    };
    let url = at(&path)?;
    for _ in 0..3 {
        let now = fetch(dav, &url, VCARD).await?;
        let seen = before.clone().or_else(|| crate::vcard::parse(&now.text, &path, "")).ok_or_else(|| Error::Rejected("Kontak ini tidak bisa dibaca".into()))?;
        let text = crate::vcard::edit(&now.text, &seen, &input).ok_or_else(|| Error::Rejected("Kontak ini juga diubah di tempat lain; isi dari server yang dipakai".into()))?;
        if text == now.text || put(dav, &url, VCARD, ("If-Match", now.tag.as_deref()), text.clone()).await? {
            return Ok((path, text));
        }
    }
    Err(Error::Offline("Kontak ini sedang diubah di tempat lain".into()))
}

/// Bawa alamat, catatan, foto, dan isi lain dari kontak yang akan dihapus ke kontak utamanya.
pub(crate) async fn gather(dav: &Dav, main: &Url, others: &[Url]) -> Result<String, Error> {
    let now = fetch(dav, main, VCARD).await?;
    let mut text = now.text.clone();
    for other in others {
        match fetch(dav, other, VCARD).await {
            Ok(o) => text = crate::vcard::absorb(&text, &o.text),
            // Sudah terhapus pada percobaan sebelumnya.
            Err(Error::Rejected(m)) if m == CONTACT_GONE => {}
            Err(e) => return Err(e),
        }
    }
    if text != now.text && !put(dav, main, VCARD, ("If-Match", now.tag.as_deref()), text.clone()).await? {
        return Err(Error::Offline("Kontak ini sedang diubah di tempat lain".into()));
    }
    Ok(text)
}

/// Kirim perubahan kontak yang menunggu, berurutan. Mengembalikan pesan untuk yang ditolak dan jumlah yang diproses.
pub(crate) async fn flush(a: &Active, st: &DavState) -> Result<(Vec<String>, usize), Error> {
    let queued: Vec<_> = db(a).ops()?.into_iter().filter(|o| o.kind.starts_with("contact_")).collect();
    if queued.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let Some(home) = &st.contacts else { return Ok((Vec::new(), 0)) };
    let base: Url = home.parse().map_err(|_| Error::Rejected("Alamat server tidak valid".into()))?;
    let dav = Dav::new(a, st)?;
    let mut problems = Vec::new();
    let total = queued.len();
    for op in queued {
        crate::ops::making(&a.db, &op)?;
        let result = async {
            let at = |path: &str| base.join(path).map_err(|_| Error::Rejected("Alamat server tidak valid".into()));
            if op.kind == "contact_delete" {
                let id = op.payload["id"].as_str().unwrap_or_default();
                // Dihapus sebelum jelas apakah pembuatannya sampai.
                let path = if op.payload["made"].is_object() { new_contact(a, id)?.1 } else { id.to_string() };
                erase(&dav, &at(&path)?, VCARD, &[]).await?;
                return Ok(None);
            }
            let saved = save_contact(a, &dav, &base, &op.payload).await?;
            // Yang digabung baru dihapus setelah kontak utamanya tersimpan.
            let others: Vec<Url> = op.payload["alsoDelete"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).map(at).collect::<Result<_, _>>()?;
            let saved = if others.is_empty() { saved } else { (saved.0.clone(), gather(&dav, &at(&saved.0)?, &others).await?) };
            for other in &others {
                erase(&dav, other, VCARD, &[]).await?;
            }
            Ok(Some(saved))
        }
        .await;
        crate::ops::made(&a.db, &op, &result)?;
        match result {
            Ok(saved) => {
                let mut s = db(a);
                let contact = saved.and_then(|(path, text)| {
                    let book = path.rsplit_once('/').map(|(b, _)| format!("{b}/")).unwrap_or_default();
                    crate::vcard::parse(&text, &path, &book)
                });
                let latest = s.ops()?.into_iter().find(|o| o.id == op.id).map(|o| o.payload);
                if let Some(c) = contact {
                    if let Some(temp) = op.payload["tempId"].as_str() {
                        s.delete_contacts(&[temp.to_string()])?;
                    }
                    // Etag kosong: sinkron berikutnya mengambil isi resminya, atau membuangnya bila sudah hilang.
                    let mut cache: Cache = s.meta(CARD.key)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
                    let book = cache.entry(c.address_book_id.clone()).or_default();
                    book.items.insert(c.id.clone(), String::new());
                    book.sig.clear();
                    s.set_meta(CARD.key, &serde_json::to_string(&cache).unwrap_or_default())?;
                    // Disunting lagi selama pengiriman: sisanya dikirim sebagai perubahan atas yang baru tersimpan.
                    if let Some(mut p) = latest.filter(|p| *p != op.payload) {
                        p["id"] = serde_json::json!(c.id);
                        p["tempId"] = serde_json::Value::Null;
                        p["raw"] = serde_json::Value::Null;
                        p["before"] = serde_json::to_value(&c).unwrap_or_default();
                        crate::ops::apply_local(&mut s, "contact_save", &p)?;
                        s.set_op_payload(op.id, &p)?;
                        continue;
                    }
                    // Dihapus selama pengiriman: hapusannya sudah antre.
                    if s.ops()?.iter().any(|o| o.id == op.id) {
                        s.upsert_contacts(&[c])?;
                    }
                }
                s.delete_op(op.id)?;
            }
            Err(Error::Rejected(m)) => {
                let name = op.payload["name"].as_str().or_else(|| op.payload["before"]["name"].as_str()).filter(|n| !n.trim().is_empty()).unwrap_or("-");
                problems.push(format!("Perubahan pada \"{name}\" ditolak server: {m}"));
                let mut s = db(a);
                forget(&mut s, &op.payload)?;
                s.delete_op(op.id)?;
            }
            Err(other) => return Err(other),
        }
    }
    Ok((problems, total))
}

pub async fn sync(a: &Active, st: &DavState) -> Result<(), Error> {
    let dav = Dav::new(a, st)?;
    let mut problem = None;
    if let Some(home) = &st.calendar {
        let listed = |s: &mut Store, l: &[Found]| {
            let list: Vec<Calendar> = l.iter().enumerate().map(|(i, f)| Calendar { id: f.path.clone(), name: f.name.clone(), color: f.color.clone(), is_default: Some(i) == l.iter().position(|f| f.write).or(Some(0)), is_visible: true, can_write: f.write }).collect();
            s.replace_calendars(&list)
        };
        problem = service(&dav, a, home, &CAL, listed, crate::dav_events::store).await.err();
        crate::dav_events::check_scheduling(&dav, a, home).await;
    }
    if let Some(home) = &st.contacts {
        let listed = |s: &mut Store, l: &[Found]| {
            let book = l.iter().find(|f| f.write);
            s.set_meta(WRITE_BOOK, book.map_or("", |f| f.path.as_str()))?;
            book.or(l.first()).map_or(Ok(()), |f| s.set_meta("defaultAddressBook", &f.path))
        };
        problem = problem.or(service(&dav, a, home, &CARD, listed, put_contacts).await.err());
    }
    problem.map_or(Ok(()), Err)
}

fn stale(st: &DavState) -> bool {
    let day = chrono::Duration::hours(24);
    st.checked.as_deref().and_then(|c| chrono::DateTime::parse_from_rfc3339(c).ok()).is_none_or(|c| chrono::Utc::now().signed_duration_since(c) > day)
}

/// Satu putaran setelah email: cari server bila belum pernah, lalu sinkron tiap `EVERY` putaran.
/// Kegagalan di sini tidak pernah menggagalkan email.
pub async fn refresh(a: &Active) -> Vec<String> {
    let round: u64 = db(a).meta("dav.round").ok().flatten().and_then(|r| r.parse().ok()).unwrap_or(0);
    let _ = db(a).set_meta("dav.round", &(round + 1).to_string());
    let mut st = state(a);
    let fresh = (st.calendar.is_none() || st.contacts.is_none()) && stale(&st);
    if fresh {
        // Tidak punya kalender atau kontak itu wajar; statusnya terlihat di Setelan > Akun.
        // Gagal mencari yang satu tidak menghentikan sinkron yang sudah ditemukan.
        if let Ok(found) = discover(a).await {
            st = found;
        }
    }
    if st.calendar.is_none() && st.contacts.is_none() {
        return Vec::new();
    }
    let told = |e: Error| format!("Kalender dan kontak: {e}");
    let (mut problems, mut sent) = match flush(a, &st).await {
        Ok(r) => r,
        Err(e) => return vec![told(e)],
    };
    match crate::dav_events::flush(a, &st).await {
        Ok((p, n)) => {
            problems.extend(p);
            sent += n;
        }
        Err(e) => {
            problems.push(told(e));
            return problems;
        }
    }
    let upgraded = st.calendar.is_some() && crate::dav_events::unchecked(a);
    if fresh || upgraded || sent > 0 || round.is_multiple_of(EVERY) {
        problems.extend(sync(a, &st).await.err().map(told));
    }
    problems
}

/// Buang isi lama setelah alamatnya diganti, lalu cari dan sinkron lagi sekarang juga.
pub async fn restart(a: &Active) -> Result<DavState, String> {
    let _busy = a.busy.lock().await;
    let st = discover(a).await?;
    {
        let mut s = db(a);
        s.replace_calendars(&[])?;
        s.clear_events()?;
        s.clear_contacts()?;
        s.remove_meta(CAL.key)?;
        s.remove_meta(CARD.key)?;
        s.remove_meta(WRITE_BOOK)?;
    }
    sync(a, &st).await?;
    Ok(st)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_hanya_ke_server_milik_akun() {
        let ok = |u: &str| trusted(&u.parse().unwrap(), "mail.penyedia.test", "contoh.test", &["dav.lain.test".into()]);
        for u in ["https://mail.penyedia.test/dav", "https://contoh.test/", "https://cal.contoh.test:8443/x", "https://dav.lain.test/", "https://CAL.Contoh.Test./"] {
            assert!(ok(u), "{u}");
        }
        for u in ["http://contoh.test/", "https://penyedia.test/", "https://jahatcontoh.test/", "https://contoh.test.jahat.test/", "https://a.dav.lain.test/", "https://jahat.test/?contoh.test", "http://127.0.0.1/"] {
            assert!(!ok(u), "{u}");
        }
        assert!(!trusted(&"https://x.test/".parse().unwrap(), "", "", &[]));
    }

    #[test]
    fn jawaban_terpotong_ditolak() {
        let xml = r#"<?xml version="1.0"?><D:multistatus xmlns:D="DAV:"><D:response><D:href>/a/</D:href><D:propstat><D:prop><D:getetag>"1"</D:getetag><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat><D:propstat><D:prop><D:displayname>x</D:displayname></D:prop><D:status>HTTP/1.1 404 Not Found</D:status></D:propstat></D:response></D:multistatus>"#;
        let n = multistatus(xml).unwrap();
        let r = n.child("response").unwrap();
        assert_eq!((prop(r, "getetag").as_deref(), prop(r, "displayname"), is_a(r, "collection")), (Some("\"1\""), None, true));
        for cut in [xml.len() - 1, xml.len() - 5, xml.len() - 20, 200, 80] {
            assert!(multistatus(&xml[..cut]).is_none(), "{cut}");
        }
        assert!(multistatus("<html><body></body></html>").is_none());
        assert!(multistatus("<multistatus xmlns=\"DAV:\"/>\n").is_some());
    }

    #[test]
    fn isi_dalam_cdata_atau_di_escape() {
        for (raw, want) in [("<![CDATA[A & B\r\nC]]>", "A & B\nC"), ("A &amp; B&#13;\nC", "A & B\r\nC")] {
            let n = parse_tree(&format!("<x><data>{raw}</data></x>"));
            assert_eq!(n.find("data").unwrap().text, want);
        }
    }

    #[test]
    fn alamat_item() {
        let base: Url = "https://a.test/dav/cal/".parse().unwrap();
        assert_eq!(path_of(&base, "/dav/cal/u%40x/1.ics").as_deref(), Some("/dav/cal/u%40x/1.ics"));
        assert_eq!(path_of(&base, "https://a.test/dav/cal/1.ics").as_deref(), Some("/dav/cal/1.ics"));
        assert_eq!(path_of(&base, "https://b.test/dav/cal/1.ics"), None);
        assert_eq!((plain("/u%40x/%zz%"), plain("/é%C3%A9")), ("/u@x/%zz%".into(), "/éé".into()));
    }
}
