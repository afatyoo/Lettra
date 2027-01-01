//! OpenPGP: membaca kunci, mengenkripsi, membuka, menandatangani, dan memeriksa.
//! `pgp` (rPGP) hanya memeriksa kebenaran kriptografis; masa berlaku, pencabutan, dan kegunaan
//! kunci diperiksa di sini.
use ::pgp::composed::{
    ArmorOptions, Deserializable, DetachedSignature, EncryptionCaps, KeyType, Message, MessageBuilder, SecretKeyParamsBuilder,
    SignedPublicKey, SignedSecretKey, SubkeyParamsBuilder,
};
use ::pgp::crypto::{ecc_curve::ECCCurve, hash::HashAlgorithm, public_key::PublicKeyAlgorithm, sym::SymmetricKeyAlgorithm};
use ::pgp::packet::{PublicKey, PublicSubkey, Signature, SignatureType};
use ::pgp::types::{CompressionAlgorithm, KeyDetails, KeyVersion, Password, SigningKey, Tag};
use chrono::{DateTime, Utc};
use std::io::Read;

/// Batas isi setelah dibuka, supaya email kecil yang dimampatkan tidak menghabiskan memori.
const MAX_PLAIN: u64 = 150 * 1024 * 1024;

fn stamp(secs: u32) -> DateTime<Utc> {
    DateTime::from_timestamp(secs as i64, 0).unwrap_or_default()
}

/// Bagian kunci yang benar-benar boleh dipakai, setelah semua tanda tangan kuncinya diperiksa.
#[derive(Default)]
pub struct Checked {
    pub name: String,
    pub emails: Vec<String>,
    pub created: DateTime<Utc>,
    pub expires: Option<DateTime<Utc>>,
    pub revoked: bool,
    /// Subkunci enkripsi yang masih berlaku: post-quantum dulu, lalu terbaru dulu.
    encrypt: Vec<PublicSubkey>,
    /// Kunci utama boleh menandatangani.
    primary_signs: bool,
    /// Subkunci tanda tangan: kunci dan akhir masa berlakunya.
    sign: Vec<(PublicSubkey, Option<DateTime<Utc>>)>,
}

impl Checked {
    pub fn expired(&self, now: DateTime<Utc>) -> bool {
        self.expires.is_some_and(|e| e <= now)
    }
    pub fn can_encrypt(&self, now: DateTime<Utc>) -> bool {
        !self.revoked && !self.expired(now) && !self.encrypt.is_empty()
    }
    /// Email ke kunci ini memakai ML-KEM bersama X25519 (RFC 9980).
    pub fn post_quantum(&self, now: DateTime<Utc>) -> bool {
        self.can_encrypt(now) && self.encrypt.first().is_some_and(is_post_quantum)
    }
    pub fn can_sign(&self, now: DateTime<Utc>) -> bool {
        !self.revoked && !self.expired(now) && (self.primary_signs || self.sign.iter().any(|(_, end)| end.is_none_or(|e| e > now)))
    }
}

fn is_post_quantum(k: &PublicSubkey) -> bool {
    matches!(k.algorithm(), PublicKeyAlgorithm::MlKem768X25519 | PublicKeyAlgorithm::MlKem1024X448)
}

/// Tanda tangan sah terbaru dari daftar, menurut pemeriksa `ok`.
fn newest<'a>(list: &'a [Signature], ok: impl Fn(&Signature) -> bool) -> Option<&'a Signature> {
    list.iter().filter(|s| ok(s)).max_by_key(|s| s.created().map(|t| t.as_secs()).unwrap_or(0))
}

fn end_of(created: u32, sig: &Signature) -> Option<DateTime<Utc>> {
    sig.key_expiration_time().and_then(|d| d.as_secs()).map(|d| stamp(created.saturating_add(d)))
}

