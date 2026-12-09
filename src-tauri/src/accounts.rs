//! Daftar akun yang masuk (`accounts.json`) dan akun yang sedang dipilih.
use crate::account::Account;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct AccountsFile {
    pub current: Option<String>,
    pub accounts: Vec<Account>,
}

impl AccountsFile {
    pub fn find(&self, email: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.email == email)
    }
}

fn file(dir: &Path) -> PathBuf {
    dir.join("accounts.json")
}

fn legacy_file(dir: &Path) -> PathBuf {
    dir.join("account.json")
}

/// Tambah akun (menggantikan entri dengan email yang sama) dan jadikan akun terpilih.
pub fn add_account(mut f: AccountsFile, account: Account) -> AccountsFile {
    let email = account.email.clone();
    match f.accounts.iter_mut().find(|a| a.email == email) {
        Some(lama) => *lama = account,
        None => f.accounts.push(account),
    }
    f.current = Some(email);
    f
}

/// Lepas satu akun. Bila akun itu yang terpilih, pilihan pindah ke akun pertama yang tersisa.
pub fn remove_account(mut f: AccountsFile, email: &str) -> AccountsFile {
    f.accounts.retain(|a| a.email != email);
    let masih_ada = f.current.as_deref().map(|c| f.find(c).is_some()).unwrap_or(false);
    if !masih_ada {
        f.current = f.accounts.first().map(|a| a.email.clone());
    }
    f
}

pub fn validate_email_unique(f: &AccountsFile, email: &str) -> Result<(), String> {
    if f.find(email).is_some() {
        Err("Akun ini sudah masuk.".into())
    } else {
        Ok(())
    }
}

/// Tulis lewat berkas sementara lalu ganti nama, supaya daftar tidak pernah setengah tertulis.
pub fn write_atomic(path: &Path, body: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

pub fn save(dir: &Path, f: &AccountsFile) -> Result<(), String> {
    write_atomic(&file(dir), &serde_json::to_vec_pretty(f).map_err(|e| e.to_string())?)
}

/// Bila `accounts.json` belum ada tapi `account.json` (versi satu akun) ada, buat daftar darinya.
/// Berkas lama dibiarkan apa adanya.
pub fn migrate_legacy(dir: &Path) -> Result<(), String> {
    if file(dir).exists() {
        return Ok(());
    }
    let Ok(raw) = std::fs::read(legacy_file(dir)) else { return Ok(()) };
    let account: Account = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
    save(dir, &add_account(AccountsFile::default(), account))
}

pub fn load(dir: &Path) -> Result<AccountsFile, String> {
    migrate_legacy(dir)?;
    match std::fs::read(file(dir)) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(AccountsFile::default()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn akun(email: &str) -> Account {
        Account { email: email.into(), server: url::Url::parse("https://mail.contoh.test").unwrap(), mail: None }
    }

    #[test]
    fn tambah_menggantikan_email_sama_dan_menjadikannya_terpilih() {
        let f = add_account(AccountsFile::default(), akun("a@x.test"));
        let f = add_account(f, akun("b@x.test"));
        let mut ganti = akun("a@x.test");
        ganti.server = url::Url::parse("https://baru.contoh.test").unwrap();
        let f = add_account(f, ganti);
        assert_eq!(f.accounts.len(), 2);
        assert_eq!(f.current.as_deref(), Some("a@x.test"));
        assert_eq!(f.find("a@x.test").unwrap().server.as_str(), "https://baru.contoh.test/");
    }

    #[test]
    fn lepas_akun_terpilih_pindah_ke_akun_pertama_yang_tersisa() {
        let f = add_account(add_account(add_account(AccountsFile::default(), akun("a@x.test")), akun("b@x.test")), akun("c@x.test"));
        let f = remove_account(f, "c@x.test");
        assert_eq!(f.current.as_deref(), Some("a@x.test"));
        assert_eq!(f.accounts.len(), 2);
    }

    #[test]
    fn lepas_akun_lain_tidak_mengubah_pilihan() {
        let f = add_account(add_account(AccountsFile::default(), akun("a@x.test")), akun("b@x.test"));
        let f = remove_account(f, "a@x.test");
        assert_eq!(f.current.as_deref(), Some("b@x.test"));
    }

    #[test]
    fn lepas_akun_terakhir_tidak_ada_pilihan() {
        let f = remove_account(add_account(AccountsFile::default(), akun("a@x.test")), "a@x.test");
        assert!(f.accounts.is_empty());
        assert_eq!(f.current, None);
        let kosong = remove_account(AccountsFile::default(), "tidak@ada.test");
        assert_eq!(kosong.current, None);
    }

    #[test]
    fn email_ganda_ditolak() {
        let f = add_account(AccountsFile::default(), akun("a@x.test"));
        assert_eq!(validate_email_unique(&f, "a@x.test").unwrap_err(), "Akun ini sudah masuk.");
        assert!(validate_email_unique(&f, "b@x.test").is_ok());
    }

    #[test]
    fn migrasi_dari_account_json_lama_dan_berkas_lama_dibiarkan() {
        let dir = tempfile::tempdir().unwrap();
        let lama = serde_json::to_vec(&akun("a@x.test")).unwrap();
        std::fs::write(dir.path().join("account.json"), &lama).unwrap();
        let f = load(dir.path()).unwrap();
        assert_eq!(f.current.as_deref(), Some("a@x.test"));
        assert_eq!(f.accounts.len(), 1);
        assert!(dir.path().join("accounts.json").exists());
        assert_eq!(std::fs::read(dir.path().join("account.json")).unwrap(), lama);
    }

    #[test]
    fn migrasi_tidak_menimpa_accounts_json_yang_sudah_ada() {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path(), &AccountsFile::default()).unwrap();
        std::fs::write(dir.path().join("account.json"), serde_json::to_vec(&akun("a@x.test")).unwrap()).unwrap();
        let f = load(dir.path()).unwrap();
        assert!(f.accounts.is_empty(), "akun yang sudah keluar tidak boleh muncul lagi");
    }

    #[test]
    fn tanpa_berkas_apa_pun_daftar_kosong() {
        let dir = tempfile::tempdir().unwrap();
        let f = load(dir.path()).unwrap();
        assert!(f.accounts.is_empty() && f.current.is_none());
    }

    #[test]
    fn tulis_atomik_mengganti_isi_dan_tidak_meninggalkan_berkas_sementara() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("accounts.json");
        write_atomic(&p, b"satu").unwrap();
        write_atomic(&p, b"dua").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"dua");
        assert!(!dir.path().join("accounts.json.tmp").exists());
    }
}
