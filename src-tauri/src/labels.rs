//! Label berwarna (keyword `$label-<slug>`), pencarian tersimpan, dan berhenti berlangganan.

use serde::{Deserialize, Serialize};

const MAX_NAME: usize = 40;
const MAX_LABELS: usize = 30;
const SLUG_MAX: usize = 40;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LabelDef {
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SavedSearch {
    pub id: String,
    pub name: String,
    pub query: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Unsubscribe {
    pub url: String,
    pub one_click: bool,
}

/// Huruf beraksen yang sering muncul di nama label Indonesia.
fn tanpa_aksen(c: char) -> Option<char> {
    Some(match c {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        _ => return None,
    })
}

/// Nama label menjadi slug huruf kecil `[a-z0-9-]`.
pub fn slugify(name: &str) -> Result<String, String> {
    let mut out = String::new();
    for ch in name.trim().to_lowercase().chars() {
        let c = tanpa_aksen(ch).unwrap_or(ch);
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let slug = out.trim_matches('-').to_string();
    if slug.is_empty() {
        return Err("Nama label harus memuat huruf atau angka".into());
    }
    if slug.chars().count() > SLUG_MAX {
        return Err(format!("Nama label paling banyak {MAX_NAME} karakter"));
    }
    Ok(slug)
}

/// Periksa nama dan warna label baru.
pub fn validate_label(name: &str, color: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Nama label harus diisi".into());
    }
    if trimmed.chars().count() > MAX_NAME {
        return Err(format!("Nama label paling banyak {MAX_NAME} karakter"));
    }
    let ok = color.len() == 7
        && color.starts_with('#')
        && color[1..].chars().all(|c| c.is_ascii_hexdigit());
    if !ok {
        return Err("Warna label harus berbentuk #RRGGBB".into());
    }
    Ok(())
}

/// Slug unik; bentrok mendapat akhiran `-2`, `-3`, dan seterusnya.
pub fn unique_slug(name: &str, existing: &[LabelDef]) -> Result<String, String> {
    let base = slugify(name)?;
    if !existing.iter().any(|l| l.id == base) {
        return Ok(base);
    }
    for n in 2..100 {
        let candidate = format!("{base}-{n}");
        if !existing.iter().any(|l| l.id == candidate) {
            return Ok(candidate);
        }
    }
    Err("Terlalu banyak label dengan nama mirip".into())
}

pub fn max_labels() -> usize {
    MAX_LABELS
}

/// Pilih URL berhenti berlangganan: https lebih dulu, lalu mailto.
pub fn pick_unsubscribe(urls: &[String], post: &str) -> Option<Unsubscribe> {
    let https = urls.iter().find(|u| u.starts_with("https://"));
    let mailto = urls.iter().find(|u| u.starts_with("mailto:"));
    let url = https.or(mailto)?.trim().to_string();
    let one_click = url.starts_with("https://") && post.contains("List-Unsubscribe=One-Click");
    Some(Unsubscribe { url, one_click })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(id: &str) -> LabelDef {
        LabelDef { id: id.into(), name: id.into(), color: "#4f6bed".into() }
    }

    #[test]
    fn slug_membuang_aksen_dan_spasi() {
        assert_eq!(slugify("Proyék Ünggul").unwrap(), "proyek-unggul");
        assert_eq!(slugify("  Klien A  ").unwrap(), "klien-a");
        assert_eq!(slugify("Laporan/2026").unwrap(), "laporan-2026");
    }

    #[test]
    fn slug_kosong_ditolak() {
        assert!(slugify("   ").is_err());
        assert!(slugify("///").is_err());
    }

    #[test]
    fn slug_dibatasi_panjang() {
        assert!(slugify(&"a".repeat(41)).is_err());
        assert_eq!(slugify(&"a".repeat(40)).unwrap().len(), 40);
    }

    #[test]
    fn bentrok_slug_diberi_akhiran() {
        assert_eq!(unique_slug("Proyek", &[]).unwrap(), "proyek");
        assert_eq!(unique_slug("Proyek", &[label("proyek")]).unwrap(), "proyek-2");
        assert_eq!(unique_slug("Proyek", &[label("proyek"), label("proyek-2")]).unwrap(), "proyek-3");
    }

    #[test]
    fn validasi_nama_dan_warna() {
        assert!(validate_label("Proyek", "#4f6bed").is_ok());
        assert!(validate_label("", "#4f6bed").is_err());
        assert!(validate_label(&"x".repeat(41), "#4f6bed").is_err());
        assert!(validate_label("Proyek", "4f6bed").is_err());
        assert!(validate_label("Proyek", "#GGGGGG").is_err());
    }

    #[test]
    fn memilih_url_berhenti_berlangganan() {
        let urls = vec!["mailto:keluar@contoh.test".to_string(), "https://contoh.test/u".to_string()];
        let picked = pick_unsubscribe(&urls, "List-Unsubscribe=One-Click").unwrap();
        assert_eq!(picked.url, "https://contoh.test/u");
        assert!(picked.one_click);

        let mailto = pick_unsubscribe(&["mailto:a@b.test".to_string()], "List-Unsubscribe=One-Click").unwrap();
        assert_eq!(mailto.url, "mailto:a@b.test");
        assert!(!mailto.one_click, "mailto tidak pernah one-click");

        let https_tanpa_post = pick_unsubscribe(&["https://a.test/u".to_string()], "").unwrap();
        assert!(!https_tanpa_post.one_click);

        assert!(pick_unsubscribe(&[], "").is_none());
    }
}
