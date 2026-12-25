//! S/MIME (CMS, RFC 8551): sertifikat X.509, enkripsi, dan tanda tangan.
//! Bentuk datanya dari `cms`; semua hitungan kriptografinya oleh AWS-LC, pustaka yang sama dengan TLS Lettra.
use aws_lc_rs::cipher::{self, DecryptionContext, PaddedBlockDecryptingKey, PaddedBlockEncryptingKey, UnboundCipherKey};
use aws_lc_rs::iv::FixedLength;
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::{
    OAEP_SHA1_MGF1SHA1, OAEP_SHA256_MGF1SHA256, OAEP_SHA384_MGF1SHA384, OAEP_SHA512_MGF1SHA512, OaepPrivateDecryptingKey, Pkcs1PrivateDecryptingKey,
    Pkcs1PublicEncryptingKey, PrivateDecryptingKey, PublicEncryptingKey,
};
use aws_lc_rs::{aead, digest, signature as sig};
use chrono::{DateTime, Utc};
use cms::cert::x509::ext::pkix::{BasicConstraints, ExtendedKeyUsage, KeyUsage, KeyUsages, SubjectAltName, SubjectKeyIdentifier, name::GeneralName};
use cms::cert::x509::{Certificate, attr::Attribute};
use cms::cert::{CertificateChoices, IssuerAndSerialNumber};
use cms::content_info::{CmsVersion, ContentInfo};
use cms::enveloped_data::{EncryptedContentInfo, EnvelopedData, KeyTransRecipientInfo, RecipientIdentifier, RecipientInfo, RecipientInfos};
use cms::signed_data::{CertificateSet, EncapsulatedContentInfo, SignedData, SignerIdentifier, SignerInfo, SignerInfos};
use der::asn1::{ObjectIdentifier as Oid, OctetString, SetOfVec};
use der::{Any, AnyRef, Decode, Encode, Sequence, Tag, Tagged};
use zeroize::Zeroizing;

type Alg = cms::cert::x509::spki::AlgorithmIdentifierOwned;

const fn oid(s: &str) -> Oid {
    Oid::new_unwrap(s)
}
const DATA: Oid = oid("1.2.840.113549.1.7.1");
const SIGNED: Oid = oid("1.2.840.113549.1.7.2");
const ENVELOPED: Oid = oid("1.2.840.113549.1.7.3");
const AUTH_ENVELOPED: Oid = oid("1.2.840.113549.1.9.16.1.23");
const RSA: Oid = oid("1.2.840.113549.1.1.1");
const RSA_OAEP: Oid = oid("1.2.840.113549.1.1.7");
const RSA_PSS: Oid = oid("1.2.840.113549.1.1.10");
const EC_KEY: Oid = oid("1.2.840.10045.2.1");
const ECDSA_SHA256: Oid = oid("1.2.840.10045.4.3.2");
const ECDSA_SHA384: Oid = oid("1.2.840.10045.4.3.3");
const P256: Oid = oid("1.2.840.10045.3.1.7");
const P384: Oid = oid("1.3.132.0.34");
const P521: Oid = oid("1.3.132.0.35");
const SHA256: Oid = oid("2.16.840.1.101.3.4.2.1");
const SHA384: Oid = oid("2.16.840.1.101.3.4.2.2");
const SHA512: Oid = oid("2.16.840.1.101.3.4.2.3");
const AES128_CBC: Oid = oid("2.16.840.1.101.3.4.1.2");
const AES192_CBC: Oid = oid("2.16.840.1.101.3.4.1.22");
const AES256_CBC: Oid = oid("2.16.840.1.101.3.4.1.42");
const AES128_GCM: Oid = oid("2.16.840.1.101.3.4.1.6");
const AES192_GCM: Oid = oid("2.16.840.1.101.3.4.1.26");
const AES256_GCM: Oid = oid("2.16.840.1.101.3.4.1.46");
const ATTR_TYPE: Oid = oid("1.2.840.113549.1.9.3");
const ATTR_DIGEST: Oid = oid("1.2.840.113549.1.9.4");
const ATTR_TIME: Oid = oid("1.2.840.113549.1.9.5");
const EMAIL_ATTR: Oid = oid("1.2.840.113549.1.9.1");
const COMMON_NAME: Oid = oid("2.5.4.3");
const EKU_EMAIL: Oid = oid("1.3.6.1.5.5.7.3.4");
const EKU_ANY: Oid = oid("2.5.29.37.0");
/// Isi OID yang sama (emailProtection) untuk webpki.
const EKU_EMAIL_DER: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x04];

