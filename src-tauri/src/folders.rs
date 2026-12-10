//! Aturan nama folder buatan sendiri.

const MAX_NAME: usize = 100;
const RESERVED: [&str; 10] = [
    "inbox", "drafts", "sent items", "sent", "junk mail", "junk", "deleted items", "trash", "archive", "draft",
];

/// Rapikan dan periksa nama folder. Mengembalikan nama yang sudah di-trim.
pub fn validate_folder_name(name: &str) -> Result<String, String> {
    let trimmed = validate_subfolder_name(name)?;
    let lower = trimmed.to_lowercase();
    if RESERVED.contains(&lower.as_str()) {
        return Err(format!("Nama {trimmed} dipakai folder sistem"));
    }
    Ok(trimmed)
}

/// Seperti `validate_folder_name`, tapi untuk folder di dalam folder lain: nama folder
/// sistem (mis. "Inbox") boleh dipakai di sana, karena tidak bentrok dengan folder akar.
pub fn validate_subfolder_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Nama folder harus diisi".into());
    }
    if trimmed.chars().count() > MAX_NAME {
        return Err(format!("Nama folder paling banyak {MAX_NAME} karakter"));
    }
    if trimmed.contains('/') {
        return Err("Nama folder tidak boleh memuat garis miring".into());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("Nama folder memuat karakter yang tidak boleh dipakai".into());
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::{validate_folder_name, validate_subfolder_name};

    #[test]
    fn subfolder_may_reuse_system_names() {
        assert!(validate_folder_name("Inbox").is_err());
        assert_eq!(validate_subfolder_name(" Inbox ").unwrap(), "Inbox");
        assert!(validate_subfolder_name("a/b").is_err());
    }

    #[test]
    fn merapikan_spasi() {
        assert_eq!(validate_folder_name("  Proyek  ").unwrap(), "Proyek");
    }

    #[test]
    fn menolak_nama_kosong() {
        assert!(validate_folder_name("   ").is_err());
    }

    #[test]
    fn menolak_nama_terlalu_panjang() {
        assert!(validate_folder_name(&"x".repeat(101)).is_err());
        assert!(validate_folder_name(&"x".repeat(100)).is_ok());
    }

    #[test]
    fn menolak_garis_miring_dan_kontrol() {
        assert!(validate_folder_name("Proyek/2026").is_err());
        assert!(validate_folder_name("Proyek\u{7}").is_err());
    }

    #[test]
    fn menolak_nama_folder_sistem() {
        for nama in ["Inbox", "DRAFTS", "Sent Items", "trash", "Archive", "sent"] {
            assert!(validate_folder_name(nama).is_err(), "{nama}");
        }
    }

    #[test]
    fn menerima_nama_biasa_termasuk_aksen() {
        assert_eq!(validate_folder_name("Proyék Ünggul").unwrap(), "Proyék Ünggul");
        assert_eq!(validate_folder_name("Klien A").unwrap(), "Klien A");
    }
}
