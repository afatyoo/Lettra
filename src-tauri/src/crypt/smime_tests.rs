//! Berkas di `testdata` dibuat dengan OpenSSL (kata sandi .p12: "uji"), jadi tes ini juga menguji kecocokan.
use super::*;

macro_rules! file {
    ($n:literal) => {
        &include_bytes!(concat!("testdata/", $n))[..]
    };
}

fn own(p12: &[u8]) -> (Own, Vec<Vec<u8>>) {
    let (key, chain) = read_p12(p12, "uji").unwrap().remove(0);
    ((chain[0].clone(), key), chain)
}

fn ca() -> Vec<Vec<u8>> {
    read_certs(file!("ca.pem"))
}

#[test]
fn berkas_p12_dan_keterangan_sertifikat() {
    let ((cert, _), chain) = own(file!("sari.p12"));
    assert_eq!(chain.len(), 2);
    let i = info(&parse(&cert).unwrap());
    assert_eq!((i.name.as_str(), i.issuer.as_str(), i.emails.clone()), ("Sari Uji", "Lettra Uji CA", vec!["sari@contoh.test".to_string()]));
    assert!(i.can_encrypt && i.can_sign && !i.is_ca);
    let ec = info(&parse(&own(file!("budi.p12")).1[0]).unwrap());
    assert!(!ec.can_encrypt && ec.can_sign);
    assert!(info(&parse(&ca()[0]).unwrap()).is_ca);
    assert_eq!(read_p12(file!("sari.p12"), "").unwrap_err(), "Berkas ini dilindungi kata sandi");
    assert!(read_p12(file!("sari.p12"), "salah").is_err());
    assert_eq!(read_certs(to_pem(&chain).as_bytes()), chain);
    assert!(read_certs(b"bukan sertifikat").is_empty());
}

#[test]
fn pesan_openssl_terbuka() {
    let (sari, _) = own(file!("sari.p12"));
    let (budi, _) = own(file!("budi.p12"));
    for (raw, sealed) in [(file!("enc-cbc.p7m"), false), (file!("enc-oaep.p7m"), false), (file!("enc-gcm.p7m"), true)] {
        let p = decrypt(raw, std::slice::from_ref(&sari)).unwrap();
        assert_eq!((p.data.as_slice(), p.sealed), (file!("isi.eml"), sealed));
        assert_eq!(decrypt(raw, std::slice::from_ref(&budi)).err().unwrap(), NO_KEY);
    }
    // GCM: satu byte berubah langsung ketahuan.
    let mut bad = file!("enc-gcm.p7m").to_vec();
    let n = bad.len() - 20;
    bad[n] ^= 1;
    assert!(decrypt(&bad, &[sari]).is_err());
}

#[test]
fn tanda_tangan_openssl_terbaca() {
    let body = embedded(file!("opaque.p7m")).unwrap();
    assert_eq!(body, file!("isi.eml"));
    let Verdict::Good(chain) = verify(file!("opaque.p7m"), &body) else { panic!() };
    assert_eq!(info(&parse(&chain[0]).unwrap()).name, "Sari Uji");
    assert!(matches!(verify(file!("det.p7s"), file!("isi.eml")), Verdict::Good(_)));
    assert_eq!(verify(file!("det.p7s"), b"isi lain"), Verdict::Bad);
    assert_eq!(verify(file!("sha1.p7s"), file!("isi.eml")), Verdict::Weak);
    assert_eq!(verify(b"rusak", b""), Verdict::Bad);
}

#[test]
fn bolak_balik_dan_rantai_kepercayaan() {
    let now = Utc::now();
    let (sari, chain) = own(file!("sari.p12"));
    let sealed = encrypt(b"rahasia", &[sari.0.clone(), sari.0.clone()]).unwrap();
    assert_eq!(decrypt(&sealed, std::slice::from_ref(&sari)).unwrap().data, b"rahasia");
    let (budi, budi_chain) = own(file!("budi.p12"));
    assert!(encrypt(b"x", &[budi.0.clone()]).unwrap_err().contains("budi@contoh.test"));
    for (o, c, alg) in [(&sari, &chain, "sha-256"), (&budi, &budi_chain, "sha-256")] {
        let (s, micalg) = sign(b"isi\r\n", &o.1, c, now).unwrap();
        assert_eq!(micalg, alg);
        let Verdict::Good(got) = verify(&s, b"isi\r\n") else { panic!() };
        assert_eq!(got[0], c[0]);
        assert_eq!(verify(&s, b"isi \r\n"), Verdict::Bad);
        assert!(trusted(&got, &ca(), now));
        assert!(!trusted(&got, &[], now));
        assert!(!trusted(&got, &ca(), DateTime::from_timestamp(0, 0).unwrap()));
    }
}

#[test]
fn masukan_acak_tidak_membuat_panik() {
    let (sari, _) = own(file!("sari.p12"));
    for raw in [file!("enc-cbc.p7m"), file!("enc-gcm.p7m"), file!("opaque.p7m"), file!("det.p7s")] {
        for i in (0..raw.len()).step_by(7) {
            let mut b = raw.to_vec();
            b[i] ^= 0xff;
            let _ = decrypt(&b, std::slice::from_ref(&sari));
            let _ = verify(&b, b"x");
            let _ = decrypt(&raw[..i], std::slice::from_ref(&sari));
            let _ = embedded(&raw[..i]);
        }
    }
}

/// Arah sebaliknya: OpenSSL membuka dan memeriksa buatan Lettra. Butuh perintah `openssl` versi 3 ke atas.
#[test]
#[ignore = "butuh openssl di PATH"]
fn openssl_menerima_buatan_lettra() {
    let dir = tempfile::tempdir().unwrap();
    let at = |n: &str| dir.path().join(n).display().to_string();
    let run = |args: &[&str]| std::process::Command::new("openssl").args(args).output().unwrap();
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/crypt/testdata");
    let (sari, chain) = own(file!("sari.p12"));
    std::fs::write(at("enc"), encrypt(b"rahasia", &[sari.0.clone()]).unwrap()).unwrap();
    let p12 = data.join("sari.p12").display().to_string();
    assert!(run(&["pkcs12", "-in", &p12, "-passin", "pass:uji", "-nodes", "-nocerts", "-out", &at("key")]).status.success());
    let o = run(&["cms", "-decrypt", "-inform", "DER", "-in", &at("enc"), "-inkey", &at("key"), "-recip", &data.join("sari.pem").display().to_string()]);
    assert_eq!(o.stdout, b"rahasia", "{}", String::from_utf8_lossy(&o.stderr));
    let (budi, budi_chain) = own(file!("budi.p12"));
    for (key, chain) in [(&sari.1, &chain), (&budi.1, &budi_chain)] {
        std::fs::write(at("isi"), b"isi\r\n").unwrap();
        std::fs::write(at("sig"), sign(b"isi\r\n", key, chain, Utc::now()).unwrap().0).unwrap();
        let o = run(&["cms", "-verify", "-binary", "-inform", "DER", "-in", &at("sig"), "-content", &at("isi"), "-CAfile", &data.join("ca.pem").display().to_string(), "-purpose", "smimesign"]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
}
