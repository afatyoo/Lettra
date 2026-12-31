//! Mengurai tautan `mailto:` menjadi isi jendela tulis.

use serde::{Deserialize, Serialize};

const MAX_SUBJECT: usize = 300;
const MAX_BODY: usize = 10_000;
const MAX_ADDRESSES: usize = 100;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MailtoDraft {
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
}

fn alamat_valid(value: &str) -> bool {
    !value.contains(char::is_whitespace) && value.split_once('@').is_some_and(|(u, d)| !u.is_empty() && !d.is_empty())
}

/// `+` pada mailto bukan spasi; hanya `%XX` yang diterjemahkan.
fn decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(b) = u8::from_str_radix(hex, 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn kumpulkan(bagian: &str, target: &mut Vec<String>) {
    for item in bagian.split([',', ';']) {
        let alamat = item.trim();
        if alamat.is_empty() {
            continue;
        }
        if !target.iter().any(|x| x.eq_ignore_ascii_case(alamat)) {
            target.push(alamat.to_string());
        }
    }
}

/// Tambahkan draft ke antrean; paling banyak 5, yang paling lama dibuang.
pub fn push_pending(list: &mut Vec<MailtoDraft>, draft: MailtoDraft) {
    if list.len() >= 5 {
        list.remove(0);
    }
    list.push(draft);
}

pub fn parse_mailto(url: &str) -> Result<MailtoDraft, String> {
    let tanpa_spasi = url.trim();
    let (scheme, rest) = tanpa_spasi.split_once(':').ok_or("Tautan mailto tidak valid")?;
    if !scheme.eq_ignore_ascii_case("mailto") {
        return Err("Bukan tautan mailto".into());
    }
    let (alamat, query) = match rest.split_once('?') {
        Some((a, q)) => (a, q),
        None => (rest, ""),
    };
    let mut to: Vec<String> = Vec::new();
    kumpulkan(&decode(alamat), &mut to);
    let mut cc: Vec<String> = Vec::new();
    let mut bcc: Vec<String> = Vec::new();
    let mut subject = String::new();
    let mut body = String::new();
    for pasangan in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = match pasangan.split_once('=') {
            Some((k, v)) => (k.to_lowercase(), decode(v)),
            None => (pasangan.to_lowercase(), String::new()),
        };
        match key.as_str() {
            "to" => kumpulkan(&value, &mut to),
            "cc" => kumpulkan(&value, &mut cc),
            "bcc" => kumpulkan(&value, &mut bcc),
            // Subjek satu baris: karakter kontrol (termasuk CR dan LF dari %0D%0A) dibuang, tab menjadi spasi,
            // supaya tautan tidak bisa menyelipkan baris header lain.
            "subject" => {
                subject = value
                    .chars()
                    .filter_map(|c| if c == '\t' { Some(' ') } else if c.is_control() { None } else { Some(c) })
                    .take(MAX_SUBJECT)
                    .collect::<String>()
                    .trim()
                    .to_string()
            }
            "body" => body = value.chars().take(MAX_BODY).collect(),
            _ => {}
        }
    }
    if to.is_empty() && cc.is_empty() && bcc.is_empty() && subject.is_empty() && body.trim().is_empty() {
        return Err("Tautan mailto tidak memuat alamat".into());
    }
    for daftar in [&to, &cc, &bcc] {
        for alamat in daftar {
            if !alamat_valid(alamat) {
                return Err(format!("Alamat tidak valid: {alamat}"));
            }
        }
    }
    if to.len() + cc.len() + bcc.len() > MAX_ADDRESSES {
        return Err(format!("Paling banyak {MAX_ADDRESSES} alamat"));
    }
    Ok(MailtoDraft { to: to.join(", "), cc: cc.join(", "), bcc: bcc.join(", "), subject, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn satu_alamat() {
        let d = parse_mailto("mailto:budi@contoh.test").unwrap();
        assert_eq!(d.to, "budi@contoh.test");
        assert!(d.subject.is_empty());
    }

    #[test]
    fn beberapa_alamat_dan_to_digabung() {
        let d = parse_mailto("mailto:a@x.test?to=b@x.test;c@x.test").unwrap();
        assert_eq!(d.to, "a@x.test, b@x.test, c@x.test");
    }

    #[test]
    fn subjek_cc_bcc_dan_isi() {
        let d = parse_mailto("mailto:a@x.test?cc=b@x.test&bcc=c@x.test&subject=Rapat%20mingguan&body=Halo%0ADunia").unwrap();
        assert_eq!(d.cc, "b@x.test");
        assert_eq!(d.bcc, "c@x.test");
        assert_eq!(d.subject, "Rapat mingguan");
        assert_eq!(d.body, "Halo\nDunia");
    }

    #[test]
    fn plus_bukan_spasi() {
        let d = parse_mailto("mailto:a@x.test?subject=a+b").unwrap();
        assert_eq!(d.subject, "a+b");
    }

    #[test]
    fn utf8_persen_diterjemahkan() {
        let d = parse_mailto("mailto:a@x.test?subject=Caf%C3%A9").unwrap();
        assert_eq!(d.subject, "Café");
    }

    #[test]
    fn header_lain_dan_attach_diabaikan() {
        let d = parse_mailto("mailto:a@x.test?attach=rahasia.pdf&x=y").unwrap();
        assert_eq!(d.subject, "");
        assert_eq!(d.body, "");
    }

    #[test]
    fn alamat_tidak_valid_ditolak() {
        assert!(parse_mailto("mailto:bukan-alamat").is_err());
        assert!(parse_mailto("mailto:a b@x.test").is_err());
    }

    #[test]
    fn skema_salah_dan_kosong_ditolak() {
        assert!(parse_mailto("https://x.test").is_err());
        assert!(parse_mailto("mailto:").is_err());
        assert!(parse_mailto("mailto:?subject=&body=%20").is_err());
        assert!(parse_mailto("MAILTO:a@x.test").is_ok());
    }

    #[test]
    fn tautan_bagikan_tanpa_alamat_tetap_dibuka() {
        let d = parse_mailto("mailto:?subject=Artikel&body=https%3A%2F%2Fx.test").unwrap();
        assert_eq!((d.to.as_str(), d.subject.as_str(), d.body.as_str()), ("", "Artikel", "https://x.test"));
    }

    #[test]
    fn batas_alamat() {
        let banyak: Vec<String> = (0..101).map(|i| format!("u{i}@x.test")).collect();
        assert!(parse_mailto(&format!("mailto:{}", banyak.join(","))).is_err());
    }

    #[test]
    fn subjek_tidak_boleh_memuat_baris_baru_atau_karakter_kontrol() {
        let d = parse_mailto("mailto:a@b.test?subject=Halo%0D%0ABcc:jahat@x.test%09lagi%00").unwrap();
        assert!(!d.subject.chars().any(|c| c.is_control()), "{:?}", d.subject);
        assert_eq!(d.subject, "HaloBcc:jahat@x.test lagi");
        assert!(d.bcc.is_empty(), "header tidak boleh berubah menjadi penerima");
    }

    #[test]
    fn isi_pesan_boleh_berbaris_banyak() {
        let d = parse_mailto("mailto:a@b.test?body=baris1%0Abaris2").unwrap();
        assert_eq!(d.body, "baris1\nbaris2");
    }

    #[test]
    fn antrean_draft_dibatasi_lima() {
        let mut list: Vec<MailtoDraft> = Vec::new();
        for i in 0..7 {
            push_pending(&mut list, MailtoDraft { to: format!("a{i}@x.test"), ..Default::default() });
        }
        assert_eq!(list.len(), 5);
        assert_eq!(list[0].to, "a2@x.test");
        assert_eq!(list[4].to, "a6@x.test");
    }
}
