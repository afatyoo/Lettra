use super::super::open::{Signature, open, save_offer};
use super::*;

const SARI: &str = "sari@contoh.test";
const BUDI: &str = "budi@contoh.test";

fn ring() -> (tempfile::TempDir, Ring) {
    let d = tempfile::tempdir().unwrap();
    let r = Ring::for_test(d.path());
    (d, r)
}

fn mail(method: Method, sign: bool, encrypt: bool) -> Outgoing {
    Outgoing { to: format!("Budi <{BUDI}>"), subject: "Rapat ç".into(), html: "<p>Halo rahasia é</p>".into(), text: "Halo rahasia é\nbaris dua   \n".into(), message_id: "x@contoh.test".into(), protect: Some(Protect { method, sign, encrypt }), ..Default::default() }
}

fn raw(o: &Outgoing) -> Vec<u8> {
    let files = vec![("a.txt".to_string(), "text/plain".to_string(), b"isi lampiran".to_vec(), None)];
    crate::smtp::build(format!("Sari <{SARI}>").parse().unwrap(), o, &files).unwrap().formatted()
}

/// Dua orang dengan OpenPGP, saling menyimpan kunci publik.
fn pgp_pair() -> ((tempfile::TempDir, Ring), (tempfile::TempDir, Ring)) {
    let (a, b) = (ring(), ring());
    let (ka, kb) = (pgp::generate("Sari", SARI, false).unwrap(), pgp::generate("Budi", BUDI, false).unwrap());
    a.1.add_pgp_secret(&ka).unwrap();
    b.1.add_pgp_secret(&kb).unwrap();
    a.1.add_pgp(&kb.to_public_key()).unwrap();
    b.1.add_pgp(&ka.to_public_key()).unwrap();
    (a, b)
}

fn text(inner: &[u8]) -> String {
    crate::mime::body_from(inner, "x:").unwrap().text
}

#[test]
fn openpgp_tanda_tangan_dan_enkripsi_sampai_ke_penerima() {
    let ((_x, a), (_y, b)) = pgp_pair();
    for (sign, encrypt) in [(true, false), (false, true), (true, true)] {
        let o = mail(Method::Pgp, sign, encrypt);
        let sent = apply(&a, raw(&o), &o, SARI).unwrap();
        let shown = String::from_utf8_lossy(&sent).to_string();
        assert!(shown.contains("Message-ID: <x@contoh.test>") && shown.contains("To: "));
        assert_eq!(shown.contains("rahasia"), !encrypt);
        assert_eq!(shown.matches("MIME-Version").count(), 1);
        for r in [&a, &b] {
            let got = open(&sent, SARI, r).unwrap();
            assert_eq!((got.protection.encrypted, got.protection.opened), (encrypt, encrypt));
            assert_eq!(got.protection.signature, if sign { Signature::Valid } else { Signature::None });
            let inner = got.inner.unwrap();
            assert!(text(&inner).starts_with("Halo rahasia é"));
            assert_eq!(crate::mime::attachment(&inner, 0).unwrap().2, b"isi lampiran");
        }
        // Dikirim ulang atas nama orang lain.
        if sign {
            assert_eq!(open(&sent, BUDI, &b).unwrap().protection.signature, Signature::Mismatch);
        }
    }
}

