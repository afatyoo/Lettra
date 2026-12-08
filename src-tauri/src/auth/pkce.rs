use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use sha2::{Digest, Sha256};
use url::Url;

pub const CLIENT_ID: &str = "lettra";
pub const SCOPE: &str = "urn:ietf:params:oauth:scope:mail";
/// Scope tambahan, diminta hanya kalau server mengiklankannya. Stalwart baru
/// menyaring kemampuan sesi JMAP sesuai scope token.
const EXTRA_SCOPES: [&str; 2] = ["urn:ietf:params:oauth:scope:contacts", "urn:ietf:params:oauth:scope:calendars"];

/// Scope yang diminta: mail selalu, kontak dan kalender kalau ada di `scopes_supported`.
pub fn scope_for(supported: &[String]) -> String {
    let mut out = vec![SCOPE];
    out.extend(EXTRA_SCOPES.iter().copied().filter(|x| supported.iter().any(|s| s == x)));
    out.join(" ")
}

pub fn random_token() -> String {
    B64.encode(rand::random::<[u8; 32]>())
}

pub fn challenge(verifier: &str) -> String {
    B64.encode(Sha256::digest(verifier.as_bytes()))
}

pub fn authorize_url(endpoint: &str, redirect: &str, state: &str, challenge: &str, login_hint: &str, scope: &str) -> Result<Url, String> {
    Url::parse_with_params(
        endpoint,
        [
            ("response_type", "code"),
            ("client_id", CLIENT_ID),
            ("redirect_uri", redirect),
            ("scope", scope),
            ("state", state),
            ("code_challenge", challenge),
            ("code_challenge_method", "S256"),
            ("login_hint", login_hint),
        ],
    )
    .map_err(|e| e.to_string())
}

pub fn parse_callback(request_line: &str, state: &str) -> Result<String, String> {
    let path = request_line.split_whitespace().nth(1).ok_or("Permintaan tidak valid")?;
    let url = Url::parse("http://127.0.0.1").and_then(|b| b.join(path)).map_err(|e| e.to_string())?;
    if url.path() != "/callback" {
        return Err("Bukan callback".into());
    }
    let get = |k: &str| url.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
    if get("state").as_deref() != Some(state) {
        return Err("State tidak cocok".into());
    }
    if let Some(e) = get("error") {
        return Err(format!("Login ditolak: {e}"));
    }
    get("code").ok_or_else(|| "Kode login tidak ada".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_sesuai_rfc7636() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn url_authorize_lengkap() {
        let u = authorize_url("https://s.test/login", "http://127.0.0.1:5000/callback", "st", "ch", "a@s.test", SCOPE).unwrap();
        let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["client_id"], "lettra");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["scope"], "urn:ietf:params:oauth:scope:mail");
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:5000/callback");
    }

    #[test]
    fn scope_ikut_yang_didukung_server() {
        assert_eq!(scope_for(&[]), SCOPE);
        let all: Vec<String> = ["openid", SCOPE, "urn:ietf:params:oauth:scope:contacts", "urn:ietf:params:oauth:scope:calendars"]
            .iter().map(|s| s.to_string()).collect();
        assert_eq!(
            scope_for(&all),
            "urn:ietf:params:oauth:scope:mail urn:ietf:params:oauth:scope:contacts urn:ietf:params:oauth:scope:calendars"
        );
    }

    #[test]
    fn callback_memeriksa_state() {
        let line = "GET /callback?code=abc&state=st HTTP/1.1";
        assert_eq!(parse_callback(line, "st").unwrap(), "abc");
        assert!(parse_callback(line, "lain").is_err());
        assert!(parse_callback("GET /callback?error=access_denied&state=st HTTP/1.1", "st").is_err());
        assert!(parse_callback("GET /favicon.ico HTTP/1.1", "st").is_err());
    }
}
