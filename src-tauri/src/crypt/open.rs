//! Membuka email yang dienkripsi dan memeriksa tanda tangannya.
//! Hanya isi yang benar-benar terlindungi yang ditampilkan; bagian lain di sekitarnya tidak dicampur,
//! supaya isi rahasia tidak bisa "dititipkan" ke bagian buatan orang lain.
use super::parts::{self, children, crlf, decoded, kind, split};
use super::pgp::{self, Verdict};
use super::ring::{KeyInfo, Method, Ring, pgp_info, smime_info};
use super::smime;
use ::pgp::composed::{Deserializable, SignedPublicKey};
use chrono::Utc;
use mail_parser::{MessageParser, MimeHeaders};
use serde::Serialize;

#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Signature {
    /// Tidak ditandatangani.
    #[default]
    None,
    /// Sah, kuncinya disimpan pengguna atau sertifikatnya diterbitkan pihak yang dipercaya sistem.
    Valid,
    /// Hitungannya cocok, tetapi pemilik kuncinya belum dipastikan.
    Unverified,
    /// Kunci penanda tangannya tidak ada di sini, jadi tidak bisa diperiksa.
    UnknownKey,
    /// Sah, tetapi kuncinya bukan milik alamat pengirim.
    Mismatch,
    /// Isinya berubah atau tanda tangannya rusak.
    Invalid,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Protection {
    pub method: Method,
    pub encrypted: bool,
    /// Isi yang dienkripsi berhasil dibuka.
    pub opened: bool,
    pub signature: Signature,
    /// Pemilik kunci penanda tangan.
    pub signer: String,
    pub fingerprint: String,
    pub problem: Option<String>,
    /// Kunci pengirim di email ini yang belum disimpan.
    pub offer: Option<KeyInfo>,
}

pub struct Opened {
    pub protection: Protection,
    /// Isi MIME yang terlindungi. `None`: tidak bisa dibuka, atau emailnya hanya membawa kunci.
    pub inner: Option<Vec<u8>>,
    /// Subjek asli yang ikut dienkripsi.
    pub subject: Option<String>,
    /// Gambar dari internet boleh dimuat. Isi terenkripsi yang keutuhannya tidak terjamin bisa disusupi
    /// tautan gambar yang membocorkan isinya (serangan EFAIL).
    pub remote_ok: bool,
    offered: Option<Offered>,
}

enum Offered {
    Pgp(Box<SignedPublicKey>),
    Smime(Vec<Vec<u8>>),
}

struct Context<'a> {
    ring: &'a Ring,
    from: String,
    /// Kunci OpenPGP pengirim yang ikut di email.
    carried: Vec<SignedPublicKey>,
}

const MAX_LAYERS: usize = 4;

/// Isinya tertutup, jadi tidak ada yang bisa dibaca dari cache saja.
pub fn looks_encrypted(b: &crate::store::Body) -> bool {
    b.attachments.iter().any(|a| {
        let mime = a.mime.to_ascii_lowercase();
        mime == "application/pgp-encrypted" || is_cms(&mime) || a.name.to_ascii_lowercase().ends_with(".p7m")
    }) || crate::mime::is_inline_pgp(&b.text)
}

/// Apakah email ini perlu dibaca utuh untuk dibuka atau diperiksa, dilihat dari isinya di cache.
pub fn looks_protected(b: &crate::store::Body) -> bool {
    looks_encrypted(b)
        || b.attachments.iter().any(|a| {
            matches!(a.mime.to_ascii_lowercase().as_str(), "application/pgp-signature" | "application/pgp-keys" | "application/pkcs7-signature" | "application/x-pkcs7-signature")
                || a.name.to_ascii_lowercase().ends_with(".p7s")
        })
}

fn blank(method: Method) -> Opened {
    Opened {
        protection: Protection { method, encrypted: false, opened: false, signature: Signature::None, signer: String::new(), fingerprint: String::new(), problem: None, offer: None },
        inner: None,
        subject: None,
        remote_ok: true,
        offered: None,
    }
}