/// Nama dan alamat dari User ID, mis. `Sari <sari@contoh.test>`.
fn user(id: &[u8]) -> (String, String) {
    let text = String::from_utf8_lossy(id).trim().to_string();
    match text.rsplit_once('<') {
        Some((n, e)) => (n.trim().to_string(), e.trim_end_matches('>').trim().to_ascii_lowercase()),
        None if text.contains('@') && !text.contains(' ') => (String::new(), text.to_ascii_lowercase()),
        None => (text, String::new()),
    }
}

pub fn check(k: &SignedPublicKey, now: DateTime<Utc>) -> Checked {
    let p = &k.primary_key;
    let born = p.created_at().as_secs();
    let mut out = Checked { created: stamp(born), ..Default::default() };
    out.revoked = k.details.revocation_signatures.iter().any(|s| s.verify_key(p).is_ok());
    let mut flags: Option<&Signature> = newest(&k.details.direct_signatures, |s| s.typ() == Some(SignatureType::Key) && s.verify_key(p).is_ok());
    let mut best = (false, 0u32);
    for u in &k.details.users {
        let own = |s: &Signature| s.verify_certification(p, Tag::UserId, &u.id).is_ok();
        // User ID yang dicabut pemiliknya tidak dipakai lagi.
        let gone = newest(&u.signatures, |s| s.typ() == Some(SignatureType::CertRevocation) && own(s));
        let Some(sig) = newest(&u.signatures, |s| s.typ() != Some(SignatureType::CertRevocation) && own(s)) else { continue };
        let at = sig.created().map(|t| t.as_secs()).unwrap_or(0);
        if gone.is_some_and(|g| g.created().map(|t| t.as_secs()).unwrap_or(0) >= at) {
            continue;
        }
        let (name, email) = user(u.id.id());
        if !email.is_empty() && !out.emails.contains(&email) {
            out.emails.push(email);
        }
        let rank = (sig.is_primary(), at);
        if out.name.is_empty() || rank > best {
            if !name.is_empty() {
                out.name = name;
            }
            best = rank;
            flags = Some(sig);
        }
    }
    // Kunci v6 menaruh kegunaan dan masa berlakunya di tanda tangan langsung (RFC 9580 bagian 5.2.3.10).
    if p.version() == KeyVersion::V6 {
        flags = newest(&k.details.direct_signatures, |s| s.typ() == Some(SignatureType::Key) && s.verify_key(p).is_ok()).or(flags);
    }
    // Tanpa satu pun tanda tangan diri yang sah, kunci ini tidak bisa dipakai apa pun.
    let Some(flags) = flags else {
        out.revoked = true;
        return out;
    };
    out.expires = end_of(born, flags);
    out.primary_signs = flags.key_flags().sign() && p.algorithm().can_sign();
    let mut enc: Vec<(u32, PublicSubkey)> = Vec::new();
    for s in &k.public_subkeys {
        if s.signatures.iter().any(|x| x.typ() == Some(SignatureType::SubkeyRevocation) && x.verify_subkey_binding(p, &s.key).is_ok()) {
            continue;
        }
        let Some(bind) = newest(&s.signatures, |x| x.typ() == Some(SignatureType::SubkeyBinding) && x.verify_subkey_binding(p, &s.key).is_ok()) else { continue };
        let made = s.key.created_at().as_secs();
        let end = end_of(made, bind);
        let use_for = bind.key_flags();
        if (use_for.encrypt_comms() || use_for.encrypt_storage()) && s.key.algorithm().can_encrypt() && end.is_none_or(|e| e > now) {
            enc.push((made, s.key.clone()));
        }
        // Subkunci tanda tangan harus menandatangani balik kunci utamanya, supaya tidak bisa "dipinjam" kunci lain.
        if use_for.sign() && bind.embedded_signature().is_some_and(|b| b.verify_primary_key_binding(&s.key, p).is_ok()) {
            out.sign.push((s.key.clone(), end));
        }
    }
    enc.sort_by_key(|(t, k)| std::cmp::Reverse((is_post_quantum(k), *t)));
    out.encrypt = enc.into_iter().map(|(_, k)| k).collect();
    out
}