/// AuthEnvelopedData (RFC 5083), belum ada di `cms`.
#[derive(Clone, Debug, Sequence)]
struct AuthEnveloped {
    version: CmsVersion,
    #[asn1(context_specific = "0", tag_mode = "IMPLICIT", constructed = "true", optional = "true")]
    originator_info: Option<cms::enveloped_data::OriginatorInfo>,
    recip_infos: RecipientInfos,
    content: EncryptedContentInfo,
    #[asn1(context_specific = "1", tag_mode = "IMPLICIT", constructed = "true", optional = "true")]
    auth_attrs: Option<SetOfVec<Attribute>>,
    mac: OctetString,
    #[asn1(context_specific = "2", tag_mode = "IMPLICIT", constructed = "true", optional = "true")]
    unauth_attrs: Option<SetOfVec<Attribute>>,
}

#[derive(Clone, Debug, Sequence)]
struct GcmParams {
    nonce: OctetString,
    #[asn1(default = "gcm_tag_len")]
    tag_len: u8,
}
fn gcm_tag_len() -> u8 {
    12
}

/// Keterangan satu sertifikat.
#[derive(Clone, Debug, Default)]
pub struct Info {
    pub name: String,
    pub emails: Vec<String>,
    pub issuer: String,
    pub created: DateTime<Utc>,
    pub expires: DateTime<Utc>,
    pub can_encrypt: bool,
    pub can_sign: bool,
    pub is_ca: bool,
}

fn time(t: &cms::cert::x509::time::Time) -> DateTime<Utc> {
    DateTime::from_timestamp(t.to_unix_duration().as_secs() as i64, 0).unwrap_or_default()
}

fn text(v: &Any) -> String {
    match v.tag() {
        Tag::BmpString => String::from_utf16_lossy(&v.value().chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        _ => String::from_utf8_lossy(v.value()).to_string(),
    }
}

fn name_part(n: &cms::cert::x509::name::Name, want: Oid) -> Option<String> {
    n.0.iter().flat_map(|r| r.0.iter()).find(|a| a.oid == want).map(|a| text(&a.value).chars().filter(|c| !c.is_control()).take(200).collect())
}

pub fn parse(der: &[u8]) -> Result<Certificate, String> {
    Certificate::from_der(der).map_err(|_| "Sertifikat tidak bisa dibaca".into())
}

pub fn info(c: &Certificate) -> Info {
    let t = &c.tbs_certificate;
    let mut emails: Vec<String> = Vec::new();
    if let Ok(Some((_, san))) = t.get::<SubjectAltName>() {
        for n in &san.0 {
            if let GeneralName::Rfc822Name(e) = n {
                emails.push(e.as_str().to_ascii_lowercase());
            }
        }
    }
    if emails.is_empty() {
        emails.extend(name_part(&t.subject, EMAIL_ATTR).map(|e| e.to_ascii_lowercase()));
    }
    emails.dedup();
    let usage = t.get::<KeyUsage>().ok().flatten().map(|(_, u)| u.0);
    let allows = |k: KeyUsages| usage.is_none_or(|u| u.contains(k));
    let for_email = t.get::<ExtendedKeyUsage>().ok().flatten().is_none_or(|(_, e)| e.0.iter().any(|o| *o == EKU_EMAIL || *o == EKU_ANY));
    Info {
        name: name_part(&t.subject, COMMON_NAME).unwrap_or_default(),
        issuer: name_part(&t.issuer, COMMON_NAME).unwrap_or_else(|| t.issuer.to_string()),
        created: time(&t.validity.not_before),
        expires: time(&t.validity.not_after),
        can_encrypt: for_email && allows(KeyUsages::KeyEncipherment) && t.subject_public_key_info.algorithm.oid == RSA,
        can_sign: for_email && (allows(KeyUsages::DigitalSignature) || allows(KeyUsages::NonRepudiation)),
        is_ca: t.get::<BasicConstraints>().ok().flatten().is_some_and(|(_, b)| b.ca),
        emails,
    }
}

pub fn fingerprint(der: &[u8]) -> String {
    digest::digest(&digest::SHA256, der).as_ref().iter().map(|b| format!("{b:02X}")).collect()
}

pub fn to_pem(ders: &[Vec<u8>]) -> String {
    ders.iter().map(|d| format!("-----BEGIN CERTIFICATE-----\n{}-----END CERTIFICATE-----\n", super::parts::base64_lines(d).replace('\r', ""))).collect()
}

/// Sertifikat dari berkas PEM, DER, atau P7B. Yang pertama dianggap milik orangnya.
pub fn read_certs(data: &[u8]) -> Vec<Vec<u8>> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let text = String::from_utf8_lossy(data);
    if text.contains("-----BEGIN ") {
        let mut out = Vec::new();
        for block in text.split("-----BEGIN ").skip(1).take(50) {
            let Some((label, rest)) = block.split_once("-----") else { continue };
            let body: String = rest.split("-----END").next().unwrap_or_default().chars().filter(|c| !c.is_whitespace()).collect();
            let Ok(der) = STANDARD.decode(body) else { continue };
            match label {
                "CERTIFICATE" | "X509 CERTIFICATE" | "TRUSTED CERTIFICATE" => out.extend(parse(&der).ok().map(|_| der)),
                "PKCS7" | "CMS" => out.extend(bundle(&der)),
                _ => {}
            }
        }
        return out;
    }
    if parse(data).is_ok() { vec![data.to_vec()] } else { bundle(data) }
}

