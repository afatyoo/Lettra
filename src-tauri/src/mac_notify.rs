//! Notifikasi macOS. Menunggu klik lewat plugin memakan satu utas per notifikasi, dan utas utama
//! memeriksa Notification Center dua kali per detik sampai notifikasinya ditutup, bisa berhari-hari.
//! Karena itu notifikasi biasa tidak ditunggui, dan yang bertombol dibatasi jumlahnya.
use block2::RcBlock;
use notify_rust::{Notification, NotificationResponse};
use objc2_foundation::{NSBundle, NSError};
use objc2_user_notifications::{UNAlertStyle, UNAuthorizationOptions, UNAuthorizationStatus, UNNotificationSettings, UNUserNotificationCenter};
use std::ptr::NonNull;
use std::sync::Mutex;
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

/// Izin notifikasi dari macOS: "unasked", "denied", "quiet" (boleh, tetapi tanpa banner), atau "allowed".
/// `None`: dijalankan di luar bundel aplikasi, yang membuat Notification Center menghentikan proses.
pub async fn permission() -> Option<&'static str> {
    let rx = {
        let center = center()?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let tx = Mutex::new(Some(tx));
        center.getNotificationSettingsWithCompletionHandler(&RcBlock::new(move |s: NonNull<UNNotificationSettings>| {
            // Aman: macOS menjamin objeknya hidup selama blok ini berjalan.
            let s = unsafe { s.as_ref() };
            if let Some(tx) = tx.lock().unwrap_or_else(|p| p.into_inner()).take() {
                let _ = tx.send(level(s.authorizationStatus(), s.alertStyle()));
            }
        }));
        rx
    };
    rx.await.ok()
}

fn level(status: UNAuthorizationStatus, style: UNAlertStyle) -> &'static str {
    match status {
        UNAuthorizationStatus::NotDetermined => "unasked",
        UNAuthorizationStatus::Denied => "denied",
        _ if style == UNAlertStyle::None => "quiet",
        _ => "allowed",
    }
}

/// Minta izin. macOS hanya bertanya sekali; setelah dijawab, panggilan ini tidak menampilkan apa-apa.
pub fn ask() {
    let Some(center) = center() else { return };
    let options = UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound | UNAuthorizationOptions::Badge;
    center.requestAuthorizationWithOptions_completionHandler(options, &RcBlock::new(|_, e: *mut NSError| {
        // Aman: penunjuknya kosong atau objek yang hidup selama blok ini berjalan.
        if let Some(e) = unsafe { e.as_ref() } {
            eprintln!("izin notifikasi: {}", e.localizedDescription());
        }
    }));
}

fn center() -> Option<objc2::rc::Retained<UNUserNotificationCenter>> {
    let bundle = NSBundle::mainBundle();
    (bundle.bundleIdentifier().is_some() && bundle.bundlePath().to_string().ends_with(".app")).then(UNUserNotificationCenter::currentNotificationCenter)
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

    #[tokio::test]
    async fn izin_dikenali_dan_aman_di_luar_bundel() {
        assert_eq!(level(UNAuthorizationStatus::NotDetermined, UNAlertStyle::None), "unasked");
        assert_eq!(level(UNAuthorizationStatus::Denied, UNAlertStyle::Banner), "denied");
        assert_eq!(level(UNAuthorizationStatus::Authorized, UNAlertStyle::None), "quiet");
        assert_eq!(level(UNAuthorizationStatus::Authorized, UNAlertStyle::Banner), "allowed");
        ask();
        assert_eq!(permission().await, None);
    }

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