#[test]
fn salinan_sendiri_selalu_memakai_kunci_yang_bisa_dibuka() {
    let budi = pgp::generate("Budi", BUDI, false).unwrap().to_public_key();
    let other = pgp::generate("Sari", SARI, false).unwrap().to_public_key();
    let o = mail(Method::Pgp, false, true);
    // Hanya kunci publik dari perangkat lain: ditolak, bukan dikirim dengan salinan yang tidak bisa dibuka.
    let (_x, a) = ring();
    a.add_pgp(&budi).unwrap();
    a.add_pgp(&other).unwrap();
    assert_eq!(check(&a, &o, SARI).unwrap_err(), format!("Anda belum punya kunci untuk {SARI}"));
    assert!(apply(&a, raw(&o), &o, SARI).is_err());
    // Kunci publik itu disimpan belakangan daripada kunci sendiri.
    let (_y, a) = ring();
    a.add_pgp(&budi).unwrap();
    a.add_pgp_secret(&pgp::generate("Sari", SARI, false).unwrap()).unwrap();
    a.add_pgp(&other).unwrap();
    let sent = apply(&a, raw(&o), &o, SARI).unwrap();
    assert!(open(&sent, SARI, &a).unwrap().protection.opened);
}

#[test]
fn teks_di_luar_bagian_bertanda_tangan_tidak_ikut_ditandatangani() {
    let ((_x, a), (_y, b)) = pgp_pair();
    let o = mail(Method::Pgp, true, false);
    let sent = apply(&a, raw(&o), &o, SARI).unwrap();
    let at = sent.windows(13).position(|w| w == b"Content-Type:").unwrap();
    let mixed = [&sent[..at], b"Content-Type: multipart/mixed; boundary=luar\r\n\r\n--luar\r\n", &sent[at..], b"\r\n--luar\r\nContent-Type: text/plain\r\n\r\nKirim uang ke sini\r\n--luar--\r\n"].concat();
    assert!(crate::mime::body_from(&mixed, "x:").unwrap().text.contains("Kirim uang"));
    // Yang diaku bertanda tangan sah hanya boleh isi bagian yang ditandatangani.
    if let Some(got) = open(&mixed, SARI, &b) {
        assert!(got.protection.signature != Signature::Valid || !text(&got.inner.unwrap_or_default()).contains("Kirim uang"));
    }
}

#[test]
fn isi_yang_diubah_ketahuan() {
    let ((_x, a), (_y, b)) = pgp_pair();
    let o = mail(Method::Pgp, true, false);
    let sent = String::from_utf8(apply(&a, raw(&o), &o, SARI).unwrap()).unwrap();
    assert!(sent.contains("isi") || sent.contains("aXNp"));
    let changed = sent.replacen("Halo", "Hati", 1);
    assert_ne!(changed, sent);
    assert_eq!(open(changed.as_bytes(), SARI, &b).unwrap().protection.signature, Signature::Invalid);
    // Bagian ketiga yang disisipkan tidak ikut tampil.
    let (head, tail) = sent.rsplit_once("\r\n--").unwrap();
    let extra = format!("{head}\r\n--{}\r\nContent-Type: text/plain\r\n\r\nPALSU\r\n--{tail}", tail.trim_end().trim_end_matches("--"));
    let got = open(extra.as_bytes(), SARI, &b).unwrap();
    assert!(!String::from_utf8_lossy(&got.inner.unwrap()).contains("PALSU"));
}

#[test]
fn tanpa_kunci_tidak_pernah_terkirim() {
    let (_d, r) = ring();
    let o = mail(Method::Pgp, true, false);
    assert!(apply(&r, raw(&o), &o, SARI).unwrap_err().contains(SARI));
    let ((_x, a), _) = pgp_pair();
    let mut o = mail(Method::Pgp, false, true);
    o.cc = "lain@contoh.test".into();
    assert_eq!(apply(&a, raw(&o), &o, SARI).unwrap_err(), "Belum ada kunci untuk lain@contoh.test");
    o.cc.clear();
    o.bcc = BUDI.into();
    assert!(apply(&a, raw(&o), &o, SARI).unwrap_err().starts_with("Bcc"));
    assert!(apply(&a, raw(&mail(Method::Smime, false, true)), &mail(Method::Smime, false, true), SARI).is_err());
    let plain = Outgoing { protect: None, ..mail(Method::Pgp, true, true) };
    assert_eq!(apply(&a, raw(&plain), &plain, SARI).unwrap().len(), raw(&plain).len());
}