fn bundle(data: &[u8]) -> Vec<Vec<u8>> {
    signed_data(data).map(|s| certs_of(&s)).unwrap_or_default()
}

/// Isi berkas `.p12`/`.pfx`: kunci pribadi (PKCS#8) dan sertifikatnya, milik sendiri di depan.
pub fn read_p12(data: &[u8], password: &str) -> Result<Vec<(Zeroizing<Vec<u8>>, Vec<Vec<u8>>)>, String> {
    use p12_keystore::Pkcs12Archive;
    let a = Pkcs12Archive::from_pkcs12(data, password).map_err(|_| if password.is_empty() { "Berkas ini dilindungi kata sandi" } else { "Kata sandi salah, atau berkasnya bukan .p12 yang utuh" })?;
    let all: Vec<Vec<u8>> = a.certs.iter().map(|c| c.cert.as_der().to_vec()).collect();
    let mut out = Vec::new();
    for k in &a.keys {
        let key = Zeroizing::new(k.key.as_der().to_vec());
        // Dicocokkan lewat kunci publiknya, bukan lewat id di berkas yang sering kosong.
        let Some(own) = all.iter().find(|d| belongs(&key, d)) else { continue };
        let mut chain = vec![own.clone()];
        chain.extend(all.iter().filter(|d| *d != own).cloned());
        out.push((key, chain));
    }
    if out.is_empty() { Err("Berkas ini tidak berisi kunci pribadi beserta sertifikatnya".into()) } else { Ok(out) }
}

/// Cadangan `.p12` (AES-256, bukan cara lama) berisi kunci pribadi dan rantai sertifikatnya.
pub fn write_p12(key: &[u8], chain: &[Vec<u8>], password: &str) -> Result<Vec<u8>, String> {
    use p12_keystore::{EncryptionAlgorithm, KeyStore, KeyStoreEntry, MacAlgorithm, PrivateKey, PrivateKeyChain};
    let fail = |e: p12_keystore::error::Error| format!("Cadangan gagal dibuat: {e}");
    let certs = chain.iter().map(|c| p12_keystore::Certificate::from_der(c)).collect::<Result<Vec<_>, _>>().map_err(fail)?;
    let mut store = KeyStore::new();
    store.add_entry("lettra", KeyStoreEntry::PrivateKeyChain(PrivateKeyChain::new(&[1u8][..], PrivateKey::from_der(key).map_err(fail)?, certs)));
    store
        .writer(password)
        .encryption_algorithm(EncryptionAlgorithm::PbeWithHmacSha256AndAes256)
        .encryption_iterations(600_000)
        .mac_algorithm(MacAlgorithm::HmacSha256)
        .mac_iterations(600_000)
        .write()
        .map_err(fail)
}

enum Signer {
    Rsa(sig::RsaKeyPair),
    Ec(sig::EcdsaKeyPair, Oid),
}

