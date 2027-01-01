//! Melindungi email yang akan dikirim. Kalau ada yang kurang, email tidak dikirim sama sekali:
//! tidak pernah turun diam-diam menjadi email biasa.
use super::parts::{base64_lines, boundary, detach};
use super::ring::{Method, Ring};
use super::{open, pgp, smime};
use crate::ops::Outgoing;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Protect {
    pub method: Method,
    #[serde(default)]
    pub sign: bool,
    #[serde(default)]
    pub encrypt: bool,
}

impl Protect {
    pub fn active(&self) -> bool {
        self.sign || self.encrypt
    }
}

fn addresses(list: &str) -> Result<Vec<String>, String> {
    Ok(crate::ops::parse_addresses(list)?.iter().filter_map(|a| a["email"].as_str()).map(str::to_ascii_lowercase).collect())
}

/// Penerima yang belum punya kunci untuk cara ini.
pub fn missing(ring: &Ring, method: Method, list: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for a in addresses(list)? {
        if !out.contains(&a) && !ring.can_encrypt_to(method, &a)? {
            out.push(a);
        }
    }
    Ok(out)
}

/// Email ini tahan komputer kuantum hanya kalau setiap salinan kuncinya dibungkus ML-KEM, juga yang untuk pengirim.
pub fn post_quantum(ring: &Ring, list: &str, from: &str) -> Result<bool, String> {
    let to = addresses(list)?;
    Ok(!to.is_empty() && to.iter().map(String::as_str).chain([from]).all(|a| ring.post_quantum_to(a, a.eq_ignore_ascii_case(from))))
}

/// Periksa sebelum masuk antrean, supaya masalahnya terlihat saat jendela tulis masih terbuka.
pub fn check(ring: &Ring, o: &Outgoing, from: &str) -> Result<(), String> {
    let Some(p) = o.protect.as_ref().filter(|p| p.active()) else { return Ok(()) };
    if p.sign && !ring.can_sign(p.method, from)? {
        return Err(format!("Anda belum punya kunci untuk {from}"));
    }
    if p.encrypt {
        if !o.bcc.trim().is_empty() {
            return Err("Bcc tidak bisa dipakai bersama enkripsi, karena penerima lain bisa melihat bahwa email ini juga dienkripsi untuknya".into());
        }
        // Tanpa kunci sendiri, email di Terkirim tidak akan bisa dibuka lagi.
        if !ring.can_encrypt_self(p.method, from)? {
            return Err(format!("Anda belum punya kunci untuk {from}"));
        }
        let lost = missing(ring, p.method, &format!("{},{}", o.to, o.cc))?;
        if !lost.is_empty() {
            return Err(format!("Belum ada kunci untuk {}", lost.join(", ")));
        }
    }
    Ok(())
}

/// Lindungi email mentah sesuai pilihan di `o`. Tanpa pilihan, email dikembalikan apa adanya.
pub fn apply(ring: &Ring, raw: Vec<u8>, o: &Outgoing, from: &str) -> Result<Vec<u8>, String> {
    let Some(p) = o.protect.as_ref().filter(|p| p.active()) else { return Ok(raw) };
    check(ring, o, from)?;
    let (mut out, inner) = detach(&raw);
    let mut to = Vec::new();
    if p.encrypt {
        to = addresses(&format!("{},{}", o.to, o.cc))?;
        to.push(from.to_ascii_lowercase());
        to.sort();
        to.dedup();
    }
    let b = boundary();
    let multipart = |kind: &str, first: &[u8], second: &str| -> Vec<u8> {
        [format!("Content-Type: {kind}; boundary=\"{b}\"\r\n\r\n--{b}\r\n").as_bytes(), first, format!("\r\n--{b}\r\n{second}\r\n--{b}--\r\n").as_bytes()].concat()
    };
    let body = match p.method {
        Method::Pgp => {
            let signer = if p.sign { Some(ring.pgp_signer(from)?) } else { None };
            if let Some(h) = signer.as_ref().and_then(|k| open::autocrypt(from, &k.to_public_key())) {
                out.extend_from_slice(h.as_bytes());
                out.extend_from_slice(b"\r\n");
            }
            if p.encrypt {
                let keys = to.iter().map(|a| ring.pgp_to(a, a.eq_ignore_ascii_case(from))).collect::<Result<Vec<_>, _>>()?;
                let armor = pgp::encrypt(&inner, &keys, signer.as_ref())?;
                multipart(
                    "multipart/encrypted; protocol=\"application/pgp-encrypted\"",
                    b"Content-Type: application/pgp-encrypted\r\nContent-Description: PGP/MIME version identification\r\n\r\nVersion: 1\r\n",
                    &format!("Content-Type: application/octet-stream; name=\"encrypted.asc\"\r\nContent-Disposition: inline; filename=\"encrypted.asc\"\r\n\r\n{}", String::from_utf8_lossy(&super::parts::crlf(armor.as_bytes()))),
                )
            } else {
                let armor = pgp::sign(signer.as_ref().ok_or("Email gagal ditandatangani")?, &inner)?;
                multipart(
                    "multipart/signed; micalg=pgp-sha256; protocol=\"application/pgp-signature\"",
                    &inner,
                    &format!("Content-Type: application/pgp-signature; name=\"signature.asc\"\r\nContent-Disposition: attachment; filename=\"signature.asc\"\r\n\r\n{}", String::from_utf8_lossy(&super::parts::crlf(armor.as_bytes()))),
                )
            }
        }
        Method::Smime => {
            let mut entity = inner;
            if p.sign {
                let (key, chain) = ring.smime_signer(from)?;
                let (cms, micalg) = smime::sign(&entity, &key, &chain, chrono::Utc::now())?;
                entity = multipart(
                    &format!("multipart/signed; micalg={micalg}; protocol=\"application/pkcs7-signature\""),
                    &entity,
                    &format!("Content-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"smime.p7s\"\r\n\r\n{}", base64_lines(&cms)),
                );
            }
            if p.encrypt {
                let certs = to.iter().map(|a| ring.smime_to(a, a.eq_ignore_ascii_case(from))).collect::<Result<Vec<_>, _>>()?;
                let cms = smime::encrypt(&entity, &certs)?;
                entity = format!("Content-Type: application/pkcs7-mime; smime-type=enveloped-data; name=\"smime.p7m\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"smime.p7m\"\r\n\r\n{}", base64_lines(&cms)).into_bytes();
            }
            entity
        }
    };
    out.extend_from_slice(&body);
    Ok(out)
}

/// `check` dan `apply` dengan gantungan kunci aplikasi. Email tanpa perlindungan tidak menyentuhnya.
pub fn check_global(o: &Outgoing, from: &str) -> Result<(), String> {
    if o.protect.as_ref().is_some_and(Protect::active) { check(super::ring::global()?, o, from) } else { Ok(()) }
}

pub fn apply_global(raw: Vec<u8>, o: &Outgoing, from: &str) -> Result<Vec<u8>, String> {
    if o.protect.as_ref().is_some_and(Protect::active) { apply(super::ring::global()?, raw, o, from) } else { Ok(raw) }
}

#[cfg(test)]
#[path = "seal_tests.rs"]
mod tests;