/// `from`: alamat pengirim yang tampil di layar. `None`: email ini tidak dilindungi.
pub fn open(raw: &[u8], from: &str, ring: &Ring) -> Option<Opened> {
    let raw = crlf(raw);
    let ctx = Context { ring, from: from.trim().to_ascii_lowercase(), carried: carried_keys(&raw, from) };
    let mut out = layer(&raw, &ctx, 0);
    if out.is_none() && !ctx.carried.is_empty() {
        out = Some(blank(Method::Pgp));
    }
    let mut out = out?;
    if out.protection.method == Method::Pgp && out.offered.is_none() {
        // Kunci bisa juga dilampirkan di dalam isi yang terlindungi.
        let mut keys = ctx.carried;
        if let Some(inner) = &out.inner {
            keys.extend(carried_keys(inner, &ctx.from));
        }
        if let Some(k) = keys.into_iter().find(|k| !ring.has(&pgp::fingerprint(k))) {
            out.offered = Some(Offered::Pgp(Box::new(k)));
        }
    }
    let now = Utc::now();
    out.protection.offer = match &out.offered {
        Some(Offered::Pgp(k)) => Some(pgp_info(k, false, now)),
        Some(Offered::Smime(c)) => c.first().and_then(|c| smime_info(c, false, now).ok()),
        None => None,
    }
    .filter(|i| i.emails.contains(&ctx.from) && !i.revoked && !i.expired);
    if out.protection.encrypted {
        out.subject = out.inner.as_deref().and_then(|i| MessageParser::default().parse_headers(i)?.subject().map(str::to_string)).filter(|s| !s.trim().is_empty());
        out.remote_ok = out.remote_ok || matches!(out.protection.signature, Signature::Valid);
    }
    Some(out)
}

/// Simpan kunci pengirim yang ditawarkan email ini. `id` harus sama dengan yang dilihat pengguna.
pub fn save_offer(raw: &[u8], from: &str, ring: &Ring, id: &str) -> Result<KeyInfo, String> {
    let gone = || "Kunci pengirim tidak ditemukan di email ini".to_string();
    let o = open(raw, from, ring).ok_or_else(gone)?;
    if o.protection.offer.is_none_or(|i| i.id != id) {
        return Err(gone());
    }
    match o.offered.ok_or_else(gone)? {
        Offered::Pgp(k) => ring.add_found(*k),
        Offered::Smime(chain) => ring.add_smime(&chain, None),
    }
}

/// Kunci pengirim dari lampiran `application/pgp-keys` dan header Autocrypt.
fn carried_keys(raw: &[u8], from: &str) -> Vec<SignedPublicKey> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let from = from.trim().to_ascii_lowercase();
    let mut out = Vec::new();
    let Some(m) = crate::mime::parse(raw) else { return out };
    for a in m.attachments().filter(|a| a.content_type().is_some_and(|c| c.subtype().is_some_and(|s| s.eq_ignore_ascii_case("pgp-keys")))).take(3) {
        out.extend(pgp::read_keys(a.contents()).into_iter().filter_map(|k| if let pgp::Found::Public(k) = k { Some(k) } else { None }));
    }
    if let Some(h) = m.header_raw("Autocrypt") {
        let text: String = h.chars().filter(|c| !c.is_whitespace()).collect();
        let field = |n: &str| text.split(';').find_map(|p| p.strip_prefix(n)).unwrap_or_default().to_string();
        if field("addr=").eq_ignore_ascii_case(&from) {
            if let Ok(k) = STANDARD.decode(field("keydata=")).map_err(drop).and_then(|b| SignedPublicKey::from_bytes(&b[..]).map_err(drop)) {
                out.push(k);
            }
        }
    }
    let now = Utc::now();
    // Alamat lain di kunci itu tidak dibuktikan oleh email ini, jadi tidak ikut ditawarkan atau dipercaya.
    let mut out: Vec<SignedPublicKey> = out.into_iter().map(|k| pgp::only_for(k, &from)).collect();
    out.retain(|k| {
        let c = pgp::check(k, now);
        c.emails.contains(&from) && !c.revoked && !c.expired(now)
    });
    out
}

fn is_cms(mime: &str) -> bool {
    matches!(mime, "application/pkcs7-mime" | "application/x-pkcs7-mime")
}

fn file_name(part: &[u8]) -> String {
    MessageParser::default().parse_headers(part).and_then(|m| m.parts.first().and_then(|p| p.attachment_name().map(str::to_ascii_lowercase))).unwrap_or_default()
}