fn signer(key: &[u8]) -> Option<Signer> {
    if let Ok(k) = sig::RsaKeyPair::from_pkcs8(key) {
        return Some(Signer::Rsa(k));
    }
    if let Ok(k) = sig::EcdsaKeyPair::from_pkcs8(&sig::ECDSA_P256_SHA256_ASN1_SIGNING, key) {
        return Some(Signer::Ec(k, ECDSA_SHA256));
    }
    sig::EcdsaKeyPair::from_pkcs8(&sig::ECDSA_P384_SHA384_ASN1_SIGNING, key).ok().map(|k| Signer::Ec(k, ECDSA_SHA384))
}

fn belongs(key: &[u8], cert: &[u8]) -> bool {
    use sig::KeyPair;
    let Ok(c) = parse(cert) else { return false };
    let public = c.tbs_certificate.subject_public_key_info.subject_public_key.raw_bytes();
    match signer(key) {
        Some(Signer::Rsa(k)) => k.public_key().as_ref() == public,
        Some(Signer::Ec(k, _)) => k.public_key().as_ref() == public,
        None => false,
    }
}

fn hash(alg: Oid, data: &[u8]) -> Option<Vec<u8>> {
    let a = match alg {
        SHA256 => &digest::SHA256,
        SHA384 => &digest::SHA384,
        SHA512 => &digest::SHA512,
        _ => return None,
    };
    Some(digest::digest(a, data).as_ref().to_vec())
}

fn attr(kind: Oid, value: Any) -> Result<Attribute, der::Error> {
    Ok(Attribute { oid: kind, values: SetOfVec::try_from(vec![value])? })
}

fn wrap(kind: Oid, content: &impl Encode) -> Result<Vec<u8>, der::Error> {
    let inner = content.to_der()?;
    ContentInfo { content_type: kind, content: Any::from(AnyRef::try_from(inner.as_slice())?) }.to_der()
}

fn id_of(c: &Certificate) -> IssuerAndSerialNumber {
    IssuerAndSerialNumber { issuer: c.tbs_certificate.issuer.clone(), serial_number: c.tbs_certificate.serial_number.clone() }
}

/// Tanda tangan terpisah atas `data`. Mengembalikan CMS dan nama hash-nya (`micalg`).
pub fn sign(data: &[u8], key: &[u8], chain: &[Vec<u8>], now: DateTime<Utc>) -> Result<(Vec<u8>, &'static str), String> {
    let fail = |e: der::Error| format!("Email gagal ditandatangani: {e}");
    let broken = || "Email gagal ditandatangani: kunci pribadi tidak bisa dipakai".to_string();
    let own = parse(chain.first().ok_or_else(broken)?)?;
    let s = signer(key).ok_or_else(broken)?;
    let (hash_alg, sig_alg, micalg) = match &s {
        Signer::Rsa(_) => (SHA256, Alg { oid: RSA, parameters: Some(Any::null()) }, "sha-256"),
        Signer::Ec(_, o) if *o == ECDSA_SHA256 => (SHA256, Alg { oid: *o, parameters: None }, "sha-256"),
        Signer::Ec(_, o) => (SHA384, Alg { oid: *o, parameters: None }, "sha-384"),
    };
    let at = der::asn1::UtcTime::from_unix_duration(std::time::Duration::from_secs(now.timestamp().max(0) as u64)).map_err(fail)?;
    let attrs = SetOfVec::try_from(vec![
        attr(ATTR_TYPE, Any::encode_from(&DATA).map_err(fail)?).map_err(fail)?,
        attr(ATTR_TIME, Any::encode_from(&at).map_err(fail)?).map_err(fail)?,
        attr(ATTR_DIGEST, Any::new(Tag::OctetString, hash(hash_alg, data).ok_or_else(broken)?).map_err(fail)?).map_err(fail)?,
    ])
    .map_err(fail)?;
    let signed = attrs.to_der().map_err(fail)?;
    let rng = SystemRandom::new();
    let value = match &s {
        Signer::Rsa(k) => {
            let mut out = vec![0; k.public_modulus_len()];
            k.sign(&sig::RSA_PKCS1_SHA256, &rng, &signed, &mut out).map_err(|_| broken())?;
            out
        }
        Signer::Ec(k, _) => k.sign(&rng, &signed).map_err(|_| broken())?.as_ref().to_vec(),
    };
    let certs: Vec<CertificateChoices> = chain.iter().filter_map(|d| parse(d).ok()).map(CertificateChoices::Certificate).collect();
    let digest_alg = Alg { oid: hash_alg, parameters: None };
    let sd = SignedData {
        version: CmsVersion::V1,
        digest_algorithms: SetOfVec::try_from(vec![digest_alg.clone()]).map_err(fail)?,
        encap_content_info: EncapsulatedContentInfo { econtent_type: DATA, econtent: None },
        certificates: Some(CertificateSet(SetOfVec::try_from(certs).map_err(fail)?)),
        crls: None,
        signer_infos: SignerInfos(SetOfVec::try_from(vec![SignerInfo {
            version: CmsVersion::V1,
            sid: SignerIdentifier::IssuerAndSerialNumber(id_of(&own)),
            digest_alg,
            signed_attrs: Some(attrs),
            signature_algorithm: sig_alg,
            signature: OctetString::new(value).map_err(fail)?,
            unsigned_attrs: None,
        }])
        .map_err(fail)?),
    };
    Ok((wrap(SIGNED, &sd).map_err(fail)?, micalg))
}