/// Kunci yang sama, hanya dengan satu alamat. Foto dan alamat lain dibuang.
pub fn only_for(mut k: SignedPublicKey, email: &str) -> SignedPublicKey {
    k.details.users.retain(|u| user(u.id.id()).1 == email);
    k.details.user_attributes.clear();
    k
}

/// Tambahkan yang sudah dikenal dari `old` ke `new`, dua salinan kunci yang sama. Pencabutan dan alamat
/// yang pernah disimpan tidak boleh hilang; `check` selalu memakai tanda tangan terbaru.
pub fn merge(mut new: SignedPublicKey, old: SignedPublicKey) -> SignedPublicKey {
    fn join(into: &mut Vec<Signature>, more: Vec<Signature>) {
        for s in more {
            if !into.contains(&s) {
                into.push(s);
            }
        }
    }
    join(&mut new.details.revocation_signatures, old.details.revocation_signatures);
    join(&mut new.details.direct_signatures, old.details.direct_signatures);
    for u in old.details.users {
        match new.details.users.iter_mut().find(|n| n.id.id() == u.id.id()) {
            Some(n) => join(&mut n.signatures, u.signatures),
            None => new.details.users.push(u),
        }
    }
    for s in old.public_subkeys {
        match new.public_subkeys.iter_mut().find(|n| n.key == s.key) {
            Some(n) => join(&mut n.signatures, s.signatures),
            None => new.public_subkeys.push(s),
        }
    }
    new
}

pub fn fingerprint(k: &SignedPublicKey) -> String {
    format!("{:X}", k.primary_key.fingerprint())
}

/// Buat kunci baru: Ed25519 untuk tanda tangan, Curve25519 untuk enkripsi. Bentuk v4 dikenali semua aplikasi.
/// `post_quantum` menambah subkunci ML-KEM-768 + X25519 (RFC 9980). Subkunci biasa tetap ada, supaya aplikasi
/// yang belum mengenal ML-KEM masih bisa mengirim ke kunci ini. Tanda tangannya tetap Ed25519.
pub fn generate(name: &str, email: &str, post_quantum: bool) -> Result<SignedSecretKey, String> {
    let fail = |e: String| format!("Kunci gagal dibuat: {e}");
    let clean: String = name.chars().filter(|c| !c.is_control() && !"<>".contains(*c)).collect();
    let uid = if clean.trim().is_empty() { format!("<{email}>") } else { format!("{} <{email}>", clean.trim()) };
    let mut kinds = vec![KeyType::ECDH(ECCCurve::Curve25519Legacy)];
    if post_quantum {
        kinds.push(KeyType::MlKem768X25519);
    }
    let subs = kinds
        .into_iter()
        .map(|kind| SubkeyParamsBuilder::default().key_type(kind).can_sign(false).can_encrypt(EncryptionCaps::All).can_authenticate(false).build())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| fail(e.to_string()))?;
    let params = SecretKeyParamsBuilder::default()
        .key_type(KeyType::Ed25519Legacy)
        .can_certify(true)
        .can_sign(true)
        .can_encrypt(EncryptionCaps::None)
        // Tanpa daftar ini GnuPG memakai SHA-1 untuk email yang dienkripsi ke kunci ini.
        .preferred_hash_algorithms(vec![HashAlgorithm::Sha512, HashAlgorithm::Sha256].into())
        .preferred_symmetric_algorithms(vec![SymmetricKeyAlgorithm::AES256, SymmetricKeyAlgorithm::AES128].into())
        .preferred_compression_algorithms(vec![CompressionAlgorithm::ZLIB, CompressionAlgorithm::ZIP].into())
        .primary_user_id(uid)
        .subkeys(subs)
        .build()
        .map_err(|e| fail(e.to_string()))?;
    params.generate(&mut rand10::rng()).map_err(|e| fail(e.to_string()))
}

/// Kunci di dalam berkas: armor atau biner, publik atau pribadi, satu atau banyak.
pub enum Found {
    Public(SignedPublicKey),
    Secret(SignedSecretKey),
}

