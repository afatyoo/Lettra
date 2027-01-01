use crate::account::{self, Account, Active};
use crate::jmap::Error;
use crate::ops::{self, Outgoing};
use crate::calendar::{Calendar, Event, EventInput, Occurrence};
use crate::contacts::{Contact, ContactInput};
use crate::store::{Attachment, Email, Mailbox};
use crate::bulk;
use crate::identity::Identity;
use crate::labels::{LabelDef, SavedSearch, Unsubscribe};
use crate::quota::QuotaInfo;
use crate::sieve::Rule;
use crate::search::SearchFilter;
use crate::sieve_remote::SieveState;
use crate::vacation::Vacation;
use crate::{accounts, auth, calendar, contact_tools, invitation, reminders, contacts, discovery, folders, identity, jmap, labels, recurrence, sanitize, search, sync};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

#[derive(Default)]
pub struct AppState {
    /// Semua akun yang masuk; sync dan push tiap akun berjalan di latar belakang.
    accounts: Mutex<Vec<Arc<Active>>>,
    /// Email akun yang sedang tampil di UI.
    current: Mutex<Option<String>>,
    tasks: Mutex<HashMap<String, Vec<tauri::async_runtime::JoinHandle<()>>>>,
    /// Tautan mailto yang datang sebelum UI siap.
    pending_mailto: Mutex<Vec<crate::mailto::MailtoDraft>>,
}

impl AppState {
    pub fn push_mailto(&self, draft: crate::mailto::MailtoDraft) {
        let mut list = self.pending_mailto.lock().unwrap_or_else(|p| p.into_inner());
        crate::mailto::push_pending(&mut list, draft);
    }
}

/// Bahasa antarmuka untuk teks yang dibuat sisi Rust (menu tray, tooltip, notifikasi).
#[tauri::command]
pub fn set_lang(app: tauri::AppHandle, lang: String) {
    crate::lang::set(&lang);
    crate::desktop::relabel_tray(&app);
}

#[tauri::command]
pub fn take_pending_mailto(state: State<'_, AppState>) -> Vec<crate::mailto::MailtoDraft> {
    let mut list = state.pending_mailto.lock().unwrap_or_else(|p| p.into_inner());
    std::mem::take(&mut *list)
}

/// Jumlah email belum dibaca di Kotak Masuk menurut cache.
pub fn inbox_unread(a: &Active) -> u64 {
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    crate::snooze::unread(&db).unwrap_or(0)
}

/// Apakah jendela harus disembunyikan saat ditutup (setelan akun aktif).
pub fn hide_on_close(state: &AppState) -> bool {
    let Ok(a) = active(state) else { return false };
    let nilai = a.db.lock().unwrap_or_else(|p| p.into_inner()).meta("hideOnClose").ok().flatten();
    crate::desktop::should_hide(nilai.as_deref())
}

/// Folder pertama email yang notifikasinya diklik. `None` bila akun atau emailnya sudah tidak ada.
pub fn mailbox_of(state: &AppState, account: &str, id: &str) -> Option<String> {
    let a = named(state, account).ok()?;
    let email = a_db(&a).email(id).ok().flatten()?;
    Some(email.mailbox_ids.first().cloned().unwrap_or_default())
}

fn a_db(a: &Active) -> std::sync::MutexGuard<'_, crate::store::Store> {
    a.db.lock().unwrap_or_else(|p| p.into_inner())
}

/// Perbarui tray setiap kali cache berubah: jumlah belum dibaca semua akun.
fn sync_tray(app: &AppHandle) {
    let state = app.state::<AppState>();
    let total: u64 = lock(&state.accounts).iter().map(|a| inbox_unread(a)).sum();
    crate::desktop::update_tray(app, total);
}

/// Apakah akun ini yang sedang tampil di UI.
fn is_current(app: &AppHandle, email: &str) -> bool {
    lock(&app.state::<AppState>().current).as_deref() == Some(email)
}

pub(crate) fn account_count(app: &AppHandle) -> usize {
    lock(&app.state::<AppState>().accounts).len()
}

#[derive(Serialize, Clone)]
pub struct AccountInfo {
    email: String,
    server: String,
    /// Akun lain yang gagal dibuka saat Lettra dimulai.
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
}

fn info(a: &Active) -> AccountInfo {
    AccountInfo { email: a.account.email.clone(), server: a.account.server.to_string().trim_end_matches('/').to_string(), problem: None }
}

#[derive(Serialize, Clone)]
pub struct AccountSummary {
    email: String,
    server: String,
    unread: u64,
    current: bool,
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
struct Status {
    offline: bool,
    need_login: bool,
    message: Option<String>,
}

#[derive(Serialize)]
pub struct Pending {
    id: i64,
    to: String,
    subject: String,
    error: Option<String>,
    /// "email", "kontak", atau "acara".
    kind: String,
    /// Waktu kirim (UTC) email terjadwal.
    #[serde(rename = "sendAt")]
    send_at: Option<String>,
}

#[derive(Serialize)]
pub struct Snapshot {
    folders: Vec<Mailbox>,
    emails: Vec<Email>,
    outbox: Vec<Pending>,
    addresses: Vec<String>,
    waiting: Vec<Email>,
    snoozed: Vec<crate::snooze::Snoozed>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    html: String,
    text: String,
    has_remote: bool,
    attachments: Vec<Attachment>,
    message_id: String,
    receipt_requested: bool,
    unsubscribe: Option<Unsubscribe>,
    link_pairs: Vec<sanitize::LinkPair>,
    invitations: Vec<invitation::InvitationInfo>,
    /// Keadaan enkripsi dan tanda tangan; kosong untuk email biasa.
    protection: Option<crate::crypt::open::Protection>,
    /// Subjek asli yang ikut dienkripsi.
    subject: Option<String>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_data_dir().map_err(|e| e.to_string())
}

/// Akun yang sedang dipilih. Semua perintah lama bekerja pada akun ini.
fn active(state: &AppState) -> Result<Arc<Active>, String> {
    let current = lock(&state.current).clone().ok_or_else(|| "Belum masuk".to_string())?;
    lock(&state.accounts).iter().find(|a| a.account.email == current).cloned().ok_or_else(|| "Belum masuk".into())
}

/// Akun pemilik email. Kotak masuk gabungan bisa menampilkan email akun yang tidak sedang dipilih.
pub(crate) fn owner(state: &AppState, account: Option<String>) -> Result<Arc<Active>, String> {
    match account {
        Some(email) => named(state, &email),
        None => active(state),
    }
}

fn status(app: &AppHandle, error: Option<&Error>) {
    let s = match error {
        None => Status::default(),
        Some(e) => Status { offline: matches!(e, Error::Offline(_)), need_login: *e == Error::Unauthorized, message: Some(e.to_string()) },
    };
    let _ = app.emit("status", s);
}

/// Email baru sudah tersimpan: beri tahu dan tampilkan sekarang, tanpa menunggu kontak, kalender, dan lainnya.
fn mail_ready(app: &AppHandle, a: &Active, fresh: &[Email]) {
    if fresh.is_empty() {
        return;
    }
    notify(app, a, fresh);
    sync_tray(app);
    let _ = app.emit(if is_current(app, &a.account.email) { "changed" } else { "accounts-changed" }, ());
}

/// Satu putaran refresh lagi setelah yang ini.
fn again(app: &AppHandle, a: &Active) {
    let state = app.state::<AppState>();
    let found = lock(&state.accounts).iter().find(|x| x.account.email == a.account.email).cloned();
    if let Some(next) = found {
        kick(app, next);
    }
}

/// Jalankan aturan lokal pada email yang baru datang. Aksinya dikirim ke server di putaran berikutnya.
fn ruled(app: &AppHandle, a: &Active, fresh: Vec<Email>) -> Vec<Email> {
    let (fresh, changed) = crate::rules::apply(a, fresh);
    if changed {
        again(app, a);
    }
    // Setelah aturan: balasan yang dipindah aturan tidak membawa kembali percakapan yang ditunda.
    if let Err(e) = crate::snooze::settle(&a_db(a), &fresh) {
        eprintln!("tunda email: {e}");
    }
    fresh
}

/// Kirim antrean, lalu tarik perubahan dari server.
pub(crate) async fn refresh(app: &AppHandle, a: &Active) {
    let _busy = a.busy.lock().await;
    if a.mail().is_some() {
        return refresh_mail(app, a).await;
    }
    let result = async {
        let s = a.session().await?;
        let problems = ops::flush(&s, &a.db).await?;
        let fresh = sync::run(&s, &a.db).await?;
        // Gagal diambil sekarang dicoba lagi di putaran berikutnya.
        let _ = crate::snooze::refetch(&s, &a.db).await;
        mail_ready(app, a, &ruled(app, a, fresh));
        // Kegagalan buku alamat tidak boleh menutupi hasil email.
        let contact_problem = contacts::sync(&s, &a.db).await.err().map(|e| e.to_string());
        let calendar_problem = calendar::sync(&s, &a.db).await.err().map(|e| e.to_string());
        let identity_problem = identity::sync(&s, &a.db).await.err().map(|e| e.to_string());
        let identity_problem = match (identity_problem, crate::pim_sync::refresh(a).await) {
            (Some(a), Some(b)) => Some(format!("{a}; {b}")),
            (a, b) => a.or(b),
        };
        Ok::<_, Error>((problems, contact_problem, calendar_problem, identity_problem))
    }
    .await;
    let tampil = is_current(app, &a.account.email);
    match result {
        Ok((problems, contact_problem, calendar_problem, identity_problem)) => {
            let shown = ops::summary(&problems)
                .or(contact_problem)
                .or(calendar_problem)
                .or(identity_problem)
                .map(Error::Rejected);
            if tampil {
                status(app, shown.as_ref());
            }
        }
        Err(e) => {
            if tampil {
                status(app, Some(&e));
            }
        }
    }
    sync_tray(app);
    // Perubahan akun lain hanya mengubah jumlah belum dibaca di pemilih akun.
    let _ = app.emit(if tampil { "changed" } else { "accounts-changed" }, ());
}

/// Refresh akun IMAP/POP3: kirim antrean aksi, lalu sinkron.
/// Dipanggil dari `refresh`, yang sudah memegang kunci `busy`.
async fn refresh_mail(app: &AppHandle, a: &Active) {
    let result = async {
        let conf = a.mail().cloned().ok_or_else(|| Error::Rejected("Bukan akun IMAP".into()))?;
        let password = a.password()?;
        if a.is_ews() {
            let (mut problems, fresh, more) = crate::ews::refresh(&a.db, &conf, &password).await?;
            problems.extend(crate::pim_sync::refresh(a).await);
            if more {
                again(app, a);
            }
            return Ok((problems, ruled(app, a, fresh)));
        }
        if a.is_pop3() {
            let (fresh, more) = crate::pop3::refresh(&a.db, &conf, &password).await?;
            if more {
                // Masih ada email yang belum diunduh: lanjut di latar setelah putaran ini.
                again(app, a);
            }
            return Ok((Vec::new(), ruled(app, a, fresh)));
        }
        let mut s = a.imap().await?;
        let mut problems = crate::imap::flush(&mut s, &a.db).await?;
        let fresh = crate::imap::sync(&mut s, &a.db).await?;
        mail_ready(app, a, &ruled(app, a, fresh));
        // Kembalikan koneksinya dulu: langkah berikut meminjam dari kumpulan yang sama.
        drop(s);
        problems.extend(crate::pim_sync::refresh(a).await);
        problems.extend(crate::dav::refresh(a).await);
        crate::rules::probe(a).await;
        // Sudah diberitahukan di atas.
        Ok::<_, Error>((problems, Vec::new()))
    }
    .await;
    let tampil = is_current(app, &a.account.email);
    match result {
        Ok((problems, fresh)) => {
            notify(app, a, &fresh);
            if tampil {
                status(app, ops::summary(&problems).map(Error::Rejected).as_ref());
            }
        }
        Err(e) => {
            if tampil {
                status(app, Some(&e));
            }
        }
    }
    sync_tray(app);
    let _ = app.emit(if tampil { "changed" } else { "accounts-changed" }, ());
}

fn notify(app: &AppHandle, a: &Active, fresh: &[Email]) {
    if !setting_on(a, "notifications", true) {
        return;
    }
    let inbox_only = setting_on(a, "notifyInboxOnly", true);
    let (inbox, sparse) = {
        let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        let inbox = db.mailbox_by_role("inbox").ok().flatten().map(|m| m.id).unwrap_or_default();
        let mut sparse: Vec<String> = Vec::new();
        for role in ["trash", "junk", "sent", "drafts"] {
            if let Ok(Some(m)) = db.mailbox_by_role(role) {
                sparse.push(m.id);
            }
        }
        sparse.extend(crate::pim_folder::hidden(&db));
        (inbox, sparse)
    };
    let fresh_json: Vec<Value> = fresh
        .iter()
        .map(|m| json!({ "id": m.id, "unread": m.unread, "mailboxIds": m.mailbox_ids }))
        .collect();
    let refs: Vec<&str> = sparse.iter().map(String::as_str).collect();
    let layak = crate::desktop::notify_filter(&fresh_json, inbox_only, &inbox, &refs);
    let Some(first_id) = layak.first() else { return };
    let (title, body) = match layak.len() {
        1 => {
            let mail = fresh.iter().find(|m| &m.id == first_id);
            (mail.map(|m| m.from_name.clone()).unwrap_or_else(|| "Lettra".into()), mail.map(|m| m.subject.clone()).unwrap_or_default())
        }
        n => ("Lettra".to_string(), new_mail_text(n)),
    };
    announce(app, a, &title, &body, first_id);
}

fn new_mail_text(n: usize) -> String {
    if crate::lang::is_english() { format!("{n} new emails") } else { format!("{n} email baru") }
}

/// Notifikasi email. `id` dibuka saat notifikasinya diklik.
fn announce(app: &AppHandle, a: &Active, title: &str, body: &str, id: &str) {
    let title = if account_count(app) > 1 { format!("{} · {title}", a.account.email) } else { title.to_string() };
    crate::desktop::notify(app, &title, body, Some((&a.account.email, id)));
}

/// Kirim email yang menunggu dan sinkron di latar.
fn kick(app: &AppHandle, a: Arc<Active>) {
    a.outbox_wake.notify_one();
    let app = app.clone();
    tauri::async_runtime::spawn(async move { refresh(&app, &a).await });
}

/// Setelah aksi pengguna. Pemindahan yang ditahan baru dikirim saat tombol Urungkan sudah hilang.
fn kick_action(app: &AppHandle, a: Arc<Active>, held: bool) {
    if !held {
        return kick(app, a);
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(ops::MOVE_HOLD + Duration::from_millis(200)).await;
        again(&app, &a);
    });
}

/// Id email berubah setelah dipindah, jadi pemindahan yang sudah terkirim tidak bisa diurungkan.
fn holds_moves(a: &Active, kind: &str) -> bool {
    kind == "move" && (a.is_imap() || a.is_ews())
}

/// Kirim dulu pemindahan yang belum sampai ke server, sebelum isi foldernya diubah langsung di server.
/// Yang gagal atau ditolak menghentikan perintahnya, supaya email yang sudah dikeluarkan tidak ikut terhapus.
/// `folder`: folder yang isinya akan diubah lewat id dari cache.
async fn send_moves(a: &Active, folder: Option<&str>) -> Result<(), String> {
    if a.is_pop3() || !ops::moving(&a_db(a))? {
        return Ok(());
    }
    let _busy = a.busy.lock().await;
    ops::release_moves(&a_db(a))?;
    let problems = if a.is_ews() {
        let ews = a.ews()?;
        let problems = crate::ews::flush(&ews, &a.db).await?;
        if let Some(f) = folder {
            // Email yang baru sampai di folder ini punya id baru.
            crate::ews::sync_folder(&ews, &a.db, f).await?;
        }
        problems
    } else if a.is_imap() {
        let mut s = a.imap().await?;
        crate::imap::flush(&mut s, &a.db).await?
    } else {
        ops::flush(&a.session().await?, &a.db).await?
    };
    if let Some(m) = ops::summary(&problems) {
        return Err(m);
    }
    if ops::moving(&a_db(a))? {
        return Err("Masih ada email yang sedang dipindah. Coba lagi sebentar lagi.".into());
    }
    Ok(())
}

/// Server diminta mengirim ping tiap 30 detik. Diam lebih lama dari ini berarti koneksinya putus
/// tanpa kabar (misalnya setelah komputer tidur), jadi sambung lagi.
const PUSH_SILENCE: Duration = Duration::from_secs(100);
/// Selama push tidak jalan, email baru dicari sendiri dengan jeda paling lama ini (detik).
/// Ditambah tunggu jawaban push 45 detik, jadi sekitar semenit sekali.
const PUSH_RETRY_MAX: u64 = 15;