/// Enkripsi (AES-256-CBC, kunci dibungkus RSA) untuk semua sertifikat penerima.
pub fn encrypt(data: &[u8], to: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    let fail = |e: der::Error| format!("Email gagal dienkripsi: {e}");
    let broken = |_| "Email gagal dienkripsi".to_string();
    if to.is_empty() {
        return Err("Isi dulu penerimanya".into());
    }
    let mut key = Zeroizing::new([0u8; 32]);
    aws_lc_rs::rand::fill(&mut *key).map_err(broken)?;
    let mut list = Vec::new();
    let mut seen: Vec<&Vec<u8>> = Vec::new();
    for d in to {
        if seen.contains(&d) {
            continue;
        }
        seen.push(d);
        let c = parse(d)?;
        let i = info(&c);
        let who = i.emails.first().cloned().unwrap_or(i.name.clone());
        if !i.can_encrypt {
            return Err(format!("Sertifikat {who} tidak bisa dipakai untuk enkripsi"));
        }
        let spki = c.tbs_certificate.subject_public_key_info.to_der().map_err(fail)?;
        let public = PublicEncryptingKey::from_der(&spki).map_err(|_| format!("Sertifikat {who} tidak bisa dipakai untuk enkripsi"))?;
        let public = Pkcs1PublicEncryptingKey::new(public).map_err(broken)?;
        let mut buf = vec![0; public.ciphertext_size()];
        let sealed = public.encrypt(&*key, &mut buf).map_err(broken)?.to_vec();
        list.push(RecipientInfo::Ktri(KeyTransRecipientInfo {
            version: CmsVersion::V0,
            rid: RecipientIdentifier::IssuerAndSerialNumber(id_of(&c)),
            key_enc_alg: Alg { oid: RSA, parameters: Some(Any::null()) },
            enc_key: OctetString::new(sealed).map_err(fail)?,
        }));
    }
    let mut body = data.to_vec();
    let k = PaddedBlockEncryptingKey::cbc_pkcs7(UnboundCipherKey::new(&cipher::AES_256, &*key).map_err(broken)?).map_err(broken)?;
    let DecryptionContext::Iv128(iv) = k.encrypt(&mut body).map_err(broken)? else { return Err("Email gagal dienkripsi".into()) };
    let ed = EnvelopedData {
        version: CmsVersion::V0,
        originator_info: None,
        recip_infos: RecipientInfos(SetOfVec::try_from(list).map_err(fail)?),
        encrypted_content: EncryptedContentInfo {
            content_type: DATA,
            content_enc_alg: Alg { oid: AES256_CBC, parameters: Some(Any::new(Tag::OctetString, iv.as_ref().to_vec()).map_err(fail)?) },
            encrypted_content: Some(OctetString::new(body).map_err(fail)?),
        },
        unprotected_attrs: None,
    };
    wrap(ENVELOPED, &ed).map_err(fail)
}

fn content(data: &[u8]) -> Option<ContentInfo> {
    ContentInfo::from_der(&super::ber::to_der(data)?).ok()
}

/// Sertifikat sendiri (DER) beserta kunci pribadinya (PKCS#8).
pub type Own = (Vec<u8>, Zeroizing<Vec<u8>>);

