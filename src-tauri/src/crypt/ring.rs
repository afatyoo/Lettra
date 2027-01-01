//! Gantungan kunci: kunci OpenPGP dan sertifikat S/MIME, milik sendiri dan milik orang lain.
//! Disimpan di satu berkas. Bagian pribadinya disegel dengan kunci acak yang ada di Keychain,
//! Credential Manager, atau Secret Service (yang terlalu sempit untuk menyimpan kunci RSA langsung).
use super::{pgp, smime};
use ::pgp::composed::{SignedPublicKey, SignedSecretKey};
use aws_lc_rs::aead;
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    Pgp,
    Smime,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Entry {
    /// Sidik jari (hex huruf besar).
    id: String,
    kind: Method,
    /// OpenPGP: armor. S/MIME: PEM, sertifikat pemiliknya di depan.
    public: String,
    /// Bagian pribadi yang disegel, base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secret: Option<String>,
}

/// Keterangan kunci untuk layar Pengaturan dan tawaran simpan.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KeyInfo {
    pub id: String,
    pub kind: Method,
    pub name: String,
    pub emails: Vec<String>,
    pub created: DateTime<Utc>,
    pub expires: Option<DateTime<Utc>>,
    /// Penerbit sertifikat; kosong untuk OpenPGP.
    pub issuer: String,
    pub mine: bool,
    pub revoked: bool,
    pub expired: bool,
    pub can_encrypt: bool,
    pub can_sign: bool,
    /// Email ke kunci ini tahan komputer kuantum.
    pub post_quantum: bool,
}

pub fn pgp_info(k: &SignedPublicKey, mine: bool, now: DateTime<Utc>) -> KeyInfo {
    let c = pgp::check(k, now);
    KeyInfo {
        id: pgp::fingerprint(k),
        kind: Method::Pgp,
        can_encrypt: c.can_encrypt(now),
        can_sign: c.can_sign(now),
        post_quantum: c.post_quantum(now),
        expired: c.expired(now),
        revoked: c.revoked,
        name: c.name,
        emails: c.emails,
        created: c.created,
        expires: c.expires,
        issuer: String::new(),
        mine,
    }
}

pub fn smime_info(cert: &[u8], mine: bool, now: DateTime<Utc>) -> Result<KeyInfo, String> {
    let i = smime::info(&smime::parse(cert)?);
    let live = i.created <= now && now < i.expires;
    Ok(KeyInfo {
        id: smime::fingerprint(cert),
        kind: Method::Smime,
        name: i.name,
        emails: i.emails,
        created: i.created,
        expires: Some(i.expires),
        issuer: i.issuer,
        mine,
        revoked: false,
        expired: !live,
        can_encrypt: live && i.can_encrypt,
        can_sign: live && i.can_sign,
        post_quantum: false,
    })
}

fn info(e: &Entry, now: DateTime<Utc>) -> Result<KeyInfo, String> {
    let mine = e.secret.is_some();
    match e.kind {
        Method::Pgp => Ok(pgp_info(&pgp::public_from(&e.public)?, mine, now)),
        Method::Smime => smime_info(smime::read_certs(e.public.as_bytes()).first().ok_or("Sertifikat tidak bisa dibaca")?, mine, now),
    }
}

/// Nama entri di penyimpanan kata sandi sistem.
const SEAL_NAME: &str = "lettra-email-keys";

enum Source {
    System,
    #[cfg(test)]
    Fixed([u8; 32]),
}

pub struct Ring {
    path: PathBuf,
    source: Source,
    seal: Mutex<Option<Zeroizing<[u8; 32]>>>,
    /// Baca, ubah, tulis berkasnya satu per satu.
    write: Mutex<()>,
}

/// Isi email terenkripsi yang disegel tidak bisa dibuka: kuncinya ditolak, hilang, atau isinya rusak.
pub const UNREADABLE: &str = "Email terenkripsi ini tidak bisa dibuka karena kuncinya di penyimpanan kata sandi sistem tidak bisa dibaca.";

static RING: OnceLock<Ring> = OnceLock::new();

/// Dipanggil sekali saat aplikasi mulai.
pub fn init(dir: &Path) {
    let _ = RING.set(Ring::new(dir));
}