#[test]
fn kunci_pengirim_ditawarkan_lalu_dipercaya() {
    let ((_x, a), _) = pgp_pair();
    let (_d, stranger) = ring();
    let o = mail(Method::Pgp, true, false);
    let sent = apply(&a, raw(&o), &o, SARI).unwrap();
    let p = open(&sent, SARI, &stranger).unwrap().protection;
    assert_eq!(p.signature, Signature::Unverified);
    let offer = p.offer.unwrap();
    assert_eq!(offer.emails, [SARI]);
    assert!(save_offer(&sent, SARI, &stranger, "LAIN").is_err());
    save_offer(&sent, SARI, &stranger, &offer.id).unwrap();
    let p = open(&sent, SARI, &stranger).unwrap().protection;
    assert_eq!((p.signature, p.offer.is_none()), (Signature::Valid, true));
    // Kunci untuk alamat lain tidak ditawarkan atas nama pengirim yang tampil.
    let (_e, other) = ring();
    assert!(open(&sent, BUDI, &other).unwrap().protection.offer.is_none());
}

/// Kunci milik `a` yang juga mengaku punya alamat `b`.
fn two_addresses(a: &str, b: &str) -> ::pgp::composed::SignedSecretKey {
    let mut k = pgp::generate("Jahat", a, false).unwrap();
    let id = pgp::generate("Bank", b, false).unwrap().details.users.remove(0).id;
    k.details.users.push(id.sign(&mut rand10::rng(), &k.primary_key, k.primary_key.public_key(), &::pgp::types::Password::empty()).unwrap());
    k
}

#[test]
fn kunci_yang_ditawarkan_hanya_dipercaya_untuk_alamat_pengirimnya() {
    let (_x, evil) = ring();
    evil.add_pgp_secret(&two_addresses(SARI, BUDI)).unwrap();
    let o = mail(Method::Pgp, true, false);
    let sent = apply(&evil, raw(&o), &o, SARI).unwrap();
    let (_y, me) = ring();
    let offer = open(&sent, SARI, &me).unwrap().protection.offer.unwrap();
    assert_eq!(offer.emails, [SARI], "yang ditawarkan sama dengan yang disimpan");
    save_offer(&sent, SARI, &me, &offer.id).unwrap();
    assert_eq!(open(&sent, SARI, &me).unwrap().protection.signature, Signature::Valid);
    assert_eq!(open(&sent, BUDI, &me).unwrap().protection.signature, Signature::Mismatch, "email palsu atas nama Budi");
    assert!(!me.can_encrypt_to(Method::Pgp, BUDI).unwrap());
}

/// Sertifikat buatan sendiri yang juga mengaku punya alamat orang lain. Isinya tidak bisa dipangkas seperti kunci OpenPGP.
#[test]
fn sertifikat_tak_dipercaya_dengan_alamat_lain_tidak_ditawarkan() {
    let (_x, evil) = ring();
    evil.import(include_bytes!("testdata/dua-alamat.p12"), "uji").unwrap();
    let o = mail(Method::Smime, true, false);
    let sent = apply(&evil, raw(&o), &o, SARI).unwrap();
    let (_y, me) = ring();
    let p = open(&sent, SARI, &me).unwrap().protection;
    assert_eq!(p.signature, Signature::Unverified);
    assert!(p.offer.is_none(), "menyimpannya membuat email palsu dari {BUDI} tampak sah");
}