/// Push dari server. Cek berkala ada di `timer_loop`.
async fn push_loop(app: AppHandle, a: Arc<Active>) {
    if a.is_ews() {
        // Exchange: tarik tiap menit; folder yang jumlahnya tidak berubah dilewati.
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            refresh(&app, &a).await;
        }
    }
    if a.mail().is_some() {
        return crate::imap::idle_loop(app, a).await;
    }
    let mut wait = 5;
    loop {
        let stream = async { a.session().await?.events().await }.await;
        if let Ok(mut stream) = stream {
            wait = 5;
            while let Ok(Ok(Some(chunk))) = tokio::time::timeout(PUSH_SILENCE, stream.chunk()).await {
                if String::from_utf8_lossy(&chunk).contains("event: state") {
                    refresh(&app, &a).await;
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(wait)).await;
        wait = (wait * 2).min(PUSH_RETRY_MAX);
        refresh(&app, &a).await;
    }
}

async fn timer_loop(app: AppHandle, a: Arc<Active>) {
    loop {
        refresh(&app, &a).await;
        // 0 = hanya manual; tetap bangun tiap menit supaya setelan baru terbaca.
        let menit = sync_minutes(&a);
        let detik = if menit == 0 { 60 } else { menit * 60 };
        tokio::time::sleep(Duration::from_secs(detik)).await;
    }
}

/// Kirim email saat waktunya tiba, juga yang waktunya lewat selama aplikasi tertutup.
async fn outbox_loop(app: AppHandle, a: Arc<Active>) {
    let mut watch = crate::outbox::Watch::default();
    let mut secured: HashMap<i64, std::time::Instant> = HashMap::new();
    loop {
        let list = a.db.lock().unwrap_or_else(|p| p.into_inner()).pending_sends().unwrap_or_default();
        let (go, wait) = watch.check(&list, chrono::Utc::now());
        if go {
            // Task terpisah: akun yang dimuat ulang tidak memutus email yang sedang dikirim.
            let (app, a) = (app.clone(), a.clone());
            let _ = tauri::async_runtime::spawn(async move { send_waiting(&app, &a).await }).await;
        }
        let missing = a.db.lock().unwrap_or_else(|p| p.into_inner()).unsecured_sends().unwrap_or_default();
        for id in missing {
            // Yang gagal (misalnya tanpa koneksi) dicoba lagi tiap lima menit.
            if secured.get(&id).is_none_or(|t| t.elapsed() >= Duration::from_secs(300)) {
                secured.insert(id, std::time::Instant::now());
                let a = a.clone();
                tauri::async_runtime::spawn(async move { crate::outbox::secure(&a, id).await });
            }
        }
        let _ = tokio::time::timeout(wait, a.outbox_wake.notified()).await;
    }
}

/// Kirim atas permintaan pengguna, walau baru saja dicoba dan gagal.
fn send_soon(app: &AppHandle, a: &Arc<Active>) {
    let (app, a) = (app.clone(), a.clone());
    tauri::async_runtime::spawn(async move { send_waiting(&app, &a).await });
}

/// Kirim yang sudah waktunya, beri tahu hasilnya, lalu sinkron di latar supaya salinannya muncul di Terkirim.
async fn send_waiting(app: &AppHandle, a: &Arc<Active>) {
    let (done, stopped) = crate::outbox::send_due(a).await;
    if done.is_empty() && stopped.is_none() {
        return;
    }
    if let Some((title, body)) = crate::outbox::notice(&done).filter(|_| setting_on(a, "notifications", true)) {
        let title = if account_count(app) > 1 { format!("{} · {title}", a.account.email) } else { title };
        crate::desktop::notify(app, &title, &body, None);
    }
    let _ = app.emit(if is_current(app, &a.account.email) { "changed" } else { "accounts-changed" }, ());
    let problem = done.into_iter().find_map(|o| o.error).map(Error::Rejected).or(stopped);
    let (app, a) = (app.clone(), a.clone());
    tauri::async_runtime::spawn(async move {
        refresh(&app, &a).await;
        if !is_current(&app, &a.account.email) {
            return;
        }
        if let Some(e) = problem {
            status(&app, Some(&e));
        } else if let Some(note) = crate::outbox::take_note(&a.db) {
            let _ = app.emit("status", Status { message: Some(note), ..Status::default() });
        }
    });
}

/// Hentikan sync dan push satu akun, lalu lepas dari daftar di memori.
fn stop_account(state: &AppState, email: &str) {
    if let Some(list) = lock(&state.tasks).remove(email) {
        for t in list {
            t.abort();
        }
    }
    lock(&state.accounts).retain(|a| a.account.email != email);
}

/// Jalankan sync dan push untuk satu akun (menggantikan yang lama bila emailnya sama).
fn start_account(app: &AppHandle, state: &AppState, a: Arc<Active>) {
    let email = a.account.email.clone();
    stop_account(state, &email);
    lock(&state.accounts).push(a.clone());
    let _ = crate::pim_sync::clear_errors(&a);
    // Tombol Urungkan dari sesi sebelumnya sudah tidak ada.
    let _ = ops::release_moves(&a_db(&a));
    let tasks = vec![
        tauri::async_runtime::spawn(timer_loop(app.clone(), a.clone())),
        tauri::async_runtime::spawn(reminder_loop(app.clone(), a.clone())),
        tauri::async_runtime::spawn(outbox_loop(app.clone(), a.clone())),
        tauri::async_runtime::spawn(push_loop(app.clone(), a)),
    ];
    lock(&state.tasks).insert(email, tasks);
}

fn set_current(app: &AppHandle, state: &AppState, email: Option<String>) -> Result<(), String> {
    *lock(&state.current) = email.clone();
    let dir = data_dir(app)?;
    let mut f = accounts::load(&dir)?;
    f.current = email;
    accounts::save(&dir, &f)
}

#[tauri::command]
pub fn accounts_list(state: State<'_, AppState>) -> Vec<AccountSummary> {
    let current = lock(&state.current).clone();
    lock(&state.accounts)
        .iter()
        .map(|a| {
            let i = info(a);
            AccountSummary { current: current.as_deref() == Some(i.email.as_str()), unread: inbox_unread(a), email: i.email, server: i.server }
        })
        .collect()
}

#[tauri::command]
pub fn account_switch(app: AppHandle, state: State<'_, AppState>, email: String) -> Result<AccountInfo, String> {
    let a = lock(&state.accounts).iter().find(|a| a.account.email == email).cloned().ok_or("Akun tidak ditemukan")?;
    set_current(&app, &state, Some(email))?;
    status(&app, None);
    let _ = app.emit("changed", ());
    kick(&app, a.clone());
    Ok(info(&a))
}

#[tauri::command]
pub async fn account_add(app: AppHandle, state: State<'_, AppState>, email: String, server: Option<String>) -> Result<AccountInfo, String> {
    let email = email.trim().to_ascii_lowercase();
    if lock(&state.accounts).iter().any(|a| a.account.email == email) {
        return Err("Akun ini sudah masuk.".into());
    }
    let url = discovery::discover(&email, server.as_deref()).await?;
    let tokens = auth::flow::login(&url, &email, |link| app.opener().open_url(link, None::<&str>).map_err(|e| e.to_string())).await?;
    let dir = data_dir(&app)?;
    let account = Account { email: email.clone(), server: url, mail: None };
    let a = account::sign_in(&dir, account.clone(), tokens)?;
    accounts::save(&dir, &accounts::add_account(accounts::load(&dir)?, account))?;
    inherit_settings(&state, &a)?;
    start_account(&app, &state, a.clone());
    *lock(&state.current) = Some(email);
    status(&app, None);
    Ok(info(&a))
}

/// Keluarkan satu akun. Mengembalikan akun yang terpilih sesudahnya, bila masih ada.
#[tauri::command]
pub async fn account_remove(app: AppHandle, state: State<'_, AppState>, email: String) -> Result<Option<AccountInfo>, String> {
    let leaving = lock(&state.accounts).iter().find(|a| a.account.email == email).cloned();
    if let Some(a) = leaving {
        // Pemindahan yang masih ditahan hilang bersama datanya kalau tidak dikirim sekarang.
        let _ = tokio::time::timeout(Duration::from_secs(10), send_moves(&a, None)).await;
    }
    stop_account(&state, &email);
    let dir = data_dir(&app)?;
    let hasil = account::sign_out(&dir, &email);
    let f = accounts::remove_account(accounts::load(&dir)?, &email);
    accounts::save(&dir, &f)?;
    let berikut = f.current.clone().filter(|c| lock(&state.accounts).iter().any(|a| &a.account.email == c));
    *lock(&state.current) = berikut.clone();
    sync_tray(&app);
    hasil?;
    let a = berikut.and_then(|c| lock(&state.accounts).iter().find(|a| a.account.email == c).cloned());
    if let Some(a) = &a {
        status(&app, None);
        let _ = app.emit("changed", ());
        kick(&app, a.clone());
    }
    Ok(a.map(|a| info(&a)))
}

/// Tambah akun IMAP/POP3 + SMTP setelah kedua server berhasil dites. Password ke keychain.
#[tauri::command]
pub async fn mail_add(app: AppHandle, state: State<'_, AppState>, email: String, conf: crate::mailconf::MailConf, password: String) -> Result<AccountInfo, String> {
    let email = email.trim().to_ascii_lowercase();
    discovery::email_domain(&email)?;
    if lock(&state.accounts).iter().any(|a| a.account.email == email) {
        return Err("Akun ini sudah masuk.".into());
    }
    if password.is_empty() {
        return Err("Password harus diisi".into());
    }
    let r = crate::mailconf::test(&conf, &password).await?;
    if let Some(e) = r.incoming.or(r.smtp) {
        return Err(e);
    }
    let scheme = match conf.protocol {
        crate::mailconf::Protocol::Imap => "imap",
        crate::mailconf::Protocol::Pop3 => "pop",
        crate::mailconf::Protocol::Ews => "ews",
    };
    let server = url::Url::parse(&format!("{scheme}://{}:{}", conf.incoming.host.trim(), conf.incoming.port)).map_err(|_| "Alamat server tidak valid".to_string())?;
    let dir = data_dir(&app)?;
    let account = Account { email: email.clone(), server, mail: Some(conf) };
    let a = account::sign_in_password(&dir, account.clone(), &password)?;
    accounts::save(&dir, &accounts::add_account(accounts::load(&dir)?, account))?;
    inherit_settings(&state, &a)?;
    start_account(&app, &state, a.clone());
    *lock(&state.current) = Some(email);
    status(&app, None);
    Ok(info(&a))
}

/// Ganti password akun IMAP/POP3 yang ditolak server. Dites dulu sebelum disimpan.
#[tauri::command]
pub async fn mail_password(app: AppHandle, state: State<'_, AppState>, password: String) -> Result<(), String> {
    let a = active(&state)?;
    let conf = a.mail().cloned().ok_or("Bukan akun IMAP")?;
    if password.is_empty() {
        return Err("Password harus diisi".into());
    }
    let r = crate::mailconf::test(&conf, &password).await?;
    if let Some(e) = r.incoming.or(r.smtp) {
        return Err(e);
    }
    crate::auth::token_store::save(&a.account.email, &password)?;
    status(&app, None);
    kick(&app, a);
    Ok(())
}

/// Ambil sertifikat server (tanpa login) untuk ditunjukkan sebelum dipercaya pengguna.
#[tauri::command]
pub async fn mail_cert(server: crate::mailconf::ServerConf, kind: String) -> Result<crate::mailconf::CertInfo, String> {
    if !["imap", "pop3", "smtp"].contains(&kind.as_str()) {
        return Err("Jenis server tidak dikenal".into());
    }
    crate::mailconf::fetch_cert(&server, &kind).await
}

/// Cari alamat EWS akun Exchange lewat Autodiscover (butuh password), lalu tebakan umum.
#[tauri::command]
pub async fn mail_ews_discover(email: String, password: String) -> Result<crate::ews::EwsFound, String> {
    if password.is_empty() {
        return Err("Password harus diisi".into());
    }
    crate::ews::discover(&email, &password).await
}

/// Cari pengaturan IMAP/POP3 + SMTP untuk alamat email (autoconfig, ISPDB, SRV, tebakan).
#[tauri::command]
pub async fn mail_discover(email: String) -> Result<crate::mailconf::Discovered, String> {
    crate::mailconf::discover(&email).await
}

/// Tes login ke server penerimaan dan pengiriman. Password tidak disimpan di sini.
#[tauri::command]
pub async fn mail_test(conf: crate::mailconf::MailConf, password: String) -> Result<crate::mailconf::TestResult, String> {
    if password.is_empty() {
        return Err("Password harus diisi".into());
    }
    crate::mailconf::test(&conf, &password).await
}

#[tauri::command]
pub async fn login(app: AppHandle, state: State<'_, AppState>, email: String, server: Option<String>) -> Result<AccountInfo, String> {
    account_add(app, state, email, server).await
}

/// Buka semua akun tersimpan (tanpa server) dan kembalikan yang terpilih.
#[tauri::command]
pub async fn restore(app: AppHandle, state: State<'_, AppState>) -> Result<Option<AccountInfo>, String> {
    if let Ok(a) = active(&state) {
        return Ok(Some(info(&a)));
    }
    let dir = data_dir(&app)?;
    let f = accounts::load(&dir)?;
    let (opened, problem) = open_all(f.accounts.clone(), |account| account::open_saved(&dir, account))?;
    for a in opened {
        start_account(&app, &state, a);
    }
    let terbuka: Vec<String> = lock(&state.accounts).iter().map(|a| a.account.email.clone()).collect();
    let pilih = f.current.filter(|c| terbuka.contains(c)).or_else(|| terbuka.first().cloned());
    *lock(&state.current) = pilih;
    Ok(active(&state).ok().map(|a| AccountInfo { problem, ..info(&a) }))
}

/// Satu akun yang gagal dibuka (keychain atau databasenya) tidak menutup akun lain; galatnya ikut dikembalikan.
fn open_all<T>(list: Vec<Account>, open: impl Fn(Account) -> Result<Option<T>, String>) -> Result<(Vec<T>, Option<String>), String> {
    let (mut opened, mut problem) = (Vec::new(), None);
    for account in list {
        let email = account.email.clone();
        match open(account) {
            Ok(a) => opened.extend(a),
            Err(e) => {
                problem.get_or_insert((email, e));
            }
        }
    }
    match problem {
        Some((_, e)) if opened.is_empty() => Err(e),
        p => Ok((opened, p.map(|(email, e)| format!("Akun {email} tidak bisa dibuka: {e}")))),
    }
}

/// Keluarkan akun yang sedang dipilih saja.
#[tauri::command]
pub async fn logout(app: AppHandle, state: State<'_, AppState>) -> Result<Option<AccountInfo>, String> {
    let a = active(&state)?;
    account_remove(app, state, a.account.email.clone()).await
}

#[tauri::command]
pub fn snapshot(state: State<'_, AppState>, mailbox: Option<String>, starred: bool, label: Option<String>, limit: Option<u32>) -> Result<Snapshot, String> {
    let a = active(&state)?;
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    let folders = crate::snooze::mailboxes(&db)?;
    let inbox = folders.iter().find(|f| f.role.as_deref() == Some("inbox")).map(|f| f.id.clone());
    let mailbox = mailbox.or_else(|| inbox.clone());
    // Batas tampilan bisa dinaikkan lewat "Muat email lama"; dijaga supaya tidak kebesaran.
    let limit = limit.unwrap_or(500).clamp(50, 20_000) as usize;
    let emails = match (starred, mailbox) {
        (true, _) => db.flagged(limit)?,
        _ if label.is_some() => db.emails_with_keyword(label.as_deref().unwrap_or_default(), limit)?,
        (false, Some(id)) if inbox.as_ref() == Some(&id) => crate::snooze::inbox_list(&db, &id, limit)?,
        (false, Some(id)) => db.emails_in(&id, limit)?,
        (false, None) => Vec::new(),
    };
    let outbox = db
        .ops()?
        .into_iter()
        .filter_map(outbox_row)
        .collect();
    let mut addresses: Vec<String> = db.contact_emails()?;
    let mut seen: std::collections::HashSet<String> = addresses.iter().map(|a| a.to_lowercase()).collect();
    for addr in db.addresses()? {
        if seen.insert(addr.to_lowercase()) {
            addresses.push(addr);
        }
    }
    Ok(Snapshot { folders, emails, outbox, addresses, waiting: crate::snooze::waiting(&db)?, snoozed: crate::snooze::visible(&db)? })
}

/// Baris Kotak Keluar: email, serta kontak dan acara yang menunggu dikirim.
fn outbox_row(o: crate::store::Op) -> Option<Pending> {
    let text = |k: &str| o.payload[k].as_str().unwrap_or_default().to_string();
    let (kind, to, subject) = match o.kind.as_str() {
        "send" => ("email", text("to"), text("subject")),
        "contact_save" => ("kontak", String::new(), text("name")),
        "contact_delete" => ("kontak", String::new(), "Hapus kontak".to_string()),
        "event_save" | "event_answer" => ("acara", String::new(), text("title")),
        "event_delete" => ("acara", String::new(), "Hapus acara".to_string()),
        _ => return None,
    };
    let send_at = o.payload["sendAt"].as_str().map(str::to_string);
    Some(Pending { id: o.id, to, subject, error: o.error.clone(), kind: kind.into(), send_at })
}

/// Kotak masuk satu akun di dalam kotak masuk gabungan.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnifiedPart {
    account: String,
    folders: Vec<Mailbox>,
    labels: Vec<LabelDef>,
    emails: Vec<Email>,
    outbox: Vec<Pending>,
    waiting: Vec<Email>,
    snoozed: Vec<crate::snooze::Snoozed>,
}

fn unified_part(a: &Active, limit: usize) -> Result<UnifiedPart, String> {
    let labels = labels_of(a);
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    let folders = crate::snooze::mailboxes(&db)?;
    let emails = match folders.iter().find(|f| f.role.as_deref() == Some("inbox")) {
        Some(f) => crate::snooze::inbox_list(&db, &f.id, limit)?,
        None => Vec::new(),
    };
    let outbox = db.ops()?.into_iter().filter_map(outbox_row).collect();
    Ok(UnifiedPart { account: a.account.email.clone(), folders, labels, emails, outbox, waiting: crate::snooze::waiting(&db)?, snoozed: crate::snooze::visible(&db)? })
}

#[tauri::command]
pub fn unified_inbox(state: State<'_, AppState>, limit: Option<u32>) -> Result<Vec<UnifiedPart>, String> {
    let all: Vec<Arc<Active>> = lock(&state.accounts).iter().cloned().collect();
    let limit = limit.unwrap_or(500).clamp(50, 20_000) as usize;
    all.iter().map(|a| unified_part(a, limit)).collect()
}

#[tauri::command]
pub async fn sync_now(app: AppHandle, state: State<'_, AppState>, account: Option<String>) -> Result<(), String> {
    let a = owner(&state, account)?;
    // Tugas dan catatan yang tadinya ditolak server dicoba lagi.
    crate::pim_sync::clear_errors(&a)?;
    send_soon(&app, &a);
    refresh(&app, &a).await;
    Ok(())
}

/// Isi email dari cache, atau diunduh lalu disimpan. Email terenkripsi masih tertutup di sini.
async fn stored_body(a: &Active, id: &str) -> Result<crate::store::Body, String> {
    if let Some(b) = a_db(a).body(id)? {
        return Ok(b);
    }
    if a.is_pop3() {
        return Ok(crate::pop3::body(&a.db, id)?);
    }
    if a.is_ews() {
        return Ok(crate::ews::body(&a.ews()?, &a.db, id).await?);
    }
    if a.mail().is_some() {
        return Ok(crate::imap::body(a, id).await?);
    }
    let s = a.session().await?;
    Ok(sync::body(Some(&s), &a.db, id).await?)
}

/// Email mentah yang terlindungi, dari salinan di komputer ini.
fn sealed_raw(a: &Active, id: &str) -> Result<Option<Vec<u8>>, String> {
    if a.is_pop3() {
        return Ok(crate::pop3::raw(&a.db, id).ok());
    }
    a_db(a).sealed(id)
}

/// Email mentah yang terlindungi, diunduh sekali. Yang disimpan tetap bentuk tertutupnya.
pub(crate) async fn sealed_source(a: &Active, id: &str) -> Result<Vec<u8>, String> {
    if let Some(raw) = sealed_raw(a, id)? {
        return Ok(raw);
    }
    let raw = raw_email(a, id).await?;
    a_db(a).set_sealed(id, &raw)?;
    Ok(raw)
}

pub(crate) fn sender_of(a: &Active, id: &str) -> Result<String, String> {
    Ok(a_db(a).email(id)?.map(|m| m.from_email).unwrap_or_default())
}

/// Awalan `blob_id` lampiran dari dalam isi yang terlindungi: `sealed:<id email>:<nomor>`.
const SEALED: &str = "sealed:";

/// Isi email seperti yang tampil: kalau terenkripsi, dibuka di memori dan tidak pernah disimpan.
pub(crate) async fn view(a: &Active, id: &str) -> Result<(crate::store::Body, Option<crate::crypt::open::Opened>), String> {
    let (mut body, sealed) = unsealed(a, id).await?;
    sanitize::reveal_attachments(&mut body);
    Ok((body, sealed))
}

async fn unsealed(a: &Active, id: &str) -> Result<(crate::store::Body, Option<crate::crypt::open::Opened>), String> {
    let mut body = stored_body(a, id).await?;
    if !crate::crypt::open::looks_protected(&body) {
        return Ok((body, None));
    }
    let raw = match sealed_source(a, id).await {
        Ok(raw) => raw,
        // Email yang hanya ditandatangani tetap terbaca dari cache saat offline, tanpa keterangan tanda tangan.
        Err(_) if !crate::crypt::open::looks_encrypted(&body) => return Ok((body, None)),
        Err(e) => return Err(e),
    };
    let from = sender_of(a, id)?;
    let Some(o) = crate::crypt::open::open(&raw, &from, crate::crypt::ring::global()?) else { return Ok((body, None)) };
    if o.protection.encrypted {
        // Email yang tersimpan sebelum Lettra mengenali enkripsi ikut diberi tanda di daftar.
        let mut db = a_db(a);
        if let Some(mut m) = db.email(id)?.filter(|m| !m.encrypted) {
            (m.encrypted, m.has_attachment, m.preview) = (true, false, String::new());
            db.upsert_emails(&[m])?;
        }
    }
    let inner = o.inner.as_deref().and_then(|i| crate::mime::body_from(i, &format!("{SEALED}{id}:")));
    match inner {
        Some(i) => {
            body.html = i.html;
            body.text = i.text;
            body.attachments = i.attachments;
            body.inline = i.inline;
        }
        // Tidak bisa dibuka: jangan tampilkan sandi mentahnya sebagai isi.
        None if o.protection.encrypted => {
            body.html = String::new();
            body.text = String::new();
            body.attachments = Vec::new();
        }
        None => {}
    }
    Ok((body, Some(o)))
}

/// Lampiran dari dalam isi yang terlindungi. Emailnya sudah pernah dibuka, jadi tidak butuh koneksi.
fn sealed_attachment(a: &Active, blob_id: &str) -> Result<Vec<u8>, String> {
    let (id, n) = blob_id.strip_prefix(SEALED).and_then(|r| r.rsplit_once(':')).ok_or("Lampiran tidak ditemukan")?;
    let index: usize = n.parse().map_err(|_| "Lampiran tidak ditemukan")?;
    let raw = sealed_raw(a, id)?.ok_or("Lampiran tidak ditemukan")?;
    let o = crate::crypt::open::open(&raw, &sender_of(a, id)?, crate::crypt::ring::global()?).ok_or("Lampiran tidak ditemukan")?;
    o.inner.as_deref().and_then(|i| crate::mime::attachment(i, index)).map(|x| x.2).ok_or_else(|| "Lampiran tidak ditemukan".into())
}

/// Lampiran yang hanya bisa dibaca di komputer ini diisi langsung, karena server tidak mengenalnya.
fn fill_local(a: &Active, list: &mut [ops::Upload]) -> Result<(), String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    for f in list.iter_mut().filter(|f| f.data.is_empty()) {
        let Some(blob) = f.blob_id.clone() else { continue };
        let data = if blob.starts_with(SEALED) {
            sealed_attachment(a, &blob)?
        } else if blob.starts_with("pop:") {
            pop_attachment(a, &blob)?
        } else {
            continue;
        };
        f.data = STANDARD.encode(data);
        f.blob_id = None;
    }
    Ok(())
}

#[tauri::command]
pub async fn open_email(state: State<'_, AppState>, account: Option<String>, id: String, allow_remote: bool) -> Result<Opened, String> {
    let a = owner(&state, account)?;
    let outer = stored_body(&a, &id).await?.attachments;
    let (body, sealed) = view(&a, &id).await?;
    let answered = a.db.lock().unwrap_or_else(|p| p.into_inner()).email(&id)?.is_some_and(|m| crate::receipt::already_sent(&m.keywords));
    let remote_ok = sealed.as_ref().is_none_or(|o| o.remote_ok);
    let html = sanitize::clean(&body.html, allow_remote && remote_ok);
    let html = sanitize::resolve_cid(&html, &body.inline);
    let has_remote = remote_ok && sanitize::clean(&body.html, true) != sanitize::clean(&body.html, false);
    let link_pairs = sanitize::link_pairs(&html);
    let encrypted = sealed.as_ref().is_some_and(|o| o.protection.encrypted);
    let invitations = if a.is_ews() {
        // Exchange: undangan dibaca dari item rapatnya sendiri, bukan dari lampiran .ics.
        match crate::ews_pim::meeting(&a.ews()?, &id).await {
            Ok(Some(info)) => vec![info],
            _ => Vec::new(),
        }
    } else if encrypted {
        // Undangan dijawab lewat server, yang tidak bisa membaca isi terenkripsi.
        Vec::new()
    } else {
        read_invitations(&a, &outer).await
    };
    let (protection, subject) = sealed.map(|o| (Some(o.protection), o.subject)).unwrap_or_default();
    Ok(Opened {
        invitations,
        has_remote,
        html,
        text: body.text,
        attachments: body.attachments.into_iter().map(|f| Attachment { name: plain_name(&f.name), ..f }).collect(),
        message_id: body.message_id,
        receipt_requested: body.receipt_requested && !answered,
        unsubscribe: body.unsubscribe,
        link_pairs,
        protection,
        subject,
    })
}

/// Alamat "saya": akun dan semua identitas pengirim.
fn my_addresses(a: &Active) -> Vec<String> {
    let mut out = vec![a.account.email.clone()];
    for i in identity::cached(&a.db) {
        if !i.email.is_empty() && !out.iter().any(|m| m.eq_ignore_ascii_case(&i.email)) {
            out.push(i.email);
        }
    }
    out
}

/// Alamat pengirim untuk identitas yang dipilih.
pub(crate) fn sender_address(a: &Active, identity_id: Option<&str>) -> String {
    if a.mail().is_some() {
        return a.account.email.clone();
    }
    let list = identity::cached(&a.db);
    let wanted = identity_id.unwrap_or_default();
    list.iter().find(|i| !wanted.is_empty() && i.id == wanted).or_else(|| list.first()).map(|i| i.email.clone()).filter(|e| !e.is_empty()).unwrap_or_else(|| a.account.email.clone())
}

/// Kartu undangan untuk setiap lampiran `.ics`. Gagal per lampiran, tidak menggagalkan email.
async fn read_invitations(a: &Active, attachments: &[Attachment]) -> Vec<invitation::InvitationInfo> {
    let list: Vec<&Attachment> = attachments.iter().filter(|x| invitation::is_calendar(&x.mime, &x.name)).take(5).collect();
    if a.is_imap() {
        return crate::imap_invite::cards(a, &list).await;
    }
    // Akun POP3 tidak punya kalender di server.
    if list.is_empty() || a.mail().is_some() {
        return Vec::new();
    }
    let mine = my_addresses(a);
    let session = a.session().await;
    let mut out = Vec::new();
    for att in list {
        let item = match &session {
            Err(e) => invitation::InvitationInfo { blob_id: att.blob_id.clone(), title: att.name.clone(), error: Some(e.to_string()), ..Default::default() },
            Ok(s) if !s.supports(jmap::CALENDARS) => invitation::InvitationInfo { blob_id: att.blob_id.clone(), title: att.name.clone(), error: Some("Server tidak mendukung kalender".into()), ..Default::default() },
            Ok(s) => match invitation::parse_blob(s, &calendar_account(s), &att.blob_id).await {
                Ok(events) => {
                    let uid = events[0]["uid"].as_str().unwrap_or_default().to_string();
                    let cached = invitation::cached_by_uid(&a.db, &uid);
                    invitation::map_invitation(&att.blob_id, &events[0], &mine, cached.as_ref())
                }
                Err(e) => invitation::InvitationInfo { blob_id: att.blob_id.clone(), title: att.name.clone(), error: Some(e.to_string()), ..Default::default() },
            },
        };
        out.push(item);
    }
    out
}

