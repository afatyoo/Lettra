//! Akun yang tersimpan, access token, dan koneksi ke server.
use crate::auth::{flow, token_store};
use crate::jmap::{Error, Session};
use crate::store::Store;
use crate::sync::Db;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use url::Url;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Account {
    pub email: String,
    pub server: Url,
    /// Diisi untuk akun IMAP/POP3 + SMTP; kosong untuk akun JMAP.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail: Option<crate::mailconf::MailConf>,
}

pub struct Active {
    pub account: Account,
    pub db: Db,
    /// Access token tidak pernah keluar dari proses Rust.
    token: tokio::sync::Mutex<Option<(String, Instant)>>,
    /// Mencegah dua sync atau flush berjalan bersamaan.
    pub busy: tokio::sync::Mutex<()>,
    /// Hanya satu pengirim email. Terpisah dari `busy`, supaya tidak menunggu sinkron.
    pub sending: tokio::sync::Mutex<()>,
    /// Membangunkan pengirim email: ada kiriman baru atau waktunya berubah.
    pub outbox_wake: tokio::sync::Notify,
    /// Membangunkan pengecekan email yang ditunda.
    pub snooze_wake: tokio::sync::Notify,
    /// Koneksi IMAP yang dipakai ulang; paling banyak tiga sekaligus (sync, buka email, cari) agar tidak kena batas server.
    imap_idle: std::sync::Mutex<Vec<(crate::mailconf::ImapSession, Instant)>>,
    imap_slots: Arc<tokio::sync::Semaphore>,
    /// Nomor pencarian server terakhir. Hanya satu yang jalan; yang lama berhenti begitu ada yang baru.
    pub search_turn: std::sync::atomic::AtomicU64,
    pub searching: tokio::sync::Mutex<()>,
}

/// Koneksi IMAP pinjaman. Saat dilepas, koneksi kembali ke kumpulan akun.
pub struct PooledImap<'a> {
    session: Option<crate::mailconf::ImapSession>,
    owner: &'a Active,
    _slot: tokio::sync::OwnedSemaphorePermit,
}

impl std::ops::Deref for PooledImap<'_> {
    type Target = crate::mailconf::ImapSession;
    fn deref(&self) -> &Self::Target {
        self.session.as_ref().expect("sesi ada")
    }
}

impl std::ops::DerefMut for PooledImap<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.session.as_mut().expect("sesi ada")
    }
}

impl PooledImap<'_> {
    /// Koneksi yang mungkin rusak (setelah error jaringan) tidak dikembalikan.
    pub fn discard(mut self) {
        self.session = None;
    }
}

impl Drop for PooledImap<'_> {
    fn drop(&mut self) {
        // Koneksi yang putus atau beku tidak dikembalikan: peminjam berikutnya membuat yang baru.
        if let Some(s) = self.session.take().filter(|s| !s.get_ref().broken()) {
            self.owner.imap_idle.lock().unwrap_or_else(|p| p.into_inner()).push((s, Instant::now()));
        }
    }
}

/// Nama berkas biasa, dan nama yang tidak mungkin dipakai alamat lain (`a-b@x` dan `a.b@x` sama-sama `a_b_x`).
fn db_names(dir: &Path, email: &str) -> (PathBuf, PathBuf) {
    let name: String = email.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let rest: Vec<String> = email.chars().filter(|c| !c.is_ascii_alphanumeric()).map(|c| format!("{:x}", c as u32)).collect();
    (dir.join(format!("{name}.db")), dir.join(format!("{name}-{}.db", rest.join("-"))))
}

/// Berkas khusus hanya ada kalau `claim_db` membuatnya, jadi akun lama tetap memakai nama biasa.
fn db_file(dir: &Path, email: &str) -> PathBuf {
    let (plain, own) = db_names(dir, email);
    if own.exists() { own } else { plain }
}

/// Akun lain di daftar yang memakai berkas ini.
fn shared(dir: &Path, email: &str, db: &Path) -> Result<bool, String> {
    Ok(crate::accounts::load(dir)?.accounts.iter().any(|a| a.email != email && db_file(dir, &a.email) == db))
}

/// Akun baru yang nama berkasnya sudah dipakai akun lain mendapat berkas sendiri.
fn claim_db(dir: &Path, email: &str) -> Result<(), String> {
    let (plain, own) = db_names(dir, email);
    let known = crate::accounts::load(dir)?.find(email).is_some();
    if known || own.exists() || !shared(dir, email, &plain)? {
        return Ok(());
    }
    std::fs::File::create(&own).map(|_| ()).map_err(|e| e.to_string())
}