fn layer(raw: &[u8], ctx: &Context, depth: usize) -> Option<Opened> {
    if depth >= MAX_LAYERS {
        return None;
    }
    let k = kind(raw);
    let (_, body) = split(raw);
    if k.mime == "multipart/signed" {
        let kids = children(body, &k.boundary);
        let (data, sig) = (kids.first()?, decoded(kids.get(1)?));
        let sig_mime = kind(kids[1]).mime;
        let mut out = if k.protocol.contains("pgp") || sig_mime == "application/pgp-signature" {
            let mut o = blank(Method::Pgp);
            judge_pgp(&mut o, pgp::verify(data, &sig, &known(ctx)), ctx, |keys| pgp::verify(data, &sig, keys));
            o
        } else if k.protocol.contains("pkcs7") || sig_mime.ends_with("pkcs7-signature") {
            let mut o = blank(Method::Smime);
            judge_smime(&mut o, smime::verify(&sig, data), ctx);
            o
        } else {
            return None;
        };
        // Isi yang ditandatangani bisa saja sendirinya terenkripsi.
        if let Some(deeper) = layer(data, ctx, depth + 1).filter(|d| d.protection.encrypted) {
            return Some(deeper);
        }
        out.inner = Some(data.to_vec());
        return Some(out);
    }
    if k.mime == "multipart/encrypted" || k.mime == "multipart/mixed" {
        // Exchange kadang mengubah multipart/encrypted menjadi multipart/mixed.
        let kids = children(body, &k.boundary);
        let at = kids.iter().position(|c| kind(c).mime == "application/pgp-encrypted")?;
        return Some(open_pgp(&decoded(kids.get(at + 1)?), ctx, depth, false));
    }
    if is_cms(&k.mime) || (k.mime == "application/octet-stream" && file_name(raw).ends_with(".p7m")) {
        let data = decoded(raw);
        if k.smime_type == "certs-only" {
            return None;
        }
        if let Some(content) = smime::embedded(&data) {
            let mut o = blank(Method::Smime);
            judge_smime(&mut o, smime::verify(&data, &content), ctx);
            let content = crlf(&content);
            if let Some(deeper) = layer(&content, ctx, depth + 1).filter(|d| d.protection.encrypted) {
                return Some(deeper);
            }
            o.inner = Some(content);
            return Some(o);
        }
        return Some(open_smime(&data, ctx, depth));
    }
    if k.mime == "text/plain" {
        let text = decoded(raw);
        let start = text.trim_ascii_start();
        if start.starts_with(b"-----BEGIN PGP MESSAGE-----") {
            return Some(open_pgp(start, ctx, depth, true));
        }
    }
    None
}

fn known(ctx: &Context) -> Vec<SignedPublicKey> {
    ctx.ring.pgp_known().unwrap_or_default()
}

/// Isi yang sudah dibuka bisa punya tanda tangan sendiri di dalamnya.
fn inside(mut o: Opened, data: Vec<u8>, ctx: &Context, depth: usize) -> Opened {
    o.protection.opened = true;
    if o.protection.signature == Signature::None {
        if let Some(deep) = layer(&data, ctx, depth + 1) {
            let (p, inner) = (deep.protection, deep.inner);
            // Lapisan enkripsi kedua yang gagal dibuka: tampilkan masalahnya, bukan isi mentahnya.
            if p.encrypted && !p.opened {
                o.protection.opened = false;
                o.protection.problem = p.problem;
                return o;
            }
            o.protection.signature = p.signature;
            o.protection.signer = p.signer;
            o.protection.fingerprint = p.fingerprint;
            o.protection.problem = p.problem;
            o.offered = deep.offered;
            o.inner = inner.or(Some(data));
            return o;
        }
    }
    o.inner = Some(data);
    o
}

fn open_pgp(data: &[u8], ctx: &Context, depth: usize, inline: bool) -> Opened {
    let mut o = blank(Method::Pgp);
    o.protection.encrypted = true;
    let plain = ctx.ring.pgp_mine().and_then(|mine| pgp::decrypt(data, &mine, &known(ctx)));
    match plain {
        Err(e) => {
            o.protection.problem = Some(e);
            o
        }
        Ok(p) => {
            o.protection.encrypted = p.encrypted;
            judge_pgp(&mut o, p.verdict, ctx, |keys| {
                ctx.ring.pgp_mine().and_then(|mine| pgp::decrypt(data, &mine, keys)).map(|p| p.verdict).unwrap_or(Verdict::Bad)
            });
            let body = if inline { [b"Content-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n", &p.data[..]].concat() } else { p.data };
            inside(o, crlf(&body), ctx, depth)
        }
    }
}