#[tauri::command]
pub fn action(app: AppHandle, state: State<'_, AppState>, account: Option<String>, kind: String, id: String, value: Option<bool>, mailbox: Option<String>) -> Result<(), String> {
    if !["flag", "seen", "move", "destroy"].contains(&kind.as_str()) || (kind == "move" && mailbox.is_none()) {
        return Err("Aksi tidak valid".into());
    }
    let a = owner(&state, account)?;
    let held = holds_moves(&a, &kind);
    ops::queue_email(&mut a_db(&a), &kind, json!({ "id": id, "value": value, "mailbox": mailbox }), held)?;
    let _ = app.emit("changed", ());
    kick_action(&app, a, held);
    Ok(())
}

#[tauri::command]
pub fn send_email(app: AppHandle, state: State<'_, AppState>, account: Option<String>, mut message: Outgoing) -> Result<i64, String> {
    let a = owner(&state, account)?;
    let to = [&message.to, &message.cc, &message.bcc];
    let mut count = 0;
    for list in to {
        count += ops::parse_addresses(list)?.len();
    }
    if count == 0 {
        return Err("Isi dulu penerimanya".into());
    }
    fill_local(&a, &mut message.attachments)?;
    crate::crypt::seal::check_global(&message, &sender_address(&a, message.identity_id.as_deref()))?;
    let id = ops::queue_send(&a.db.lock().unwrap_or_else(|p| p.into_inner()), &a.account.email, message)?;
    let _ = app.emit("changed", ());
    kick(&app, a);
    Ok(id)
}

#[tauri::command]
pub fn outbox_action(app: AppHandle, state: State<'_, AppState>, account: Option<String>, id: i64, retry: bool) -> Result<(), String> {
    let a = owner(&state, account)?;
    {
        let mut db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        if retry {
            db.clear_op_error(id)?;
        } else {
            // Kontak atau acara yang dibuang: perubahan lokalnya dibatalkan lewat sync ulang penuh.
            if let Some(op) = db.ops()?.into_iter().find(|o| o.id == id) {
                if ops::PIM_KINDS.contains(&op.kind.as_str()) {
                    if a.is_imap() && op.kind.starts_with("event_") {
                        crate::dav_events::forget(&mut db, &op.payload)?;
                    } else if a.is_imap() {
                        crate::dav::forget(&mut db, &op.payload)?;
                    }
                    db.remove_meta(ops::state_key(&op.kind))?;
                }
            }
            db.delete_op(id)?;
        }
    }
    let _ = app.emit("changed", ());
    if retry {
        send_soon(&app, &a);
    }
    kick(&app, a);
    Ok(())
}

#[derive(Serialize)]
pub struct Unsent {
    total: u32,
    scheduled: u32,
}

/// Email yang ikut hilang kalau akun ini dikeluarkan.
#[tauri::command]
pub fn outbox_unsent(state: State<'_, AppState>, account: String) -> Result<Unsent, String> {
    let (total, scheduled) = a_db(&*named(&state, &account)?).unsent()?;
    Ok(Unsent { total, scheduled })
}