fn open(dir: &Path, account: Account, token: Option<(String, Instant)>) -> Result<Arc<Active>, String> {
    let store = Store::open(&db_file(dir, &account.email))?;
    // Gagal di sini (mis. Keychain terkunci) tidak boleh menghalangi akunnya; dicoba lagi saat Lettra dibuka berikutnya.
    let _ = store.seal_old();
    let db = Mutex::new(store);
    Ok(Arc::new(Active { account, db, token: tokio::sync::Mutex::new(token), busy: Default::default(), sending: Default::default(), outbox_wake: Default::default(), snooze_wake: Default::default(), imap_idle: Default::default(), imap_slots: Arc::new(tokio::sync::Semaphore::new(3)), search_turn: Default::default(), searching: Default::default() }))
}

/// Kata sandi akun uji untuk tes ke server lokal, supaya tes tidak menyentuh keychain.
#[cfg(test)]
static TEST_PASSWORDS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

#[cfg(test)]
fn test_password(email: &str) -> Option<String> {
    TEST_PASSWORDS.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|(e, _)| e == email).map(|(_, p)| p.clone())
}

/// Akun untuk tes ke server lokal: JMAP masuk dengan Basic, IMAP memakai kata sandi ini.
#[cfg(test)]
pub fn for_test(dir: &Path, account: Account, password: &str) -> Arc<Active> {
    TEST_PASSWORDS.lock().unwrap_or_else(|p| p.into_inner()).push((account.email.clone(), password.to_string()));
    open(dir, account, None).unwrap()
}

fn expiry(t: &flow::Tokens) -> Instant {
    Instant::now() + Duration::from_secs(t.expires_in.unwrap_or(600).saturating_sub(60))
}

pub fn sign_in(dir: &Path, account: Account, tokens: flow::Tokens) -> Result<Arc<Active>, String> {
    let refresh = tokens.refresh_token.as_ref().ok_or("Server tidak memberi refresh token")?;
    token_store::save(&account.email, refresh)?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    claim_db(dir, &account.email)?;
    let until = expiry(&tokens);
    open(dir, account, Some((tokens.access_token, until)))
}

/// Buka akun tersimpan tanpa menghubungi server (supaya bisa dibuka offline).
/// `None` bila refresh token-nya sudah tidak ada.
pub fn open_saved(dir: &Path, account: Account) -> Result<Option<Arc<Active>>, String> {
    if token_store::load(&account.email)?.is_none() {
        return Ok(None);
    }
    Ok(Some(open(dir, account, None)?))
}

fn remove_if_exists(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// Hapus semua data lokal akun: database beserta berkas WAL dan SHM, dan cadangan
/// migrasi (`<db>.bak-v<angka>`). Cadangan itu salinan utuh database (email dan isinya), jadi harus
/// ikut hilang saat keluar. Berkas akun lain atau yang namanya hanya mirip tidak disentuh.
pub fn remove_local_data(dir: &Path, email: &str) -> Result<(), String> {
    let db = db_file(dir, email);
    // Dua akun dari versi lama bisa berbagi satu berkas; akun yang tersisa masih membutuhkannya.
    if shared(dir, email, &db)? {
        return Ok(());
    }
    for f in [db.with_extension("db-wal"), db.with_extension("db-shm")] {
        remove_if_exists(&f)?;
    }
    let awalan = format!("{}.bak-v", db.file_name().unwrap_or_default().to_string_lossy());
    for entri in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let berkas = entri.file_name().to_string_lossy().to_string();
        let ekor = berkas.strip_prefix(&awalan).unwrap_or("");
        // Cadangan bisa punya berkas pendamping SQLite (`-wal`, `-shm`) yang juga memuat isi email.
        let angka = ekor.strip_suffix("-wal").or_else(|| ekor.strip_suffix("-shm")).unwrap_or(ekor);
        if !angka.is_empty() && angka.chars().all(|c| c.is_ascii_digit()) {
            remove_if_exists(&entri.path())?;
        }
    }
    // Terakhir: keberadaannya yang menentukan nama berkas akun ini, juga kalau penghapusan di atas gagal dan diulang.
    remove_if_exists(&db)
}

/// Simpan akun IMAP/POP3: password ke keychain, lalu buka cache lokalnya.
pub fn sign_in_password(dir: &Path, account: Account, password: &str) -> Result<Arc<Active>, String> {
    token_store::save(&account.email, password)?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    claim_db(dir, &account.email)?;
    open(dir, account, None)
}

pub fn sign_out(dir: &Path, email: &str) -> Result<(), String> {
    token_store::delete(email)?;
    let _ = token_store::delete(&crate::dav::secret_name(email));
    remove_local_data(dir, email)
}