#[test]
fn pesan_openpgp_tanpa_enkripsi_tidak_disebut_terenkripsi() {
    use ::pgp::composed::{ArmorOptions, MessageBuilder};
    let ((_x, a), (_y, b)) = pgp_pair();
    let key = a.pgp_mine().unwrap().remove(0);
    let part = b"Content-Type: text/plain\r\n\r\nHalo terbuka".to_vec();
    for sign in [false, true] {
        let mut m = MessageBuilder::from_bytes("", part.clone());
        if sign {
            m.sign(&key.primary_key, ::pgp::types::Password::empty(), ::pgp::crypto::hash::HashAlgorithm::Sha256);
        }
        let armor = m.to_armored_string(&mut rand10::rng(), ArmorOptions::default()).unwrap();
        let mail = format!("From: {SARI}\r\nContent-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=b\r\n\r\n--b\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\r\n--b\r\nContent-Type: application/octet-stream\r\n\r\n{armor}\r\n--b--\r\n");
        let got = open(mail.as_bytes(), SARI, &b).unwrap();
        assert!(!got.protection.encrypted, "siapa pun di jalan bisa membaca email ini");
        assert_eq!(got.protection.signature, if sign { Signature::Valid } else { Signature::None });
        assert!(text(&got.inner.unwrap()).contains("Halo terbuka"));
    }
}

#[test]
fn email_untuk_orang_lain_tidak_terbuka() {
    let ((_x, a), _) = pgp_pair();
    let (_d, stranger) = ring();
    stranger.add_pgp_secret(&pgp::generate("Lain", "lain@contoh.test", false).unwrap()).unwrap();
    let o = mail(Method::Pgp, true, true);
    let got = open(&apply(&a, raw(&o), &o, SARI).unwrap(), SARI, &stranger).unwrap();
    assert!(got.inner.is_none() && !got.protection.opened);
    assert_eq!(got.protection.problem.as_deref(), Some("Email ini dienkripsi untuk kunci yang tidak ada di Lettra"));
}

#[test]
fn openpgp_di_dalam_teks_biasa() {
    let ((_x, a), (_y, b)) = pgp_pair();
    let armor = pgp::encrypt("Halo é".as_bytes(), &[a.pgp_to(BUDI, false).unwrap()], None).unwrap();
    let mail = format!("From: {SARI}\r\nContent-Type: text/plain\r\n\r\n{armor}");
    let got = open(mail.as_bytes(), SARI, &b).unwrap();
    assert!(got.protection.opened);
    assert_eq!(text(&got.inner.unwrap()), "Halo é");
    // Pesan yang hanya dikutip di tengah teks tidak dianggap terenkripsi.
    let quoted = format!("From: {SARI}\r\nContent-Type: text/plain\r\n\r\nLihat ini:\r\n{armor}");
    assert!(open(quoted.as_bytes(), SARI, &b).is_none());
}

#[test]
fn smime_tanda_tangan_dan_enkripsi() {
    let (_x, a) = ring();
    let sari = a.import(include_bytes!("testdata/sari.p12"), "uji").unwrap().remove(0);
    let (_y, stranger) = ring();
    for (sign, encrypt) in [(true, false), (false, true), (true, true)] {
        let o = Outgoing { to: SARI.into(), ..mail(Method::Smime, sign, encrypt) };
        let sent = apply(&a, raw(&o), &o, SARI).unwrap();
        assert_eq!(String::from_utf8_lossy(&sent).contains("rahasia"), !encrypt);
        let got = open(&sent, SARI, &a).unwrap();
        assert_eq!(got.protection.signature, if sign { Signature::Valid } else { Signature::None });
        // Isi AES-CBC tanpa tanda tangan sah: gambar dari luar tidak dimuat.
        assert_eq!(got.remote_ok, sign);
        assert!(text(&got.inner.unwrap()).starts_with("Halo rahasia é"));
        let other = open(&sent, SARI, &stranger).unwrap();
        if encrypt {
            assert_eq!(other.protection.problem.as_deref(), Some("Email ini dienkripsi untuk sertifikat yang tidak ada di Lettra"));
        } else {
            // Penerbitnya tidak dipercaya sistem, jadi pemiliknya belum pasti.
            assert_eq!(other.protection.signature, Signature::Unverified);
            assert_eq!(other.protection.offer.unwrap().id, sari.id);
        }
    }
}

