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
    let loopback = matches!(url.host_str(), Some("127.0.0.1") | Some("[::1]"));
    match url.scheme() {
        "https" => Ok(url),
        "http" if loopback => Ok(url),
        _ => Err("Server harus memakai HTTPS".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::server_url;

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