impl Active {
    async fn token(&self, force: bool) -> Result<String, Error> {
        // Kunci dipegang selama refresh: server memutar refresh token, jadi tidak boleh paralel.
        let mut cached = self.token.lock().await;
        if let Some((t, until)) = cached.as_ref() {
            if !force && Instant::now() < *until {
                return Ok(t.clone());
            }
        }
        let refresh = token_store::load(&self.account.email)?.ok_or(Error::Unauthorized)?;
        let tokens = flow::refresh(&self.account.server, &refresh).await?;
        if let Some(next) = &tokens.refresh_token {
            token_store::save(&self.account.email, next)?;
        }
        *cached = Some((tokens.access_token.clone(), expiry(&tokens)));
        Ok(tokens.access_token)
    }

    pub fn mail(&self) -> Option<&crate::mailconf::MailConf> {
        self.account.mail.as_ref()
    }

    pub fn is_ews(&self) -> bool {
        self.mail().map(|m| m.protocol == crate::mailconf::Protocol::Ews).unwrap_or(false)
    }

    pub fn is_imap(&self) -> bool {
        self.mail().map(|m| m.protocol == crate::mailconf::Protocol::Imap).unwrap_or(false)
    }

    pub fn is_pop3(&self) -> bool {
        self.mail().map(|m| m.protocol == crate::mailconf::Protocol::Pop3).unwrap_or(false)
    }

    /// Password akun IMAP/POP3 dari keychain (disimpan di tempat refresh token akun JMAP).
    pub fn password(&self) -> Result<String, Error> {
        #[cfg(test)]
        if let Some(p) = test_password(&self.account.email) {
            return Ok(p);
        }
        token_store::load(&self.account.email)?.ok_or(Error::Unauthorized)
    }

    /// Koneksi IMAP baru, di luar kumpulan (untuk IDLE yang memegangnya lama).
    /// Klien EWS untuk akun Exchange.
    pub fn ews(&self) -> Result<crate::ews::Ews, Error> {
        let conf = self.mail().filter(|m| m.protocol == crate::mailconf::Protocol::Ews).ok_or_else(|| Error::Rejected("Bukan akun Exchange".into()))?;
        crate::ews::Ews::new(conf, &self.password()?).map_err(Error::Rejected)
    }

    pub async fn imap_fresh(&self) -> Result<crate::mailconf::ImapSession, Error> {
        let conf = self.mail().ok_or_else(|| Error::Rejected("Bukan akun IMAP".into()))?;
        if conf.protocol == crate::mailconf::Protocol::Ews {
            return Err(Error::Rejected("Belum tersedia untuk akun Exchange".into()));
        }
        crate::imap::connect(conf, &self.password()?).await
    }

    /// Tutup koneksi cadangan. Carbonio memutus koneksi yang sedang membuka folder yang dihapus.
    pub fn drop_idle_imap(&self) {
        self.imap_idle.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }

    /// Pinjam koneksi IMAP dari kumpulan; koneksi lama dicek dulu dengan NOOP.
    pub async fn imap(&self) -> Result<PooledImap<'_>, Error> {
        if self.is_ews() {
            return Err(Error::Rejected("Belum tersedia untuk akun Exchange".into()));
        }
        let slot = self.imap_slots.clone().acquire_owned().await.map_err(|_| Error::Offline("IMAP".into()))?;
        loop {
            let reuse = self.imap_idle.lock().unwrap_or_else(|p| p.into_inner()).pop();
            let Some((mut s, since)) = reuse else { break };
            if since.elapsed() < std::time::Duration::from_secs(20) || s.noop().await.is_ok() {
                return Ok(PooledImap { session: Some(s), owner: self, _slot: slot });
            }
        }
        let s = self.imap_fresh().await?;
        Ok(PooledImap { session: Some(s), owner: self, _slot: slot })
    }

    pub async fn session(&self) -> Result<Session, Error> {
        if self.account.mail.is_some() {
            return Err(Error::Rejected("Tidak tersedia untuk akun IMAP/POP3".into()));
        }
        #[cfg(test)]
        if let Some(p) = test_password(&self.account.email) {
            use base64::Engine;
            let basic = base64::engine::general_purpose::STANDARD.encode(format!("{}:{p}", self.account.email));
            return Session::connect(&self.account.server, format!("Basic {basic}")).await;
        }
        let token = self.token(false).await?;
        match Session::connect(&self.account.server, format!("Bearer {token}")).await {
            Err(Error::Unauthorized) => {
                let token = self.token(true).await?;
                Session::connect(&self.account.server, format!("Bearer {token}")).await
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buat(dir: &Path, nama: &str) {
        std::fs::write(dir.join(nama), b"x").unwrap();
    }

    #[test]
    fn keluar_menghapus_semua_data_lokal_akun_itu_termasuk_cadangan_migrasi() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        for f in ["budi_contoh_test.db", "budi_contoh_test.db-wal", "budi_contoh_test.db-shm", "budi_contoh_test.db.bak-v0", "budi_contoh_test.db.bak-v1", "budi_contoh_test.db.bak-v12", "budi_contoh_test.db.bak-v0-wal", "budi_contoh_test.db.bak-v1-shm"] {
            buat(d, f);
        }
        remove_local_data(d, "budi@contoh.test").unwrap();
        let sisa: Vec<String> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        assert!(sisa.is_empty(), "masih ada: {sisa:?}");
    }

    #[test]
    fn keluar_tidak_menyentuh_data_akun_lain_atau_berkas_yang_namanya_mirip() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        for f in ["budi_contoh_test.db", "budi_contoh_test.db.bak-v0", "sari_contoh_test.db", "sari_contoh_test.db.bak-v0", "budi_contoh_test.db.bak-v0.txt", "budi_contoh_test2.db", "budi_contoh_test.db.bak-vx", "budi_contoh_test.db.bak-v0-walx", "budi_contoh_test.db.bak-v-wal"] {
            buat(d, f);
        }
        remove_local_data(d, "budi@contoh.test").unwrap();
        let mut sisa: Vec<String> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        sisa.sort();
        assert_eq!(sisa, ["budi_contoh_test.db.bak-v-wal", "budi_contoh_test.db.bak-v0-walx", "budi_contoh_test.db.bak-v0.txt", "budi_contoh_test.db.bak-vx", "budi_contoh_test2.db", "sari_contoh_test.db", "sari_contoh_test.db.bak-v0"]);
    }

    fn daftar(dir: &Path, emails: &[&str]) {
        let accounts = emails.iter().map(|e| Account { email: e.to_string(), server: Url::parse("https://mail.contoh.test").unwrap(), mail: None }).collect();
        crate::accounts::save(dir, &crate::accounts::AccountsFile { current: None, accounts }).unwrap();
    }

    #[test]
    fn akun_baru_yang_namanya_bentrok_mendapat_berkas_sendiri() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let lama = d.join("a_b_contoh_test.db");
        claim_db(d, "a.b@contoh.test").unwrap();
        assert_eq!(db_file(d, "a.b@contoh.test"), lama, "tanpa bentrok namanya tetap");
        buat(d, "a_b_contoh_test.db");
        daftar(d, &["a.b@contoh.test"]);

        claim_db(d, "a-b@contoh.test").unwrap();
        let sendiri = db_file(d, "a-b@contoh.test");
        assert_ne!(sendiri, lama);
        assert_eq!(db_file(d, "a.b@contoh.test"), lama);
        Store::open(&sendiri).unwrap().set_meta("signature", "Salam").unwrap();
        daftar(d, &["a.b@contoh.test", "a-b@contoh.test"]);
        // Mulai lagi, atau masuk ulang.
        claim_db(d, "a-b@contoh.test").unwrap();
        assert_eq!(Store::open(&db_file(d, "a-b@contoh.test")).unwrap().meta("signature").unwrap().as_deref(), Some("Salam"));

        // Mengeluarkan salah satu, juga dua kali, tidak menyentuh yang lain.
        buat(d, &format!("{}.bak-v1", sendiri.file_name().unwrap().to_string_lossy()));
        remove_local_data(d, "a-b@contoh.test").unwrap();
        remove_local_data(d, "a-b@contoh.test").unwrap();
        let sisa: Vec<String> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).filter(|f| f.contains(".db")).collect();
        assert_eq!(sisa, ["a_b_contoh_test.db"]);
    }

    #[test]
    fn akun_lama_yang_terlanjur_berbagi_berkas_tidak_saling_menghapus() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        buat(d, "a_b_contoh_test.db");
        daftar(d, &["a.b@contoh.test", "a-b@contoh.test"]);
        claim_db(d, "a-b@contoh.test").unwrap();
        assert_eq!(db_file(d, "a-b@contoh.test"), d.join("a_b_contoh_test.db"), "akun lama tetap di berkas yang sama");
        remove_local_data(d, "a-b@contoh.test").unwrap();
        assert!(d.join("a_b_contoh_test.db").exists());
        daftar(d, &["a.b@contoh.test"]);
        remove_local_data(d, "a.b@contoh.test").unwrap();
        assert!(!d.join("a_b_contoh_test.db").exists());
    }

    #[test]
    fn keluar_tanpa_data_lokal_tidak_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(remove_local_data(dir.path(), "tidak@ada.test").is_ok());
    }
}