fn is_mine(rid: &RecipientIdentifier, c: &Certificate) -> bool {
    match rid {
        RecipientIdentifier::IssuerAndSerialNumber(i) => *i == id_of(c),
        RecipientIdentifier::SubjectKeyIdentifier(s) => has_ski(c, s),
    }
}

fn has_ski(c: &Certificate, s: &SubjectKeyIdentifier) -> bool {
    c.tbs_certificate.get::<SubjectKeyIdentifier>().ok().flatten().is_some_and(|(_, k)| k == *s)
}

fn unwrap_key(r: &KeyTransRecipientInfo, key: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let private = PrivateDecryptingKey::from_pkcs8(key).ok()?;
    let sealed = r.enc_key.as_bytes();
    if r.key_enc_alg.oid == RSA {
        let k = Pkcs1PrivateDecryptingKey::new(private).ok()?;
        let mut buf = Zeroizing::new(vec![0; k.min_output_size()]);
        return k.decrypt(sealed, &mut buf).ok().map(|p| Zeroizing::new(p.to_vec()));
    }
    if r.key_enc_alg.oid != RSA_OAEP {
        return None;
    }
    let params = r.key_enc_alg.parameters.as_ref().and_then(|p| p.to_der().ok()).unwrap_or_default();
    let has = |o: Oid| params.windows(o.as_bytes().len()).any(|w| w == o.as_bytes());
    let alg = if has(SHA256) { &OAEP_SHA256_MGF1SHA256 } else if has(SHA384) { &OAEP_SHA384_MGF1SHA384 } else if has(SHA512) { &OAEP_SHA512_MGF1SHA512 } else { &OAEP_SHA1_MGF1SHA1 };
    let k = OaepPrivateDecryptingKey::new(private).ok()?;
    let mut buf = Zeroizing::new(vec![0; k.min_output_size()]);
    k.decrypt(alg, sealed, &mut buf, None).ok().map(|p| Zeroizing::new(p.to_vec()))
}

const NO_KEY: &str = "Email ini dienkripsi untuk sertifikat yang tidak ada di Lettra";
const CANT_OPEN: &str = "Email tidak bisa dibuka dengan sertifikat Anda";

fn session_key(list: &RecipientInfos, mine: &[Own]) -> Result<Zeroizing<Vec<u8>>, String> {
    let mut found = false;
    for (der, key) in mine {
        let Ok(c) = parse(der) else { continue };
        for r in list.0.iter() {
            if let RecipientInfo::Ktri(k) = r {
                if is_mine(&k.rid, &c) {
                    found = true;
                    if let Some(k) = unwrap_key(k, key) {
                        return Ok(k);
                    }
                }
            }
        }
    }
    Err(if found { CANT_OPEN } else { NO_KEY }.into())
}

/// Hasil membuka email terenkripsi. `sealed`: keutuhan isinya dijamin (AES-GCM), tidak seperti AES-CBC.
pub struct Plain {
    pub data: Vec<u8>,
    pub sealed: bool,
}