pub fn global() -> Result<&'static Ring, String> {
    #[cfg(test)]
    return Ok(RING.get_or_init(|| Ring::for_test(&std::env::temp_dir().join(format!("lettra-uji-{}", std::process::id())))));
    #[cfg(not(test))]
    RING.get().ok_or_else(|| "Penyimpanan kunci belum siap".into())
}

fn hold<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Ring {
    fn new(dir: &Path) -> Ring {
        Ring { path: dir.join("email-keys.json"), source: Source::System, seal: Mutex::new(None), write: Mutex::new(()) }
    }

    #[cfg(test)]
    pub fn for_test(dir: &Path) -> Ring {
        Ring { source: Source::Fixed([7; 32]), ..Ring::new(dir) }
    }

    /// Pasang sebagai penyimpanan bersama, supaya jalur kirim dan baca yang sesungguhnya bisa diuji.
    #[cfg(test)]
    pub fn global_for_test(dir: &Path) -> &'static Ring {
        RING.get_or_init(|| Ring::for_test(dir))
    }

    fn load(&self) -> Result<Vec<Entry>, String> {
        match std::fs::read(&self.path) {
            Ok(raw) => serde_json::from_slice(&raw).map_err(|_| "Berkas kunci email rusak".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Tulis ke berkas sementara lalu ganti namanya, supaya mati listrik di tengah jalan tidak menghilangkan kunci.
    fn store(&self, list: &[Entry]) -> Result<(), String> {
        use std::io::Write;
        let dir = self.path.parent().ok_or("Berkas kunci email rusak")?;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("tmp");
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut f = o.open(&tmp).map_err(|e| e.to_string())?;
        f.write_all(&serde_json::to_vec_pretty(list).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        drop(f);
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }

    /// Kunci penyegel. Dibuat baru hanya kalau belum ada kunci pribadi yang bergantung padanya.
    fn seal_key(&self, may_create: bool) -> Result<Zeroizing<[u8; 32]>, String> {
        let mut held = hold(&self.seal);
        if let Some(k) = &*held {
            return Ok(k.clone());
        }
        let key = match &self.source {
            #[cfg(test)]
            Source::Fixed(k) => Zeroizing::new(*k),
            Source::System => match crate::auth::token_store::load(SEAL_NAME)? {
                Some(text) => {
                    let raw = Zeroizing::new(STANDARD.decode(text).unwrap_or_default());
                    Zeroizing::new(raw.as_slice().try_into().map_err(|_| "Kunci penyegel di penyimpanan kata sandi sistem rusak")?)
                }
                None if may_create => {
                    let mut k = Zeroizing::new([0u8; 32]);
                    aws_lc_rs::rand::fill(&mut *k).map_err(|_| "Kunci gagal dibuat")?;
                    crate::auth::token_store::save(SEAL_NAME, &STANDARD.encode(*k))?;
                    k
                }
                None => return Err("Kunci pribadi Anda tidak bisa dibuka karena kunci penyegelnya hilang dari penyimpanan kata sandi sistem. Impor lagi kunci dari cadangan.".into()),
            },
        };
        *held = Some(key.clone());
        Ok(key)
    }

    fn cipher(&self, may_create: bool) -> Result<aead::LessSafeKey, String> {
        let k = self.seal_key(may_create)?;
        Ok(aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_256_GCM, &*k).map_err(|_| "Kunci gagal dibuat")?))
    }

    fn seal(&self, id: &str, secret: &[u8], may_create: bool) -> Result<String, String> {
        let mut nonce = [0u8; 12];
        aws_lc_rs::rand::fill(&mut nonce).map_err(|_| "Kunci gagal dibuat")?;
        let mut body = secret.to_vec();
        self.cipher(may_create)?
            .seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce), aead::Aad::from(id.as_bytes()), &mut body)
            .map_err(|_| "Kunci gagal dibuat")?;
        Ok(STANDARD.encode([&nonce[..], &body].concat()))
    }

    /// Segel isi email terenkripsi yang harus menunggu di komputer ini. `what` membedakan kegunaannya.
    pub fn seal_text(&self, what: &str, text: &str) -> Result<String, String> {
        let first = !self.load()?.iter().any(|e| e.secret.is_some());
        self.seal(what, text.as_bytes(), first)
    }

    pub fn open_text(&self, what: &str, sealed: &str) -> Result<String, String> {
        // Mengimpor kunci pribadi lagi tidak menolong di sini, jadi pesannya tidak ikut pesan kunci pribadi.
        let raw = self.unseal(what, sealed, UNREADABLE).map_err(|_| UNREADABLE)?;
        String::from_utf8(raw.to_vec()).map_err(|_| UNREADABLE.into())
    }

    fn open(&self, e: &Entry) -> Result<Zeroizing<Vec<u8>>, String> {
        self.unseal(&e.id, e.secret.as_deref().unwrap_or_default(), "Kunci pribadi Anda tidak bisa dibuka. Impor lagi kunci dari cadangan.")
    }

    fn unseal(&self, id: &str, sealed: &str, problem: &str) -> Result<Zeroizing<Vec<u8>>, String> {
        let broken = || problem.to_string();
        let mut raw = Zeroizing::new(STANDARD.decode(sealed).map_err(|_| broken())?);
        if raw.len() < 28 {
            return Err(broken());
        }
        let nonce = aead::Nonce::try_assume_unique_for_key(&raw[..12]).map_err(|_| broken())?;
        let plain = self.cipher(false)?.open_in_place(nonce, aead::Aad::from(id.as_bytes()), &mut raw[12..]).map_err(|_| broken())?;
        Ok(Zeroizing::new(plain.to_vec()))
    }

    pub fn list(&self) -> Result<Vec<KeyInfo>, String> {
        let now = Utc::now();
        Ok(self.load()?.iter().filter_map(|e| info(e, now).ok()).collect())
    }

    fn put(&self, id: String, kind: Method, public: String, secret: Option<&[u8]>) -> Result<(), String> {
        let _one = hold(&self.write);
        let mut list = self.load()?;
        let old = list.iter().position(|e| e.id == id).map(|i| list.remove(i));
        let secret = match secret {
            Some(s) => Some(self.seal(&id, s, !list.iter().any(|e| e.secret.is_some()) && old.as_ref().is_none_or(|o| o.secret.is_none()))?),
            None => old.and_then(|o| o.secret),
        };
        list.push(Entry { id, kind, public, secret });
        self.store(&list)
    }

    /// Kunci harus punya pemilik dan alamat email yang jelas supaya bisa dicocokkan dengan penerima.
    fn worth(i: &KeyInfo) -> Result<(), String> {
        if i.revoked {
            return Err("Kunci ini sudah dicabut pemiliknya".into());
        }
        if i.emails.is_empty() {
            return Err("Kunci ini tidak memuat alamat email".into());
        }
        Ok(())
    }

    pub fn add_pgp(&self, k: &SignedPublicKey) -> Result<KeyInfo, String> {
        let i = pgp_info(k, false, Utc::now());
        // Pencabutan untuk kunci yang sudah disimpan tetap harus masuk.
        if !(i.revoked && self.load()?.iter().any(|e| e.id == i.id)) {
            Self::worth(&i)?;
        }
        if self.load()?.iter().any(|e| e.id == i.id && info(e, Utc::now()).is_ok_and(|o| o.revoked)) {
            return Err("Kunci ini sudah dicabut pemiliknya".into());
        }
        self.put(i.id.clone(), Method::Pgp, pgp::armor_public(k)?, None)?;
        self.one(&i.id)
    }

    /// Kunci dari domain penerima, yang hanya memuat alamat yang dicari. Kalau kuncinya sudah tersimpan
    /// untuk alamat lain, keduanya digabung.
    pub fn add_found(&self, k: SignedPublicKey) -> Result<KeyInfo, String> {
        let id = pgp::fingerprint(&k);
        let k = match self.load()?.iter().find(|e| e.id == id) {
            Some(old) => pgp::merge(k, pgp::public_from(&old.public)?),
            None => k,
        };
        self.add_pgp(&k)
    }

    /// Pernah menyimpan kunci OpenPGP lain untuk alamat ini, misalnya yang sudah kedaluwarsa.
    pub fn had_other(&self, email: &str, id: &str) -> Result<bool, String> {
        Ok(self.list()?.iter().any(|k| k.kind == Method::Pgp && k.id != id && k.emails.iter().any(|e| e == email)))
    }

    /// `k` sudah tanpa kata sandi.
    pub fn add_pgp_secret(&self, k: &SignedSecretKey) -> Result<KeyInfo, String> {
        let public = k.to_public_key();
        let i = pgp_info(&public, true, Utc::now());
        Self::worth(&i)?;
        let text = Zeroizing::new(pgp::armor_secret(k)?);
        self.put(i.id.clone(), Method::Pgp, pgp::armor_public(&public)?, Some(text.as_bytes()))?;
        self.one(&i.id)
    }

    pub fn add_smime(&self, chain: &[Vec<u8>], key: Option<&[u8]>) -> Result<KeyInfo, String> {
        let i = smime_info(chain.first().ok_or("Sertifikat tidak bisa dibaca")?, key.is_some(), Utc::now())?;
        Self::worth(&i)?;
        self.put(i.id.clone(), Method::Smime, smime::to_pem(chain), key)?;
        self.one(&i.id)
    }

    pub fn one(&self, id: &str) -> Result<KeyInfo, String> {
        self.list()?.into_iter().find(|k| k.id == id).ok_or_else(|| "Kunci tidak ditemukan".into())
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let _one = hold(&self.write);
        let mut list = self.load()?;
        list.retain(|e| e.id != id);
        self.store(&list)
    }

    /// Impor isi berkas: kunci OpenPGP, sertifikat, atau `.p12`.
    pub fn import(&self, data: &[u8], password: &str) -> Result<Vec<KeyInfo>, String> {
        let text = String::from_utf8_lossy(data);
        let mut out = Vec::new();
        if !text.contains("-----BEGIN PGP") {
            if text.contains("PRIVATE KEY-----") {
                return Err("Impor kunci pribadi S/MIME dari berkas .p12 atau .pfx".into());
            }
            let certs = smime::read_certs(data);
            if !certs.is_empty() {
                // Berkas berisi rantai sertifikat: hanya milik orangnya yang disimpan, sisanya ikut sebagai rantai.
                let people: Vec<&Vec<u8>> = certs.iter().filter(|c| smime::parse(c).is_ok_and(|c| !smime::info(&c).is_ca)).collect();
                if people.is_empty() {
                    return Err("Berkas ini hanya berisi sertifikat penerbit, bukan sertifikat email".into());
                }
                for p in people {
                    let mut chain = vec![p.clone()];
                    chain.extend(certs.iter().filter(|c| smime::parse(c).is_ok_and(|c| smime::info(&c).is_ca)).cloned());
                    out.push(self.add_smime(&chain, None)?);
                }
                return Ok(out);
            }
            if data.first() == Some(&0x30) {
                for (key, chain) in smime::read_p12(data, password)? {
                    out.push(self.add_smime(&chain, Some(&key))?);
                }
                return Ok(out);
            }
        }
        let found = pgp::read_keys(data);
        if found.is_empty() {
            return Err("Berkas ini tidak berisi kunci atau sertifikat yang dikenal".into());
        }
        // Semua kata sandi dibuka dulu, supaya tidak ada yang tersimpan setengah jalan.
        let ready = found.into_iter().map(|k| match k {
            pgp::Found::Secret(k) => pgp::unlock(k, password).map(pgp::Found::Secret),
            public => Ok(public),
        }).collect::<Result<Vec<_>, String>>()?;
        for k in ready {
            out.push(match k {
                pgp::Found::Public(k) => self.add_pgp(&k)?,
                pgp::Found::Secret(k) => self.add_pgp_secret(&k)?,
            });
        }
        Ok(out)
    }

    fn entry(&self, id: &str) -> Result<Entry, String> {
        self.load()?.into_iter().find(|e| e.id == id).ok_or_else(|| "Kunci tidak ditemukan".into())
    }

    /// Bagian publik, aman dibagikan. Mengembalikan akhiran nama berkas dan isinya.
    pub fn export_public(&self, id: &str) -> Result<(&'static str, Vec<u8>), String> {
        let e = self.entry(id)?;
        Ok((if e.kind == Method::Pgp { "asc" } else { "crt" }, e.public.into_bytes()))
    }

    /// Cadangan kunci pribadi yang dilindungi kata sandi.
    pub fn export_secret(&self, id: &str, password: &str) -> Result<(&'static str, Vec<u8>), String> {
        if password.chars().count() < 8 {
            return Err("Kata sandi cadangan minimal 8 huruf".into());
        }
        let e = self.entry(id)?;
        let secret = self.open(&e)?;
        match e.kind {
            Method::Pgp => {
                let k = pgp::secret_from(std::str::from_utf8(&secret).unwrap_or_default())?;
                Ok(("asc", pgp::armor_secret(&pgp::lock(k, password)?)?.into_bytes()))
            }
            Method::Smime => Ok(("p12", smime::write_p12(&secret, &smime::read_certs(e.public.as_bytes()), password)?)),
        }
    }

    // ---------- untuk membuka ----------

    pub fn pgp_known(&self) -> Result<Vec<SignedPublicKey>, String> {
        Ok(self.load()?.iter().filter(|e| e.kind == Method::Pgp).filter_map(|e| pgp::public_from(&e.public).ok()).collect())
    }

    pub fn pgp_mine(&self) -> Result<Vec<SignedSecretKey>, String> {
        self.load()?.iter().filter(|e| e.kind == Method::Pgp && e.secret.is_some()).map(|e| pgp::secret_from(std::str::from_utf8(&self.open(e)?).unwrap_or_default())).collect()
    }

    pub fn smime_mine(&self) -> Result<Vec<smime::Own>, String> {
        self.load()?
            .iter()
            .filter(|e| e.kind == Method::Smime && e.secret.is_some())
            .filter_map(|e| smime::read_certs(e.public.as_bytes()).into_iter().next().map(|c| self.open(e).map(|k| (c, k))))
            .collect()
    }

    /// Apakah sertifikat persis ini sudah disimpan pengguna.
    pub fn has(&self, id: &str) -> bool {
        self.load().is_ok_and(|l| l.iter().any(|e| e.id == id))
    }

    // ---------- untuk mengirim ----------

    /// Kunci terbaik untuk satu alamat: yang terakhir disimpan dan masih bisa dipakai.
    fn pick(&self, method: Method, email: &str, ok: impl Fn(&KeyInfo) -> bool) -> Result<Option<Entry>, String> {
        let now = Utc::now();
        let email = email.trim().to_ascii_lowercase();
        Ok(self.load()?.into_iter().rev().find(|e| e.kind == method && info(e, now).is_ok_and(|i| i.emails.contains(&email) && ok(&i))))
    }

    pub fn can_sign(&self, method: Method, email: &str) -> Result<bool, String> {
        Ok(self.pick(method, email, |i| i.mine && i.can_sign)?.is_some())
    }

    pub fn can_encrypt_to(&self, method: Method, email: &str) -> Result<bool, String> {
        Ok(self.pick(method, email, |i| i.can_encrypt)?.is_some())
    }

    /// Seperti `can_encrypt_to`, tetapi hanya kunci yang kunci pribadinya ada di sini, jadi salinannya bisa dibuka lagi.
    pub fn can_encrypt_self(&self, method: Method, email: &str) -> Result<bool, String> {
        Ok(self.pick(method, email, |i| i.mine && i.can_encrypt)?.is_some())
    }

    /// Kunci untuk mengenkripsi ke `email`. `own`: alamat pengirim sendiri, wajib kunci yang bisa dibuka di sini.
    fn encrypt_key(&self, method: Method, email: &str, own: bool) -> Result<Entry, String> {
        self.pick(method, email, |i| i.can_encrypt && (i.mine || !own))?.ok_or_else(|| if own { format!("Anda belum punya kunci untuk {email}") } else { format!("Belum ada kunci untuk {email}") })
    }

    pub fn pgp_to(&self, email: &str, own: bool) -> Result<SignedPublicKey, String> {
        let e = self.encrypt_key(Method::Pgp, email, own)?;
        pgp::public_from(&e.public)
    }

    /// Kunci yang akan dipakai untuk alamat ini memakai post-quantum.
    pub fn post_quantum_to(&self, email: &str, own: bool) -> bool {
        let now = Utc::now();
        self.pgp_to(email, own).is_ok_and(|k| pgp::check(&k, now).post_quantum(now))
    }

    pub fn smime_to(&self, email: &str, own: bool) -> Result<Vec<u8>, String> {
        let e = self.encrypt_key(Method::Smime, email, own)?;
        smime::read_certs(e.public.as_bytes()).into_iter().next().ok_or_else(|| "Sertifikat tidak bisa dibaca".into())
    }

    pub fn pgp_signer(&self, email: &str) -> Result<SignedSecretKey, String> {
        let e = self.pick(Method::Pgp, email, |i| i.mine && i.can_sign)?.ok_or_else(|| format!("Anda belum punya kunci untuk {email}"))?;
        pgp::secret_from(std::str::from_utf8(&self.open(&e)?).unwrap_or_default())
    }

    /// Kunci pribadi (PKCS#8) dan rantai sertifikatnya.
    pub fn smime_signer(&self, email: &str) -> Result<(Zeroizing<Vec<u8>>, Vec<Vec<u8>>), String> {
        let e = self.pick(Method::Smime, email, |i| i.mine && i.can_sign)?.ok_or_else(|| format!("Anda belum punya kunci untuk {email}"))?;
        Ok((self.open(&e)?, smime::read_certs(e.public.as_bytes())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kunci_tersimpan_tersegel_dan_bisa_dicadangkan() {
        let dir = tempfile::tempdir().unwrap();
        let r = Ring::for_test(dir.path());
        let k = pgp::generate("Sari", "sari@contoh.test", false).unwrap();
        let i = r.add_pgp_secret(&k).unwrap();
        assert!(i.mine && i.can_encrypt && i.can_sign);
        let raw = std::fs::read_to_string(dir.path().join("email-keys.json")).unwrap();
        assert!(!raw.contains("PRIVATE KEY"), "kunci pribadi tidak boleh tersimpan terbuka");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.path().join("email-keys.json")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // Mengimpor bagian publiknya saja tidak menghilangkan bagian pribadi.
        r.add_pgp(&k.to_public_key()).unwrap();
        assert!(r.one(&i.id).unwrap().mine);
        assert!(r.export_secret(&i.id, "pendek").is_err());
        let (ext, backup) = r.export_secret(&i.id, "kata sandi panjang").unwrap();
        assert_eq!(ext, "asc");
        r.remove(&i.id).unwrap();
        assert!(r.list().unwrap().is_empty());
        assert_eq!(r.import(&backup, "").unwrap_err(), "Kunci ini dilindungi kata sandi");
        assert_eq!(r.import(&backup, "salah").unwrap_err(), "Kata sandi kunci salah");
        assert_eq!(r.import(&backup, "kata sandi panjang").unwrap()[0].id, i.id);
        assert_eq!(r.pgp_mine().unwrap().len(), 1);
        // Berkas publik yang dibagikan tidak memuat bagian pribadi.
        let shared = String::from_utf8(r.export_public(&i.id).unwrap().1).unwrap();
        assert!(shared.contains("PUBLIC KEY BLOCK") && !shared.contains("PRIVATE"));
        // Segel terikat pada kunci dan berkasnya: dengan penyegel lain tidak terbuka.
        let other = Ring { source: Source::Fixed([8; 32]), ..Ring::new(dir.path()) };
        assert!(other.pgp_mine().is_err());
    }

    #[test]
    fn sertifikat_masuk_dari_p12_dan_pem() {
        let dir = tempfile::tempdir().unwrap();
        let r = Ring::for_test(dir.path());
        let p12 = include_bytes!("testdata/sari.p12");
        assert_eq!(r.import(p12, "").unwrap_err(), "Berkas ini dilindungi kata sandi");
        let i = r.import(p12, "uji").unwrap().remove(0);
        assert!(i.mine && i.kind == Method::Smime && i.issuer == "Lettra Uji CA");
        assert!(r.can_sign(Method::Smime, "Sari@Contoh.test").unwrap() && !r.can_sign(Method::Pgp, "sari@contoh.test").unwrap());
        let (ext, backup) = r.export_secret(&i.id, "kata sandi panjang").unwrap();
        assert_eq!(ext, "p12");
        r.remove(&i.id).unwrap();
        assert_eq!(r.import(&backup, "kata sandi panjang").unwrap()[0].id, i.id);
        assert_eq!(r.smime_mine().unwrap().len(), 1);
        let b = r.import(include_bytes!("testdata/budi.pem"), "").unwrap().remove(0);
        assert!(!b.mine);
        assert!(r.import(include_bytes!("testdata/ca.pem"), "").unwrap_err().contains("penerbit"));
        assert!(r.import(b"halo", "").is_err());
        assert!(r.import(b"-----BEGIN PRIVATE KEY-----\nAA==\n-----END PRIVATE KEY-----", "").unwrap_err().contains(".p12"));
    }
}