pub fn read_keys(data: &[u8]) -> Vec<Found> {
    let mut out = Vec::new();
    let text = String::from_utf8_lossy(data);
    let blocks: Vec<&str> = text.match_indices("-----BEGIN PGP P").map(|(i, _)| &text[i..]).collect();
    for b in &blocks {
        if b.starts_with("-----BEGIN PGP PRIVATE KEY BLOCK") {
            if let Ok((list, _)) = SignedSecretKey::from_string_many(b) {
                out.extend(list.take(50).filter_map(Result::ok).map(Found::Secret));
            }
        } else if let Ok((list, _)) = SignedPublicKey::from_string_many(b) {
            out.extend(list.take(50).filter_map(Result::ok).map(Found::Public));
        }
    }
    if blocks.is_empty() {
        if let Ok(list) = SignedSecretKey::from_bytes_many(data) {
            out.extend(list.take(50).filter_map(Result::ok).map(Found::Secret));
        }
        if out.is_empty() {
            if let Ok(list) = SignedPublicKey::from_bytes_many(data) {
                out.extend(list.take(50).filter_map(Result::ok).map(Found::Public));
            }
        }
    }
    out
}

pub fn public_from(text: &str) -> Result<SignedPublicKey, String> {
    SignedPublicKey::from_string(text).map(|x| x.0).map_err(|_| "Kunci tidak bisa dibaca".into())
}

pub fn secret_from(text: &str) -> Result<SignedSecretKey, String> {
    SignedSecretKey::from_string(text).map(|x| x.0).map_err(|_| "Kunci tidak bisa dibaca".into())
}

pub fn armor_public(k: &SignedPublicKey) -> Result<String, String> {
    k.to_armored_string(ArmorOptions::default()).map_err(|e| e.to_string())
}

pub fn armor_secret(k: &SignedSecretKey) -> Result<String, String> {
    k.to_armored_string(ArmorOptions::default()).map_err(|e| e.to_string())
}

/// Lepas kata sandi kunci. Lettra menyimpannya dengan segel sendiri.
pub fn unlock(mut k: SignedSecretKey, password: &str) -> Result<SignedSecretKey, String> {
    let pw: Password = password.into();
    let wrong = |_| -> String { if password.is_empty() { "Kunci ini dilindungi kata sandi".into() } else { "Kata sandi kunci salah".into() } };
    if k.primary_key.secret_params().is_encrypted() {
        k.primary_key.remove_password(&pw).map_err(wrong)?;
    }
    for s in k.secret_subkeys.iter_mut().filter(|s| s.key.secret_params().is_encrypted()) {
        s.key.remove_password(&pw).map_err(wrong)?;
    }
    Ok(k)
}

/// Salinan kunci pribadi yang dilindungi kata sandi, untuk cadangan.
pub fn lock(mut k: SignedSecretKey, password: &str) -> Result<SignedSecretKey, String> {
    let pw: Password = password.into();
    let mut rng = rand10::rng();
    k.primary_key.set_password(&mut rng, &pw).map_err(|e| e.to_string())?;
    for s in &mut k.secret_subkeys {
        s.key.set_password(&mut rng, &pw).map_err(|e| e.to_string())?;
    }
    Ok(k)
}

fn signer<'a>(k: &'a SignedSecretKey, now: DateTime<Utc>) -> Result<&'a dyn SigningKey, String> {
    let c = check(&k.to_public_key(), now);
    if c.revoked || c.expired(now) {
        return Err("Kunci OpenPGP Anda sudah kedaluwarsa atau dicabut".into());
    }
    for (p, _) in c.sign.iter().filter(|(_, end)| end.is_none_or(|e| e > now)) {
        if let Some(s) = k.secret_subkeys.iter().find(|s| s.key.fingerprint() == p.fingerprint()) {
            return Ok(&s.key);
        }
    }
    if c.primary_signs {
        return Ok(&k.primary_key);
    }
    Err("Kunci OpenPGP Anda tidak bisa dipakai menandatangani".into())
}

