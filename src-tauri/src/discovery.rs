use url::Url;

/// Domain dari alamat email, divalidasi sederhana.
pub fn email_domain(email: &str) -> Result<String, String> {
    let (user, domain) = email.trim().split_once('@').ok_or("Alamat email tidak valid")?;
    let ok = !domain.is_empty()
        && domain.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if user.is_empty() || !ok {
        return Err("Alamat email tidak valid".into());
    }
    Ok(domain.to_ascii_lowercase())
}

pub fn server_url(email: &str, manual: Option<&str>) -> Result<Url, String> {
    let raw = match manual.map(str::trim).filter(|s| !s.is_empty()) {
        Some(m) => m.to_string(),
        None => format!("https://{}", email_domain(email)?),
    };
    let url = Url::parse(&raw).map_err(|_| "Alamat server tidak valid".to_string())?;
    match url.scheme() {
        "https" => Ok(url),
        "http" if is_loopback(&url) => Ok(url),
        _ => Err("Server harus memakai HTTPS".into()),
    }
}

/// Satu record SRV yang sudah disederhanakan, supaya pemilihan bisa diuji tanpa DNS.
#[derive(Clone, Debug, PartialEq)]
pub struct Srv {
    pub priority: u16,
    pub weight: u16,
    pub port: u16,
    pub target: String,
}

/// Pilih target sesuai RFC 2782: prioritas terendah, lalu berbobot.
/// Target "." berarti layanan tidak tersedia di domain itu.
pub fn pick_srv(records: &[Srv]) -> Option<Srv> {
    let usable: Vec<&Srv> = records.iter().filter(|r| !r.target.is_empty() && r.target != ".").collect();
    let lowest = usable.iter().map(|r| r.priority).min()?;
    let group: Vec<&Srv> = usable.iter().copied().filter(|r| r.priority == lowest).collect();
    let total: u32 = group.iter().map(|r| r.weight as u32).sum();
    if total == 0 {
        return group.first().map(|r| (*r).clone());
    }
    let mut point = rand::Rng::random_range(&mut rand::rng(), 0..total);
    for r in &group {
        if point < r.weight as u32 {
            return Some((*r).clone());
        }
        point -= r.weight as u32;
    }
    group.last().map(|r| (*r).clone())
}

fn srv_url(pick: &Srv) -> Option<String> {
    let host = pick.target.trim_end_matches('.');
    if host.is_empty() {
        return None;
    }
    Some(if pick.port == 443 { format!("https://{host}") } else { format!("https://{host}:{}", pick.port) })
}

/// Query DNS SRV `_jmap._tcp.<domain>`. Gagal atau kosong berarti pemanggil memakai tebakan domain.
async fn srv_records(domain: &str) -> Vec<Srv> {
    srv_lookup(&format!("_jmap._tcp.{domain}")).await
}

/// Query DNS SRV untuk nama lengkap, misalnya `_imaps._tcp.contoh.test`. Gagal berarti daftar kosong.
pub async fn srv_lookup(name: &str) -> Vec<Srv> {
    use hickory_resolver::TokioResolver;
    use hickory_resolver::proto::rr::RData;
    let Ok(builder) = TokioResolver::builder_tokio() else { return Vec::new() };
    let Ok(resolver) = builder.build() else { return Vec::new() };
    let name = name.to_string();
    let Ok(Ok(lookup)) = tokio::time::timeout(std::time::Duration::from_secs(4), resolver.srv_lookup(name)).await else {
        return Vec::new();
    };
    lookup
        .answers()
        .iter()
        .filter_map(|rec| match &rec.data {
            RData::SRV(srv) => Some(Srv {
                priority: srv.priority,
                weight: srv.weight,
                port: srv.port,
                target: srv.target.to_utf8().trim_end_matches('.').to_string(),
            }),
            _ => None,
        })
        .collect()
}

/// Tentukan alamat server: isian manual menang, lalu SRV, lalu tebakan `https://<domain>`.
pub async fn discover(email: &str, manual: Option<&str>) -> Result<Url, String> {
    if manual.map(str::trim).is_some_and(|m| !m.is_empty()) {
        return server_url(email, manual);
    }
    let domain = email_domain(email)?;
    let pick = pick_srv(&srv_records(&domain).await);
    if let Some(url) = pick.as_ref().and_then(srv_url) {
        // Hasil SRV tetap lewat validasi yang sama: wajib HTTPS.
        if let Ok(parsed) = Url::parse(&url) {
            if parsed.scheme() == "https" {
                return Ok(parsed);
            }
        }
    }
    server_url(email, None)
}

pub fn is_loopback(url: &Url) -> bool {
    matches!(url.host_str(), Some("127.0.0.1") | Some("[::1]"))
}