pub fn decrypt(data: &[u8], mine: &[Own]) -> Result<Plain, String> {
    let bad = || "Pesan S/MIME rusak atau tidak dikenal".to_string();
    let old = || "Email ini memakai enkripsi lama yang tidak didukung Lettra".to_string();
    let ci = content(data).ok_or_else(bad)?;
    let inner = ci.content.to_der().map_err(|_| bad())?;
    if ci.content_type == ENVELOPED {
        let ed = EnvelopedData::from_der(&inner).map_err(|_| bad())?;
        let e = &ed.encrypted_content;
        let alg = match e.content_enc_alg.oid {
            AES128_CBC => &cipher::AES_128,
            AES192_CBC => &cipher::AES_192,
            AES256_CBC => &cipher::AES_256,
            _ => return Err(old()),
        };
        let key = session_key(&ed.recip_infos, mine)?;
        let iv: [u8; 16] = e.content_enc_alg.parameters.as_ref().and_then(|p| p.value().try_into().ok()).ok_or_else(bad)?;
        let mut body = e.encrypted_content.as_ref().ok_or_else(bad)?.as_bytes().to_vec();
        let k = UnboundCipherKey::new(alg, &key).and_then(PaddedBlockDecryptingKey::cbc_pkcs7).map_err(|_| CANT_OPEN)?;
        let n = k.decrypt(&mut body, DecryptionContext::Iv128(FixedLength::from(iv))).map_err(|_| CANT_OPEN)?.len();
        body.truncate(n);
        return Ok(Plain { data: body, sealed: false });
    }
    if ci.content_type == AUTH_ENVELOPED {
        let ed = AuthEnveloped::from_der(&inner).map_err(|_| bad())?;
        let alg = match ed.content.content_enc_alg.oid {
            AES128_GCM => &aead::AES_128_GCM,
            AES192_GCM => &aead::AES_192_GCM,
            AES256_GCM => &aead::AES_256_GCM,
            _ => return Err(old()),
        };
        let key = session_key(&ed.recip_infos, mine)?;
        let params = ed.content.content_enc_alg.parameters.as_ref().and_then(|p| p.to_der().ok()).and_then(|d| GcmParams::from_der(&d).ok()).ok_or_else(bad)?;
        // Hanya segel penuh 16 byte: yang lebih pendek lebih mudah dipalsukan.
        if ed.mac.as_bytes().len() != 16 || params.tag_len != 16 {
            return Err(old());
        }
        let nonce = aead::Nonce::try_assume_unique_for_key(params.nonce.as_bytes()).map_err(|_| old())?;
        let aad = match &ed.auth_attrs {
            Some(a) => a.to_der().map_err(|_| bad())?,
            None => Vec::new(),
        };
        let mut body = ed.content.encrypted_content.as_ref().ok_or_else(bad)?.as_bytes().to_vec();
        body.extend_from_slice(ed.mac.as_bytes());
        let k = aead::LessSafeKey::new(aead::UnboundKey::new(alg, &key).map_err(|_| CANT_OPEN)?);
        let n = k.open_in_place(nonce, aead::Aad::from(aad), &mut body).map_err(|_| "Isi email berubah di jalan, jadi tidak ditampilkan")?.len();
        body.truncate(n);
        return Ok(Plain { data: body, sealed: true });
    }
    Err(bad())
}

fn signed_data(data: &[u8]) -> Option<SignedData> {
    let ci = content(data)?;
    (ci.content_type == SIGNED).then(|| SignedData::from_der(&ci.content.to_der().ok()?).ok())?
}

fn certs_of(s: &SignedData) -> Vec<Vec<u8>> {
    s.certificates.iter().flat_map(|c| c.0.iter()).filter_map(|c| if let CertificateChoices::Certificate(c) = c { c.to_der().ok() } else { None }).take(30).collect()
}

/// Isi yang ikut di dalam CMS (email bertanda tangan "opaque", biasa dari Outlook).
pub fn embedded(data: &[u8]) -> Option<Vec<u8>> {
    let s = signed_data(data)?;
    Some(s.encap_content_info.econtent?.value().to_vec())
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Sah menurut sertifikat di posisi pertama; sisanya sertifikat perantara dari email itu.
    Good(Vec<Vec<u8>>),
    /// Isinya berubah atau tanda tangannya rusak.
    Bad,
    /// Memakai cara lama (mis. SHA-1) yang tidak dipercaya lagi.
    Weak,
}

/// Periksa tanda tangan atas `body`. Rantai sertifikatnya diperiksa terpisah di `trusted`.
pub fn verify(data: &[u8], body: &[u8]) -> Verdict {
    let Some(s) = signed_data(data) else { return Verdict::Bad };
    let certs = certs_of(&s);
    let mut weak = false;
    for si in s.signer_infos.0.iter().take(5) {
        let own = certs.iter().find(|d| {
            parse(d).is_ok_and(|c| match &si.sid {
                SignerIdentifier::IssuerAndSerialNumber(i) => *i == id_of(&c),
                SignerIdentifier::SubjectKeyIdentifier(k) => has_ski(&c, k),
            })
        });
        let Some(own) = own else { continue };
        match check_signer(si, own, body, s.encap_content_info.econtent_type) {
            Some(true) => {
                let mut chain = vec![own.clone()];
                chain.extend(certs.iter().filter(|d| *d != own).cloned());
                return Verdict::Good(chain);
            }
            Some(false) => {}
            None => weak = true,
        }
    }
    if weak { Verdict::Weak } else { Verdict::Bad }
}

