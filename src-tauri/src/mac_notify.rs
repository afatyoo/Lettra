//! Notifikasi macOS. Menunggu klik lewat plugin memakan satu utas per notifikasi, dan utas utama
//! memeriksa Notification Center dua kali per detik sampai notifikasinya ditutup, bisa berhari-hari.
//! Karena itu notifikasi biasa tidak ditunggui: kliknya ditangkap langsung dari Notification Center.
//! Yang bertombol tetap ditunggui, dan dibatasi jumlahnya.
use block2::RcBlock;
use notify_rust::{Notification, NotificationResponse};
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
#[allow(deprecated)]
use objc2_foundation::{NSBundle, NSError, NSString, NSUserNotification, NSUserNotificationCenter};
use objc2_user_notifications::{UNAlertStyle, UNAuthorizationOptions, UNAuthorizationStatus, UNNotificationSettings, UNUserNotificationCenter};
use std::collections::VecDeque;
use std::ptr::NonNull;
use std::sync::{Mutex, OnceLock};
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

type OnClick = Box<dyn FnOnce() + Send>;

/// Notifikasi biasa yang kliknya masih diingat. Yang lebih lama hanya memunculkan jendela.
const MAX_CLICKS: usize = 50;
static CLICKS: Mutex<VecDeque<(String, OnClick)>> = Mutex::new(VecDeque::new());
static SENT: AtomicUsize = AtomicUsize::new(0);

fn remember(list: &mut VecDeque<(String, OnClick)>, id: String, click: OnClick) {
    if list.len() >= MAX_CLICKS {
        list.pop_front();
    }
    list.push_back((id, click));
}

fn take(list: &mut VecDeque<(String, OnClick)>, id: &str) -> Option<OnClick> {
    let at = list.iter().position(|(k, _)| k == id)?;
    list.remove(at).map(|(_, click)| click)
}

#[allow(deprecated)]
type Activated = extern "C-unwind" fn(&AnyObject, Sel, Option<&NSUserNotificationCenter>, &NSUserNotification);
static LIBRARY: OnceLock<Option<Activated>> = OnceLock::new();

/// Dipanggil macOS saat notifikasi diklik, sebelum diteruskan ke pustaka notifikasi.
#[allow(deprecated)]
extern "C-unwind" fn activated(this: &AnyObject, cmd: Sel, center: Option<&NSUserNotificationCenter>, n: &NSUserNotification) {
    let id = n.identifier().map(|s| s.to_string()).unwrap_or_default();
    if let Some(click) = take(&mut CLICKS.lock().unwrap_or_else(|p| p.into_inner()), &id) {
        // Di utas lain: ini utas utama, dan kliknya membaca database.
        std::thread::spawn(click);
    }
    if let Some(Some(library)) = LIBRARY.get() {
        library(this, cmd, center, n);
    }
}

/// Pasang `activated` di penerima milik pustaka notifikasi. `false` bila penerimanya tidak ditemukan.
fn listen() -> bool {
    let library = LIBRARY.get_or_init(|| {
        let class = AnyClass::get(c"NotificationCenterDelegate")?;
        let method = class.instance_method(objc2::sel!(userNotificationCenter:didActivateNotification:))?;
        // Aman: tanda tangannya sama dengan metode aslinya, dan `sharedDelegate` mengembalikan satu objek tetap.
        unsafe {
            let _: *mut AnyObject = objc2::msg_send![class, sharedDelegate];
            let old = method.set_implementation(std::mem::transmute::<Activated, Imp>(activated));
            Some(std::mem::transmute::<Imp, Activated>(old))
        }
    });
    library.is_some()
}

fn identify(app: &AppHandle) {
    // Build pengembangan tidak punya bundel sendiri: pinjam nama Lettra yang terpasang, supaya izinnya juga sama.
    // Tanpa itu dipakai Terminal, yang notifikasinya sering dimatikan di macOS. Namanya hanya bisa dipasang sekali.
    let borrowed = tauri::is_dev() && !std::path::Path::new("/Applications/lettra.app").exists();
    let _ = notify_rust::set_application(if borrowed { "com.apple.Terminal" } else { &app.config().identifier });
}

