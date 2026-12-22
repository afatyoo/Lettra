//! Notifikasi macOS. Menunggu klik lewat plugin memakan satu utas per notifikasi, dan utas utama
//! memeriksa Notification Center dua kali per detik sampai notifikasinya ditutup, bisa berhari-hari.
//! Karena itu notifikasi biasa tidak ditunggui, dan yang bertombol dibatasi jumlahnya.
use notify_rust::{Notification, NotificationResponse};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use tauri::AppHandle;

/// Notifikasi bertombol yang ditunggui sekaligus. Selebihnya tampil tanpa tombol.
const MAX_WAITING: usize = 5;
static WAITING: AtomicUsize = AtomicUsize::new(0);

/// Satu jatah menunggu; kembali saat dibuang, juga bila utasnya panik.
struct Slot(&'static AtomicUsize);

impl Slot {
    fn take(count: &'static AtomicUsize) -> Option<Slot> {
        count.fetch_update(SeqCst, SeqCst, |n| (n < MAX_WAITING).then_some(n + 1)).ok().map(|_| Slot(count))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

fn build(app: &AppHandle, title: &str, body: &str) -> Notification {
    // Build pengembangan tidak punya bundel sendiri: pinjam nama Lettra yang terpasang, supaya izinnya juga sama.
    // Tanpa itu dipakai Terminal, yang notifikasinya sering dimatikan di macOS. Namanya hanya bisa dipasang sekali.
    let borrowed = tauri::is_dev() && !std::path::Path::new("/Applications/lettra.app").exists();
    let _ = notify_rust::set_application(if borrowed { "com.apple.Terminal" } else { &app.config().identifier });
    let mut n = Notification::new();
    n.summary(title).body(body);
    n
}

/// Tampilkan tanpa menunggu. Klik tetap mengaktifkan aplikasi.
pub fn plain(app: &AppHandle, title: &str, body: &str) {
    let n = build(app, title, body);
    tauri::async_runtime::spawn_blocking(move || {
        let _ = n.show();
    });
}

/// Tampilkan dengan tombol (id dan judul). `act` menerima "tap" atau judul tombolnya.
pub fn with_actions(app: &AppHandle, title: &str, body: &str, actions: &[(&str, &str)], act: impl FnOnce(&str) + Send + 'static) {
    let Some(slot) = Slot::take(&WAITING) else { return plain(app, title, body) };
    let mut n = build(app, title, body);
    for (id, label) in actions {
        n.action(id, label);
    }
    let _ = std::thread::Builder::new().name("notification".into()).spawn(move || {
        let _slot = slot;
        let Ok(handle) = n.show() else { return };
        let mut answer = None;
        let _ = handle.wait_for_response(|r: &NotificationResponse| {
            answer = match r {
                NotificationResponse::Default => Some("tap".to_string()),
                NotificationResponse::Action(a) => Some(a.clone()),
                _ => None,
            };
        });
        if let Some(a) = answer {
            act(&a);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jatah_menunggu_terbatas_dan_kembali() {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let mut held: Vec<Slot> = (0..MAX_WAITING).map(|_| Slot::take(&COUNT).unwrap()).collect();
        assert!(Slot::take(&COUNT).is_none());
        held.pop();
        assert!(Slot::take(&COUNT).is_some());
        drop(held);
        assert_eq!(COUNT.load(SeqCst), 0);
    }
}