/// Kirim email terjadwal sekarang, tanpa menunggu waktunya.
#[tauri::command]
pub fn outbox_send_now(app: AppHandle, state: State<'_, AppState>, account: Option<String>, id: i64) -> Result<(), String> {
    let a = owner(&state, account)?;
    crate::outbox::send_now(&a.db.lock().unwrap_or_else(|p| p.into_inner()), id)?;
    let _ = app.emit("changed", ());
    send_soon(&app, &a);
    kick(&app, a);
    Ok(())
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftInput {
    #[serde(default)]
    pub id: Option<String>,
    pub to: String,
    #[serde(default)]
    pub cc: String,
    #[serde(default)]
    pub bcc: String,
    #[serde(default)]
    pub subject: String,
    pub html: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<ops::Upload>,
}

/// Simpan draft ke folder Draft di server. Mengembalikan id email di server.
#[tauri::command]
pub async fn save_draft(state: State<'_, AppState>, account: Option<String>, mut draft: DraftInput) -> Result<String, String> {
    let a = owner(&state, account)?;
    fill_local(&a, &mut draft.attachments)?;
    let drafts = {
        let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        db.mailbox_by_role("drafts")?.map(|m| m.id)
    };
    let drafts = drafts.ok_or("Folder Draft tidak ada")?;
    if a.is_pop3() {
        return Err("Draft di server tidak tersedia untuk akun POP3".into());
    }
    if a.mail().is_some() {
        let o = ops::Outgoing {
            to: draft.to.clone(),
            cc: draft.cc.clone(),
            bcc: draft.bcc.clone(),
            subject: draft.subject.clone(),
            html: sanitize::clean(&draft.html, true),
            text: draft.text.clone(),
            attachments: draft.attachments.clone(),
            message_id: format!("draft-{}@{}", auth::pkce::random_token(), a.account.email.split('@').nth(1).unwrap_or("lettra.local")),
            ..Default::default()
        };
        if a.is_ews() {
            return Ok(crate::ews::save_draft(&a.ews()?, &a.db, &a.account.email, &o, draft.id.as_deref()).await?);
        }
        let mut s = a.imap().await?;
        let id = crate::smtp::save_draft(&mut s, &a.db, &a.account.email, &o, draft.id.as_deref()).await?;
        return Ok(id);
    }
    let s = a.session().await?;
    let save = ops::DraftSave {
        id: draft.id.as_deref(),
        to: &draft.to,
        cc: &draft.cc,
        bcc: &draft.bcc,
        subject: &draft.subject,
        html: &draft.html,
        text: &draft.text,
        attachments: &draft.attachments,
    };
    ops::draft_save(&s, &drafts, &save).await.map_err(|e| e.to_string())
}

/// Hapus draft di server, mis. setelah email terkirim atau draft dibuang.
#[tauri::command]
pub async fn discard_draft(state: State<'_, AppState>, account: Option<String>, id: String) -> Result<(), String> {
    let a = owner(&state, account)?;
    discard(&a, id).await
}

async fn discard(a: &Active, id: String) -> Result<(), String> {
    match remove_draft(a, &id).await {
        // Tanpa koneksi penghapusannya menunggu di antrean. Kalau dilupakan, email yang sudah terkirim tetap tampak sebagai draft.
        Err(Error::Offline(_)) => {
            let mut db = lock(&a.db);
            db.delete_emails(&[id.clone()])?;
            db.push_op("destroy", &serde_json::json!({ "id": id })).map(|_| ())
        }
        other => Ok(other?),
    }
}

async fn remove_draft(a: &Active, id: &str) -> Result<(), Error> {
    if a.is_pop3() {
        return Ok(());
    }
    if a.mail().is_none() {
        return ops::draft_destroy(&a.session().await?, id).await;
    }
    if a.is_ews() {
        crate::ews::delete_items(&a.ews()?, &[id.to_string()]).await?;
    } else {
        crate::smtp::destroy_draft(&mut *a.imap().await?, &a.db, id).await?;
    }
    Ok(lock(&a.db).delete_emails(&[id.to_string()])?)
}

/// Isi satu percakapan, lintas folder. Tanpa koneksi memakai cache.
#[tauri::command]
pub async fn thread_emails(state: State<'_, AppState>, account: Option<String>, thread_id: String) -> Result<Vec<Email>, String> {
    let a = owner(&state, account)?;
    let session = a.session().await.ok();
    sync::thread(session.as_ref(), &a.db, &thread_id).await.map_err(|e| e.to_string())
}

/// Folder dibuka di layar: akun IMAP langsung sinkron folder itu.
#[tauri::command]
pub async fn folder_opened(app: AppHandle, state: State<'_, AppState>, mailbox: String) -> Result<(), String> {
    let a = active(&state)?;
    if a.mail().is_none() || a.is_pop3() {
        return Ok(());
    }
    let _busy = a.busy.lock().await;
    if a.is_ews() {
        crate::ews::sync_folder(&a.ews()?, &a.db, &mailbox).await?;
        let _ = app.emit("changed", ());
        return Ok(());
    }
    let mut s = a.imap().await?;
    crate::imap::sync_one(&mut s, &a.db, &mailbox).await?;
    let _ = app.emit("changed", ());
    Ok(())
}

#[tauri::command]
pub async fn load_older(app: AppHandle, state: State<'_, AppState>, account: Option<String>, mailbox: String) -> Result<usize, String> {
    let a = owner(&state, account)?;
    // POP3 dan Exchange: semua email sudah ikut tersinkron bertahap.
    if a.is_pop3() || a.is_ews() {
        return Ok(0);
    }
    if a.mail().is_some() {
        let mut s = a.imap().await?;
        let n = crate::imap::older(&mut s, &a.db, &mailbox).await?;
        let _ = app.emit("changed", ());
        return Ok(n);
    }
    let s = a.session().await?;
    let n = sync::older(&s, &a.db, &mailbox).await?;
    let _ = app.emit("changed", ());
    Ok(n)
}

pub(crate) fn safe_name(name: &str) -> String {
    let cleaned: String = plain_name(name).chars().filter(|c| !c.is_control() && !"/\\:*?\"<>|".contains(*c)).collect();
    let cleaned = cleaned.trim().trim_start_matches('.').chars().take(180).collect::<String>();
    if cleaned.is_empty() { "lampiran".into() } else { cleaned }
}

/// Tanpa karakter pengatur arah teks, yang bisa membuat `.app` terlihat seperti `.pdf`.
fn plain_name(name: &str) -> String {
    name.chars().filter(|c| !matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect()
}

/// Simpan berkas dari email dengan tanda "dari internet", supaya macOS dan Windows memeriksanya sebelum dibuka.
/// Disk yang tidak mendukung tanda itu tetap boleh dipakai.
pub(crate) fn write_download(path: &std::path::Path, data: &[u8]) -> Result<(), String> {
    std::fs::write(path, data).map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    let _ = xattr::set(path, "com.apple.quarantine", format!("0081;{:x};Lettra;", chrono::Utc::now().timestamp()).as_bytes());
    #[cfg(target_os = "windows")]
    {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let _ = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    Ok(())
}

/// Nama berkas yang belum dipakai di folder itu, mis. `laporan.pdf`, `1-laporan.pdf`.
pub(crate) fn unique_download_path(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let mut path = dir.join(name);
    let mut n = 1;
    while path.exists() {
        path = dir.join(format!("{n}-{name}"));
        n += 1;
    }
    path
}

/// Simpan ke folder Unduhan lalu tunjukkan di Finder atau Explorer. Berkas tidak dijalankan.
#[tauri::command]
pub async fn save_attachment(app: AppHandle, state: State<'_, AppState>, account: Option<String>, email_id: String, blob_id: String) -> Result<String, String> {
    let a = owner(&state, account)?;
    let (body, _) = view(&a, &email_id).await?;
    let att = body.attachments.into_iter().find(|x| x.blob_id == blob_id).ok_or("Lampiran tidak ditemukan")?;
    let data = download_blob(&a, &att.blob_id, &safe_name(&att.name), &att.mime).await?;
    let dir = app.path().download_dir().map_err(|e| e.to_string())?;
    let path = unique_download_path(&dir, &safe_name(&att.name));
    write_download(&path, &data)?;
    let _ = app.opener().reveal_item_in_dir(&path);
    Ok(path.display().to_string())
}

const MAX_SAVE_BYTES: usize = 50 * 1024 * 1024;

/// Simpan data dari UI (ekspor kontak, lampiran catatan) ke folder Unduhan. Webview tidak bisa mengunduh sendiri.
#[tauri::command]
pub async fn save_file(app: AppHandle, name: String, data_base64: String) -> Result<String, String> {
    let dir = app.path().download_dir().map_err(|e| e.to_string())?;
    let path = save_base64(&dir, &name, &data_base64)?;
    let _ = app.opener().reveal_item_in_dir(&path);
    Ok(path.display().to_string())
}

fn save_base64(dir: &std::path::Path, name: &str, data: &str) -> Result<PathBuf, String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    if data.len() > MAX_SAVE_BYTES * 4 / 3 + 8 {
        return Err("Berkas paling besar 50 MB".into());
    }
    let data = STANDARD.decode(data.trim()).map_err(|_| "Berkas tidak bisa dibaca".to_string())?;
    let path = unique_download_path(dir, &safe_name(name));
    write_download(&path, &data)?;
    Ok(path)
}

#[tauri::command]
pub fn open_link(app: AppHandle, url: String) -> Result<(), String> {
    let parsed = url::Url::parse(&url).map_err(|_| "Tautan tidak valid")?;
    if !["http", "https", "mailto"].contains(&parsed.scheme()) {
        return Err("Jenis tautan ini tidak dibuka".into());
    }
    app.opener().open_url(parsed.as_str(), None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn action_bulk(app: AppHandle, state: State<'_, AppState>, account: Option<String>, kind: String, ids: Vec<String>, value: Option<bool>, mailbox: Option<String>) -> Result<(), String> {
    bulk::validate_bulk(&kind, &ids, mailbox.as_deref())?;
    let a = owner(&state, account)?;
    let held = holds_moves(&a, &kind);
    bulk::apply_bulk_local(&mut a_db(&a), &kind, &ids, value, mailbox.as_deref(), held)?;
    let _ = app.emit("changed", ());
    kick_action(&app, a, held);
    Ok(())
}

#[tauri::command]
pub async fn mark_folder_read(app: AppHandle, state: State<'_, AppState>, account: Option<String>, mailbox: String) -> Result<u32, String> {
    let a = owner(&state, account)?;
    if a.mail().is_some() {
        send_moves(&a, Some(&mailbox)).await.inspect_err(|_| { let _ = app.emit("changed", ()); })?;
    }
    let total = mark_read(&a, &mailbox).await?;
    let _ = app.emit("changed", ());
    Ok(total)
}

/// Email yang sedang ditunda dilewati: tidak terlihat di Kotak Masuk, jadi tidak boleh ikut ditandai.
pub(crate) async fn mark_read(a: &Active, mailbox: &str) -> Result<u32, String> {
    let skip = crate::snooze::hidden(&a_db(a), mailbox)?;
    if a.mail().is_some() {
        let ids: Vec<String> = a_db(a).emails_in(mailbox, 1_000_000)?.into_iter().filter(|m| m.unread && !skip.contains(&m.id)).map(|m| m.id).collect();
        if a.is_ews() {
            crate::ews::mark_all_read(&a.ews()?, &ids).await?;
        } else if !a.is_pop3() {
            let mut s = a.imap().await?;
            crate::imap::mark_all_read(&mut s, mailbox, &skip).await?;
        }
        // Dibaca lagi: selama menunggu server, emailnya bisa berubah atau dipindah.
        let mut db = a_db(a);
        let mut read = db.by_ids(&ids)?;
        for m in &mut read {
            m.unread = false;
            if !m.keywords.iter().any(|k| k == "$seen") {
                m.keywords.push("$seen".into());
            }
        }
        db.upsert_emails(&read)?;
        return Ok(ids.len() as u32);
    }
    let s = a.session().await?;
    let total = crate::mail_remote::mark_folder_read(&s, mailbox, &skip).await?;
    sync::run(&s, &a.db).await?;
    Ok(total)
}

#[tauri::command]
pub async fn empty_folder(app: AppHandle, state: State<'_, AppState>, mailbox: String) -> Result<u32, String> {
    let role = {
        let a = active(&state)?;
        let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        db.mailboxes()?.into_iter().find(|m| m.id == mailbox).and_then(|m| m.role)
    };
    if !matches!(role.as_deref(), Some("trash") | Some("junk")) {
        return Err("Hanya Sampah dan Junk yang bisa dikosongkan.".into());
    }
    let a = active(&state)?;
    send_moves(&a, Some(&mailbox)).await.inspect_err(|_| { let _ = app.emit("changed", ()); })?;
    if a.mail().is_some() {
        let ids: Vec<String> = a.db.lock().unwrap_or_else(|p| p.into_inner()).emails_in(&mailbox, 1_000_000)?.into_iter().map(|m| m.id).collect();
        if a.is_ews() {
            crate::ews::delete_items(&a.ews()?, &ids).await?;
        } else if !a.is_pop3() {
            let mut s = a.imap().await?;
            crate::imap::empty(&mut s, &mailbox).await?;
        }
        a.db.lock().unwrap_or_else(|p| p.into_inner()).delete_emails(&ids)?;
        let _ = app.emit("changed", ());
        kick(&app, a);
        return Ok(ids.len() as u32);
    }
    let s = a.session().await?;
    let total = crate::mail_remote::empty_folder(&s, &mailbox).await?;
    sync::run(&s, &a.db).await?;
    let _ = app.emit("changed", ());
    Ok(total)
}

#[tauri::command]
pub fn identities(state: State<'_, AppState>, account: Option<String>) -> Result<Vec<Identity>, String> {
    let a = owner(&state, account)?;
    if a.mail().is_some() {
        return Ok(vec![mail_identity(&a)]);
    }
    Ok(identity::cached(&a.db))
}

/// Akun IMAP/POP3 punya satu identitas: alamat akun dengan nama dari setelan lokal.
fn mail_identity(a: &Active) -> Identity {
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    Identity {
        id: "main".into(),
        name: db.meta("setting.displayName").ok().flatten().unwrap_or_default(),
        email: a.account.email.clone(),
        text_signature: String::new(),
    }
}

#[tauri::command]
pub async fn identity_update(app: AppHandle, state: State<'_, AppState>, id: String, name: String, text_signature: String) -> Result<Identity, String> {
    let a = active(&state)?;
    if a.mail().is_some() {
        let _ = (&id, &text_signature);
        let name: String = name.trim().chars().filter(|c| !c.is_control()).take(100).collect();
        a.db.lock().unwrap_or_else(|p| p.into_inner()).set_meta("setting.displayName", &name)?;
        let _ = app.emit("changed", ());
        return Ok(mail_identity(&a));
    }
    let s = a.session().await?;
    let updated = identity::update(&s, &a.db, &id, &name, &text_signature).await?;
    let _ = app.emit("changed", ());
    Ok(updated)
}

/// Batalkan satu email di Kotak Keluar dan kembalikan isinya untuk jendela tulis.
#[tauri::command]
pub fn undo_send(app: AppHandle, state: State<'_, AppState>, account: Option<String>, id: i64) -> Result<Value, String> {
    let a = owner(&state, account)?;
    let message = ops::cancel_send(&a.db.lock().unwrap_or_else(|p| p.into_inner()), id)?;
    let _ = app.emit("changed", ());
    Ok(message)
}

/// Kirim tanda baca untuk satu email.
#[tauri::command]
pub async fn send_receipt(app: AppHandle, state: State<'_, AppState>, account: Option<String>, email_id: String) -> Result<(), String> {
    let a = owner(&state, account)?;
    if a.mail().is_some() {
        crate::receipt::send(&a, &email_id).await?;
    } else {
        let s = a.session().await?;
        ops::send_mdn(&s, &a.db, &email_id).await?;
        sync::run(&s, &a.db).await?;
    }
    let _ = app.emit("changed", ());
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeaderLine {
    name: String,
    value: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailSource {
    headers: Vec<HeaderLine>,
    text: String,
    truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveAll {
    folder: String,
    count: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    kind: String,
    data: String,
}

/// Jenis pratinjau yang diizinkan untuk sebuah lampiran.
pub fn preview_kind(mime: &str, size: u64) -> &'static str {
    let m = mime.to_ascii_lowercase();
    if sanitize::previewable_image_mime(&m) {
        return if size <= 5 * 1024 * 1024 { "image" } else { "none" };
    }
    let teks = matches!(m.as_str(), "text/plain" | "text/csv" | "application/json");
    if teks && size <= 200 * 1024 {
        "text"
    } else {
        "none"
    }
}

async fn email_blob_id(a: &Active, id: &str) -> Result<String, String> {
    let s = a.session().await?;
    let r = s.call("Email/get", json!({ "ids": [id], "properties": ["blobId"] })).await?;
    r["list"]
        .get(0)
        .and_then(|v| v["blobId"].as_str())
        .map(str::to_string)
        .ok_or_else(|| "Email tidak ditemukan di server".to_string())
}

/// Lampiran email POP3, dari salinan email di komputer ini.
fn pop_attachment(a: &Active, blob_id: &str) -> Result<Vec<u8>, String> {
    let (id, n) = blob_id.strip_prefix("pop:").and_then(|r| r.rsplit_once(':')).ok_or("Lampiran tidak ditemukan")?;
    let raw = crate::pop3::raw(&a.db, id)?;
    let index: usize = n.parse().map_err(|_| "Lampiran tidak ditemukan")?;
    crate::mime::attachment(&raw, index).map(|x| x.2).ok_or_else(|| "Lampiran tidak ditemukan".into())
}

/// Isi lampiran dari server, untuk akun apa pun: JMAP (blob), IMAP (`imap:`), atau POP3 (`pop:`).
pub(crate) async fn download_blob(a: &Active, blob_id: &str, name: &str, mime: &str) -> Result<Vec<u8>, String> {
    if blob_id.starts_with(SEALED) {
        return sealed_attachment(a, blob_id);
    }
    if blob_id.starts_with("pop:") {
        return pop_attachment(a, blob_id);
    }
    if blob_id.starts_with("ews:") {
        return Ok(crate::ews::attachment(&a.ews()?, blob_id).await?.2);
    }
    if blob_id.starts_with("imap:") {
        let mut s = a.imap().await?;
        let data = crate::imap::attachment(&mut s, blob_id).await?.2;
        return Ok(data);
    }
    Ok(a.session().await?.download(blob_id, name, mime).await?)
}

/// Email mentah (RFC 5322) untuk akun apa pun.
async fn raw_email(a: &Active, id: &str) -> Result<Vec<u8>, String> {
    if a.is_pop3() {
        return Ok(crate::pop3::raw(&a.db, id)?);
    }
    if a.is_ews() {
        return Ok(crate::ews::raw(&a.ews()?, id).await?);
    }
    if a.mail().is_some() {
        let mut s = a.imap().await?;
        let data = crate::imap::raw(&mut s, id).await?;
        return Ok(data);
    }
    let blob = email_blob_id(a, id).await?;
    Ok(a.session().await?.download(&blob, "mail.eml", "message/rfc822").await?)
}

fn subject_of(a: &Active, id: &str) -> String {
    a.db.lock()
        .unwrap_or_else(|p| p.into_inner())
        .email(id)
        .ok()
        .flatten()
        .map(|m| m.subject)
        .unwrap_or_default()
}

#[tauri::command]
pub async fn save_eml(app: AppHandle, state: State<'_, AppState>, account: Option<String>, email_id: String) -> Result<String, String> {
    let a = owner(&state, account)?;
    let data = raw_email(&a, &email_id).await?;
    let dir = app.path().download_dir().map_err(|e| e.to_string())?;
    let subject = subject_of(&a, &email_id);
    let base = if subject.trim().is_empty() { "email".to_string() } else { safe_name(&subject) };
    let path = unique_download_path(&dir, &format!("{base}.eml"));
    write_download(&path, &data)?;
    let _ = app.opener().reveal_item_in_dir(&path);
    Ok(path.display().to_string())
}

#[tauri::command]
pub async fn email_source(state: State<'_, AppState>, account: Option<String>, email_id: String) -> Result<EmailSource, String> {
    let a = owner(&state, account)?;
    if a.mail().is_some() {
        let raw = raw_email(&a, &email_id).await?;
        let headers = mail_parser::MessageParser::default()
            .parse_headers(&raw[..])
            .map(|m| m.headers_raw().map(|(n, v)| HeaderLine { name: n.to_string(), value: v.trim().to_string() }).collect())
            .unwrap_or_default();
        let truncated = raw.len() > 200_000;
        let slice = if truncated { &raw[..200_000] } else { &raw[..] };
        return Ok(EmailSource { headers, text: String::from_utf8_lossy(slice).to_string(), truncated });
    }
    let s = a.session().await?;
    let r = s
        .call("Email/get", json!({ "ids": [email_id.clone()], "properties": ["headers"] }))
        .await?;
    let headers: Vec<HeaderLine> = r["list"]
        .get(0)
        .and_then(|v| v["headers"].as_array())
        .into_iter()
        .flatten()
        .map(|h| HeaderLine {
            name: h["name"].as_str().unwrap_or_default().to_string(),
            value: h["value"].as_str().unwrap_or_default().trim_start().to_string(),
        })
        .collect();
    let blob = email_blob_id(&a, &email_id).await?;
    let raw = s.download(&blob, "mail.eml", "message/rfc822").await?;
    let truncated = raw.len() > 200_000;
    let slice = if truncated { &raw[..200_000] } else { &raw[..] };
    Ok(EmailSource { headers, text: String::from_utf8_lossy(slice).to_string(), truncated })
}

#[tauri::command]
pub async fn save_all_attachments(app: AppHandle, state: State<'_, AppState>, account: Option<String>, email_id: String) -> Result<SaveAll, String> {
    let a = owner(&state, account)?;
    let (body, _) = view(&a, &email_id).await?;
    let list: Vec<_> = body.attachments.into_iter().filter(|x| x.cid.is_none()).collect();
    if list.is_empty() {
        return Err("Email ini tidak punya lampiran".into());
    }
    let dir = app.path().download_dir().map_err(|e| e.to_string())?;
    let subject = subject_of(&a, &email_id);
    let base = if subject.trim().is_empty() { "email".to_string() } else { safe_name(&subject) };
    let mut folder = dir.join(&base);
    let mut n = 1;
    while folder.exists() {
        folder = dir.join(format!("{n}-{base}"));
        n += 1;
    }
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let mut count = 0usize;
    let mut dilewati = 0usize;
    for att in list {
        if att.size > 100 * 1024 * 1024 {
            dilewati += 1;
            continue;
        }
        let data = match download_blob(&a, &att.blob_id, &safe_name(&att.name), &att.mime).await {
            Ok(d) => d,
            Err(_) => { dilewati += 1; continue }
        };
        let path = unique_download_path(&folder, &safe_name(&att.name));
        if write_download(&path, &data).is_ok() {
            count += 1;
        } else {
            dilewati += 1;
        }
    }
    if count == 0 {
        return Err(format!("Tidak ada lampiran yang tersimpan ({dilewati} dilewati)"));
    }
    let _ = app.opener().reveal_item_in_dir(&folder);
    Ok(SaveAll { folder: folder.display().to_string(), count })
}

#[tauri::command]
pub async fn attachment_preview(state: State<'_, AppState>, account: Option<String>, email_id: String, blob_id: String) -> Result<Preview, String> {
    let a = owner(&state, account)?;
    let (body, _) = view(&a, &email_id).await?;
    let att = body.attachments.into_iter().find(|x| x.blob_id == blob_id).ok_or("Lampiran tidak ditemukan")?;
    let kind = preview_kind(&att.mime, att.size);
    if kind == "none" {
        return Ok(Preview { kind: kind.into(), data: String::new() });
    }
    let data = download_blob(&a, &att.blob_id, &safe_name(&att.name), &att.mime).await?;
    let isi = if kind == "image" {
        use base64::{Engine, engine::general_purpose::STANDARD};
        format!("data:{};base64,{}", att.mime, STANDARD.encode(&data))
    } else {
        crate::mime::readable(&data)
    };
    Ok(Preview { kind: kind.into(), data: isi })
}

fn trusted_of(a: &Active) -> Vec<String> {
    a.db.lock()
        .unwrap_or_else(|p| p.into_inner())
        .meta("trustedSenders")
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .unwrap_or_default()
}

#[tauri::command]
pub fn trusted_senders(state: State<'_, AppState>, account: Option<String>) -> Result<Vec<String>, String> {
    let a = owner(&state, account)?;
    Ok(trusted_of(&a))
}

#[tauri::command]
pub fn trust_sender(state: State<'_, AppState>, account: Option<String>, email: String, trusted: bool) -> Result<Vec<String>, String> {
    let alamat = email.trim().to_lowercase();
    let valid = alamat.split_once('@').is_some_and(|(u, d)| !u.is_empty() && !d.is_empty() && !alamat.contains(char::is_whitespace));
    if !valid {
        return Err("Alamat email tidak valid".into());
    }
    let a = owner(&state, account)?;
    let mut list = trusted_of(&a);
    if trusted {
        if !list.contains(&alamat) {
            if list.len() >= 500 {
                return Err("Daftar pengirim tepercaya sudah penuh".into());
            }
            list.push(alamat);
        }
    } else {
        list.retain(|x| x != &alamat);
    }
    let raw = serde_json::to_string(&list).map_err(|e| e.to_string())?;
    a.db.lock().unwrap_or_else(|p| p.into_inner()).set_meta("trustedSenders", &raw)?;
    Ok(list)
}

#[tauri::command]
pub async fn sieve_get(state: State<'_, AppState>) -> Result<SieveState, String> {
    crate::rules::get(&*active(&state)?).await
}

#[tauri::command]
pub async fn sieve_save(state: State<'_, AppState>, rules: Vec<Rule>, replace_active: bool) -> Result<(), String> {
    crate::rules::save(&*active(&state)?, &rules, replace_active).await
}

#[tauri::command]
pub async fn sieve_block_sender(app: AppHandle, state: State<'_, AppState>, account: Option<String>, email: String) -> Result<(), String> {
    crate::rules::block(&*owner(&state, account)?, &email).await?;
    let _ = app.emit("changed", ());
    Ok(())
}

#[tauri::command]
pub async fn quota(state: State<'_, AppState>) -> Result<Vec<QuotaInfo>, String> {
    let a = active(&state)?;
    if a.is_pop3() {
        return Ok(Vec::new());
    }
    if a.is_ews() {
        return Ok(crate::ews::quota(&a.ews()?).await?);
    }
    if a.is_imap() {
        return Ok(crate::imap::quota(&mut *a.imap().await?).await?);
    }
    let s = a.session().await?;
    if !s.supports(jmap::QUOTA) {
        return Ok(Vec::new());
    }
    let r = s.call("Quota/get", json!({ "ids": Value::Null })).await?;
    Ok(crate::quota::parse_quota(&r))
}

pub(crate) fn labels_of(a: &Active) -> Vec<LabelDef> {
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    db.meta("labels")
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<Vec<LabelDef>>(&raw).ok())
        .unwrap_or_default()
}

pub(crate) fn write_labels(a: &Active, list: &[LabelDef]) -> Result<(), String> {
    let raw = serde_json::to_string(list).map_err(|e| e.to_string())?;
    a.db.lock().unwrap_or_else(|p| p.into_inner()).set_meta("labels", &raw)
}

#[tauri::command]
pub fn labels(state: State<'_, AppState>, account: Option<String>) -> Result<Vec<LabelDef>, String> {
    let a = owner(&state, account)?;
    Ok(labels_of(&a))
}

#[tauri::command]
pub fn label_save(state: State<'_, AppState>, account: Option<String>, name: String, color: String) -> Result<LabelDef, String> {
    let a = owner(&state, account)?;
    labels::validate_label(&name, &color)?;
    let mut list = labels_of(&a);
    if list.len() >= labels::max_labels() {
        return Err(format!("Paling banyak {} label", labels::max_labels()));
    }
    labels::check_name_free(&name, list.iter())?;
    let slug = labels::unique_slug(&name, &list)?;
    let def = LabelDef { id: slug, name: name.trim().to_string(), color };
    list.push(def.clone());
    write_labels(&a, &list)?;
    Ok(def)
}

#[tauri::command]
pub fn label_rename(state: State<'_, AppState>, slug: String, name: String, color: Option<String>) -> Result<LabelDef, String> {
    let a = active(&state)?;
    let mut list = labels_of(&a);
    let updated = labels::rename(&mut list, &slug, &name, color)?;
    write_labels(&a, &list)?;
    Ok(updated)
}

#[tauri::command]
pub async fn label_delete(app: AppHandle, state: State<'_, AppState>, slug: String) -> Result<crate::label_rules::LabelUse, String> {
    let a = active(&state)?;
    let changed = crate::label_clear::delete(&a, &slug).await?;
    let _ = app.emit("changed", ());
    if a.mail().is_some() {
        kick(&app, a);
    }
    Ok(changed)
}

/// Aturan yang memakai label ini, ditanyakan sebelum label dihapus.
#[tauri::command]
pub async fn label_uses(state: State<'_, AppState>, slug: String) -> Result<crate::label_rules::LabelUse, String> {
    crate::label_rules::uses(&*active(&state)?, &slug).await
}

fn bulk_ids(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

#[tauri::command]
pub fn label_apply(app: AppHandle, state: State<'_, AppState>, account: Option<String>, ids: Vec<String>, slug: String, value: bool) -> Result<(), String> {
    if ids.is_empty() {
        return Err("Tidak ada email yang dipilih".into());
    }
    let a = owner(&state, account)?;
    {
        let mut db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        for id in &ids {
            ops::queue_email(&mut db, "label", json!({ "id": id, "label": slug, "value": value }), false)?;
        }
    }
    let _ = app.emit("changed", ());
    kick(&app, a);
    Ok(())
}

/// Tunda email sampai `until` (UTC), atau kembalikan sekarang bila kosong. Hasilnya dipakai untuk Urungkan.
#[tauri::command]
pub fn snooze(app: AppHandle, state: State<'_, AppState>, account: Option<String>, ids: Vec<String>, until: Option<String>) -> Result<Vec<crate::snooze::Before>, String> {
    let a = owner(&state, account)?;
    let before = crate::snooze::set(&a_db(&a), &ids, until.as_deref(), chrono::Utc::now())?;
    a.snooze_wake.notify_one();
    snooze_changed(&app);
    Ok(before)
}

#[tauri::command]
pub fn snooze_undo(app: AppHandle, state: State<'_, AppState>, account: Option<String>, before: Vec<crate::snooze::Before>) -> Result<(), String> {
    let a = owner(&state, account)?;
    crate::snooze::restore(&a_db(&a), &before)?;
    a.snooze_wake.notify_one();
    snooze_changed(&app);
    Ok(())
}

fn snooze_changed(app: &AppHandle) {
    sync_tray(app);
    let _ = app.emit("changed", ());
}

/// Email yang waktu tundanya habis, juga yang habis saat aplikasi tertutup.
fn check_snoozed(app: &AppHandle, a: &Arc<Active>, now: chrono::DateTime<chrono::Utc>) {
    let idle = a.busy.try_lock();
    let back = crate::snooze::wake(&mut a_db(a), now, idle.is_ok()).unwrap_or_default();
    drop(idle);
    let Some((title, body)) = crate::snooze::notice(&back) else { return };
    snooze_changed(app);
    // Tanda belum dibaca dikirim ke server.
    kick(app, a.clone());
    if setting_on(a, "notifications", true) {
        announce(app, a, &title, &body, &back[0].id);
    }
}

#[tauri::command]
pub async fn search_advanced(app: AppHandle, state: State<'_, AppState>, account: Option<String>, filter: SearchFilter) -> Result<Vec<Email>, String> {
    let a = owner(&state, account)?;
    let mailboxes = { a.db.lock().unwrap_or_else(|p| p.into_inner()).mailboxes()? };
    if a.mail().is_some() {
        let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        return Ok(db.recent(5000)?.into_iter().filter(|m| search::matches_local(&filter, m, &mailboxes)).take(300).collect());
    }
    let jmap_filter = search::build_filter(&filter, &mailboxes)?;
    let jmap_filter = crate::pim_folder::exclude(jmap_filter, &crate::pim_folder::hidden(&a_db(&a)));
    let s = a.session().await?;
    let r = s.call("Email/query", json!({ "filter": jmap_filter, "sort": [{ "property": "receivedAt", "isAscending": false }], "limit": 300 })).await?;
    let ids = bulk_ids(&r["ids"]);
    let found = sync::fetch_ids(&s, &a.db, &ids).await?;
    let _ = app.emit("changed", ());
    Ok(found)
}

/// Lanjutan pencarian akun IMAP dan Exchange: isi email dan email lama yang belum ada di komputer ini.
/// None: `search_advanced` sudah lengkap, atau server tidak bisa ditanya untuk jenis akun ini.
#[tauri::command]
pub async fn search_server(state: State<'_, AppState>, account: Option<String>, filter: SearchFilter) -> Result<Option<Vec<Email>>, String> {
    let a = owner(&state, account)?;
    let able = if a.is_ews() { crate::ews::search_query(&filter, false).is_some() } else { a.is_imap() && crate::imap::search_criteria(&filter, false).is_some() };
    if !able {
        return Ok(None);
    }
    Ok(Some(search_remote(&a, &filter).await?))
}

pub(crate) async fn search_remote(a: &Active, filter: &SearchFilter) -> Result<Vec<Email>, Error> {
    use std::sync::atomic::Ordering::SeqCst;
    let turn = a.search_turn.fetch_add(1, SeqCst) + 1;
    let stale = || a.search_turn.load(SeqCst) != turn;
    let _one = a.searching.lock().await;
    if stale() {
        return Ok(Vec::new());
    }
    if a.is_ews() {
        return crate::ews::search(&a.ews()?, &a.db, filter, stale).await;
    }
    let mut s = a.imap().await?;
    let found = crate::imap::search(&mut s, &a.db, filter, stale).await;
    if matches!(found, Err(Error::Offline(_))) {
        s.discard();
    }
    found
}

fn saved_of(a: &Active) -> Vec<SavedSearch> {
    a.db.lock()
        .unwrap_or_else(|p| p.into_inner())
        .meta("savedSearches")
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<Vec<SavedSearch>>(&raw).ok())
        .unwrap_or_default()
}

fn write_saved(a: &Active, list: &[SavedSearch]) -> Result<(), String> {
    let raw = serde_json::to_string(list).map_err(|e| e.to_string())?;
    a.db.lock().unwrap_or_else(|p| p.into_inner()).set_meta("savedSearches", &raw)
}

#[tauri::command]
pub fn saved_searches(state: State<'_, AppState>) -> Result<Vec<SavedSearch>, String> {
    let a = active(&state)?;
    Ok(saved_of(&a))
}

#[tauri::command]
pub fn saved_search_save(state: State<'_, AppState>, name: String, query: String) -> Result<SavedSearch, String> {
    let nama = name.trim();
    if nama.is_empty() || nama.chars().count() > 40 {
        return Err("Nama pencarian 1 sampai 40 karakter".into());
    }
    if query.trim().is_empty() {
        return Err("Isi pencarian masih kosong".into());
    }
    let a = active(&state)?;
    let mut list = saved_of(&a);
    if list.len() >= 20 {
        return Err("Paling banyak 20 pencarian tersimpan".into());
    }
    let item = SavedSearch { id: next_saved_id(&list), name: nama.to_string(), query: query.trim().to_string() };
    list.push(item.clone());
    write_saved(&a, &list)?;
    Ok(item)
}

/// Nomor sesudah yang terbesar: setelah ada yang dihapus, jumlahnya bisa sama dengan id yang masih dipakai.
fn next_saved_id(list: &[SavedSearch]) -> String {
    let last = list.iter().filter_map(|s| s.id.strip_prefix('s')?.parse::<u64>().ok()).max().unwrap_or(0);
    format!("s{}", last + 1)
}

#[tauri::command]
pub fn saved_search_delete(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let a = active(&state)?;
    let mut list = saved_of(&a);
    list.retain(|s| s.id != id);
    write_saved(&a, &list)
}

/// Berhenti berlangganan sekali klik lewat POST List-Unsubscribe=One-Click.
#[tauri::command]
pub async fn unsubscribe(url: String, one_click: bool) -> Result<(), String> {
    crate::mail_remote::unsubscribe(&url, one_click).await
}

#[tauri::command]
pub fn autostart_get(app: AppHandle) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn autostart_set(app: AppHandle, enabled: bool) -> Result<(), String> {
    use tauri_plugin_autostart::ManagerExt;
    let manager = app.autolaunch();
    if enabled { manager.enable() } else { manager.disable() }.map_err(|e| e.to_string())
}

/// Jumlah menit antar sinkronisasi berkala (0 = hanya manual).
pub fn sync_minutes(a: &Active) -> u64 {
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    db.meta("syncMinutes")
        .ok()
        .flatten()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(5)
}

pub(crate) fn setting_on(a: &Active, key: &str, default: bool) -> bool {
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    match db.meta(key).ok().flatten() {
        Some(v) => v != "off",
        None => default,
    }
}

#[tauri::command]
pub async fn vacation_get(state: State<'_, AppState>) -> Result<Vacation, String> {
    let a = active(&state)?;
    if a.is_ews() {
        return Ok(crate::ews_pim::vacation_get(&a.ews()?, &a.account.email).await?);
    }
    if a.is_imap() {
        return crate::rules::vacation_get(&a).await;
    }
    let s = a.session().await?;
    crate::mail_remote::vacation_get(&s).await
}

#[tauri::command]
pub async fn vacation_set(state: State<'_, AppState>, vacation: Vacation) -> Result<(), String> {
    let a = active(&state)?;
    if a.is_ews() {
        crate::vacation::validate(&vacation)?;
        return Ok(crate::ews_pim::vacation_set(&a.ews()?, &a.account.email, &vacation).await?);
    }
    if a.is_imap() {
        return crate::rules::vacation_set(&a, &vacation).await;
    }
    let s = a.session().await?;
    crate::mail_remote::vacation_set(&s, &vacation).await
}

/// Nama folder dari cache, dipakai untuk menolak perubahan pada folder sistem.
fn cached_folder(state: &State<'_, AppState>, id: &str) -> Result<Option<Mailbox>, String> {
    let a = active(state)?;
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    Ok(db.mailboxes()?.into_iter().find(|m| m.id == id))
}

#[tauri::command]
pub async fn folder_create(app: AppHandle, state: State<'_, AppState>, name: String) -> Result<String, String> {
    let a = active(&state)?;
    if a.is_pop3() {
        return Err("Folder tidak tersedia untuk akun POP3".into());
    }
    if a.mail().is_some() {
        folders::validate_folder_name(&name)?;
        let _id = if a.is_ews() {
            crate::ews::folder_op(&a.ews()?, &a.db, "create", "", &name).await?
        } else {
            let mut s = a.imap().await?;
            crate::imap::folder_op(&mut s, &a.db, "create", "", &name).await?
        };
        let _ = app.emit("changed", ());
        return Ok(_id);
    }
    let s = a.session().await?;
    let id = crate::mail_remote::folder_create(&s, &name).await?;
    sync::mailboxes(&s, &a.db).await?;
    let _ = app.emit("changed", ());
    Ok(id)
}

#[tauri::command]
pub async fn folder_rename(app: AppHandle, state: State<'_, AppState>, id: String, name: String) -> Result<(), String> {
    folders::validate_folder_name(&name)?;
    if cached_folder(&state, &id)?.and_then(|m| m.role).is_some() {
        return Err("Hanya folder buatan sendiri yang bisa diubah.".into());
    }
    let a = active(&state)?;
    if a.is_pop3() {
        return Err("Folder tidak tersedia untuk akun POP3".into());
    }
    send_moves(&a, None).await.inspect_err(|_| { let _ = app.emit("changed", ()); })?;
    let renamed = crate::rules::Renamed::new(&a_db(&a).mailboxes()?, &id, &name);
    if a.mail().is_some() {
        let _id = if a.is_ews() {
            crate::ews::folder_op(&a.ews()?, &a.db, "rename", &id, &name).await?
        } else {
            let mut s = a.imap().await?;
            crate::imap::folder_op(&mut s, &a.db, "rename", &id, &name).await?
        };
        let _ = app.emit("changed", ());
        return follow_rename(&a, renamed).await;
    }
    let s = a.session().await?;
    crate::mail_remote::folder_rename(&s, &id, &name).await?;
    sync::mailboxes(&s, &a.db).await?;
    let _ = app.emit("changed", ());
    follow_rename(&a, renamed).await
}

/// Aturan menyebut folder dengan namanya. Folder sudah terlanjur diganti, jadi kegagalan di sini harus mengatakannya.
async fn follow_rename(a: &Active, renamed: Option<crate::rules::Renamed>) -> Result<(), String> {
    let Some(r) = renamed else { return Ok(()) };
    crate::rules::rename_folder(a, &r).await.map_err(|m| format!("Nama folder sudah diganti, tetapi aturan yang memakainya belum diperbarui: {m}"))
}

#[tauri::command]
pub async fn folder_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    if cached_folder(&state, &id)?.and_then(|m| m.role).is_some() {
        return Err("Hanya folder buatan sendiri yang bisa dihapus.".into());
    }
    let a = active(&state)?;
    if a.is_pop3() {
        return Err("Folder tidak tersedia untuk akun POP3".into());
    }
    send_moves(&a, None).await.inspect_err(|_| { let _ = app.emit("changed", ()); })?;
    if a.mail().is_some() {
        // Ditanyakan ke server tepat sebelum menghapus: cache bisa ketinggalan email yang baru masuk.
        let filled = "Folder masih berisi email. Pindahkan atau hapus emailnya dulu.";
        let _id = if a.is_ews() {
            let ews = a.ews()?;
            let (empty, trashed) = crate::ews::folder_state(&ews, &id).await?;
            if !empty {
                return Err(filled.into());
            }
            crate::ews::folder_op(&ews, &a.db, if trashed { "purge" } else { "delete" }, &id, "").await?
        } else {
            let mut s = a.imap().await?;
            if !crate::imap::folder_empty(&mut s, &id).await? {
                return Err(filled.into());
            }
            let done = crate::imap::folder_op(&mut s, &a.db, "delete", &id, "").await;
            a.drop_idle_imap();
            done?
        };
        let _ = app.emit("changed", ());
        return Ok(());
    }
    let s = a.session().await?;
    crate::mail_remote::folder_delete(&s, &id).await?;
    sync::mailboxes(&s, &a.db).await?;
    let _ = app.emit("changed", ());
    Ok(())
}

fn calendar_account(s: &jmap::Session) -> String {
    s.account_for(jmap::CALENDARS).unwrap_or(&s.account_id).to_string()
}

#[tauri::command]
pub fn calendars_list(state: State<'_, AppState>) -> Result<Vec<Calendar>, String> {
    let a = active(&state)?;
    a.db.lock().unwrap_or_else(|p| p.into_inner()).calendars()
}

/// Kemunculan acara pada rentang waktu tertentu, dari cache.
#[tauri::command]
pub fn calendar_range(state: State<'_, AppState>, from: String, to: String) -> Result<Vec<Occurrence>, String> {
    let start = chrono::DateTime::parse_from_rfc3339(&from).map_err(|_| "Waktu mulai tidak valid")?.with_timezone(&chrono::Utc);
    let end = chrono::DateTime::parse_from_rfc3339(&to).map_err(|_| "Waktu akhir tidak valid")?.with_timezone(&chrono::Utc);
    if end <= start {
        return Err("Rentang waktu tidak valid".into());
    }
    if end - start > chrono::Duration::days(400) {
        return Err("Rentang paling lama 400 hari".into());
    }
    let a = active(&state)?;
    let (calendars, events) = {
        let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        (db.calendars()?, db.events()?)
    };
    let mut out = Vec::new();
    for event in &events {
        let Some(cal) = calendars.iter().find(|c| c.id == event.calendar_id) else { continue };
        if !cal.is_visible {
            continue;
        }
        for mut occurrence in recurrence::expand(event, start, end) {
            occurrence.color = cal.color.clone();
            out.push(occurrence);
        }
    }
    out.sort_by(|a, b| a.start_utc.cmp(&b.start_utc));
    Ok(out)
}

#[tauri::command]
pub fn event_get(state: State<'_, AppState>, id: String) -> Result<Event, String> {
    let a = active(&state)?;
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    crate::occurrence::find(&db, &id)?.ok_or_else(|| "Acara tidak ditemukan".to_string())
}

#[tauri::command]
pub fn event_save(app: AppHandle, state: State<'_, AppState>, input: EventInput) -> Result<Event, String> {
    let a = active(&state)?;
    let mut input = input;
    if input.organizer_email.trim().is_empty() {
        input.organizer_email = a.account.email.clone();
    }
    calendar::validate(&input)?;
    // Cache Exchange dari versi lama belum memuat peserta; menyimpan daftar baru akan menimpa yang ada.
    if let Some(old) = input.id.as_deref().filter(|i| a.is_ews() && !i.is_empty() && !i.starts_with("local-")) {
        let loaded = a.db.lock().unwrap_or_else(|p| p.into_inner()).event(old)?.is_none_or(|e| e.attendees_loaded == Some(true));
        if !loaded && calendar::attendees_changed(&input) {
            return Err("Peserta acara belum dimuat dari Exchange. Sinkronkan dulu, lalu ubah lagi".into());
        }
    }
    if input.whole_series {
        let old = a.db.lock().unwrap_or_else(|p| p.into_inner()).event(input.id.as_deref().unwrap_or_default())?;
        let old = old.filter(|e| a.is_ews() && e.series_part).ok_or("Acara tidak ditemukan")?;
        input.tell_people = calendar::people_to_tell(&old, &input.organizer_email);
    }
    let id = queue_save(&a, "event_save", serde_json::to_value(&input).map_err(|e| e.to_string())?)?;
    let event = crate::occurrence::find(&a.db.lock().unwrap_or_else(|p| p.into_inner()), &id)?.ok_or("Acara tidak ditemukan")?;
    let _ = app.emit("changed", ());
    kick(&app, a);
    Ok(event)
}

#[tauri::command]
pub fn event_delete(app: AppHandle, state: State<'_, AppState>, id: String, notify: Option<bool>, series: Option<bool>) -> Result<(), String> {
    let a = active(&state)?;
    // Hanya Exchange: seluruh seri, ditunjuk lewat salah satu kejadiannya.
    let series = series.unwrap_or(false) && a.is_ews();
    queue_delete(&a, "event_save", "event_delete", json!({ "id": id, "notify": notify.unwrap_or(false), "series": series }))?;
    let _ = app.emit("changed", ());
    kick(&app, a);
    Ok(())
}

#[tauri::command]
pub async fn invitation_respond(app: AppHandle, state: State<'_, AppState>, account: Option<String>, blob_id: String, status: String) -> Result<Event, String> {
    let a = owner(&state, account)?;
    if let Some(item) = blob_id.strip_prefix(crate::ews_pim::MEETING_PREFIX) {
        let ews = a.ews()?;
        let info = crate::ews_pim::meeting(&ews, item).await?.ok_or("Undangan tidak ditemukan")?;
        if info.method == "cancel" {
            return Err("Acara ini sudah dibatalkan".into());
        }
        crate::ews_pim::meeting_respond(&ews, item, &status).await?;
        crate::ews_pim::sync(&ews, &a.db).await?;
        let _ = app.emit("changed", ());
        let found = invitation::cached_by_uid(&a.db, &info.uid);
        return Ok(found.unwrap_or(Event { uid: info.uid, title: info.title, start: info.start_local, duration: info.duration, all_day: info.all_day, location: info.location, ..Default::default() }));
    }
    if a.is_imap() {
        let event = crate::imap_invite::respond(&a, &blob_id, &status).await?;
        let _ = app.emit("changed", ());
        kick(&app, a);
        return Ok(event);
    }
    let s = a.session().await?;
    if !s.supports(jmap::CALENDARS) {
        return Err("Server tidak mendukung kalender".into());
    }
    let mine = my_addresses(&a);
    let event = invitation::respond(&s, &a.db, &calendar_account(&s), &blob_id, &status, &mine).await?;
    let _ = app.emit("changed", ());
    Ok(event)
}

#[tauri::command]
pub async fn import_ics_data(app: AppHandle, state: State<'_, AppState>, data_base64: String) -> Result<usize, String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    if data_base64.len() > invitation::MAX_ICS_BYTES * 4 / 3 + 8 {
        return Err("Berkas paling besar 2 MB".into());
    }
    let data = STANDARD.decode(data_base64.trim()).map_err(|_| "Berkas tidak bisa dibaca".to_string())?;
    let a = active(&state)?;
    if a.is_imap() {
        let n = crate::dav_events::import(&a, &data)?;
        let _ = app.emit("changed", ());
        kick(&app, a);
        return Ok(n);
    }
    let s = a.session().await?;
    if !s.supports(jmap::CALENDARS) {
        return Err("Server tidak mendukung kalender".into());
    }
    let n = invitation::import_ics(&s, &a.db, &calendar_account(&s), data).await?;
    let _ = app.emit("changed", ());
    Ok(n)
}

/// Satu putaran pemeriksaan pengingat untuk satu akun, dari cache saja.
fn check_reminders(app: &AppHandle, a: &Active, last_check: chrono::DateTime<chrono::Utc>, now: chrono::DateTime<chrono::Utc>) {
    let (events, fired_raw) = {
        let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        (db.events().unwrap_or_default(), db.meta(reminders::FIRED_KEY).ok().flatten())
    };
    let fired_list: Vec<String> = fired_raw.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default();
    let fired: std::collections::HashSet<String> = fired_list.iter().cloned().collect();
    let due = reminders::due_events(&events, last_check, now, &fired);
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    let _ = db.set_meta(reminders::CHECK_KEY, &now.to_rfc3339());
    if due.is_empty() {
        return;
    }
    let keys: Vec<String> = due.iter().map(|d| d.key.clone()).collect();
    let kept = reminders::remember(fired_list, &keys);
    let _ = db.set_meta(reminders::FIRED_KEY, &serde_json::to_string(&kept).unwrap_or_default());
    drop(db);
    if !setting_on(a, "notifications", true) {
        return;
    }
    let banyak = account_count(app) > 1;
    for d in due {
        let title = if banyak { format!("{} · {}", a.account.email, d.title) } else { d.title.clone() };
        crate::desktop::notify(app, &title, &reminders::body(&d), None);
    }
}

async fn reminder_loop(app: AppHandle, a: Arc<Active>) {
    let stored = a.db.lock().unwrap_or_else(|p| p.into_inner()).meta(reminders::CHECK_KEY).ok().flatten();
    let stored = stored.and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok()).map(|d| d.with_timezone(&chrono::Utc));
    let mut window = reminders::Window::new(stored, chrono::Utc::now());
    loop {
        let now = chrono::Utc::now();
        let from = window.next(now);
        crate::task_alerts::check(&app, &a, from, now);
        check_reminders(&app, &a, from, now);
        check_snoozed(&app, &a, now);
        let wait = crate::snooze::next_check(&a_db(&a), chrono::Utc::now(), Duration::from_secs(30));
        let _ = tokio::time::timeout(wait, a.snooze_wake.notified()).await;
    }
}

/// Status kalender dan kontak akun IMAP; None untuk jenis akun lain.
#[tauri::command]
pub fn dav_status(state: State<'_, AppState>) -> Result<Option<crate::dav::DavState>, String> {
    let a = active(&state)?;
    Ok(a.is_imap().then(|| crate::dav::state(&a)))
}

async fn dav_restart(app: &AppHandle, a: &Active) -> Result<crate::dav::DavState, String> {
    let done = crate::dav::restart(a).await;
    let _ = app.emit("changed", ());
    done
}

#[tauri::command]
pub async fn dav_configure(app: AppHandle, state: State<'_, AppState>, url: String, username: String, password: Option<String>) -> Result<crate::dav::DavState, String> {
    let a = active(&state)?;
    if !a.is_imap() {
        return Err("Bukan akun IMAP".into());
    }
    crate::dav::configure(&a, &url, &username, password.as_deref())?;
    dav_restart(&app, &a).await
}

#[tauri::command]
pub async fn dav_allow(app: AppHandle, state: State<'_, AppState>, url: String) -> Result<crate::dav::DavState, String> {
    let a = active(&state)?;
    crate::dav::allow(&a, &url)?;
    dav_restart(&app, &a).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    contacts: bool,
    calendars: bool,
    vacation: bool,
    quota: bool,
    /// Tugas dan catatan hanya ada di komputer ini (POP3).
    pim_local: bool,
    /// Kalender hanya bisa dibaca (IMAP lewat CalDAV).
    calendar_read_only: bool,
    contacts_read_only: bool,
    /// Akun IMAP: apakah servernya mengirim undangan. None: Lettra yang menentukan kapan peserta dikabari.
    calendar_invites: Option<bool>,
}

fn cached_caps(a: &Active) -> Option<Capabilities> {
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    let raw = db.meta("capabilities").ok().flatten()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    Some(Capabilities {
        contacts: v["contacts"].as_bool().unwrap_or(false),
        calendars: v["calendars"].as_bool().unwrap_or(false),
        vacation: v["vacation"].as_bool().unwrap_or(false),
       
        quota: v["quota"].as_bool().unwrap_or(true),
        pim_local: a.is_pop3(),
        calendar_read_only: false, contacts_read_only: false, calendar_invites: None,
    })
}

/// Kapabilitas server. Tanpa koneksi memakai jawaban terakhir yang disimpan.
#[tauri::command]
pub async fn capabilities(state: State<'_, AppState>) -> Result<Capabilities, String> {
    let a = active(&state)?;
    if a.is_ews() {
        return Ok(Capabilities { contacts: true, calendars: true, vacation: true, quota: true, pim_local: false, calendar_read_only: false, contacts_read_only: false, calendar_invites: None });
    }
    if a.is_imap() {
        let dav = crate::dav::state(&a);
        return Ok(Capabilities { contacts: dav.contacts.is_some(), calendars: dav.calendar.is_some(), vacation: crate::rules::has_vacation(&a), quota: true, pim_local: false, calendar_read_only: !crate::dav_events::writable(&a), contacts_read_only: !crate::dav::contacts_writable(&a), calendar_invites: Some(crate::dav_events::invites(&a)) });
    }
    let caps = match a.session().await {
        Ok(s) => Capabilities {
            contacts: s.supports(jmap::CONTACTS),
            calendars: s.supports(jmap::CALENDARS),
            vacation: s.supports(jmap::VACATION),
           
            quota: s.supports(jmap::QUOTA),
            pim_local: false,
            calendar_read_only: false, contacts_read_only: false, calendar_invites: None,
        },
        Err(_) => return Ok(cached_caps(&a).unwrap_or(Capabilities { contacts: false, calendars: false, vacation: false, quota: !a.is_pop3(), pim_local: a.is_pop3(), calendar_read_only: false, contacts_read_only: false, calendar_invites: None })),
    };
    let raw = json!({
        "contacts": caps.contacts,
        "calendars": caps.calendars,
        "vacation": caps.vacation,
        "quota": caps.quota,
    })
    .to_string();
    a.db.lock().unwrap_or_else(|p| p.into_inner()).set_meta("capabilities", &raw)?;
    Ok(caps)
}

fn contact_account(s: &jmap::Session) -> String {
    s.account_for(jmap::CONTACTS).unwrap_or(&s.account_id).to_string()
}

#[tauri::command]
pub fn contacts_list(state: State<'_, AppState>, query: Option<String>, kind: Option<String>) -> Result<Vec<Contact>, String> {
    let a = active(&state)?;
    let list = a.db.lock().unwrap_or_else(|p| p.into_inner()).contacts(query.as_deref())?;
    Ok(match kind.as_deref() {
        Some("group") => list.into_iter().filter(|c| c.kind == "group").collect(),
        Some("individual") => list.into_iter().filter(|c| c.kind != "group").collect(),
        _ => list,
    })
}

/// Id sementara untuk item yang belum sampai ke server.
fn temp_id() -> String {
    format!("local-{}", chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default())
}

/// Akun IMAP: kontak dan acara bisa diubah bila ada buku alamat atau kalender yang boleh ditulis.
fn imap_can(a: &Active, kind: &str) -> Result<(), String> {
    match a.is_imap() {
        true if !kind.starts_with("contact_") => if crate::dav_events::writable(a) { Ok(()) } else { Err(crate::dav::READ_ONLY.into()) },
        true if !crate::dav::contacts_writable(a) => Err("Buku alamat di server ini hanya bisa dibaca".into()),
        _ => Ok(()),
    }
}

/// Satu kejadian hanya bisa dipisah dari seri yang sudah ada di server.
fn unsent_part(id: &str) -> Result<(), String> {
    if id.starts_with("local-") && id.contains('#') {
        return Err("Acara ini belum sampai ke server. Coba lagi setelah tersinkron".into());
    }
    Ok(())
}

/// Exchange memecah seri menjadi satu acara per kejadian. Selama itu belum tersinkron, kejadiannya belum punya id.
fn only_jmap(a: &Active) -> Result<(), String> {
    if a.is_ews() { Err("Acara ini belum sampai ke server. Coba lagi setelah tersinkron".into()) } else { Ok(()) }
}

/// Simpan kontak atau acara lewat antrean: terapkan di cache dulu, kirim saat tersambung.
/// Mengubah item yang masih sementara memperbarui antrean pembuatannya, bukan menambah aksi baru.
pub(crate) fn queue_save(a: &Active, kind: &str, input: Value) -> Result<String, String> {
    imap_can(a, kind)?;
    let given = input["id"].as_str().unwrap_or_default().to_string();
    unsent_part(&given)?;
    let mut db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    if given.starts_with("local-") {
        let op = db
            .ops()?
            .into_iter()
            .find(|o| o.kind == kind && o.payload["tempId"].as_str() == Some(given.as_str()))
            .ok_or_else(|| "Item ini sudah tidak menunggu dikirim; muat ulang lalu coba lagi".to_string())?;
        let mut payload = input;
        payload["id"] = Value::Null;
        payload["tempId"] = json!(given);
        // Kontak atau acara dari berkas: suntingan masuk ke isi aslinya.
        if let Some(raw) = op.payload["raw"].as_str().filter(|_| kind == "event_save") {
            payload["raw"] = json!(crate::dav_events::edit_raw(raw, &payload)?);
        } else if let Some(raw) = op.payload["raw"].as_str() {
            let input = serde_json::from_value(payload.clone()).map_err(|e| e.to_string())?;
            payload["raw"] = json!(crate::vcard::parse(raw, "", "").and_then(|c| crate::vcard::edit(raw, &c, &input)));
        }
        ops::apply_local(&mut db, kind, &payload)?;
        db.set_op_payload(op.id, &payload)?;
        return Ok(given);
    }
    let mut payload = input;
    let id = if given.is_empty() {
        let t = temp_id();
        payload["id"] = Value::Null;
        payload["tempId"] = json!(t);
        t
    } else {
        given
    };
    if kind == "contact_save" {
        // Hanya selisihnya yang dikirim ke server, jadi keadaan sebelum disunting ikut disimpan.
        let before = db.contacts(None)?.into_iter().find(|c| c.id == id);
        if before.as_ref().is_some_and(|c| c.read_only) {
            return Err("Buku alamat di server ini hanya bisa dibaca".into());
        }
        payload["before"] = serde_json::to_value(before).map_err(|e| e.to_string())?;
        // Kontak yang digabung hilang dari daftar bersamaan.
        let also: Vec<String> = payload["alsoDelete"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
        db.delete_contacts(&also)?;
    }
    if a.is_imap() && kind == "event_save" {
        crate::dav_events::prepare(&mut db, &id, &mut payload)?;
    } else if kind == "event_save" && crate::occurrence::split(&id).is_some() {
        only_jmap(a)?;
        crate::occurrence::prepare(&db, &id, &mut payload)?;
    }
    ops::apply_local(&mut db, kind, &payload)?;
    db.push_op(kind, &payload)?;
    Ok(id)
}

/// Hapus lewat antrean. Item sementara cukup dibuang dari antrean dan cache.
pub(crate) fn queue_delete(a: &Active, save_kind: &str, delete_kind: &str, payload: Value) -> Result<(), String> {
    imap_can(a, delete_kind)?;
    unsent_part(payload["id"].as_str().unwrap_or_default())?;
    let mut db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    let id = payload["id"].as_str().unwrap_or_default();
    if id.starts_with("local-") {
        for o in db.ops()?.into_iter().filter(|o| o.kind == save_kind && o.payload["tempId"].as_str() == Some(id)) {
            db.delete_op(o.id)?;
        }
        ops::apply_local(&mut db, delete_kind, &payload)?;
        // Pernah dikirim tanpa jawaban, atau sedang dikirim: mungkin sudah ada di server.
        if let Some(p) = ops::unmake(&db, save_kind, id)? {
            db.push_op(delete_kind, &p)?;
        }
        return Ok(());
    }
    if a.is_imap() && delete_kind == "event_delete" {
        crate::dav_events::hide(&mut db, id)?;
    } else if delete_kind == "event_delete" && crate::occurrence::split(id).is_some() {
        only_jmap(a)?;
    }
    ops::apply_local(&mut db, delete_kind, &payload)?;
    db.push_op(delete_kind, &payload)?;
    Ok(())
}

#[tauri::command]
pub fn contact_save(app: AppHandle, state: State<'_, AppState>, input: ContactInput) -> Result<Contact, String> {
    contacts::validate(&input)?;
    let a = active(&state)?;
    let id = queue_save(&a, "contact_save", serde_json::to_value(&input).map_err(|e| e.to_string())?)?;
    let contact = a.db.lock().unwrap_or_else(|p| p.into_inner()).contacts(None)?.into_iter().find(|c| c.id == id).ok_or("Kontak tidak ditemukan")?;
    let _ = app.emit("changed", ());
    kick(&app, a);
    Ok(contact)
}

#[tauri::command]
pub fn contact_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    let a = active(&state)?;
    queue_delete(&a, "contact_save", "contact_delete", json!({ "id": id }))?;
    let _ = app.emit("changed", ());
    kick(&app, a);
    Ok(())
}

/// Akun yang disebut namanya. Simpan otomatis bisa datang tepat saat pengguna pindah akun,
/// jadi tugas dan catatan tidak boleh memakai "akun yang sedang dipilih".
pub(crate) fn named(state: &AppState, email: &str) -> Result<Arc<Active>, String> {
    lock(&state.accounts).iter().find(|a| a.account.email == email).cloned().ok_or_else(|| "Belum masuk".into())
}

/// Setelah tugas atau catatan berubah di penyimpanan lokal: perbarui tampilan, lalu kirim.
pub(crate) fn pim_changed(app: &AppHandle, a: Arc<Active>) {
    let _ = app.emit("changed", ());
    if !a.is_pop3() {
        kick(app, a);
    }
}

#[tauri::command]
pub async fn tasks_list(state: State<'_, AppState>, account: String) -> Result<Vec<crate::tasks::Task>, String> {
    crate::pim_sync::tasks(&*named(&state, &account)?)
}

#[tauri::command]
pub async fn task_save(app: AppHandle, state: State<'_, AppState>, account: String, input: crate::tasks::Task) -> Result<crate::tasks::Task, String> {
    let a = named(&state, &account)?;
    let saved = crate::pim_sync::task_save(&a, input)?;
    pim_changed(&app, a);
    Ok(saved)
}

#[tauri::command]
pub async fn task_delete(app: AppHandle, state: State<'_, AppState>, account: String, uid: String) -> Result<(), String> {
    let a = named(&state, &account)?;
    crate::pim_sync::task_delete(&a, &uid)?;
    pim_changed(&app, a);
    Ok(())
}

#[tauri::command]
pub async fn task_toggle(app: AppHandle, state: State<'_, AppState>, account: String, uid: String, done: bool) -> Result<(), String> {
    let a = named(&state, &account)?;
    crate::pim_sync::task_toggle(&a, &uid, done)?;
    pim_changed(&app, a);
    Ok(())
}

#[tauri::command]
pub async fn task_lists_rename(app: AppHandle, state: State<'_, AppState>, account: String, from: String, to: String) -> Result<(), String> {
    let a = named(&state, &account)?;
    crate::pim_sync::task_lists_rename(&a, &from, &to)?;
    pim_changed(&app, a);
    Ok(())
}

/// Email asal sebuah tugas, dicari menurut Message-ID: cache dulu, lalu server.
#[tauri::command]
pub async fn email_open_by_message_id(state: State<'_, AppState>, account: String, message_id: String) -> Result<Email, String> {
    crate::find_mail::find(&*named(&state, &account)?, &message_id).await
}

#[tauri::command]
pub async fn notes_list(state: State<'_, AppState>, account: String) -> Result<Vec<crate::notes::Note>, String> {
    crate::pim_sync::notes(&*named(&state, &account)?)
}

#[tauri::command]
pub async fn note_get(state: State<'_, AppState>, account: String, uid: String) -> Result<crate::notes::Note, String> {
    crate::pim_sync::note(&*named(&state, &account)?, &uid)
}

#[tauri::command]
pub async fn note_save(app: AppHandle, state: State<'_, AppState>, account: String, input: crate::notes::NoteInput) -> Result<crate::notes::Note, String> {
    let a = named(&state, &account)?;
    let saved = crate::pim_sync::note_save(&a, input)?;
    pim_changed(&app, a);
    Ok(saved)
}

#[tauri::command]
pub async fn note_delete(app: AppHandle, state: State<'_, AppState>, account: String, uid: String) -> Result<(), String> {
    let a = named(&state, &account)?;
    crate::pim_sync::note_delete(&a, &uid)?;
    pim_changed(&app, a);
    Ok(())
}

#[tauri::command]
pub async fn note_labels_rename(app: AppHandle, state: State<'_, AppState>, account: String, from: String, to: String) -> Result<(), String> {
    let a = named(&state, &account)?;
    crate::pim_sync::note_labels_rename(&a, &from, &to)?;
    pim_changed(&app, a);
    Ok(())
}

/// Impor .vcf ke akun IMAP lewat antrean. Isi asli tiap kontak ikut dikirim, termasuk bagian yang tidak ditampilkan Lettra.
pub(crate) fn import_vcards(a: &Active, data: &[u8]) -> Result<contact_tools::ImportResult, String> {
    let cards = crate::vcard::split(&crate::vcard::decode_file(data));
    if cards.is_empty() {
        return Err("Tidak ada kontak yang terbaca di berkas ini".into());
    }
    if cards.len() > contact_tools::MAX_IMPORT {
        return Err(format!("Paling banyak {} kontak sekali impor", contact_tools::MAX_IMPORT));
    }
    let mut seen: std::collections::HashSet<String> = a_db(a).contacts(None)?.iter().flat_map(|c| c.emails.iter().map(|e| e.value.trim().to_lowercase())).collect();
    let mut result = contact_tools::ImportResult::default();
    for card in cards {
        let Some((input, raw)) = crate::vcard::imported(&card) else {
            result.skipped += 1;
            continue;
        };
        let email = input.emails.iter().map(|e| e.value.trim().to_lowercase()).find(|e| !e.is_empty());
        if contacts::validate(&input).is_err() || email.is_some_and(|e| !seen.insert(e)) {
            result.skipped += 1;
            continue;
        }
        let mut payload = serde_json::to_value(&input).map_err(|e| e.to_string())?;
        payload["raw"] = json!(raw);
        queue_save(a, "contact_save", payload)?;
        result.created += 1;
    }
    Ok(result)
}

#[tauri::command]
pub async fn contacts_import_vcf(app: AppHandle, state: State<'_, AppState>, data_base64: String) -> Result<contact_tools::ImportResult, String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    if data_base64.len() > contact_tools::MAX_VCF_BYTES * 4 / 3 + 8 {
        return Err("Berkas paling besar 2 MB".into());
    }
    let data = STANDARD.decode(data_base64.trim()).map_err(|_| "Berkas tidak bisa dibaca".to_string())?;
    let a = active(&state)?;
    if a.is_imap() {
        let result = import_vcards(&a, &data)?;
        let _ = app.emit("changed", ());
        kick(&app, a);
        return Ok(result);
    }
    let s = a.session().await?;
    if !s.supports(jmap::CONTACTS) {
        return Err("Server tidak mendukung buku alamat".into());
    }
    let result = contact_tools::import_vcf(&s, &a.db, &contact_account(&s), data).await?;
    let _ = app.emit("changed", ());
    Ok(result)
}

#[tauri::command]
pub fn contacts_export_vcf(state: State<'_, AppState>) -> Result<String, String> {
    let a = active(&state)?;
    let list = a.db.lock().unwrap_or_else(|p| p.into_inner()).contacts(None)?;
    Ok(contact_tools::export(&list, None))
}

#[tauri::command]
pub fn contacts_duplicates(state: State<'_, AppState>) -> Result<Vec<Vec<Contact>>, String> {
    let a = active(&state)?;
    // Kontak yang tidak boleh diubah tidak bisa digabung.
    let list: Vec<Contact> = a_db(&a).contacts(None)?.into_iter().filter(|c| !c.read_only).collect();
    let groups = contact_tools::find_duplicates(&list);
    Ok(groups
        .into_iter()
        .map(|ids| ids.iter().filter_map(|id| list.iter().find(|c| &c.id == id).cloned()).collect())
        .collect())
}

/// Gabungan lewat antrean: satu aksi, supaya yang lain tidak terhapus bila kontak utamanya gagal disimpan.
pub(crate) fn merge_queued(a: &Active, primary: &str, others: &[String]) -> Result<Contact, String> {
    let all = a_db(a).contacts(None)?;
    if others.is_empty() || others.iter().any(|o| o == primary) {
        return Err("Pilih kontak lain untuk digabung".into());
    }
    let first = all.iter().find(|c| c.id == primary).ok_or("Kontak utama tidak ditemukan")?;
    let rest: Vec<Contact> = all.iter().filter(|c| others.contains(&c.id) && !c.read_only).cloned().collect();
    if rest.len() != others.len() {
        return Err("Ada kontak yang tidak ditemukan".into());
    }
    let mut payload = serde_json::to_value(contact_tools::merge_contacts(first, &rest)).map_err(|e| e.to_string())?;
    payload["alsoDelete"] = json!(others);
    let id = queue_save(a, "contact_save", payload)?;
    for (_, group) in contact_tools::regroup(&all, first, &rest) {
        queue_save(a, "contact_save", serde_json::to_value(&group).map_err(|e| e.to_string())?)?;
    }
    a_db(a).contacts(None)?.into_iter().find(|c| c.id == id).ok_or_else(|| "Kontak tidak ditemukan".into())
}

#[tauri::command]
pub async fn contacts_merge(app: AppHandle, state: State<'_, AppState>, primary_id: String, other_ids: Vec<String>) -> Result<Contact, String> {
    if primary_id.starts_with("local-") || other_ids.iter().any(|o| o.starts_with("local-")) {
        return Err("Tunggu sampai semua kontak terkirim ke server, lalu gabungkan".into());
    }
    let a = active(&state)?;
    if a.is_imap() {
        let merged = merge_queued(&a, &primary_id, &other_ids)?;
        let _ = app.emit("changed", ());
        kick(&app, a);
        return Ok(merged);
    }
    let s = a.session().await?;
    let merged = contact_tools::merge_remote(&s, &a.db, &contact_account(&s), &primary_id, &other_ids).await?;
    let _ = app.emit("changed", ());
    Ok(merged)
}

/// Setelan yang disimpan per akun di tabel `meta`.
const SETTING_KEYS: [&str; 12] = ["signAlways", "keyLookup", "signature", "signatures", "templates", "holdSeconds", "theme", "density", "syncMinutes", "notifications", "notifyInboxOnly", "hideOnClose"];
/// Setelan aplikasi, bukan akun: nilainya disamakan di semua akun supaya tidak berubah saat berpindah akun.
const APP_KEYS: [&str; 3] = ["theme", "density", "hideOnClose"];
const SETTING_MAX: usize = 500;
/// Kumpulan tanda tangan dan template (JSON) boleh lebih panjang dari setelan biasa: logo yang sudah
/// diperkecil disimpan sebagai data URL di dalamnya.
const SIGNATURES_MAX: usize = 1_000_000;

#[tauri::command]
pub fn settings(state: State<'_, AppState>, account: Option<String>) -> Result<BTreeMap<String, String>, String> {
    let a = owner(&state, account)?;
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    stored_settings(&db)
}

fn stored_settings(db: &crate::store::Store) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for key in SETTING_KEYS {
        if let Some(value) = db.meta(key)? {
            out.insert(key.to_string(), value);
        }
    }
    Ok(out)
}

