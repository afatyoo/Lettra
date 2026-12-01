use url::Url;

pub fn server_url(email: &str, manual: Option<&str>) -> Result<Url, String> {
    let raw = match manual.map(str::trim).filter(|s| !s.is_empty()) {
        Some(m) => m.to_string(),
        None => {
            let (user, domain) = email.trim().split_once('@').ok_or("Alamat email tidak valid")?;
            let ok = !domain.is_empty()
                && domain.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
            if user.is_empty() || !ok {
                return Err("Alamat email tidak valid".into());
            }
            format!("https://{}", domain.to_ascii_lowercase())
        }
    };
    let url = Url::parse(&raw).map_err(|_| "Alamat server tidak valid".to_string())?;
    match url.scheme() {
        "https" => Ok(url),
        "http" if is_loopback(&url) => Ok(url),
        _ => Err("Server harus memakai HTTPS".into()),
    }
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
}
