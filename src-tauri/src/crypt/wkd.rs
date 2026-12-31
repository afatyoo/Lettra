//! Mencari kunci OpenPGP penerima di domain emailnya sendiri (Web Key Directory,
//! draft-koch-openpgp-webkey-service). Domain itu jadi tahu alamat mana yang dicari, jadi hanya
//! dijalankan kalau pengguna menyalakannya.
//!
//! Yang ditemukan tidak pernah langsung dipakai: pengguna melihat sidik jarinya dan menyimpannya sendiri.
//! Kunci hanya diterima untuk alamat yang dicari. Tanpa itu, sebuah domain bisa menitipkan alamat orang
//! lain di kuncinya dan email untuk orang itu ikut dienkripsi ke kunci yang salah.
use super::pgp;
use ::pgp::composed::SignedPublicKey;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use url::{Host, Url};

/// Kunci dengan banyak tanda tangan orang lain bisa besar, tetapi tidak sebesar ini.
const MAX_SIZE: usize = 1024 * 1024;
/// Hasil diingat sebentar, supaya domain yang sama tidak ditanya setiap kali penerima diubah.
const KEEP: Duration = Duration::from_secs(600);
const KEEP_MAX: usize = 200;

#[derive(Debug, PartialEq)]
struct Place {
    host: String,
    url: Url,
}

fn zbase32(data: &[u8]) -> String {
    const ABC: &[u8; 32] = b"ybndrfg8ejkmcpqxot1uwisza345h769";
    let mut out = String::new();
    let (mut held, mut bits) = (0u32, 0u32);
    for b in data {
        held = (held << 8) | u32::from(*b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ABC[(held >> bits) as usize & 31] as char);
        }
        held &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(ABC[(held << (5 - bits)) as usize & 31] as char);
    }
    out
}

/// Dua tempat yang diatur standarnya: `openpgpkey.<domain>` dulu, lalu domainnya sendiri.
fn places(email: &str) -> Result<[Place; 2], String> {
    let wrong = || "Alamat email tidak valid".to_string();
    let (local, domain) = email.trim().rsplit_once('@').ok_or_else(wrong)?;
    let Ok(Host::Domain(domain)) = Host::parse(domain) else { return Err(wrong()) };
    let domain = domain.trim_end_matches('.').to_ascii_lowercase();
    if local.is_empty() || crate::safe_url::is_local_name(&domain) {
        return Err(wrong());
    }
    let name = zbase32(aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA1_FOR_LEGACY_USE_ONLY, local.to_ascii_lowercase().as_bytes()).as_ref());
    let place = |host: String, dir: String| -> Result<Place, String> {
        let mut url = Url::parse(&format!("https://{host}/.well-known/openpgpkey/{dir}hu/{name}")).map_err(|_| wrong())?;
        url.query_pairs_mut().append_pair("l", local);
        Ok(Place { host, url })
    };
    Ok([place(format!("openpgpkey.{domain}"), format!("{domain}/"))?, place(domain, String::new())?])
}

/// `None`: nama itu tidak ada. Alamat di jaringan lokal ditolak, karena penerima bisa berasal dari email orang lain.
async fn resolve(host: &str) -> Result<Option<Vec<SocketAddr>>, String> {
    let found = tokio::time::timeout(Duration::from_secs(5), tokio::net::lookup_host((host, 443))).await.map_err(|_| "DNS terlalu lama menjawab")?;
    let list: Vec<SocketAddr> = found.map(Iterator::collect).unwrap_or_default();
    if list.iter().any(|a| !crate::safe_url::is_public_ip(a.ip())) {
        return Err("Domain penerima mengarah ke jaringan lokal".into());
    }
    Ok((!list.is_empty()).then_some(list))
}