#[tauri::command]
pub fn set_setting(state: State<'_, AppState>, account: Option<String>, key: String, value: String) -> Result<(), String> {
    save_setting(&state, account, &key, &value)
}

fn save_setting(state: &AppState, account: Option<String>, key: &str, value: &str) -> Result<(), String> {
    check_setting(key, value)?;
    let a = owner(state, account)?;
    let targets = if APP_KEYS.contains(&key) { lock(&state.accounts).clone() } else { vec![a] };
    for a in targets {
        let db = a_db(&a);
        if value.trim().is_empty() {
            db.remove_meta(key)?;
        } else {
            db.set_meta(key, value)?;
        }
    }
    Ok(())
}

/// Akun yang baru ditambahkan mengikuti setelan aplikasi dari akun yang sedang dipakai.
fn inherit_settings(state: &AppState, new: &Active) -> Result<(), String> {
    let Ok(a) = active(state) else { return Ok(()) };
    let have = stored_settings(&a_db(&a))?;
    let db = a_db(new);
    for key in APP_KEYS {
        if let Some(value) = have.get(key) {
            db.set_meta(key, value)?;
        }
    }
    Ok(())
}

fn check_setting(key: &str, value: &str) -> Result<(), String> {
    match crate::desktop::validate_setting(key, value)? {
        true => {}
        false => {
            if !SETTING_KEYS.contains(&key) {
                return Err("Setelan tidak dikenal".into());
            }
        }
    }
    let max = if ["signatures", "templates"].contains(&key) { SIGNATURES_MAX } else { SETTING_MAX };
    if value.chars().count() > max {
        return Err(format!("Setelan paling banyak {max} karakter"));
    }
    Ok(())
}