/// Tanda tangan terpisah (armor) atas `data`.
pub fn sign(k: &SignedSecretKey, data: &[u8]) -> Result<String, String> {
    let key = signer(k, Utc::now())?;
    let sig = DetachedSignature::sign_binary_data(&mut rand10::rng(), &Box::new(key), &Password::empty(), HashAlgorithm::Sha256, data).map_err(|e| format!("Email gagal ditandatangani: {e}"))?;
    sig.to_armored_string(ArmorOptions::default()).map_err(|e| e.to_string())
}

/// Enkripsi ke semua penerima, sekalian ditandatangani kalau `sign_with` ada.
pub fn encrypt(data: &[u8], to: &[SignedPublicKey], sign_with: Option<&SignedSecretKey>) -> Result<String, String> {
    let now = Utc::now();
    let fail = |e: ::pgp::errors::Error| format!("Email gagal dienkripsi: {e}");
    let mut rng = rand10::rng();
    // SEIPDv1 dengan AES-256: isi berubah selalu ketahuan, dan bisa dibuka GnuPG lama.
    let mut b = MessageBuilder::from_bytes("", data.to_vec()).seipd_v1(&mut rng, SymmetricKeyAlgorithm::AES256);
    if to.is_empty() {
        return Err("Isi dulu penerimanya".into());
    }
    for k in to {
        let c = check(k, now);
        let sub = c.encrypt.first().filter(|_| c.can_encrypt(now)).ok_or_else(|| format!("Kunci {} tidak bisa dipakai lagi", c.emails.first().cloned().unwrap_or_default()))?;
        b.encrypt_to_key(&mut rng, sub).map_err(fail)?;
    }
    if let Some(k) = sign_with {
        b.sign(signer(k, now)?, Password::empty(), HashAlgorithm::Sha256);
    }
    b.to_armored_string(&mut rng, ArmorOptions::default()).map_err(fail)
}

/// Hasil pemeriksaan tanda tangan terhadap kunci yang dikenal.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Tidak ditandatangani.
    None,
    /// Sah, oleh kunci dengan sidik jari ini.
    Good(String),
    /// Ditandatangani kunci yang belum disimpan. Isinya id atau sidik jari dari tanda tangan.
    Unknown(String),
    /// Isinya berubah, atau kuncinya dicabut/kedaluwarsa saat menandatangani.
    Bad,
}

fn hex_upper(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect()
}

fn issuer(sig: &Signature) -> String {
    sig.issuer_fingerprint().first().map(|f| format!("{f:X}")).or_else(|| sig.issuer_key_id().first().map(|k| hex_upper(k.as_ref()))).unwrap_or_default()
}