/// `None`: algoritmanya tidak dipercaya atau tidak dikenal.
fn check_signer(si: &SignerInfo, cert: &[u8], body: &[u8], content_type: Oid) -> Option<bool> {
    let c = parse(cert).ok()?;
    let i = info(&c);
    if !i.can_sign {
        return Some(false);
    }
    let hashed = hash(si.digest_alg.oid, body)?;
    let message = match &si.signed_attrs {
        Some(attrs) => {
            // Tepat satu nilai untuk tiap atribut wajib, supaya tidak ada nilai kedua yang menipu.
            let one = |o: Oid| {
                let mut l = attrs.iter().filter(|a| a.oid == o);
                l.next().filter(|_| l.next().is_none()).filter(|a| a.values.len() == 1).and_then(|a| a.values.get(0))
            };
            if one(ATTR_DIGEST).map(|v| v.value()) != Some(&hashed[..]) || one(ATTR_TYPE).and_then(|v| v.decode_as::<Oid>().ok()) != Some(content_type) {
                return Some(false);
            }
            attrs.to_der().ok()?
        }
        None if content_type != DATA => return Some(false),
        None => body.to_vec(),
    };
    let spki = &c.tbs_certificate.subject_public_key_info;
    let d = si.digest_alg.oid;
    let alg: &dyn sig::VerificationAlgorithm = if spki.algorithm.oid == RSA {
        match (si.signature_algorithm.oid == RSA_PSS, d) {
            (false, SHA256) => &sig::RSA_PKCS1_2048_8192_SHA256,
            (false, SHA384) => &sig::RSA_PKCS1_2048_8192_SHA384,
            (false, SHA512) => &sig::RSA_PKCS1_2048_8192_SHA512,
            (true, SHA256) => &sig::RSA_PSS_2048_8192_SHA256,
            (true, SHA384) => &sig::RSA_PSS_2048_8192_SHA384,
            (true, SHA512) => &sig::RSA_PSS_2048_8192_SHA512,
            _ => return None,
        }
    } else if spki.algorithm.oid == EC_KEY {
        let curve = spki.algorithm.parameters.as_ref()?.decode_as::<Oid>().ok()?;
        match (curve, d) {
            (P256, SHA256) => &sig::ECDSA_P256_SHA256_ASN1,
            (P256, SHA384) => &sig::ECDSA_P256_SHA384_ASN1,
            (P384, SHA256) => &sig::ECDSA_P384_SHA256_ASN1,
            (P384, SHA384) => &sig::ECDSA_P384_SHA384_ASN1,
            (P521, SHA512) => &sig::ECDSA_P521_SHA512_ASN1,
            _ => return None,
        }
    } else {
        return None;
    };
    Some(sig::UnparsedPublicKey::new(alg, spki.subject_public_key.raw_bytes()).verify(&message, si.signature.as_bytes()).is_ok())
}

/// Sertifikat akar yang dipercaya sistem operasi, dibaca sekali.
pub fn system_roots() -> &'static [Vec<u8>] {
    static ROOTS: std::sync::OnceLock<Vec<Vec<u8>>> = std::sync::OnceLock::new();
    ROOTS.get_or_init(|| rustls_native_certs::load_native_certs().certs.into_iter().map(|c| c.as_ref().to_vec()).collect())
}

/// Apakah sertifikat pertama di `chain` diterbitkan (langsung atau lewat perantara) oleh salah satu `roots`
/// dan berlaku pada waktu `at`.
pub fn trusted(chain: &[Vec<u8>], roots: &[Vec<u8>], at: DateTime<Utc>) -> bool {
    use rustls::pki_types::{CertificateDer, UnixTime};
    let Some(own) = chain.first() else { return false };
    let own = CertificateDer::from(own.as_slice());
    let Ok(leaf) = webpki::EndEntityCert::try_from(&own) else { return false };
    let roots: Vec<CertificateDer> = roots.iter().map(|r| CertificateDer::from(r.as_slice())).collect();
    let anchors: Vec<_> = roots.iter().filter_map(|r| webpki::anchor_from_trusted_cert(r).ok()).collect();
    let middle: Vec<CertificateDer> = chain[1..].iter().map(|c| CertificateDer::from(c.as_slice())).collect();
    let time = UnixTime::since_unix_epoch(std::time::Duration::from_secs(at.timestamp().max(0) as u64));
    leaf.verify_for_usage(webpki::ALL_VERIFICATION_ALGS, &anchors, &middle, time, webpki::KeyUsage::required_if_present(EKU_EMAIL_DER), None, None).is_ok()
}

#[cfg(test)]
#[path = "smime_tests.rs"]
mod tests;