// ---------- Impor PST ----------

static PST_CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PST_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Tanda impor sedang berjalan, dilepas saat nilainya dibuang.
struct PstBusy;

impl Drop for PstBusy {
    fn drop(&mut self) {
        PST_BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Satu impor dalam satu waktu: tombol Batal dan kemajuannya dipakai bersama.
fn pst_begin() -> Result<PstBusy, String> {
    if PST_BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return Err("Impor lain masih berjalan. Tunggu sampai selesai, atau batalkan dulu".into());
    }
    Ok(PstBusy)
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PstProgress {
    pub done: usize,
    pub total: usize,
    pub folder: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PstResult {
    pub imported: usize,
    pub failed: usize,
    pub skipped: usize,
    pub cancelled: bool,
    /// Pesan galat pertama, kalau ada yang gagal.
    pub error: Option<String>,
    /// Nama folder induk tempat email diimpor.
    pub folder: Option<String>,
    /// Email, kontak, atau acara yang dilewati karena sudah ada.
    pub duplicates: usize,
    pub contacts: usize,
    pub events: usize,
    pub tasks: usize,
    pub notes: usize,
}

/// Pilih berkas .pst lewat dialog sistem. Jalurnya tidak pernah lewat base64.
#[tauri::command]
pub async fn pst_pick(app: AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().add_filter("Outlook PST", &["pst"]).pick_file(move |f| {
        let _ = tx.send(f.and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().to_string()));
    });
    rx.await.map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn pst_scan(path: String) -> Result<Vec<crate::pst::PstFolder>, String> {
    tauri::async_runtime::spawn_blocking(move || crate::pst::scan(std::path::Path::new(&path))).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn pst_cancel() {
    PST_CANCEL.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Buat satu folder di bawah `parent` (atau di akar) untuk impor PST, Tugas, dan Catatan.
pub(crate) async fn pst_create(a: &Active, parent: Option<&str>, name: &str) -> Result<String, Error> {
    let name = if parent.is_some() { folders::validate_subfolder_name(name) } else { folders::validate_folder_name(name) }.map_err(Error::Rejected)?;
    if a.is_ews() {
        return crate::ews::create_child(&a.ews()?, parent, &name).await;
    }
    if a.mail().is_some() {
        let mut s = a.imap().await?;
        return crate::imap::create_child(&mut s, parent, &name).await;
    }
    let s = a.session().await?;
    let mut create = json!({ "name": name });
    if let Some(p) = parent {
        create["parentId"] = json!(p);
    }
    let r = s.call("Mailbox/set", json!({ "create": { "f": create } })).await?;
    if let Some(e) = r["notCreated"].get("f") {
        return Err(Error::Rejected(e["description"].as_str().filter(|d| !d.is_empty()).unwrap_or("Server menolak membuat folder").to_string()));
    }
    jmap::created_id(&r, "f").ok_or_else(|| Error::Rejected("Server tidak mengembalikan folder baru".into()))
}

/// Hapus folder kosong hasil impor yang gagal.
async fn pst_remove(a: &Active, id: &str) -> Result<(), Error> {
    if a.is_ews() {
        return crate::ews::folder_op(&a.ews()?, &a.db, "delete", id, "").await.map(|_| ());
    }
    if a.mail().is_some() {
        let mut s = a.imap().await?;
        return s.delete(id).await.map_err(|e| Error::Rejected(e.to_string()));
    }
    let s = a.session().await?;
    s.call("Mailbox/set", json!({ "destroy": [id], "onDestroyRemoveEmails": false })).await.map(|_| ())
}

/// Folder tujuan untuk jalur PST, berjenjang di bawah folder impor. Subfolder yang sudah ada
/// (nama sama di induk yang sama) dipakai ulang. `made` mencatat (id, baru dibuat) per jalur.
/// Mengembalikan (id, baru dibuat).
async fn pst_destination(a: &Active, root: &str, id: &str, made: &mut HashMap<String, (String, bool)>) -> Result<(String, bool), Error> {
    let cached = a.db.lock().unwrap_or_else(|p| p.into_inner()).mailboxes()?;
    let path_of = |mid: &str| cached.iter().find(|m| m.id == mid).map(|m| if m.path.is_empty() { m.name.clone() } else { m.path.clone() });
    let parts: Vec<&str> = id.split('/').collect();
    let mut parent = (root.to_string(), false);
    let mut parent_path = path_of(root);
    for i in 0..parts.len() {
        let key = parts[..=i].join("/");
        if let Some(found) = made.get(&key) {
            parent = found.clone();
            parent_path = if parent.1 { None } else { path_of(&parent.0) };
            continue;
        }
        let name = parts[i].replace('∕', "/").replace('/', "-");
        let existing = parent_path.as_ref().and_then(|pp| {
            let want = format!("{pp}/{}", name.trim()).to_lowercase();
            cached.iter().find(|m| m.path.to_lowercase() == want).map(|m| m.id.clone())
        });
        let next = match existing {
            Some(e) => (e, false),
            None => (pst_create(a, Some(&parent.0), &name).await?, true),
        };
        parent_path = if next.1 { None } else { path_of(&next.0) };
        made.insert(key, next.clone());
        parent = next;
    }
    Ok(parent)
}

/// Message-ID yang sudah ada di folder tujuan, dari daftar `mids` (tanpa kurung sudut).
async fn pst_existing(a: &Active, folder: &str, mids: &[String]) -> Result<std::collections::HashSet<String>, Error> {
    let mut found = std::collections::HashSet::new();
    if mids.is_empty() {
        return Ok(found);
    }
    if a.is_ews() {
        let ors: String = mids.iter().map(|m| format!(r#"<t:IsEqualTo><t:ExtendedFieldURI PropertyTag="0x1035" PropertyType="String"/><t:FieldURIOrConstant><t:Constant Value="&lt;{}&gt;"/></t:FieldURIOrConstant></t:IsEqualTo>"#, crate::ews::esc(m))).collect();
        let body = format!(r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties><t:ExtendedFieldURI PropertyTag="0x1035" PropertyType="String"/></t:AdditionalProperties></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="200" Offset="0" BasePoint="Beginning"/><m:Restriction><t:Or>{ors}</t:Or></m:Restriction><m:ParentFolderIds><t:FolderId Id="{}"/></m:ParentFolderIds></m:FindItem>"#, crate::ews::esc(folder));
        let xml = a.ews()?.call(&body).await?;
        for v in crate::ews::all_text(&xml, "Value") {
            found.insert(v.trim().trim_matches(['<', '>']).to_string());
        }
        return Ok(found);
    }
    if a.mail().is_some() {
        let mut s = a.imap().await?;
        s.select(folder).await.map_err(|e| Error::Rejected(e.to_string()))?;
        for m in mids {
            let hits = s.uid_search(format!("HEADER Message-ID {}", crate::imap::quote(m))).await.map_err(|e| Error::Rejected(e.to_string()))?;
            if !hits.is_empty() {
                found.insert(m.clone());
            }
        }
        return Ok(found);
    }
    let s = a.session().await?;
    let ors: Vec<Value> = mids.iter().map(|m| json!({ "header": ["Message-ID", m] })).collect();
    let calls = json!([
        ["Email/query", { "accountId": s.account_id, "filter": { "operator": "AND", "conditions": [{ "inMailbox": folder }, { "operator": "OR", "conditions": ors }] }, "limit": 200 }, "q"],
        ["Email/get", { "accountId": s.account_id, "#ids": { "resultOf": "q", "name": "Email/query", "path": "/ids" }, "properties": ["messageId"] }, "g"]
    ]);
    for (name, r) in s.request(calls).await? {
        if name == "Email/get" {
            for e in r["list"].as_array().into_iter().flatten() {
                for id in e["messageId"].as_array().into_iter().flatten() {
                    if let Some(id) = id.as_str() {
                        found.insert(id.to_string());
                    }
                }
            }
        }
    }
    Ok(found)
}

/// Kontak PST ke bentuk form kontak.
pub fn pst_contact_input(c: &crate::pst::PstContact) -> ContactInput {
    serde_json::from_value(json!({
        "name": if c.name.trim().is_empty() { c.emails.first().cloned().unwrap_or_default() } else { c.name.trim().to_string() },
        "emails": c.emails.iter().map(|e| json!({ "value": e })).collect::<Vec<_>>(),
        "phones": c.phones.iter().map(|(n, l)| json!({ "value": n, "label": l })).collect::<Vec<_>>(),
        "organization": c.organization,
    }))
    .unwrap_or_else(|_| serde_json::from_value(json!({ "name": c.name })).expect("kontak minimal"))
}

/// Acara PST ke bentuk form acara. None kalau waktunya tidak terbaca.
pub fn pst_event_input(e: &crate::pst::PstEvent, calendar_id: &str, organizer: &str) -> Option<EventInput> {
    let start = e.start?;
    let end = e.end.filter(|end| *end > start).unwrap_or(start + chrono::Duration::minutes(30));
    let (start_s, tz, duration) = if e.all_day {
        let d0 = start.with_timezone(&chrono::Local).date_naive();
        let d1 = end.with_timezone(&chrono::Local).date_naive();
        let days = (d1 - d0).num_days().max(1);
        (format!("{}T00:00:00", d0.format("%Y-%m-%d")), None, format!("P{days}D"))
    } else {
        let mins = (end - start).num_minutes().max(1);
        (crate::recurrence::format_local(start.naive_utc()), Some("UTC".to_string()), format!("PT{mins}M"))
    };
    let title: String = if e.title.trim().is_empty() { "(tanpa judul)".into() } else { e.title.trim().chars().take(200).collect() };
    let input: EventInput = serde_json::from_value(json!({
        "calendarId": calendar_id,
        "title": title,
        "description": e.description.chars().take(calendar::MAX_DESCRIPTION).collect::<String>(),
        "location": e.location.chars().take(200).collect::<String>(),
        "start": start_s,
        "timeZone": tz,
        "duration": duration,
        "allDay": e.all_day,
        "repeat": "none",
        "organizerEmail": organizer,
    }))
    .ok()?;
    calendar::validate(&input).ok()?;
    Some(input)
}

/// Selisih waktu lokal Outlook terhadap UTC: tengah malam StartDate + menit mulai, dikurangi waktu UTC acara.
fn local_offset(start: chrono::DateTime<chrono::Utc>, recur: &crate::pst_recur::Recur) -> chrono::Duration {
    use chrono::{Datelike, Timelike};
    if recur.start_date.year() >= 1900 {
        let local = recur.start_date.and_hms_opt(0, 0, 0).unwrap_or_default() + chrono::Duration::minutes(recur.start_offset as i64);
        return local - start.naive_utc();
    }
    // Cadangan kalau StartDate tidak masuk akal: tebak dari jam UTC.
    let utc_minutes = (start.time().num_seconds_from_midnight() / 60) as i64;
    let mut diff = recur.start_offset as i64 - utc_minutes;
    if diff > 14 * 60 {
        diff -= 24 * 60
    }
    if diff < -12 * 60 {
        diff += 24 * 60
    }
    chrono::Duration::minutes(diff)
}

/// Zona untuk menulis seri berulang.
#[derive(Debug, Clone, PartialEq)]
pub enum SeriesZone {
    /// Waktu dinding lokal dalam zona ini.
    Local(String),
    /// Tidak ada zona yang cocok: tetap UTC.
    Utc,
}

/// Pilih zona yang offsetnya pada saat `at` sama dengan `offset`: zona mesin kalau cocok, lalu Etc/GMT untuk jam bulat.
pub fn series_zone(offset: chrono::Duration, machine: Option<chrono_tz::Tz>, at: chrono::DateTime<chrono::Utc>) -> SeriesZone {
    use chrono::{Offset, TimeZone};
    if let Some(tz) = machine {
        let o = tz.offset_from_utc_datetime(&at.naive_utc()).fix().local_minus_utc() as i64;
        if o == offset.num_seconds() {
            return SeriesZone::Local(tz.name().to_string());
        }
    }
    let secs = offset.num_seconds();
    if secs % 3600 == 0 {
        let h = secs / 3600;
        if h == 0 {
            return SeriesZone::Local("UTC".into());
        }
        if (-12..=14).contains(&h) {
            return SeriesZone::Local(format!("Etc/GMT{}{}", if h > 0 { "-" } else { "+" }, h.abs()));
        }
    }
    SeriesZone::Utc
}

fn machine_zone() -> Option<chrono_tz::Tz> {
    iana_time_zone::get_timezone().ok()?.parse().ok()
}

const DAY_CODES: [&str; 7] = ["su", "mo", "tu", "we", "th", "fr", "sa"];

fn shift_day(code: &str, by: i64) -> String {
    match DAY_CODES.iter().position(|c| *c == code) {
        Some(i) => DAY_CODES[(i as i64 + by).rem_euclid(7) as usize].to_string(),
        None => code.to_string(),
    }
}

fn pst_series_zone(e: &crate::pst::PstEvent, machine: Option<chrono_tz::Tz>) -> Option<(chrono::Duration, SeriesZone)> {
    let recur = e.recur.as_ref()?;
    let start = e.start?;
    let offset = local_offset(start, recur);
    Some((offset, series_zone(offset, machine, start)))
}

/// True kalau seri berulang tidak bisa ditulis tanpa kehilangan pola (zona tak cocok, bukan harian atau mingguan).
pub fn pst_recur_degraded(e: &crate::pst::PstEvent) -> bool {
    recur_degraded_in(e, machine_zone())
}

fn recur_degraded_in(e: &crate::pst::PstEvent, machine: Option<chrono_tz::Tz>) -> bool {
    let Some(recur) = &e.recur else { return false };
    !e.all_day && matches!(pst_series_zone(e, machine), Some((_, SeriesZone::Utc))) && !matches!(recur.rule.frequency.as_str(), "daily" | "weekly")
}

/// Acara PST ke daftar form acara: satu seri (dengan aturan dan pengecualian) plus kejadian yang dipindah.
pub fn pst_event_inputs(e: &crate::pst::PstEvent, calendar_id: &str, organizer: &str) -> Vec<EventInput> {
    pst_event_inputs_in(e, calendar_id, organizer, machine_zone())
}

fn pst_event_inputs_in(e: &crate::pst::PstEvent, calendar_id: &str, organizer: &str, machine: Option<chrono_tz::Tz>) -> Vec<EventInput> {
    use chrono::TimeZone;
    let Some(mut series) = pst_event_input(e, calendar_id, organizer) else { return vec![] };
    let Some(recur) = &e.recur else { return vec![series] };
    let start = e.start.expect("pst_event_input memeriksa start");
    let offset = local_offset(start, recur);
    let local_start = start.naive_utc() + offset;
    let mut rule = recur.rule.clone();
    if e.all_day {
        // Acara seharian ditulis sebagai tanggal lokal tanpa zona.
        series.excluded = recur.deleted.iter().map(|d| format!("{}T00:00:00", d.format("%Y-%m-%d"))).collect();
    } else {
        let local_time = local_start.time();
        match series_zone(offset, machine, start) {
            SeriesZone::Local(z) => {
                // Aturan dihitung di zona lokal, jadi hari dan tanggal akhir tetap seperti di Outlook.
                series.start = recurrence::format_local(local_start);
                series.time_zone = Some(z);
                series.excluded = recur.deleted.iter().map(|d| recurrence::format_local(d.and_time(local_time))).collect();
            }
            SeriesZone::Utc => {
                series.excluded = recur.deleted.iter().map(|d| recurrence::format_local(d.and_time(local_time) - offset)).collect();
                if recur_degraded_in(e, machine) {
                    // Bulanan atau tahunan tanpa zona yang cocok: jadi satu kejadian.
                    series.excluded.clear();
                    return vec![series];
                }
                // Mingguan: geser hari ke hari UTC.
                let delta = (local_start.date() - start.naive_utc().date()).num_days();
                rule.by_day = rule.by_day.iter().map(|d| shift_day(d, -delta)).collect();
            }
        }
    }
    series.rules = Some(vec![rule]);
    let mut out = vec![series];
    for m in &recur.modified {
        let single = crate::pst::PstEvent {
            title: m.subject.clone().unwrap_or_else(|| e.title.clone()),
            location: m.location.clone().unwrap_or_else(|| e.location.clone()),
            description: e.description.clone(),
            start: Some(chrono::Utc.from_utc_datetime(&(m.start - offset))),
            end: Some(chrono::Utc.from_utc_datetime(&(m.end - offset))),
            all_day: e.all_day,
            recur: None,
            recur_unreadable: false,
        };
        let Some(mut input) = pst_event_input(&single, calendar_id, organizer) else { continue };
        if e.all_day {
            // Pakai tanggal lokal dari blob langsung, bukan lewat konversi UTC.
            let days = (m.end.date() - m.start.date()).num_days().max(1);
            input.start = format!("{}T00:00:00", m.start.date().format("%Y-%m-%d"));
            input.duration = format!("P{days}D");
        }
        out.push(input);
    }
    out
}

/// Kunci pembanding acara saat impor: judul dan saat mulainya dalam UTC, sehingga 09.00 WIB sama dengan
/// 02.00 UTC. Acara seharian dibandingkan tanggalnya.
fn event_key(title: &str, start: &str, zone: Option<&str>, all_day: bool) -> (String, String) {
    let when = match recurrence::parse_local(start) {
        Some(t) if all_day => t.format("%Y-%m-%d").to_string(),
        Some(t) => recurrence::local_to_utc(zone.and_then(|z| z.trim().parse().ok()), t).to_rfc3339(),
        None => start.to_string(),
    };
    (title.trim().to_lowercase(), when)
}

/// Impor kontak atau acara dari satu folder PST lewat antrean biasa (JMAP, Exchange, dan IMAP lewat CardDAV/CalDAV).
/// Mengembalikan (masuk, dilewati karena sudah ada, gagal, galat pertama).
async fn pst_import_pim(a: &Arc<Active>, path: &str, f: &crate::pst::PstFolder) -> (usize, usize, usize, Option<String>) {
    let contacts = f.kind == "contacts";
    let supported = if a.is_ews() {
        true
    } else if a.is_imap() {
        if contacts { crate::dav::contacts_writable(a) } else { crate::dav_events::writable(a) }
    } else if a.mail().is_some() {
        false
    } else {
        match a.session().await {
            Ok(s) => s.supports(if contacts { jmap::CONTACTS } else { jmap::CALENDARS }),
            Err(_) => false,
        }
    };
    if !supported {
        let what = if contacts { "Server tidak mendukung buku alamat" } else { "Server tidak mendukung kalender" };
        return (0, 0, f.count as usize, Some(what.to_string()));
    }
    let (p, id) = (path.to_string(), f.id.clone());
    let (mut ok, mut dup, mut failed, mut first) = (0, 0, 0, None);
    if contacts {
        let list = match tauri::async_runtime::spawn_blocking(move || crate::pst::read_contacts(std::path::Path::new(&p), &id)).await {
            Ok(Ok((l, bad))) => {
                if bad > 0 {
                    failed += bad;
                    first.get_or_insert(format!("{bad} item tidak bisa dibaca dari berkas PST"));
                }
                l
            }
            Ok(Err(e)) => return (0, 0, f.count as usize, Some(e)),
            Err(e) => return (0, 0, f.count as usize, Some(e.to_string())),
        };
        let existing = a.db.lock().unwrap_or_else(|p| p.into_inner()).contacts(None).unwrap_or_default();
        let mut emails: std::collections::HashSet<String> = existing.iter().flat_map(|c| c.emails.iter().map(|e| e.value.to_lowercase())).collect();
        let mut names: std::collections::HashSet<String> = existing.iter().map(|c| c.name.trim().to_lowercase()).collect();
        for c in &list {
            let input = pst_contact_input(c);
            let known = if c.emails.is_empty() { names.contains(&input.name.trim().to_lowercase()) } else { c.emails.iter().any(|e| emails.contains(&e.to_lowercase())) };
            if known {
                dup += 1;
                continue;
            }
            let saved = contacts::validate(&input).and_then(|_| queue_save(a, "contact_save", serde_json::to_value(&input).map_err(|e| e.to_string())?));
            match saved {
                Ok(_) => {
                    ok += 1;
                    names.insert(input.name.trim().to_lowercase());
                    emails.extend(c.emails.iter().map(|e| e.to_lowercase()));
                }
                Err(e) => {
                    failed += 1;
                    first.get_or_insert(e);
                }
            }
        }
    } else {
        let list = match tauri::async_runtime::spawn_blocking(move || crate::pst::read_events(std::path::Path::new(&p), &id)).await {
            Ok(Ok((l, bad))) => {
                if bad > 0 {
                    failed += bad;
                    first.get_or_insert(format!("{bad} item tidak bisa dibaca dari berkas PST"));
                }
                l
            }
            Ok(Err(e)) => return (0, 0, f.count as usize, Some(e)),
            Err(e) => return (0, 0, f.count as usize, Some(e.to_string())),
        };
        let (calendar, mut seen) = {
            let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
            let cals = db.calendars().unwrap_or_default();
            let cal = cals.iter().find(|c| c.is_default && c.can_write).or_else(|| cals.iter().find(|c| c.can_write)).map(|c| c.id.clone());
            let seen: std::collections::HashSet<(String, String)> = db.events().unwrap_or_default().iter().map(|e| event_key(&e.title, &e.start, e.time_zone.as_deref(), e.all_day)).collect();
            (cal, seen)
        };
        if a.is_ews() {
            // Cache Exchange hanya 90 hari ke belakang sampai setahun ke depan. Tanpa daftar lengkap, impor
            // ulang menggandakan acara, jadi lebih baik berhenti.
            let found = match a.ews() {
                Ok(ews) => crate::ews_pim::existing_events(&ews).await,
                Err(e) => Err(e),
            };
            match found {
                Ok(l) => seen.extend(l.iter().map(|e| event_key(&e.title, &e.start, e.time_zone.as_deref(), e.all_day))),
                Err(e) => return (0, 0, failed + list.len(), Some(e.to_string())),
            }
        }
        let Some(calendar) = calendar else {
            return (0, 0, failed + list.len(), Some("Tidak ada kalender yang bisa ditulisi".into()));
        };
        for e in &list {
            let inputs = pst_event_inputs(e, &calendar, &a.account.email);
            if inputs.is_empty() {
                failed += 1;
                first.get_or_insert("Waktu acara tidak terbaca".into());
                continue;
            }
            if e.recur_unreadable || pst_recur_degraded(e) {
                first.get_or_insert("Pengulangan acara tidak terbaca, diimpor sebagai satu kejadian".into());
            }
            for input in inputs {
                let key = event_key(&input.title, &input.start, input.time_zone.as_deref(), input.all_day);
                if seen.contains(&key) {
                    dup += 1;
                    continue;
                }
                match queue_save(a, "event_save", serde_json::to_value(&input).unwrap_or_default()) {
                    Ok(_) => {
                        ok += 1;
                        seen.insert(key);
                    }
                    Err(e) => {
                        failed += 1;
                        first.get_or_insert(e);
                    }
                }
            }
        }
    }
    (ok, dup, failed, first)
}

/// Impor tugas atau catatan tempel dari satu folder PST ke penyimpanan lokal sekaligus (juga POP3).
/// `done` = kemajuan sebelum folder ini. Mengembalikan (hasil, item jenis lain, batal).
async fn pst_import_items(app: &AppHandle, a: &Arc<Active>, path: &str, f: &crate::pst::PstFolder, done: usize, total: usize) -> (crate::pim_sync::Imported, usize, bool) {
    use std::sync::atomic::Ordering::SeqCst;
    let tasks = f.kind == "tasks";
    let (p, id, app2, name) = (path.to_string(), f.id.clone(), app.clone(), f.name.clone());
    let go = move |n: usize| {
        if n.is_multiple_of(50) && n > 0 {
            let _ = app2.emit("pst-progress", PstProgress { done: done + n, total, folder: name.clone() });
        }
        !PST_CANCEL.load(SeqCst)
    };
    let a2 = a.clone();
    let work = tauri::async_runtime::spawn_blocking(move || -> Result<(crate::pim_sync::Imported, usize, bool), String> {
        let now = chrono::Utc::now();
        let (mut r, skipped) = if tasks {
            let read = crate::pst::read_tasks(std::path::Path::new(&p), &id, go)?;
            if read.cancelled {
                return Ok((Default::default(), 0, true));
            }
            let zone = machine_zone();
            let conv: Vec<_> = read.items.iter().map(|t| crate::pst_items::task_from(t, zone, now)).collect();
            let lost = conv.iter().filter(|c| c.recur_lost).count();
            let mut r = crate::pim_sync::import_tasks(&a2, conv.into_iter().map(|c| c.task).collect())?;
            if lost > 0 {
                r.error.get_or_insert("Pengulangan tugas tidak terbaca, diimpor tanpa pengulangan".into());
            }
            r.failed += read.failed;
            (r, read.skipped)
        } else {
            let read = crate::pst::read_notes(std::path::Path::new(&p), &id, go)?;
            if read.cancelled {
                return Ok((Default::default(), 0, true));
            }
            let total = read.items.len();
            let list: Vec<_> = read.items.iter().filter_map(|n| crate::pst_items::note_from(n, now)).collect();
            let empty = total - list.len();
            let mut r = crate::pim_sync::import_notes(&a2, list)?;
            r.failed += read.failed;
            (r, read.skipped + empty)
        };
        if r.failed > 0 && r.error.is_none() {
            r.error = Some(format!("{} item tidak bisa dibaca dari berkas PST", r.failed));
        }
        Ok((r, skipped, false))
    });
    match work.await {
        Ok(Ok(x)) => x,
        Ok(Err(e)) => (crate::pim_sync::Imported { failed: f.count as usize, error: Some(e), ..Default::default() }, 0, false),
        Err(e) => (crate::pim_sync::Imported { failed: f.count as usize, error: Some(e.to_string()), ..Default::default() }, 0, false),
    }
}

/// Nama folder induk impor: awalan sesuai bahasa tampilan, nama berkas, lalu waktu, supaya impor ulang tidak tercampur.
pub fn pst_root_name(prefix: Option<&str>, path: &str, now: chrono::DateTime<chrono::Local>) -> String {
    let stem = std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "PST".into());
    let prefix = prefix.map(str::trim).filter(|p| !p.is_empty()).unwrap_or("Impor");
    format!("{prefix} {} {}", stem.replace('/', "-"), now.format("%Y-%m-%d %H.%M"))
}

const PST_BATCH: usize = 10;
const PST_BATCH_BYTES: usize = 8 * 1024 * 1024;
const PST_PARALLEL: usize = 4;

/// Unggah sekumpulan email ke satu folder. Mengembalikan (berhasil, galat pertama).
async fn pst_upload(a: &Active, folder: &str, list: &[crate::pst::PstMail]) -> (usize, Option<String>) {
    if a.is_ews() {
        return match a.ews() {
            Ok(e) => crate::ews::import_batch(&e, folder, list).await.unwrap_or_else(|e| (0, Some(e.to_string()))),
            Err(e) => (0, Some(e.to_string())),
        };
    }
    if a.mail().is_some() {
        let mut s = match a.imap().await {
            Ok(s) => s,
            Err(e) => return (0, Some(e.to_string())),
        };
        let (mut ok, mut first) = (0, None);
        for m in list {
            let mut flags = Vec::new();
            if m.seen { flags.push("\\Seen") }
            if m.flagged { flags.push("\\Flagged") }
            if m.draft { flags.push("\\Draft") }
            let flags = format!("({})", flags.join(" "));
            let date = m.received.map(|d| format!("\"{}\"", d.format("%d-%b-%Y %H:%M:%S +0000")));
            match s.append(folder, Some(&flags), date.as_deref(), &m.raw).await {
                Ok(()) => ok += 1,
                Err(e) => { first.get_or_insert(e.to_string()); }
            }
        }
        return (ok, first);
    }
    let s = match a.session().await {
        Ok(s) => s,
        Err(e) => return (0, Some(e.to_string())),
    };
    // Unggah blob bersamaan, lalu satu Email/import untuk semuanya.
    let blobs = futures_util::future::join_all(list.iter().map(|m| s.upload(m.raw.clone(), "message/rfc822"))).await;
    let mut first = None;
    let mut emails = serde_json::Map::new();
    for (i, (m, b)) in list.iter().zip(blobs).enumerate() {
        let blob = match b {
            Ok(b) => b,
            Err(e) => { first.get_or_insert(e.to_string()); continue }
        };
        let mut keywords = serde_json::Map::new();
        if m.seen { keywords.insert("$seen".into(), json!(true)); }
        if m.flagged { keywords.insert("$flagged".into(), json!(true)); }
        if m.draft { keywords.insert("$draft".into(), json!(true)); }
        let mut email = json!({ "blobId": blob, "mailboxIds": { folder: true }, "keywords": keywords });
        if let Some(d) = m.received {
            email["receivedAt"] = json!(d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
        }
        emails.insert(format!("e{i}"), email);
    }
    if emails.is_empty() {
        return (0, first);
    }
    match s.call("Email/import", json!({ "emails": emails })).await {
        Ok(r) => {
            let ok = r["created"].as_object().map(|c| c.len()).unwrap_or(0);
            if let Some((_, e)) = r["notCreated"].as_object().and_then(|n| n.iter().next()) {
                first.get_or_insert(format!("{} {}", e["type"].as_str().unwrap_or("error"), e["description"].as_str().unwrap_or("")));
            }
            (ok, first)
        }
        Err(e) => (0, Some(e.to_string())),
    }
}

/// Impor folder terpilih dari berkas PST ke folder baru "Impor <berkas> <waktu>" di akun aktif,
/// dengan susunan subfolder seperti di PST. Kemajuan dikirim lewat event "pst-progress".
#[tauri::command]
pub async fn pst_import(app: AppHandle, state: State<'_, AppState>, path: String, folders: Vec<String>, target: Option<String>, new_name: Option<String>, prefix: Option<String>) -> Result<PstResult, String> {
    let a = active(&state)?;
    let _busy = pst_begin()?;
    PST_CANCEL.store(false, std::sync::atomic::Ordering::SeqCst);
    let p = path.clone();
    let all = tauri::async_runtime::spawn_blocking(move || crate::pst::scan(std::path::Path::new(&p))).await.map_err(|e| e.to_string())??;
    let local = |f: &crate::pst::PstFolder| f.kind == "tasks" || f.kind == "notes";
    let (pim, chosen): (Vec<_>, Vec<_>) = all.into_iter().filter(|f| folders.contains(&f.id) && (f.mail || f.kind == "contacts" || f.kind == "calendar" || local(f))).partition(|f| !f.mail);
    // POP3 tidak punya folder server, tetapi tugas dan catatan tersimpan lokal.
    if a.is_pop3() && (!chosen.is_empty() || pim.iter().any(|f| !local(f))) {
        return Err("Impor PST tidak tersedia untuk akun POP3".into());
    }
    let total: usize = chosen.iter().chain(pim.iter()).map(|f| f.count as usize).sum();
    let mut out = PstResult { imported: 0, failed: 0, skipped: 0, cancelled: false, error: None, folder: None, duplicates: 0, contacts: 0, events: 0, tasks: 0, notes: 0 };
    let progress = |o: &PstResult| o.contacts + o.events + o.tasks + o.notes + o.duplicates + o.failed + o.skipped;
    // Kontak, acara, tugas, dan catatan masuk ke tempatnya masing-masing, bukan ke folder email.
    for f in &pim {
        if PST_CANCEL.load(std::sync::atomic::Ordering::SeqCst) {
            out.cancelled = true;
            break;
        }
        let err = if local(f) {
            let (r, skipped, cancelled) = pst_import_items(&app, &a, &path, f, progress(&out), total).await;
            if f.kind == "tasks" { out.tasks += r.saved } else { out.notes += r.saved }
            out.duplicates += r.duplicates;
            out.failed += r.failed;
            out.skipped += skipped;
            out.cancelled |= cancelled;
            r.error
        } else {
            let (ok, dup, failed, err) = pst_import_pim(&a, &path, f).await;
            if f.kind == "contacts" { out.contacts += ok } else { out.events += ok }
            out.duplicates += dup;
            out.failed += failed;
            err
        };
        if let Some(e) = err {
            out.error.get_or_insert(format!("{}: {e}", f.name));
        }
        let _ = app.emit("pst-progress", PstProgress { done: progress(&out), total, folder: f.name.clone() });
        if out.cancelled {
            break;
        }
    }
    if !pim.is_empty() && !a.is_pop3() {
        kick(&app, a.clone());
    }
    if chosen.is_empty() || out.cancelled {
        let _ = app.emit("changed", ());
        return Ok(out);
    }
    // Tujuan: folder yang sudah ada, folder baru dengan nama pilihan, atau nama otomatis.
    let mut created_root = false;
    let root = match target.filter(|t| !t.is_empty()) {
        Some(id) => {
            let name = a.db.lock().unwrap_or_else(|p| p.into_inner()).mailboxes()?.into_iter().find(|m| m.id == id).map(|m| m.name);
            out.folder = Some(name.ok_or("Folder tujuan tidak ada")?);
            id
        }
        None => {
            let name = new_name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| pst_root_name(prefix.as_deref(), &path, chrono::Local::now()));
            let id = pst_create(&a, None, &name).await?;
            out.folder = Some(name);
            created_root = true;
            id
        }
    };
    let mut made = HashMap::new();
    for f in chosen {
        if PST_CANCEL.load(std::sync::atomic::Ordering::SeqCst) {
            out.cancelled = true;
            break;
        }
        let (dest, fresh) = match pst_destination(&a, &root, &f.id, &mut made).await {
            Ok(d) => d,
            Err(e) => {
                out.failed += f.count as usize;
                out.error.get_or_insert(format!("{}: {e}", f.name));
                continue;
            }
        };
        // Pembaca PST (Rc, tidak Send) jalan di thread sendiri; email dikirim lewat kanal.
        let (tx, rx) = tokio::sync::mpsc::channel::<crate::pst::PstMail>(PST_BATCH * 2);
        let (p, id) = (path.clone(), f.id.clone());
        let reader = tauri::async_runtime::spawn_blocking(move || {
            crate::pst::read_folder(std::path::Path::new(&p), &id, |m| !PST_CANCEL.load(std::sync::atomic::Ordering::SeqCst) && tx.blocking_send(m).is_ok())
        });
        use futures_util::StreamExt;
        // Email dikumpulkan per kelompok; beberapa kelompok diunggah bersamaan (IMAP satu-satu).
        let in_flight = if a.is_ews() || a.mail().is_none() { PST_PARALLEL } else { 1 };
        let batches = futures_util::stream::unfold((rx, false), |(mut rx, ended)| async move {
            if ended || PST_CANCEL.load(std::sync::atomic::Ordering::SeqCst) {
                return None;
            }
            let mut batch = Vec::new();
            let mut size = 0;
            let mut ended = false;
            while batch.len() < PST_BATCH && size < PST_BATCH_BYTES {
                match rx.recv().await {
                    Some(m) => {
                        size += m.raw.len();
                        batch.push(m);
                    }
                    None => {
                        ended = true;
                        break;
                    }
                }
            }
            if batch.is_empty() { None } else { Some((batch, (rx, ended))) }
        });
        let (a2, dest2) = (a.clone(), dest.clone());
        let mut uploads = std::pin::pin!(batches
            .map(move |batch: Vec<crate::pst::PstMail>| {
                let (a, dest) = (a2.clone(), dest2.clone());
                async move {
                    // Folder yang sudah ada sebelumnya: lewati email yang Message-ID-nya sudah ada.
                    let mut batch = batch;
                    let mut dup = 0;
                    if !fresh {
                        let mids: Vec<String> = batch.iter().filter_map(|m| m.message_id.clone()).collect();
                        if let Ok(have) = pst_existing(&a, &dest, &mids).await {
                            let before = batch.len();
                            batch.retain(|m| m.message_id.as_ref().is_none_or(|id| !have.contains(id)));
                            dup = before - batch.len();
                        }
                    }
                    let (ok, err) = if batch.is_empty() { (0, None) } else { pst_upload(&a, &dest, &batch).await };
                    (batch.len(), ok, err, dup)
                }
            })
            .buffer_unordered(in_flight));
        while let Some((n, ok, err, dup)) = uploads.next().await {
            out.imported += ok;
            out.failed += n - ok;
            out.duplicates += dup;
            if let Some(e) = err {
                out.error.get_or_insert(e);
            }
            let _ = app.emit("pst-progress", PstProgress { done: out.imported + out.failed + out.duplicates + out.contacts + out.events + out.tasks + out.notes + out.skipped, total, folder: f.name.clone() });
        }
        if PST_CANCEL.load(std::sync::atomic::Ordering::SeqCst) {
            out.cancelled = true;
        }
        match reader.await.map_err(|e| e.to_string())? {
            Ok((skipped, failed)) => {
                out.skipped += skipped;
                out.failed += failed;
            }
            Err(e) => {
                out.error.get_or_insert(e);
            }
        }
        if out.cancelled {
            break;
        }
    }
    // Tidak ada yang masuk: hapus lagi folder yang tadi dibuat, anak dulu baru induk.
    if out.imported == 0 && out.duplicates == 0 {
        let mut pairs: Vec<(String, String)> = made.into_iter().filter(|(_, (_, fresh))| *fresh).map(|(k, (id, _))| (k, id)).collect();
        pairs.sort_by_key(|(k, _)| std::cmp::Reverse(k.matches('/').count()));
        let mut ids: Vec<String> = pairs.into_iter().map(|(_, id)| id).collect();
        if created_root {
            ids.push(root.clone());
            out.folder = None;
        }
        for id in ids {
            let _ = pst_remove(&a, &id).await;
        }
    }
    // Daftar folder dimuat ulang sekali di akhir, bukan tiap folder dibuat.
    let reload: Result<(), Error> = async {
        if a.is_ews() {
            crate::ews::sync(&a.ews()?, &a.db).await.map(|_| ())
        } else if a.mail().is_some() {
            let mut s = a.imap().await?;
            crate::imap::refresh_folders(&mut s, &a.db).await
        } else {
            sync::mailboxes(&a.session().await?, &a.db).await.map(|_| ())
        }
    }
    .await;
    if let Err(e) = reload {
        out.error.get_or_insert(e.to_string());
    }
    let _ = app.emit("changed", ());
    Ok(out)
}

#[cfg(test)]
mod pst_tests {
    use chrono::TimeZone;

    #[test]
    fn kunci_impor_sama_untuk_saat_yang_sama() {
        let k = |s, z, d| super::event_key(" Rapat ", s, z, d);
        assert_eq!(k("2026-12-14T09:00:00", Some("Asia/Jakarta"), false), k("2026-12-14T02:00:00", Some("UTC"), false));
        assert_ne!(k("2026-12-14T09:00:00", Some("Asia/Jakarta"), false), k("2026-12-14T09:00:00", Some("UTC"), false));
        assert_eq!(k("2026-12-24T00:00:00", None, true), k("2026-12-24T00:00:00", Some("Asia/Jakarta"), true));
    }

    fn weekly_mo() -> crate::calendar::Rule {
        crate::calendar::Rule { frequency: "weekly".into(), interval: 1, count: Some(5), until: None, by_day: vec!["mo".into()], nth: None }
    }

    #[test]
    fn recurring_pst_event_becomes_rule_and_exceptions() {
        use chrono::{NaiveDate, TimeZone, Utc};
        let recur = crate::pst_recur::Recur {
            rule: weekly_mo(),
            deleted: vec![NaiveDate::from_ymd_opt(2026, 1, 12).unwrap(), NaiveDate::from_ymd_opt(2026, 1, 19).unwrap()],
            modified: vec![crate::pst_recur::Modified {
                start: NaiveDate::from_ymd_opt(2026, 1, 19).unwrap().and_hms_opt(14, 0, 0).unwrap(),
                end: NaiveDate::from_ymd_opt(2026, 1, 19).unwrap().and_hms_opt(15, 0, 0).unwrap(),
                original: NaiveDate::from_ymd_opt(2026, 1, 19).unwrap(),
                subject: Some("Moved".into()),
                location: None,
            }],
            start_offset: 9 * 60,
            start_date: NaiveDate::from_ymd_opt(2026, 1, 5).unwrap(),
        };
        // Seri mulai Senin 5 Jan 2026 09:00 lokal, tersimpan di PST sebagai 02:00 UTC (UTC+7).
        let e = crate::pst::PstEvent {
            title: "Standup".into(),
            start: Some(Utc.with_ymd_and_hms(2026, 1, 5, 2, 0, 0).unwrap()),
            end: Some(Utc.with_ymd_and_hms(2026, 1, 5, 3, 0, 0).unwrap()),
            recur: Some(recur),
            ..Default::default()
        };
        let list = super::pst_event_inputs_in(&e, "cal", "me@x", None);
        assert_eq!(list.len(), 2, "series plus the moved occurrence");
        let series = &list[0];
        assert_eq!(series.rules.as_ref().unwrap()[0].by_day, vec!["mo"]);
        assert_eq!((series.start.as_str(), series.time_zone.as_deref()), ("2026-01-05T09:00:00", Some("Etc/GMT-7")));
        assert_eq!(series.excluded, vec!["2026-01-12T09:00:00", "2026-01-19T09:00:00"]);
        let moved = &list[1];
        assert_eq!(moved.title, "Moved");
        assert_eq!(moved.start, "2026-01-19T07:00:00");
        assert_eq!(moved.duration, "PT60M");
        assert!(moved.rules.is_none());
    }

    fn local_monday_6am_utc7() -> crate::pst::PstEvent {
        use chrono::{NaiveDate, TimeZone, Utc};
        let recur = crate::pst_recur::Recur {
            rule: weekly_mo(),
            deleted: vec![NaiveDate::from_ymd_opt(2026, 1, 12).unwrap()],
            modified: vec![],
            start_offset: 6 * 60,
            start_date: NaiveDate::from_ymd_opt(2026, 1, 5).unwrap(),
        };
        // Senin 06:00 lokal (UTC+7) = Minggu 23:00 UTC.
        crate::pst::PstEvent {
            title: "Pagi".into(),
            start: Some(Utc.with_ymd_and_hms(2026, 1, 4, 23, 0, 0).unwrap()),
            end: Some(Utc.with_ymd_and_hms(2026, 1, 5, 0, 0, 0).unwrap()),
            recur: Some(recur),
            ..Default::default()
        }
    }

    #[test]
    fn series_written_in_local_zone_keeps_weekday() {
        let e = local_monday_6am_utc7();
        for (machine, zone) in [(None, "Etc/GMT-7"), (Some(chrono_tz::Asia::Jakarta), "Asia/Jakarta")] {
            let s = &super::pst_event_inputs_in(&e, "cal", "me@x", machine)[0];
            assert_eq!(s.time_zone.as_deref(), Some(zone));
            assert_eq!(s.start, "2026-01-05T06:00:00");
            assert_eq!(s.rules.as_ref().unwrap()[0].by_day, vec!["mo"]);
            assert_eq!(s.excluded, vec!["2026-01-12T06:00:00"]);
        }
        // Zona mesin yang offsetnya beda tidak dipakai.
        let at = e.start.unwrap();
        assert_eq!(super::series_zone(chrono::Duration::hours(7), Some(chrono_tz::Europe::Paris), at), super::SeriesZone::Local("Etc/GMT-7".into()));
        assert_eq!(super::series_zone(chrono::Duration::hours(-5), None, at), super::SeriesZone::Local("Etc/GMT+5".into()));
        assert_eq!(super::series_zone(chrono::Duration::zero(), None, at), super::SeriesZone::Local("UTC".into()));
    }

    #[test]
    fn half_hour_zone_without_machine_match_shifts_weekday_to_utc() {
        use chrono::{NaiveDate, TimeZone, Utc};
        let mut e = local_monday_6am_utc7();
        // Senin 04:00 lokal di UTC+5:30 = Minggu 22:30 UTC.
        e.start = Some(Utc.with_ymd_and_hms(2026, 1, 4, 22, 30, 0).unwrap());
        e.end = Some(Utc.with_ymd_and_hms(2026, 1, 4, 23, 30, 0).unwrap());
        let r = e.recur.as_mut().unwrap();
        r.start_offset = 4 * 60;
        r.start_date = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let list = super::pst_event_inputs_in(&e, "cal", "me@x", None);
        let s = &list[0];
        assert_eq!(s.time_zone.as_deref(), Some("UTC"));
        assert_eq!(s.start, "2026-01-04T22:30:00");
        assert_eq!(s.rules.as_ref().unwrap()[0].by_day, vec!["su"]);
        assert_eq!(s.excluded, vec!["2026-01-11T22:30:00"]);
        // Bulanan tanpa zona cocok jadi satu kejadian.
        e.recur.as_mut().unwrap().rule.frequency = "monthly".into();
        assert!(super::recur_degraded_in(&e, None));
        let list = super::pst_event_inputs_in(&e, "cal", "me@x", None);
        assert_eq!(list.len(), 1);
        assert!(list[0].rules.is_none());
    }

    #[test]
    fn recurring_all_day_pst_event_excludes_local_dates() {
        use chrono::{NaiveDate, TimeZone, Utc};
        let recur = crate::pst_recur::Recur {
            rule: weekly_mo(),
            deleted: vec![NaiveDate::from_ymd_opt(2026, 1, 12).unwrap()],
            modified: vec![],
            start_offset: 0,
            start_date: NaiveDate::from_ymd_opt(2026, 1, 5).unwrap(),
        };
        let start = Utc.with_ymd_and_hms(2026, 1, 5, 12, 0, 0).unwrap();
        let e = crate::pst::PstEvent {
            title: "Libur".into(),
            start: Some(start),
            end: Some(start + chrono::Duration::days(1)),
            all_day: true,
            recur: Some(recur),
            ..Default::default()
        };
        let list = super::pst_event_inputs(&e, "cal", "me@x");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].excluded, vec!["2026-01-12T00:00:00"]);
        assert!(list[0].rules.is_some());
    }

    #[test]
    fn contact_and_event_conversion() {
        let c = crate::pst::PstContact { name: "".into(), emails: vec!["ani@x.com".into()], phones: vec![("0812".into(), "mobile".into())], organization: "PT X".into() };
        let i = super::pst_contact_input(&c);
        assert_eq!(i.name, "ani@x.com");
        assert_eq!(i.phones[0].label.as_deref(), Some("mobile"));
        assert!(crate::contacts::validate(&i).is_ok());

        let start = chrono::Utc.with_ymd_and_hms(2026, 12, 1, 3, 0, 0).unwrap();
        let e = crate::pst::PstEvent { title: "Rapat".into(), start: Some(start), end: Some(start + chrono::Duration::minutes(90)), ..Default::default() };
        let ev = super::pst_event_input(&e, "cal1", "me@x.com").unwrap();
        assert_eq!((ev.start.as_str(), ev.duration.as_str(), ev.time_zone.as_deref()), ("2026-12-01T03:00:00", "PT90M", Some("UTC")));

        let day = crate::pst::PstEvent { title: "".into(), start: Some(start), end: Some(start + chrono::Duration::days(2)), all_day: true, ..Default::default() };
        let ev = super::pst_event_input(&day, "cal1", "me@x.com").unwrap();
        assert_eq!((ev.duration.as_str(), ev.all_day, ev.title.as_str()), ("P2D", true, "(tanpa judul)"));
        assert!(super::pst_event_input(&crate::pst::PstEvent::default(), "cal1", "me@x.com").is_none());
    }

    #[test]
    fn root_name_uses_file_stem_and_time() {
        let now = chrono::Local.with_ymd_and_hms(2026, 12, 10, 14, 5, 0).unwrap();
        assert_eq!(super::pst_root_name(None, "/Users/a/Downloads/backup.pst", now), "Impor backup 2026-12-10 14.05");
        assert_eq!(super::pst_root_name(Some("Import"), "/Users/a/Downloads/backup.pst", now), "Import backup 2026-12-10 14.05");
        assert_eq!(super::pst_root_name(Some("  "), "/Users/a/Downloads/backup.pst", now), "Impor backup 2026-12-10 14.05");
        assert_eq!(super::pst_root_name(None, "C:\\x\\arsip kantor.pst", now).ends_with("2026-12-10 14.05"), true);
    }
}

#[cfg(test)]
mod tests {
    use super::{check_setting, discard, mark_read, new_mail_text, next_saved_id, safe_name, send_moves, stored_settings, write_download};
    use crate::store::{Email, Mailbox, Store};

    /// Server yang tidak bisa dihubungi: perubahan yang belum sampai tidak boleh tampak berhasil.
    #[tokio::test]
    async fn tanpa_koneksi_tidak_ada_yang_dianggap_selesai() {
        use crate::mailconf::{MailConf, Protocol, Security, ServerConf};
        let dir = tempfile::tempdir().unwrap();
        let server = ServerConf { host: "127.0.0.1".into(), port: 1, security: Security::None, username: "putus@lettra.test".into(), pinned_cert: None };
        let mail = MailConf { protocol: Protocol::Imap, incoming: server.clone(), smtp: server, pop_delete: false, ews_url: None };
        let account = crate::account::Account { email: "putus@lettra.test".into(), server: "imap://127.0.0.1".parse().unwrap(), mail: Some(mail) };
        let a = crate::account::for_test(dir.path(), account, "rahasia");
        // Draft yang sudah dibuang atau terkirim: penghapusannya di server menunggu di antrean.
        discard(&a, "draft:a@x".into()).await.unwrap();
        let op = a.db.lock().unwrap().ops().unwrap().remove(0);
        assert_eq!((op.kind.as_str(), &op.payload["id"]), ("destroy", &serde_json::json!("draft:a@x")));
        a.db.lock().unwrap().delete_op(op.id).unwrap();
        let id = "i1.5.INBOX".to_string();
        {
            let mut st = a.db.lock().unwrap();
            st.replace_mailboxes(&[Mailbox { id: "INBOX".into(), name: "INBOX".into(), role: Some("inbox".into()), ..Default::default() }]).unwrap();
            st.upsert_emails(&[Email { id: id.clone(), unread: true, received_at: "2026-12-01T00:00:00Z".into(), mailbox_ids: vec!["INBOX".into()], ..Default::default() }]).unwrap();
        }
        assert!(mark_read(&a, "INBOX").await.is_err());
        assert!(a.db.lock().unwrap().email(&id).unwrap().unwrap().unread, "belum dibaca di server, jadi juga di layar");

        assert!(send_moves(&a, None).await.is_ok(), "tidak ada yang dipindah");
        crate::ops::queue_email(&mut a.db.lock().unwrap(), "move", serde_json::json!({ "id": id, "mailbox": "Arsip" }), true).unwrap();
        assert!(send_moves(&a, None).await.is_err());
        assert_eq!(a.db.lock().unwrap().ops().unwrap().len(), 1, "pemindahannya tetap menunggu");
    }

    #[test]
    fn pencarian_tersimpan_tidak_memakai_id_yang_masih_ada() {
        let saved = |id: &str| crate::labels::SavedSearch { id: id.into(), name: "x".into(), query: "x".into() };
        assert_eq!(next_saved_id(&[]), "s1");
        assert_eq!(next_saved_id(&[saved("s2"), saved("s10")]), "s11");
    }

    #[test]
    fn notifikasi_beberapa_email_ikut_bahasa() {
        let _g = crate::lang::TEST_LOCK.lock().unwrap();
        crate::lang::set("en");
        assert_eq!(new_mail_text(3), "3 new emails");
        crate::lang::set("id");
        assert_eq!(new_mail_text(3), "3 email baru");
    }

    #[test]
    fn setelan_tersimpan_terbaca_lagi() {
        let st = Store::memory().unwrap();
        for (key, value) in [("theme", "dark"), ("density", "compact"), ("syncMinutes", "15"), ("notifications", "off"), ("notifyInboxOnly", "off"), ("hideOnClose", "off"), ("holdSeconds", "30")] {
            assert_eq!(crate::desktop::validate_setting(key, value), Ok(true));
            st.set_meta(key, value).unwrap();
            assert_eq!(stored_settings(&st).unwrap().get(key).map(String::as_str), Some(value), "{key}");
        }
    }

    /// Tema dan perilaku tray milik aplikasi: berpindah atau menambah akun tidak mengubahnya.
    #[tokio::test]
    async fn setelan_aplikasi_sama_di_semua_akun() {
        let dir = tempfile::tempdir().unwrap();
        let open = |email: &str| {
            let account = crate::account::Account { email: email.into(), server: "https://setelan.test".parse().unwrap(), mail: None };
            crate::account::for_test(dir.path(), account, "x")
        };
        let state = super::AppState::default();
        super::lock(&state.accounts).extend([open("a@setelan.test"), open("b@setelan.test")]);
        *super::lock(&state.current) = Some("a@setelan.test".into());
        for (key, value) in [("theme", "dark"), ("hideOnClose", "on"), ("signature", "Andi")] {
            super::save_setting(&state, None, key, value).unwrap();
        }
        let of = |email: &str| stored_settings(&super::a_db(&super::named(&state, email).unwrap())).unwrap();
        *super::lock(&state.current) = Some("b@setelan.test".into());
        assert!(super::hide_on_close(&state));
        assert_eq!(of("b@setelan.test").get("theme").map(String::as_str), Some("dark"));
        assert_eq!(of("b@setelan.test").get("signature"), None, "tanda tangan tetap per akun");

        let c = open("c@setelan.test");
        super::inherit_settings(&state, &c).unwrap();
        let c = stored_settings(&super::a_db(&c)).unwrap();
        assert_eq!((c.get("theme").map(String::as_str), c.get("hideOnClose").map(String::as_str)), (Some("dark"), Some("on")));
    }

    #[test]
    fn satu_akun_rusak_tidak_menutup_akun_lain() {
        let list = |names: &[&str]| names.iter().map(|n| crate::account::Account { email: n.to_string(), server: "https://a.test".parse().unwrap(), mail: None }).collect::<Vec<_>>();
        let open = |a: crate::account::Account| if a.email == "rusak" { Err("database rusak".to_string()) } else { Ok(Some(a.email)) };
        assert_eq!(super::open_all(list(&["rusak", "b"]), open), Ok((vec!["b".to_string()], Some("Akun rusak tidak bisa dibuka: database rusak".into()))));
        assert_eq!(super::open_all(list(&["rusak"]), open), Err("database rusak".into()));
        assert_eq!(super::open_all(list(&["a"]), open), Ok((vec!["a".to_string()], None)));
    }

    #[test]
    fn template_disimpan_seperti_tanda_tangan() {
        let besar = "x".repeat(200_000);
        for key in ["signatures", "templates"] {
            assert_eq!(check_setting(key, &besar), Ok(()), "{key}");
            assert!(check_setting(key, &"x".repeat(1_000_001)).is_err());
        }
        assert!(check_setting("signature", &besar).is_err());
        assert!(check_setting("template", "[]").is_err());
        // Setiap setelan yang ditulis layar Pengaturan harus diterima.
        for key in ["signAlways", "keyLookup"] {
            assert_eq!(check_setting(key, "1"), Ok(()), "{key}");
            assert!(super::SETTING_KEYS.contains(&key));
        }
        let st = Store::memory().unwrap();
        st.set_meta("templates", "[]").unwrap();
        assert_eq!(stored_settings(&st).unwrap().get("templates").map(String::as_str), Some("[]"));
    }

    #[test]
    fn hanya_satu_impor_dalam_satu_waktu() {
        let first = super::pst_begin().unwrap();
        assert!(super::pst_begin().is_err());
        drop(first);
        assert!(super::pst_begin().is_ok());
    }

    #[test]
    fn nama_lampiran_tidak_bisa_keluar_folder() {
        assert_eq!(safe_name("../../.zshrc"), "zshrc");
        assert_eq!(safe_name("a/b\\c.pdf"), "abc.pdf");
        assert_eq!(safe_name(".."), "lampiran");
        assert_eq!(safe_name("faktur\u{202e}fdp.app"), "fakturfdp.app");
    }

    #[test]
    fn berkas_dari_ui_disimpan_dengan_nama_aman_tanpa_menimpa() {
        use super::{save_base64, MAX_SAVE_BYTES};
        let dir = tempfile::tempdir().unwrap();
        let first = save_base64(dir.path(), "../kontak.vcf", "YWJj").unwrap();
        let second = save_base64(dir.path(), "../kontak.vcf", "ZGVm").unwrap();
        assert_eq!(first, dir.path().join("kontak.vcf"));
        assert_eq!(second, dir.path().join("1-kontak.vcf"));
        assert_eq!(std::fs::read(&first).unwrap(), b"abc");
        assert_eq!(std::fs::read(&second).unwrap(), b"def");
        assert!(save_base64(dir.path(), "a", "bukan base64!").is_err());
        assert!(save_base64(dir.path(), "a", &"A".repeat(MAX_SAVE_BYTES * 4 / 3 + 9)).is_err());
    }

    #[test]
    fn berkas_dari_email_ditandai_dari_internet() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.command");
        write_download(&path, b"isi").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"isi");
        #[cfg(target_os = "macos")]
        assert!(String::from_utf8(xattr::get(&path, "com.apple.quarantine").unwrap().unwrap()).unwrap().starts_with("0081;"));
        #[cfg(target_os = "windows")]
        assert!(std::fs::read_to_string(format!("{}:Zone.Identifier", path.display())).unwrap().contains("ZoneId=3"));
    }
}

#[tauri::command]
pub fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Izin notifikasi dari sistem operasi, lihat `mac_notify::permission`. `None` bila tidak bisa diketahui.
/// `ask`: tampilkan pertanyaan izin kalau belum pernah dijawab.
#[tauri::command]
pub async fn notification_permission(ask: bool) -> Option<&'static str> {
    #[cfg(target_os = "macos")]
    {
        if ask {
            crate::mac_notify::ask();
        }
        crate::mac_notify::permission().await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = ask;
        None
    }
}

/// Membuka halaman notifikasi di pengaturan sistem. Alamat ini tetap, bukan dari UI.
#[tauri::command]
pub fn open_notification_settings(app: AppHandle) -> Result<(), String> {
    let target = if cfg!(target_os = "macos") {
        "x-apple.systempreferences:com.apple.Notifications-Settings.extension"
    } else if cfg!(target_os = "windows") {
        "ms-settings:notifications"
    } else {
        return Err("Buka pengaturan notifikasi dari sistem operasi Anda.".into());
    };
    app.opener().open_url(target, None::<&str>).map_err(|e| e.to_string())
}
