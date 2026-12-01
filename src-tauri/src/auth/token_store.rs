use keyring::{Entry, Error};

const SERVICE: &str = "id.co.excellent.lettra";

fn entry(email: &str) -> Result<Entry, String> {
    Entry::new(SERVICE, email).map_err(|e| e.to_string())
}

pub fn save(email: &str, refresh_token: &str) -> Result<(), String> {
    entry(email)?.set_password(refresh_token).map_err(|e| e.to_string())
}

pub fn load(email: &str) -> Result<Option<String>, String> {
    match entry(email)?.get_password() {
        Ok(v) => Ok(Some(v)),
        Err(Error::NoEntry) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

pub fn delete(email: &str) -> Result<(), String> {
    match entry(email)?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "menulis ke keychain OS"]
    fn simpan_baca_hapus() {
        let email = "uji-keychain@lettra.test";
        save(email, "nilai-uji").unwrap();
        assert_eq!(load(email).unwrap().as_deref(), Some("nilai-uji"));
        delete(email).unwrap();
        assert_eq!(load(email).unwrap(), None);
    }
}