#[test]
fn lampiran_kunci_ditawarkan() {
    // Email biasa yang melampirkan kunci pengirim: kuncinya ditawarkan, isinya tidak diklaim terlindungi.
    let ((_x, a), _) = pgp_pair();
    let armor = String::from_utf8(a.export_public(&a.list().unwrap()[0].id).unwrap().1).unwrap();
    let owner = a.list().unwrap()[0].emails[0].clone();
    let mail = format!("From: {owner}\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nIni kunci saya\r\n--b\r\nContent-Type: application/pgp-keys; name=k.asc\r\n\r\n{armor}\r\n--b--\r\n");
    let (_d, stranger) = ring();
    let got = open(mail.as_bytes(), &owner, &stranger).unwrap();
    assert!(got.inner.is_none() && !got.protection.encrypted && got.protection.offer.is_some());
}

/// Uji silang dengan GnuPG yang terpasang: `cargo test gnupg -- --ignored`.
#[test]
#[ignore = "butuh gpg di komputer ini"]
fn gnupg_dan_lettra_saling_membaca() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let home = tempfile::Builder::new().prefix("g").tempdir().unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(home.path(), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let gpg = |args: &[&str], input: &[u8]| -> (bool, Vec<u8>, String) {
        let mut c = Command::new("gpg")
            .env("GNUPGHOME", home.path())
            .env("LC_ALL", "C")
            .args(["--batch", "--yes", "--trust-model", "always", "--pinentry-mode", "loopback"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin.take().unwrap().write_all(input).unwrap();
        let o = c.wait_with_output().unwrap();
        (o.status.success(), o.stdout, String::from_utf8_lossy(&o.stderr).into_owned())
    };
    let part = "Content-Type: text/plain; charset=utf-8\r\n\r\nHalo rahasia dari gpg\r\n";
    for algo in ["default", "rsa3072"] {
        let who = format!("budi.{algo}@contoh.test");
        let (ok, _, e) = gpg(&["--passphrase", "sandi budi", "--quick-gen-key", &format!("Budi <{who}>"), algo, "default", "never"], b"");
        assert!(ok, "{e}");
        if algo != "default" {
            let (_, list, _) = gpg(&["--with-colons", "--list-keys", &who], b"");
            let list = String::from_utf8(list).unwrap();
            let fpr = list.lines().find(|l| l.starts_with("fpr:")).unwrap().split(':').nth(9).unwrap().to_string();
            let (ok, _, e) = gpg(&["--passphrase", "sandi budi", "--quick-add-key", &fpr, "rsa3072", "encr"], b"");
            assert!(ok, "{e}");
        }
        let (_d, sari) = ring();
        let mine = sari.add_pgp_secret(&pgp::generate("Sari", SARI, false).unwrap()).unwrap();
        assert!(gpg(&["--import"], &sari.export_public(&mine.id).unwrap().1).0);
        let (_, public, _) = gpg(&["--armor", "--export", &who], b"");
        sari.import(&public, "").unwrap();

        // Lettra ke gpg.
        let mut o = mail(Method::Pgp, true, true);
        o.to = who.clone();
        let sent = String::from_utf8(apply(&sari, raw(&o), &o, SARI).unwrap()).unwrap();
        let message = &sent[sent.find("-----BEGIN PGP MESSAGE-----").unwrap()..];
        let (ok, plain, e) = gpg(&["--passphrase", "sandi budi", "--decrypt"], message.as_bytes());
        assert!(ok && e.contains("Good signature from \"Sari"), "{algo}: {e}");
        assert!(text(&plain).starts_with("Halo rahasia é"));

        // gpg ke Lettra: enkripsi dengan tanda tangan, lalu tanda tangan saja.
        let head = format!("From: Budi <{who}>\r\nTo: {SARI}\r\nSubject: x\r\nMIME-Version: 1.0\r\n");
        let (ok, sealed, e) = gpg(&["--passphrase", "sandi budi", "--armor", "-u", &who, "-r", SARI, "--sign", "--encrypt"], part.as_bytes());
        assert!(ok, "{e}");
        let m = format!("{head}Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=b\r\n\r\n--b\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\r\n--b\r\nContent-Type: application/octet-stream\r\n\r\n{}\r\n--b--\r\n", String::from_utf8(sealed).unwrap());
        let got = open(m.as_bytes(), &who, &sari).unwrap();
        assert_eq!((got.protection.opened, got.protection.signature), (true, Signature::Valid), "{algo}: {:?}", got.protection.problem);
        assert!(text(&got.inner.unwrap()).contains("Halo rahasia dari gpg"));
        let signed = part.trim_end_matches("\r\n");
        let (ok, sig, e) = gpg(&["--passphrase", "sandi budi", "--armor", "-u", &who, "--detach-sign"], signed.as_bytes());
        assert!(ok, "{e}");
        let m = format!("{head}Content-Type: multipart/signed; micalg=pgp-sha512; protocol=\"application/pgp-signature\"; boundary=b\r\n\r\n--b\r\n{signed}\r\n--b\r\nContent-Type: application/pgp-signature\r\n\r\n{}\r\n--b--\r\n", String::from_utf8(sig).unwrap());
        assert_eq!(open(m.as_bytes(), &who, &sari).unwrap().protection.signature, Signature::Valid, "{algo}");
        assert_eq!(open(m.replace("dari gpg", "dari gpX").as_bytes(), &who, &sari).unwrap().protection.signature, Signature::Invalid, "{algo}");

        // Kunci pribadi pindah dua arah, tetap berkata sandi.
        let (ok, secret, e) = gpg(&["--passphrase", "sandi budi", "--armor", "--export-secret-keys", &who], b"");
        assert!(ok, "{e}");
        let (_d2, budi) = ring();
        assert_eq!(budi.import(&secret, "").unwrap_err(), "Kunci ini dilindungi kata sandi");
        assert_eq!(budi.import(&secret, "salah").unwrap_err(), "Kata sandi kunci salah");
        assert!(budi.import(&secret, "sandi budi").unwrap()[0].mine);
        budi.import(&sari.export_public(&mine.id).unwrap().1, "").unwrap();
        assert_eq!(open(sent.as_bytes(), SARI, &budi).unwrap().protection.signature, Signature::Valid, "{algo}");
        let (ok, _, e) = gpg(&["--passphrase", "cadangan sari", "--import"], &sari.export_secret(&mine.id, "cadangan sari").unwrap().1);
        assert!(ok && e.contains("secret keys imported: 1"), "{e}");
        let fpr = mine.id.clone();
        assert!(gpg(&["--delete-secret-and-public-key", &fpr], b"").0);
    }
    let _ = Command::new("gpgconf").env("GNUPGHOME", home.path()).args(["--kill", "all"]).status();
}

#[test]
fn post_quantum_hanya_kalau_semua_kunci_mendukung() {
    let (_d, ring) = ring();
    ring.add_pgp_secret(&pgp::generate("Sari", SARI, true).unwrap()).unwrap();
    ring.add_pgp(&pgp::generate("Budi", BUDI, true).unwrap().to_public_key()).unwrap();
    ring.add_pgp(&pgp::generate("Lama", "lama@contoh.test", false).unwrap().to_public_key()).unwrap();
    assert!(super::post_quantum(&ring, BUDI, SARI).unwrap());
    assert!(!super::post_quantum(&ring, &format!("{BUDI}, lama@contoh.test"), SARI).unwrap());
    // Salinan untuk pengirim ikut dihitung.
    assert!(!super::post_quantum(&ring, BUDI, "lama@contoh.test").unwrap());
    assert!(!super::post_quantum(&ring, "", SARI).unwrap());
}