fn build(app: &AppHandle, title: &str, body: &str) -> Notification {
    identify(app);
    let mut n = Notification::new();
    n.summary(title).body(body);
    n
}

/// Tampilkan tanpa menunggu. `click` dijalankan kalau notifikasinya diklik.
#[allow(deprecated)]
pub fn plain(app: &AppHandle, title: &str, body: &str, click: impl FnOnce() + Send + 'static) {
    let (app, title, body) = (app.clone(), title.to_string(), body.to_string());
    tauri::async_runtime::spawn_blocking(move || {
        identify(&app);
        if !listen() {
            let _ = build(&app, &title, &body).show();
            return;
        }
        objc2::rc::autoreleasepool(|_| {
            let id = format!("lettra-{}-{}", std::process::id(), SENT.fetch_add(1, SeqCst));
            let n = NSUserNotification::new();
            n.setIdentifier(Some(&NSString::from_str(&id)));
            n.setTitle(Some(&NSString::from_str(&title)));
            n.setInformativeText(Some(&NSString::from_str(&body)));
            n.setHasActionButton(false);
            remember(&mut CLICKS.lock().unwrap_or_else(|p| p.into_inner()), id, Box::new(click));
            NSUserNotificationCenter::defaultUserNotificationCenter().deliverNotification(&n);
        });
    });
}

/// Tampilkan dengan tombol (id dan judul). `act` menerima "tap" atau judul tombolnya.
pub fn with_actions(app: &AppHandle, title: &str, body: &str, actions: &[(&str, &str)], act: impl FnOnce(&str) + Send + 'static) {
    let Some(slot) = Slot::take(&WAITING) else {
        return plain(app, title, body, move || act("tap"));
    };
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
    fn klik_menjalankan_notifikasinya_sendiri() {
        let hit = std::sync::Arc::new(Mutex::new(Vec::new()));
        let mut list = VecDeque::new();
        for i in 0..MAX_CLICKS + 1 {
            let hit = hit.clone();
            remember(&mut list, format!("n{i}"), Box::new(move || hit.lock().unwrap().push(i)));
        }
        assert!(take(&mut list, "n0").is_none(), "yang paling lama dilupakan");
        assert!(take(&mut list, "").is_none());
        take(&mut list, "n7").unwrap()();
        assert!(take(&mut list, "n7").is_none(), "satu notifikasi hanya sekali");
        assert_eq!(*hit.lock().unwrap(), [7]);
    }

    /// Klik dikirim ke penerima pustaka, persis seperti yang dilakukan macOS.
    #[test]
    #[allow(deprecated)]
    fn klik_dari_macos_sampai_ke_notifikasinya() {
        assert!(listen());
        assert!(listen(), "aman dipanggil lagi");
        let (tx, rx) = std::sync::mpsc::channel();
        for id in ["uji-a", "uji-b"] {
            let tx = tx.clone();
            remember(&mut CLICKS.lock().unwrap(), id.into(), Box::new(move || tx.send(id).unwrap()));
        }
        let class = AnyClass::get(c"NotificationCenterDelegate").unwrap();
        // Di luar bundel aplikasi tidak ada Notification Center.
        let center: Option<&NSUserNotificationCenter> = None;
        let click = |id: &str| {
            let n = NSUserNotification::new();
            n.setIdentifier(Some(&NSString::from_str(id)));
            // Aman: tanda tangan metode ini sama dengan yang dipanggil macOS.
            unsafe {
                let to: *mut AnyObject = objc2::msg_send![class, sharedDelegate];
                let _: () = objc2::msg_send![to, userNotificationCenter: center, didActivateNotification: &*n];
            }
        };
        let wait = std::time::Duration::from_secs(5);
        click("bukan milik kita");
        click("uji-b");
        assert_eq!(rx.recv_timeout(wait), Ok("uji-b"));
        click("uji-b");
        click("uji-a");
        assert_eq!(rx.recv_timeout(wait), Ok("uji-a"), "klik kedua pada notifikasi yang sama tidak dihitung");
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