/// Kunci yang dicoba untuk memeriksa: kunci utama atau subkuncinya.
enum Key<'a> {
    Primary(&'a PublicKey),
    Sub(&'a PublicSubkey),
}

/// Cari kunci pembuat tanda tangan, lalu periksa dengan `verify`.
fn judge(sig: &Signature, known: &[SignedPublicKey], verify: impl Fn(&Key) -> bool) -> Verdict {
    let now = Utc::now();
    let ids: Vec<String> = sig.issuer_fingerprint().iter().map(|f| format!("{f:X}")).chain(sig.issuer_key_id().iter().map(|k| hex_upper(k.as_ref()))).collect();
    let matches = |fp: String| ids.is_empty() || ids.iter().any(|i| !i.is_empty() && fp.ends_with(i.as_str()));
    let at = sig.created().map(|t| stamp(t.as_secs()));
    let sig_end = sig.signature_expiration_time().and_then(|d| d.as_secs()).zip(at).map(|(d, a)| a + chrono::Duration::seconds(d as i64));
    let mut seen = false;
    for k in known {
        let c = check(k, now);
        let mut keys: Vec<(Key, Option<DateTime<Utc>>)> = Vec::new();
        if matches(format!("{:X}", k.primary_key.fingerprint())) {
            seen = true;
            if c.primary_signs {
                keys.push((Key::Primary(&k.primary_key), c.expires));
            }
        }
        for s in &k.public_subkeys {
            if matches(format!("{:X}", s.key.fingerprint())) {
                seen = true;
            }
        }
        for (s, end) in &c.sign {
            if matches(format!("{:X}", s.fingerprint())) {
                keys.push((Key::Sub(s), *end));
            }
        }
        for (key, end) in keys {
            if !verify(&key) {
                continue;
            }
            let in_time = at.is_some_and(|a| {
                a <= now + chrono::Duration::days(1) && a >= c.created && [end, c.expires].iter().flatten().all(|e| a <= *e)
            });
            if c.revoked || !in_time || sig_end.is_some_and(|e| e <= now) {
                return Verdict::Bad;
            }
            return Verdict::Good(fingerprint(k));
        }
    }
    if seen && !ids.is_empty() { Verdict::Bad } else { Verdict::Unknown(issuer(sig)) }
}

/// Hasil terbaik dari beberapa tanda tangan: yang sah menang, lalu yang rusak, lalu yang tidak dikenal.
fn best(list: Vec<Verdict>) -> Verdict {
    let pick = |f: fn(&Verdict) -> bool| list.iter().find(|v| f(v)).cloned();
    pick(|v| matches!(v, Verdict::Good(_))).or_else(|| pick(|v| *v == Verdict::Bad)).or_else(|| list.first().cloned()).unwrap_or(Verdict::Bad)
}

/// Periksa tanda tangan terpisah (armor atau biner) atas `data`.
pub fn verify(data: &[u8], signature: &[u8], known: &[SignedPublicKey]) -> Verdict {
    let sigs: Vec<DetachedSignature> = match DetachedSignature::from_armor_many(signature) {
        Ok((l, _)) => l.take(10).filter_map(Result::ok).collect(),
        Err(_) => DetachedSignature::from_bytes_many(signature).map(|l| l.take(10).filter_map(Result::ok).collect()).unwrap_or_default(),
    };
    best(sigs.iter().map(|s| judge(&s.signature, known, |k| match k {
        Key::Primary(k) => s.signature.verify(*k, data).is_ok(),
        Key::Sub(k) => s.signature.verify(*k, data).is_ok(),
    })).collect())
}

pub struct Plain {
    pub data: Vec<u8>,
    /// `false`: pesannya hanya dibungkus atau ditandatangani, siapa pun bisa membacanya.
    pub encrypted: bool,
    pub verdict: Verdict,
}

/// Buka pesan OpenPGP (armor atau biner). Pesan tanpa pelindung keutuhan ditolak oleh pustakanya.
pub fn decrypt(data: &[u8], mine: &[SignedSecretKey], known: &[SignedPublicKey]) -> Result<Plain, String> {
    let bad = |_| -> String { "Pesan OpenPGP rusak atau tidak dikenal".into() };
    let armored = data.windows(27).take(4096).any(|w| w == b"-----BEGIN PGP MESSAGE-----");
    let msg = if armored { Message::from_armor(data).map(|x| x.0).map_err(bad)? } else { Message::from_bytes(data).map_err(bad)? };
    let encrypted = msg.is_encrypted();
    let mut msg = if encrypted {
        let pw = Password::empty();
        msg.decrypt_with_keys(vec![&pw], mine.iter().collect()).map_err(|e| match e {
            ::pgp::errors::Error::MissingKey { .. } => "Email ini dienkripsi untuk kunci yang tidak ada di Lettra".to_string(),
            _ => "Email tidak bisa dibuka dengan kunci Anda".to_string(),
        })?
    } else {
        msg
    };
    for _ in 0..4 {
        if !msg.is_compressed() {
            break;
        }
        msg = msg.decompress().map_err(bad)?;
    }
    let mut out = Vec::new();
    // Kegagalan membaca di sini juga berarti pemeriksaan keutuhan gagal: jangan tampilkan isinya.
    (&mut msg).take(MAX_PLAIN + 1).read_to_end(&mut out).map_err(|_| "Isi email berubah di jalan, jadi tidak ditampilkan".to_string())?;
    if out.len() as u64 > MAX_PLAIN {
        return Err("Email terlalu besar".into());
    }
    let verdict = match &msg {
        Message::Signed { reader, .. } => {
            let n = reader.num_signatures().unwrap_or(0).min(10);
            best((0..n).filter_map(|i| {
                let sig = reader.signature(i).ok().flatten()?.clone();
                Some(judge(&sig, known, |k| match k {
                    Key::Primary(k) => msg.verify_nested_explicit(i, *k).is_ok(),
                    Key::Sub(k) => msg.verify_nested_explicit(i, *k).is_ok(),
                }))
            }).collect())
        }
        _ => Verdict::None,
    };
    Ok(Plain { data: out, encrypted, verdict })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: &str) -> (SignedSecretKey, SignedPublicKey) {
        let k = generate(n, &format!("{n}@contoh.test"), false).unwrap();
        let p = k.to_public_key();
        (k, p)
    }

    #[test]
    fn enkripsi_dan_tanda_tangan_bolak_balik() {
        let (sari, sari_p) = key("sari");
        let (budi, budi_p) = key("budi");
        let (lain, lain_p) = key("lain");
        let text = encrypt(b"rahasia \xc3\xa7", &[sari_p.clone(), budi_p.clone()], Some(&budi)).unwrap();
        assert!(text.starts_with("-----BEGIN PGP MESSAGE-----"));
        let open = decrypt(text.as_bytes(), &[lain.clone(), sari], &[budi_p.clone()]).unwrap();
        assert_eq!(open.data, b"rahasia \xc3\xa7");
        assert_eq!(open.verdict, Verdict::Good(fingerprint(&budi_p)));
        // Pengirim tidak dikenal, dan kunci yang salah.
        let mine = decrypt(text.as_bytes(), &[budi], &[lain_p]).unwrap();
        assert_eq!(mine.verdict, Verdict::Unknown(fingerprint(&budi_p)));
        assert!(decrypt(text.as_bytes(), &[lain], &[]).is_err());
    }

    #[test]
    fn isi_yang_diubah_ketahuan() {
        let (k, p) = key("sari");
        let sig = sign(&k, b"asli\r\n").unwrap();
        assert_eq!(verify(b"asli\r\n", sig.as_bytes(), &[p.clone()]), Verdict::Good(fingerprint(&p)));
        assert_eq!(verify(b"palsu\r\n", sig.as_bytes(), &[p.clone()]), Verdict::Bad);
        assert_eq!(verify(b"asli\r\n", b"bukan tanda tangan", &[p.clone()]), Verdict::Bad);
        // Satu byte pesan terenkripsi diubah.
        let text = encrypt(&[7u8; 4000], &[p], None).unwrap();
        use base64::{Engine, engine::general_purpose::STANDARD};
        let body: String = text.lines().skip(1).skip_while(|l| !l.is_empty()).skip(1).take_while(|l| !l.starts_with('=') && !l.starts_with('-')).collect();
        let mut bin = STANDARD.decode(body).unwrap();
        assert_eq!(decrypt(&bin, &[k.clone()], &[]).unwrap().data.len(), 4000);
        let n = bin.len() - 900;
        bin[n] ^= 1;
        assert!(decrypt(&bin, &[k], &[]).is_err());
    }

    #[test]
    fn kunci_terbaca_dan_kata_sandi_bekerja() {
        let (k, p) = key("sari");
        let c = check(&p, Utc::now());
        assert_eq!((c.name.as_str(), c.emails.clone(), c.revoked), ("sari", vec!["sari@contoh.test".to_string()], false));
        assert!(c.can_encrypt(Utc::now()));
        let locked = lock(k, "sandi uji").unwrap();
        let text = armor_secret(&locked).unwrap();
        let both = format!("{}\n{text}", armor_public(&p).unwrap());
        assert_eq!(read_keys(both.as_bytes()).len(), 2);
        assert!(read_keys(b"bukan kunci").is_empty());
        let back = secret_from(&text).unwrap();
        assert!(unlock(back.clone(), "").is_err());
        assert!(unlock(back.clone(), "salah").is_err());
        let open = unlock(back, "sandi uji").unwrap();
        assert!(sign(&open, b"x").is_ok());
    }

    /// Algoritma pembungkus kunci pesan, satu per penerima.
    fn wrapped_with(text: &str) -> Vec<PublicKeyAlgorithm> {
        let Message::Encrypted { esk, .. } = Message::from_armor(text.as_bytes()).unwrap().0 else { panic!("tidak terenkripsi") };
        esk.iter().filter_map(|e| match e { ::pgp::composed::Esk::PublicKeyEncryptedSessionKey(p) => p.algorithm().ok(), _ => None }).collect()
    }

    #[test]
    fn kunci_post_quantum_dipakai_dan_kunci_biasa_tetap_ada() {
        let now = Utc::now();
        let sari = generate("Sari", "sari@contoh.test", true).unwrap();
        let sari_p = sari.to_public_key();
        let (budi, budi_p) = key("budi");
        let kinds: Vec<_> = sari_p.public_subkeys.iter().map(|s| s.key.algorithm()).collect();
        assert_eq!(kinds, [PublicKeyAlgorithm::ECDH, PublicKeyAlgorithm::MlKem768X25519]);
        assert!(check(&sari_p, now).post_quantum(now));
        assert!(!check(&budi_p, now).post_quantum(now));
        // Kunci yang punya keduanya hanya dipakai lewat ML-KEM. Lewat kunci biasa juga, perlindungannya hilang.
        let one = encrypt(b"rahasia", &[sari_p.clone()], Some(&sari)).unwrap();
        assert_eq!(wrapped_with(&one), [PublicKeyAlgorithm::MlKem768X25519]);
        let open = decrypt(one.as_bytes(), &[sari.clone()], &[sari_p.clone()]).unwrap();
        assert_eq!((open.data.as_slice(), open.verdict), (&b"rahasia"[..], Verdict::Good(fingerprint(&sari_p))));
        assert!(decrypt(one.as_bytes(), &[budi.clone()], &[]).is_err());
        let both = encrypt(b"rahasia", &[sari_p, budi_p], None).unwrap();
        assert_eq!(wrapped_with(&both), [PublicKeyAlgorithm::MlKem768X25519, PublicKeyAlgorithm::ECDH]);
        for k in [&sari, &budi] {
            assert_eq!(decrypt(both.as_bytes(), &[k.clone()], &[]).unwrap().data, b"rahasia");
        }
        // Cadangan berkata sandi membawa bagian ML-KEM juga.
        let text = armor_secret(&lock(sari, "sandi uji").unwrap()).unwrap();
        let back = unlock(secret_from(&text).unwrap(), "sandi uji").unwrap();
        assert_eq!(decrypt(one.as_bytes(), &[back], &[]).unwrap().data, b"rahasia");
    }

    /// Kunci v6 (RFC 9580) menaruh kegunaan dan masa berlakunya di tanda tangan langsung, bukan di User ID.
    #[test]
    fn kunci_v6_mengikuti_tanda_tangan_langsungnya() {
        let params = SecretKeyParamsBuilder::default().version(KeyVersion::V6).key_type(KeyType::Ed25519).can_certify(true).can_sign(true).primary_user_id("Sari <sari@contoh.test>".into()).build().unwrap();
        let k = params.generate(&mut rand10::rng()).unwrap();
        let p = k.to_public_key();
        let c = check(&p, Utc::now());
        assert!(c.can_sign(Utc::now()));
        let s = sign(&k, b"halo").unwrap();
        assert_eq!(verify(b"halo", s.as_bytes(), &[p.clone()]), Verdict::Good(fingerprint(&p)));
    }

    #[test]
    fn user_id_terurai() {
        assert_eq!(user(b"Sari W <Sari@Contoh.test>"), ("Sari W".into(), "sari@contoh.test".into()));
        assert_eq!(user(b"sari@contoh.test"), (String::new(), "sari@contoh.test".into()));
        assert_eq!(user(b"Sari"), ("Sari".into(), String::new()));
    }
}
