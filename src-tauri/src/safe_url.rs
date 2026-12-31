//! Pemeriksaan alamat yang berasal dari email sebelum aplikasi menghubunginya.
//! Isi header email dikendalikan pengirim, jadi alamat di dalamnya tidak boleh dipakai
//! untuk menjangkau komputer atau jaringan lokal pengguna.
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use url::{Host, Url};

fn public_v4(a: Ipv4Addr) -> bool {
    let o = a.octets();
    !(a.is_loopback()
        || a.is_private()
        || a.is_link_local()
        || a.is_broadcast()
        || a.is_unspecified()
        || a.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // 100.64.0.0/10, CGNAT
        || (o[0] == 192 && o[1] == 0 && (o[2] == 0 || o[2] == 2)) // 192.0.0.0/24 dan 192.0.2.0/24
        || (o[0] == 198 && (o[1] & 0xfe) == 18) // 198.18.0.0/15, uji performa
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
        || o[0] >= 240)
}

/// Benar hanya untuk alamat yang bisa dijangkau dari internet publik.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => public_v4(a),
        IpAddr::V6(a) => {
            if let Some(mapped) = a.to_ipv4_mapped() {
                return public_v4(mapped);
            }
            let seg = a.segments();
            // NAT64 (64:ff9b::/96): alamat IPv4 tertanam di 32 bit terakhir.
            if seg[0] == 0x64 && seg[1] == 0xff9b && seg[2..6] == [0, 0, 0, 0] {
                return public_v4(Ipv4Addr::new((seg[6] >> 8) as u8, seg[6] as u8, (seg[7] >> 8) as u8, seg[7] as u8));
            }
            !(a.is_loopback()
                || a.is_unspecified()
                || a.is_multicast()
                || (seg[0] & 0xfe00) == 0xfc00 // fc00::/7, ULA
                || (seg[0] & 0xffc0) == 0xfe80 // fe80::/10, link-local
                || (seg[0] == 0x2001 && seg[1] == 0x0db8)) // dokumentasi
        }
    }
}

const NAMA_LOKAL: [&str; 7] = [".local", ".localhost", ".internal", ".lan", ".home", ".corp", ".intranet"];

/// Nama yang hanya berlaku di komputer atau jaringan sendiri.
pub fn is_local_name(host: &str) -> bool {
    !host.contains('.') || NAMA_LOKAL.iter().any(|s| host.ends_with(s))
}

/// Alamat berhenti berlangganan satu klik: wajib https, tanpa userinfo, port bawaan, dan nama
/// domain biasa (bukan alamat IP, bukan nama lokal). Mengembalikan nama host huruf kecil.
pub fn check_unsubscribe_url(url: &Url) -> Result<String, String> {
    if url.scheme() != "https" {
        return Err("Alamat berhenti berlangganan harus memakai HTTPS".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Alamat berhenti berlangganan tidak boleh memuat nama pengguna".into());
    }
    if url.port().is_some() {
        return Err("Alamat berhenti berlangganan memakai port tidak biasa".into());
    }
    match url.host() {
        Some(Host::Domain(d)) => {
            let host = d.to_ascii_lowercase();
            if is_local_name(&host) {
                return Err("Alamat berhenti berlangganan mengarah ke jaringan lokal".into());
            }
            Ok(host)
        }
        Some(_) => Err("Alamat berhenti berlangganan berupa alamat IP, bukan nama domain".into()),
        None => Err("Alamat berhenti berlangganan tidak valid".into()),
    }
}

/// Mencari alamat IP sebuah host dan menolaknya kalau SATU saja bukan alamat publik.
/// Hasilnya dipakai untuk menyematkan koneksi, supaya DNS tidak bisa berubah di antara
/// pemeriksaan dan pengiriman.
pub async fn resolve_public(host: &str) -> Result<Vec<SocketAddr>, String> {
    let lookup = tokio::net::lookup_host((host, 443));
    let found: Vec<SocketAddr> = tokio::time::timeout(std::time::Duration::from_secs(5), lookup)
        .await
        .map_err(|_| "DNS terlalu lama menjawab".to_string())?
        .map_err(|e| format!("Nama {host} tidak ditemukan: {e}"))?
        .collect();
    if found.is_empty() {
        return Err(format!("Nama {host} tidak ditemukan"));
    }
    if found.iter().any(|a| !is_public_ip(a.ip())) {
        return Err("Alamat berhenti berlangganan mengarah ke jaringan lokal".into());
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn alamat_publik_diterima() {
        for s in ["8.8.8.8", "1.1.1.1", "93.184.216.34", "2606:4700:4700::1111", "2001:4860:4860::8888"] {
            assert!(is_public_ip(ip(s)), "{s}");
        }
    }

    #[test]
    fn alamat_lokal_ditolak() {
        for s in [
            "127.0.0.1", "127.8.8.8", "0.0.0.0", "10.0.0.5", "172.16.0.1", "172.31.255.255", "192.168.1.1", "169.254.169.254",
            "100.64.0.1", "100.127.255.255", "224.0.0.1", "255.255.255.255", "192.0.0.1", "198.18.0.1", "240.0.0.1", "192.0.2.1",
            "::1", "::", "fe80::1", "fc00::1", "fd12:3456::1", "ff02::1", "2001:db8::1", "::ffff:127.0.0.1", "::ffff:10.0.0.1",
            "::ffff:192.168.0.1", "64:ff9b::7f00:1",
        ] {
            assert!(!is_public_ip(ip(s)), "{s} seharusnya ditolak");
        }
    }

    #[test]
    fn alamat_berhenti_berlangganan_yang_aman() {
        let ok = |s: &str| check_unsubscribe_url(&Url::parse(s).unwrap());
        assert_eq!(ok("https://contoh.com/u?id=1").unwrap(), "contoh.com");
        assert_eq!(ok("https://Mail.Contoh.co.id:443/u").unwrap(), "mail.contoh.co.id");
        for bad in [
            "http://contoh.com/u",
            "https://127.0.0.1/u",
            "https://192.168.1.1/u",
            "https://[::1]/u",
            "https://[fe80::1]/u",
            "https://169.254.169.254/latest/meta-data",
            "https://user:pass@contoh.com/u",
            "https://user@contoh.com/u",
            "https://contoh.com:8443/u",
            "https://localhost/u",
            "https://printer/u",
            "https://router.local/u",
            "https://x.localhost/u",
            "https://server.internal/u",
            "https://nas.lan/u",
            "https://2130706433/u",
            "ftp://contoh.com/u",
            "mailto:a@b.test",
        ] {
            assert!(ok(bad).is_err(), "{bad} seharusnya ditolak");
        }
    }

    #[tokio::test]
    #[ignore = "butuh internet"]
    async fn dns_sungguhan_menolak_nama_yang_mengarah_ke_loopback() {
        // lvh.me selalu menjawab 127.0.0.1.
        let galat = resolve_public("lvh.me").await.unwrap_err();
        assert!(galat.contains("jaringan lokal"), "{galat}");
    }

    #[tokio::test]
    #[ignore = "butuh internet"]
    async fn dns_sungguhan_menerima_situs_publik() {
        let alamat = resolve_public("example.com").await.unwrap();
        assert!(!alamat.is_empty() && alamat.iter().all(|a| is_public_ip(a.ip())), "{alamat:?}");
    }
}