/// `None`: domain menjawab bahwa kuncinya tidak ada.
async fn get(client: &reqwest::Client, url: Url) -> Result<Option<Vec<u8>>, String> {
    let failed = |_| "Domain penerima tidak bisa dihubungi".to_string();
    let mut r = client.get(url).send().await.map_err(failed)?;
    match r.status().as_u16() {
        200 => {}
        404 | 410 => return Ok(None),
        s => return Err(format!("Server menjawab HTTP {s}")),
    }
    let mut out = Vec::new();
    while let Some(part) = r.chunk().await.map_err(failed)? {
        if out.len() + part.len() > MAX_SIZE {
            return Err("Berkas ini terlalu besar untuk sebuah kunci".into());
        }
        out.extend_from_slice(&part);
    }
    Ok(Some(out))
}

/// Pengalihan tidak diikuti: tujuannya belum tentu milik domain penerima.
fn client() -> reqwest::ClientBuilder {
    reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(10))
}

/// Kunci termuda yang masih bisa dipakai, dengan alamat lain di dalamnya dibuang.
fn choose(data: &[u8], email: &str, now: DateTime<Utc>) -> Option<SignedPublicKey> {
    pgp::read_keys(data)
        .into_iter()
        .filter_map(|k| if let pgp::Found::Public(k) = k { Some(pgp::only_for(k, email)) } else { None })
        .filter(|k| pgp::check(k, now).can_encrypt(now))
        .filter(|k| pgp::check(k, now).emails == [email])
        .max_by_key(|k| pgp::check(k, now).created)
}

async fn search(email: &str) -> Result<Option<SignedPublicKey>, String> {
    for p in places(email)? {
        // Domainnya sendiri hanya ditanya kalau `openpgpkey.` tidak ada, sesuai standarnya.
        let Some(addrs) = resolve(&p.host).await? else { continue };
        let client = client().resolve_to_addrs(&p.host, &addrs).build().map_err(|e| e.to_string())?;
        return Ok(get(&client, p.url).await?.and_then(|d| choose(&d, email, Utc::now())));
    }
    Err("Domain penerima tidak bisa dihubungi".into())
}

type Known = HashMap<String, (Instant, Option<SignedPublicKey>)>;

fn known() -> std::sync::MutexGuard<'static, Known> {
    static KNOWN: OnceLock<Mutex<Known>> = OnceLock::new();
    KNOWN.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

pub async fn lookup(email: &str) -> Result<Option<SignedPublicKey>, String> {
    let email = email.trim().to_ascii_lowercase();
    if let Some((at, k)) = known().get(&email) {
        if at.elapsed() < KEEP {
            return Ok(k.clone());
        }
    }
    let k = search(&email).await?;
    remember(&email, k.clone());
    Ok(k)
}

fn remember(email: &str, k: Option<SignedPublicKey>) {
    let mut all = known();
    if all.len() >= KEEP_MAX {
        all.clear();
    }
    all.insert(email.to_string(), (Instant::now(), k));
}

/// Kunci yang tadi ditampilkan ke pengguna, bukan yang diambil ulang.
pub fn shown(email: &str, id: &str) -> Option<SignedPublicKey> {
    known().get(&email.trim().to_ascii_lowercase()).and_then(|(_, k)| k.clone()).filter(|k| pgp::fingerprint(k) == id)
}

#[cfg(test)]
mod tests {
    use super::super::ring::{Method, Ring};
    use super::*;
    use ::pgp::ser::Serialize;

    fn bytes(k: &SignedPublicKey) -> Vec<u8> {
        k.to_bytes().unwrap()
    }

    #[test]
    fn alamat_sesuai_contoh_standar() {
        let [a, b] = places("Joe.Doe@Example.ORG").unwrap();
        assert_eq!(a.url.as_str(), "https://openpgpkey.example.org/.well-known/openpgpkey/example.org/hu/iy9q119eutrkn8s1mk4r39qejnbu3n5q?l=Joe.Doe");
        assert_eq!(b.url.as_str(), "https://example.org/.well-known/openpgpkey/hu/iy9q119eutrkn8s1mk4r39qejnbu3n5q?l=Joe.Doe");
        assert_eq!(places("a+b&c=/#?@contoh.id").unwrap()[1].url.query(), Some("l=a%2Bb%26c%3D%2F%23%3F"));
    }