fn open_smime(data: &[u8], ctx: &Context, depth: usize) -> Opened {
    let mut o = blank(Method::Smime);
    o.protection.encrypted = true;
    match ctx.ring.smime_mine().and_then(|mine| smime::decrypt(data, &mine)) {
        Err(e) => {
            o.protection.problem = Some(e);
            o
        }
        Ok(p) => {
            o.remote_ok = p.sealed;
            inside(o, crlf(&p.data), ctx, depth)
        }
    }
}

/// `again`: periksa ulang dengan kunci yang dibawa email, kalau penanda tangannya belum dikenal.
fn judge_pgp(o: &mut Opened, v: Verdict, ctx: &Context, again: impl Fn(&[SignedPublicKey]) -> Verdict) {
    let p = &mut o.protection;
    let now = Utc::now();
    match v {
        Verdict::None => {}
        Verdict::Bad => p.signature = Signature::Invalid,
        Verdict::Good(id) => {
            p.fingerprint = id.clone();
            let info = ctx.ring.one(&id).ok();
            p.signer = info.as_ref().map(owner).unwrap_or_default();
            p.signature = if info.is_some_and(|i| i.emails.contains(&ctx.from)) { Signature::Valid } else { Signature::Mismatch };
        }
        Verdict::Unknown(id) => {
            p.signature = Signature::UnknownKey;
            p.fingerprint = id;
            if let Verdict::Good(id) = again(&ctx.carried) {
                if let Some(k) = ctx.carried.iter().find(|k| pgp::fingerprint(k) == id) {
                    p.signature = Signature::Unverified;
                    p.signer = owner(&pgp_info(k, false, now));
                    p.fingerprint = id;
                    o.offered = Some(Offered::Pgp(Box::new(k.clone())));
                }
            }
        }
    }
}

fn judge_smime(o: &mut Opened, v: smime::Verdict, ctx: &Context) {
    let p = &mut o.protection;
    let chain = match v {
        smime::Verdict::Bad => return p.signature = Signature::Invalid,
        smime::Verdict::Weak => {
            p.signature = Signature::Invalid;
            p.problem = Some("Tanda tangan ini memakai cara lama yang tidak aman lagi".into());
            return;
        }
        smime::Verdict::Good(c) => c,
    };
    let now = Utc::now();
    let Ok(i) = smime_info(&chain[0], false, now) else { return p.signature = Signature::Invalid };
    p.signer = owner(&i);
    p.fingerprint = i.id.clone();
    let saved = ctx.ring.has(&i.id);
    p.signature = if !i.emails.contains(&ctx.from) {
        Signature::Mismatch
    } else if (saved && !i.expired) || smime::trusted(&chain, smime::system_roots(), now) {
        Signature::Valid
    } else {
        Signature::Unverified
    };
    if i.expired && p.signature == Signature::Unverified {
        p.problem = Some("Sertifikat pengirim sudah kedaluwarsa".into());
    }
    // Alamat lain di sertifikat yang penerbitnya tidak dipercaya tidak dibuktikan oleh email ini.
    if !saved && (i.emails.len() == 1 || p.signature == Signature::Valid) {
        o.offered = Some(Offered::Smime(chain));
    }
}

fn owner(i: &KeyInfo) -> String {
    match (i.name.is_empty(), i.emails.first()) {
        (false, Some(e)) => format!("{} <{e}>", i.name),
        (true, Some(e)) => e.clone(),
        _ => i.name.clone(),
    }
}

/// Nilai header Autocrypt (RFC-nya draft, dibaca Thunderbird dan lainnya) supaya penerima bisa membalas terenkripsi.
pub fn autocrypt(email: &str, k: &SignedPublicKey) -> Option<String> {
    use ::pgp::ser::Serialize;
    let raw = k.to_bytes().ok().filter(|b| b.len() < 8192)?;
    Some(format!("Autocrypt: addr={email}; keydata=\r\n {}", parts::base64_lines(&raw).trim_end().replace("\r\n", "\r\n ")))
}