/// Alamat yang diumumkan server (OAuth, JMAP). Untuk server development di loopback,
/// host yang diumumkan diganti dengan alamat server itu sendiri. Server lain wajib HTTPS.
pub fn resolve_advertised(server: &Url, advertised: &str) -> Result<Url, String> {
    let adv = Url::parse(advertised).map_err(|_| format!("Alamat dari server tidak valid: {advertised}"))?;
    if is_loopback(server) {
        let mut out = server.clone();
        out.set_path(adv.path());
        out.set_query(adv.query());
        return Ok(out);
    }
    if adv.scheme() != "https" {
        return Err("Server mengumumkan alamat tanpa HTTPS".into());
    }
    Ok(adv)
}

#[cfg(test)]
mod tests {
    use super::{resolve_advertised, server_url};
    use url::Url;

    #[test]
    fn loopback_memakai_alamat_server_sendiri() {
        let s = Url::parse("http://127.0.0.1:8080").unwrap();
        let u = resolve_advertised(&s, "https://mail.lettra.test/jmap/?a=1").unwrap();
        assert_eq!(u.as_str(), "http://127.0.0.1:8080/jmap/?a=1");
    }

    #[test]
    fn server_asli_wajib_https() {
        let s = Url::parse("https://mail.contoh.test").unwrap();
        assert_eq!(resolve_advertised(&s, "https://api.contoh.test/jmap/").unwrap().as_str(), "https://api.contoh.test/jmap/");
        assert!(resolve_advertised(&s, "http://api.contoh.test/jmap/").is_err());
    }

    #[test]
    fn dari_domain_email() {
        assert_eq!(server_url("Budi@Contoh.test", None).unwrap().as_str(), "https://contoh.test/");
    }

    #[test]
    fn isian_manual_menang() {
        let u = server_url("a@contoh.test", Some("https://mail.contoh.test")).unwrap();
        assert_eq!(u.as_str(), "https://mail.contoh.test/");
    }

    #[test]
    fn http_hanya_untuk_loopback() {
        assert!(server_url("a@x.test", Some("http://127.0.0.1:8080")).is_ok());
        assert!(server_url("a@x.test", Some("http://mail.x.test")).is_err());
    }

    #[test]
    fn email_tidak_valid_ditolak() {
        for e in ["", "budi", "@x.test", "budi@", "a@x.test/path"] {
            assert!(server_url(e, None).is_err(), "{e}");
        }
    }

    use super::{email_domain, pick_srv, srv_url, Srv};

    fn rec(priority: u16, weight: u16, port: u16, target: &str) -> Srv {
        Srv { priority, weight, port, target: target.to_string() }
    }

    #[test]
    fn memilih_prioritas_terendah() {
        let records = [rec(20, 0, 443, "b.test"), rec(10, 0, 443, "a.test")];
        assert_eq!(pick_srv(&records).unwrap().target, "a.test");
    }

    #[test]
    fn target_titik_berarti_tidak_ada_layanan() {
        assert!(pick_srv(&[rec(0, 0, 443, ".")]).is_none());
        assert!(pick_srv(&[]).is_none());
    }

    #[test]
    fn bobot_nol_diambil_yang_pertama() {
        let records = [rec(0, 0, 443, "a.test"), rec(0, 0, 443, "b.test")];
        assert_eq!(pick_srv(&records).unwrap().target, "a.test");
    }

    #[test]
    fn port_443_tidak_ditulis() {
        assert_eq!(srv_url(&rec(0, 0, 443, "mail.contoh.test.")).unwrap(), "https://mail.contoh.test");
        assert_eq!(srv_url(&rec(0, 0, 8443, "mail.contoh.test.")).unwrap(), "https://mail.contoh.test:8443");
        assert!(srv_url(&rec(0, 0, 443, ".")).is_none());
    }

    #[test]
    fn domain_email_divalidasi() {
        assert_eq!(email_domain("Budi@Contoh.test").unwrap(), "contoh.test");
        for e in ["", "budi", "@x.test", "budi@", "a@x.test/path"] {
            assert!(email_domain(e).is_err(), "{e}");
        }
    }

    #[tokio::test]
    #[ignore = "butuh DNS jaringan sungguhan"]
    async fn srv_sungguhan_dari_dns() {
        let url = super::discover("uji@fastmail.com", None).await.unwrap();
        assert_eq!(url.as_str(), "https://api.fastmail.com/");
        let url = super::discover("uji@stalwart.email", None).await.unwrap();
        assert_eq!(url.as_str(), "https://mail.stalw.art/");
    }

    #[tokio::test]
    async fn tanpa_srv_jatuh_ke_domain_email() {
        let url = super::discover("uji@lettra.test", None).await.unwrap();
        assert_eq!(url.as_str(), "https://lettra.test/");
    }
}