    #[test]
    fn domain_aneh_dan_lokal_ditolak() {
        for a in ["", "budi", "@contoh.id", "budi@", "budi@127.0.0.1", "budi@[::1]", "budi@2130706433", "budi@localhost", "budi@localhost.", "budi@printer.local", "budi@contoh.id/x", "budi@contoh.id:8443", "budi@a@10.0.0.1"] {
            assert!(places(a).is_err(), "{a}");
        }
    }

    #[tokio::test]
    async fn jaringan_lokal_tidak_dihubungi() {
        assert_eq!(resolve("localhost").await.unwrap_err(), "Domain penerima mengarah ke jaringan lokal");
    }

    /// Domain jahat menitipkan alamat orang lain di kuncinya.
    #[test]
    fn alamat_titipan_dibuang() {
        let dir = tempfile::tempdir().unwrap();
        let r = Ring::for_test(dir.path());
        let mut k = pgp::generate("Penipu", "x@jahat.id", false).unwrap();
        let mut bank = pgp::generate("Bank", "cs@bank.id", false).unwrap();
        // User ID kedua yang ditandatangani sah oleh kunci yang sama.
        let id = bank.details.users.remove(0).id;
        k.details.users.push(id.sign(&mut rand10::rng(), &k.primary_key, k.primary_key.public_key(), &::pgp::types::Password::empty()).unwrap());
        let k = k.to_public_key();
        assert_eq!(pgp::check(&k, Utc::now()).emails.len(), 2, "kedua alamat sah menurut kuncinya");
        let got = choose(&bytes(&k), "x@jahat.id", Utc::now()).unwrap();
        let i = r.add_found(got).unwrap();
        assert_eq!(i.emails, ["x@jahat.id"]);
        assert!(!r.can_encrypt_to(Method::Pgp, "cs@bank.id").unwrap());
        // Dicari untuk alamat yang tidak ada di kuncinya.
        assert!(choose(&bytes(&k), "lain@jahat.id", Utc::now()).is_none());
    }

    #[test]
    fn isi_yang_tidak_layak_dilewati() {
        let k = pgp::generate("Budi", "budi@contoh.id", false).unwrap();
        assert!(choose(b"<html>tidak ada</html>", "budi@contoh.id", Utc::now()).is_none());
        assert!(choose(b"", "budi@contoh.id", Utc::now()).is_none());
        // Domain yang tidak sengaja memasang kunci pribadi: tidak ada yang disimpan.
        assert!(choose(&k.to_bytes().unwrap(), "budi@contoh.id", Utc::now()).is_none());
        // Tanpa subkunci enkripsi.
        let mut p = k.to_public_key();
        p.public_subkeys.clear();
        assert!(choose(&bytes(&p), "budi@contoh.id", Utc::now()).is_none());
    }

    #[test]
    fn kunci_tersimpan_tidak_kehilangan_alamat_lain() {
        let dir = tempfile::tempdir().unwrap();
        let r = Ring::for_test(dir.path());
        let mut k = pgp::generate("Budi", "budi@contoh.id", true).unwrap();
        let id = pgp::generate("Budi", "budi@kantor.id", false).unwrap().details.users.remove(0).id;
        k.details.users.push(id.sign(&mut rand10::rng(), &k.primary_key, k.primary_key.public_key(), &::pgp::types::Password::empty()).unwrap());
        let whole = k.to_public_key();
        r.add_pgp(&pgp::only_for(whole.clone(), "budi@kantor.id")).unwrap();
        let mut found = choose(&bytes(&whole), "budi@contoh.id", Utc::now()).unwrap();
        found.public_subkeys.truncate(1);
        let i = r.add_found(found).unwrap();
        assert!(r.can_encrypt_to(Method::Pgp, "budi@contoh.id").unwrap() && r.can_encrypt_to(Method::Pgp, "budi@kantor.id").unwrap());
        assert!(i.post_quantum, "subkunci yang sudah dikenal tetap ada");
        assert_eq!(r.list().unwrap().len(), 1);
        // Menyimpan sekali lagi tidak menggandakan apa pun.
        let before = r.export_public(&i.id).unwrap().1;
        r.add_found(pgp::only_for(whole, "budi@contoh.id")).unwrap();
        assert_eq!(r.export_public(&i.id).unwrap().1.len(), before.len());
    }

