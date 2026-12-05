//! Bahasa untuk teks yang dibuat sisi Rust sendiri (menu tray, tooltip, notifikasi, halaman login).
//! Pesan error tetap bahasa Indonesia; antarmuka yang menerjemahkannya (src/locales/errors.ts).
use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

/// Setel bahasa dari antarmuka: "en" untuk Inggris, selain itu Indonesia.
pub fn set(lang: &str) {
    ENGLISH.store(lang == "en", Ordering::Relaxed);
}

pub fn is_english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// Pilih teks sesuai bahasa aktif.
pub fn tr<'a>(id: &'a str, en: &'a str) -> &'a str {
    if is_english() { en } else { id }
}

#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pilih_teks_sesuai_bahasa() {
        let _g = TEST_LOCK.lock().unwrap();
        set("en");
        assert_eq!(tr("Keluar", "Quit"), "Quit");
        set("id");
        assert_eq!(tr("Keluar", "Quit"), "Keluar");
        set("fr");
        assert!(!is_english());
    }
}