    /// Domain memberi salinan lama dari kunci yang pencabutannya sudah tersimpan di Lettra.
    #[test]
    fn kunci_yang_dicabut_tidak_hidup_lagi() {
        use ::pgp::packet::{SignatureConfig, SignatureType, Subpacket, SubpacketData};
        let dir = tempfile::tempdir().unwrap();
        let r = Ring::for_test(dir.path());
        let k = pgp::generate("Budi", "budi@contoh.id", false).unwrap();
        let old = k.to_public_key();
        let mut c = SignatureConfig::from_key(&mut rand10::rng(), &k.primary_key, SignatureType::KeyRevocation).unwrap();
        c.hashed_subpackets = vec![Subpacket::regular(SubpacketData::SignatureCreationTime(::pgp::types::Timestamp::now())).unwrap()];
        let gone = c.sign_key(&k.primary_key, &::pgp::types::Password::empty(), k.primary_key.public_key()).unwrap();
        r.add_pgp(&old).unwrap();
        let mut revoked = old.clone();
        revoked.details.revocation_signatures.push(gone);
        assert!(choose(&bytes(&revoked), "budi@contoh.id", Utc::now()).is_none(), "yang dicabut tidak ditawarkan");
        r.add_pgp(&revoked).unwrap();
        assert!(!r.can_encrypt_to(Method::Pgp, "budi@contoh.id").unwrap());
        assert_eq!(r.add_found(choose(&bytes(&old), "budi@contoh.id", Utc::now()).unwrap()).unwrap_err(), "Kunci ini sudah dicabut pemiliknya");
        assert!(!r.can_encrypt_to(Method::Pgp, "budi@contoh.id").unwrap());
    }

    #[test]
    fn hanya_kunci_yang_ditampilkan_yang_bisa_disimpan() {
        let k = pgp::generate("Tina", "tina@ingat.id", false).unwrap().to_public_key();
        remember("tina@ingat.id", Some(k.clone()));
        assert!(shown("Tina@ingat.id", &pgp::fingerprint(&k)).is_some());
        assert!(shown("tina@ingat.id", "AB12").is_none());
        assert!(shown("lain@ingat.id", &pgp::fingerprint(&k)).is_none());
    }

    async fn serve(answer: Vec<u8>) -> Url {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}/k", l.local_addr().unwrap())).unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let mut b = [0u8; 2048];
                let _ = s.read(&mut b).await;
                let _ = s.write_all(&answer).await;
            }
        });
        url
    }

    #[tokio::test]
    async fn jawaban_server() {
        let c = client().no_proxy().build().unwrap();
        let ok = |n: usize| [format!("HTTP/1.1 200 OK\r\ncontent-length: {n}\r\nconnection: close\r\n\r\n").into_bytes(), vec![b'a'; n]].concat();
        assert_eq!(get(&c, serve(ok(10)).await).await.unwrap().unwrap().len(), 10);
        assert_eq!(get(&c, serve(ok(MAX_SIZE + 1)).await).await.unwrap_err(), "Berkas ini terlalu besar untuk sebuah kunci");
        assert_eq!(get(&c, serve(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_vec()).await).await, Ok(None));
        let away = serve(ok(10)).await;
        let moved = format!("HTTP/1.1 302 Found\r\nlocation: {away}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        assert_eq!(get(&c, serve(moved.into_bytes()).await).await.unwrap_err(), "Server menjawab HTTP 302");
    }

    /// Ke domain sungguhan, dijalankan dengan tangan: LETTRA_WKD=alamat cargo test wkd_sungguhan -- --ignored --nocapture
    #[tokio::test]
    #[ignore = "butuh internet"]
    async fn wkd_sungguhan() {
        for a in std::env::var("LETTRA_WKD").expect("LETTRA_WKD").split(',') {
            println!("{a}: {:?}", lookup(a).await.map(|k| k.map(|k| (pgp::fingerprint(&k), pgp::check(&k, Utc::now()).emails))));
        }
    }
}
