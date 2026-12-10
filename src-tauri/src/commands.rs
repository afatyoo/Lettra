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
use crate::{accounts, auth, calendar, contact_tools, invitation, reminders, contacts, discovery, folders, identity, jmap, labels, recurrence, sanitize, search, sieve_remote, sync};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_notification::NotificationExt;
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
    db.mailbox_by_role("inbox").ok().flatten().map(|m| m.unread).unwrap_or(0)
}

/// Apakah jendela harus disembunyikan saat ditutup (setelan akun aktif).
pub fn hide_on_close(state: &AppState) -> bool {
    let Ok(a) = active(state) else { return false };
    let nilai = a.db.lock().unwrap_or_else(|p| p.into_inner()).meta("hideOnClose").ok().flatten();
    crate::desktop::should_hide(nilai.as_deref())
}

/// Ambil email yang baru dinotifikasi bila masih dalam 120 detik, sekaligus menghapus catatannya.
pub fn take_recent_notification(state: &AppState) -> Option<(String, String)> {
    let aktif = active(state).ok()?;
    let (record, email) = {
        let db = a_db(&aktif);
        let record = db.meta("lastNotifiedEmail").ok().flatten();
        if record.is_some() {
            let _ = db.remove_meta("lastNotifiedEmail");
        }
        let id = record
            .as_deref()
            .and_then(|r| crate::desktop::recent_notification(r, chrono::Utc::now()));
        let email = id.as_deref().and_then(|id| db.email(id).ok().flatten());
        (record, email)
    };
    let _ = record;
    let email = email?;
    let mailbox = email.mailbox_ids.first().cloned().unwrap_or_default();
    Some((email.id, mailbox))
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

fn account_count(app: &AppHandle) -> usize {
    lock(&app.state::<AppState>().accounts).len()
}

#[derive(Serialize, Clone)]
pub struct AccountInfo {
    email: String,
    server: String,
}

fn info(a: &Active) -> AccountInfo {
    AccountInfo { email: a.account.email.clone(), server: a.account.server.to_string().trim_end_matches('/').to_string() }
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
}

#[derive(Serialize)]
pub struct Snapshot {
    folders: Vec<Mailbox>,
    emails: Vec<Email>,
    outbox: Vec<Pending>,
    addresses: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    html: String,
    text: String,
    links: Vec<String>,
    has_remote: bool,
    attachments: Vec<Attachment>,
    message_id: String,
    receipt_requested: bool,
    unsubscribe: Option<Unsubscribe>,
    link_pairs: Vec<sanitize::LinkPair>,
    invitations: Vec<invitation::InvitationInfo>,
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

fn status(app: &AppHandle, error: Option<&Error>) {
    let s = match error {
        None => Status::default(),
        Some(e) => Status { offline: matches!(e, Error::Offline(_)), need_login: *e == Error::Unauthorized, message: Some(e.to_string()) },
    };
    let _ = app.emit("status", s);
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
        // Kegagalan buku alamat tidak boleh menutupi hasil email.
        let contact_problem = contacts::sync(&s, &a.db).await.err().map(|e| e.to_string());
        let calendar_problem = calendar::sync(&s, &a.db).await.err().map(|e| e.to_string());
        let identity_problem = identity::sync(&s, &a.db).await.err().map(|e| e.to_string());
        Ok::<_, Error>((problems, fresh, contact_problem, calendar_problem, identity_problem))
    }
    .await;
    let tampil = is_current(app, &a.account.email);
    match result {
        Ok((problems, fresh, contact_problem, calendar_problem, identity_problem)) => {
            notify(app, a, &fresh);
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

/// Refresh akun IMAP/POP3: kirim antrean (aksi dan email keluar), lalu sinkron.
/// Dipanggil dari `refresh`, yang sudah memegang kunci `busy`.
async fn refresh_mail(app: &AppHandle, a: &Active) {
    let result = async {
        let conf = a.mail().cloned().ok_or_else(|| Error::Rejected("Bukan akun IMAP".into()))?;
        let password = a.password()?;
        if a.is_ews() {
            let (problems, fresh, more) = crate::ews::refresh(&a.db, &conf, &password).await?;
            if more {
                let state = app.state::<AppState>();
                let found = lock(&state.accounts).iter().find(|x| x.account.email == a.account.email).cloned();
                if let Some(next) = found {
                    kick(app, next);
                }
            }
            return Ok((problems, fresh));
        }
        if a.is_pop3() {
            let (problems, fresh, more) = crate::pop3::refresh(&a.db, &conf, &password, &a.account.email).await?;
            if more {
                // Masih ada email yang belum diunduh: lanjut di latar setelah putaran ini.
                let state = app.state::<AppState>();
                let found = lock(&state.accounts).iter().find(|x| x.account.email == a.account.email).cloned();
                if let Some(next) = found {
                    kick(app, next);
                }
            }
            return Ok((problems, fresh));
        }
        let mut s = a.imap().await?;
        let problems = crate::imap::flush(&mut s, &a.db, &conf, &password).await?;
        let fresh = crate::imap::sync(&mut s, &a.db).await?;
        Ok::<_, Error>((problems, fresh))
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
        n => ("Lettra".to_string(), format!("{n} email baru")),
    };
    let title = if account_count(app) > 1 { format!("{} · {title}", a.account.email) } else { title };
    let _ = app.notification().builder().title(title).body(body).show();
    let record = json!({ "id": first_id, "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true) });
    let _ = a.db.lock().unwrap_or_else(|p| p.into_inner()).set_meta("lastNotifiedEmail", &record.to_string());
}

fn kick(app: &AppHandle, a: Arc<Active>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move { refresh(&app, &a).await });
}

/// Push dari server, dan cek berkala 5 menit sebagai cadangan.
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
            while let Ok(Some(chunk)) = stream.chunk().await {
                if String::from_utf8_lossy(&chunk).contains("event: state") {
                    refresh(&app, &a).await;
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(wait)).await;
        wait = (wait * 2).min(300);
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
    let tasks = vec![
        tauri::async_runtime::spawn(timer_loop(app.clone(), a.clone())),
        tauri::async_runtime::spawn(reminder_loop(app.clone(), a.clone())),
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
    start_account(&app, &state, a.clone());
    *lock(&state.current) = Some(email);
    status(&app, None);
    Ok(info(&a))
}

/// Keluarkan satu akun. Mengembalikan akun yang terpilih sesudahnya, bila masih ada.
#[tauri::command]
pub async fn account_remove(app: AppHandle, state: State<'_, AppState>, email: String) -> Result<Option<AccountInfo>, String> {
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
    for account in f.accounts.clone() {
        if let Some(a) = account::open_saved(&dir, account)? {
            start_account(&app, &state, a);
        }
    }
    let terbuka: Vec<String> = lock(&state.accounts).iter().map(|a| a.account.email.clone()).collect();
    let pilih = f.current.filter(|c| terbuka.contains(c)).or_else(|| terbuka.first().cloned());
    *lock(&state.current) = pilih;
    Ok(active(&state).ok().map(|a| info(&a)))
}

/// Keluarkan akun yang sedang dipilih saja.
#[tauri::command]
pub async fn logout(app: AppHandle, state: State<'_, AppState>) -> Result<Option<AccountInfo>, String> {
    let a = active(&state)?;
    account_remove(app, state, a.account.email.clone()).await
}

#[tauri::command]
pub fn snapshot(state: State<'_, AppState>, mailbox: Option<String>, starred: bool, limit: Option<u32>) -> Result<Snapshot, String> {
    let a = active(&state)?;
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    let folders = db.mailboxes()?;
    let mailbox = mailbox.or_else(|| folders.iter().find(|f| f.role.as_deref() == Some("inbox")).map(|f| f.id.clone()));
    // Batas tampilan bisa dinaikkan lewat "Muat email lama"; dijaga supaya tidak kebesaran.
    let limit = limit.unwrap_or(500).clamp(50, 20_000) as usize;
    let emails = match (starred, mailbox) {
        (true, _) => db.flagged(limit)?,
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
    Ok(Snapshot { folders, emails, outbox, addresses })
}

/// Baris Kotak Keluar: email, serta kontak dan acara yang menunggu dikirim.
fn outbox_row(o: crate::store::Op) -> Option<Pending> {
    let text = |k: &str| o.payload[k].as_str().unwrap_or_default().to_string();
    let (kind, to, subject) = match o.kind.as_str() {
        "send" => ("email", text("to"), text("subject")),
        "contact_save" => ("kontak", String::new(), text("name")),
        "contact_delete" => ("kontak", String::new(), "Hapus kontak".to_string()),
        "event_save" => ("acara", String::new(), text("title")),
        "event_delete" => ("acara", String::new(), "Hapus acara".to_string()),
        _ => return None,
    };
    Some(Pending { id: o.id, to, subject, error: o.error.clone(), kind: kind.into() })
}

#[tauri::command]
pub async fn sync_now(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    refresh(&app, &*active(&state)?).await;
    Ok(())
}

#[tauri::command]
pub async fn open_email(state: State<'_, AppState>, id: String, allow_remote: bool) -> Result<Opened, String> {
    let a = active(&state)?;
    let cached = a.db.lock().unwrap_or_else(|p| p.into_inner()).body(&id)?;
    let body = match cached {
        Some(b) => b,
        None if a.is_pop3() => crate::pop3::body(&a.db, &id)?,
        None if a.is_ews() => crate::ews::body(&a.ews()?, &a.db, &id).await?,
        None if a.mail().is_some() => {
            let mut s = a.imap().await?;
            let b = crate::imap::body(&mut s, &a.db, &id).await?;
            b
        }
        None => {
            let s = a.session().await?;
            sync::body(Some(&s), &a.db, &id).await?
        }
    };
    let html = sanitize::clean(&body.html, allow_remote);
    let html = sanitize::resolve_cid(&html, &body.inline);
    let has_remote = sanitize::clean(&body.html, true) != sanitize::clean(&body.html, false);
    let links = sanitize::links(&html);
    let link_pairs = sanitize::link_pairs(&html);
    let invitations = read_invitations(&a, &body.attachments).await;
    Ok(Opened {
        invitations,
        links,
        has_remote,
        html,
        text: body.text,
        attachments: body.attachments,
        message_id: body.message_id,
        receipt_requested: body.receipt_requested,
        unsubscribe: body.unsubscribe,
        link_pairs,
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

/// Kartu undangan untuk setiap lampiran `.ics`. Gagal per lampiran, tidak menggagalkan email.
async fn read_invitations(a: &Active, attachments: &[Attachment]) -> Vec<invitation::InvitationInfo> {
    let list: Vec<&Attachment> = attachments.iter().filter(|x| invitation::is_calendar(&x.mime, &x.name)).take(5).collect();
    // Akun IMAP/POP3 tidak punya kalender di server.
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
pub fn action(app: AppHandle, state: State<'_, AppState>, kind: String, id: String, value: Option<bool>, mailbox: Option<String>) -> Result<(), String> {
    if !["flag", "seen", "move", "destroy"].contains(&kind.as_str()) || (kind == "move" && mailbox.is_none()) {
        return Err("Aksi tidak valid".into());
    }
    let a = active(&state)?;
    let payload: Value = json!({ "id": id, "value": value, "mailbox": mailbox });
    {
        let mut db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        ops::apply_local(&mut db, &kind, &payload)?;
        db.push_op(&kind, &payload)?;
    }
    let _ = app.emit("changed", ());
    kick(&app, a);
    Ok(())
}

#[tauri::command]
pub fn send_email(app: AppHandle, state: State<'_, AppState>, mut message: Outgoing) -> Result<(), String> {
    let a = active(&state)?;
    let to = [&message.to, &message.cc, &message.bcc];
    let mut count = 0;
    for list in to {
        count += ops::parse_addresses(list)?.len();
    }
    if count == 0 {
        return Err("Isi dulu penerimanya".into());
    }
    let domain = a.account.email.split('@').nth(1).unwrap_or("lettra.local");
    message.message_id = format!("{}@{domain}", auth::pkce::random_token());
    message.html = sanitize::clean(&message.html, true);
    let mut payload = serde_json::to_value(&message).map_err(|e| e.to_string())?;
    if a.mail().is_some() {
        payload["account"] = json!(a.account.email);
        if message.hold_seconds > 0 {
            let at = chrono::Utc::now() + chrono::Duration::seconds(message.hold_seconds as i64);
            payload["sendAfter"] = json!(at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
            // Refresh lagi saat waktunya tiba.
            let (app2, a2, wait) = (app.clone(), a.clone(), message.hold_seconds as u64 + 1);
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_secs(wait)).await;
                refresh(&app2, &a2).await;
            });
        }
    }
    a.db.lock().unwrap_or_else(|p| p.into_inner()).push_op("send", &payload)?;
    let _ = app.emit("changed", ());
    kick(&app, a);
    Ok(())
}

#[tauri::command]
pub fn outbox_action(app: AppHandle, state: State<'_, AppState>, id: i64, retry: bool) -> Result<(), String> {
    let a = active(&state)?;
    {
        let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        if retry {
            db.clear_op_error(id)?;
        } else {
            // Kontak atau acara yang dibuang: perubahan lokalnya dibatalkan lewat sync ulang penuh.
            if let Some(op) = db.ops()?.into_iter().find(|o| o.id == id) {
                if ops::PIM_KINDS.contains(&op.kind.as_str()) {
                    db.remove_meta(ops::state_key(&op.kind))?;
                }
            }
            db.delete_op(id)?;
        }
    }
    let _ = app.emit("changed", ());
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
pub async fn save_draft(state: State<'_, AppState>, draft: DraftInput) -> Result<String, String> {
    let a = active(&state)?;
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
pub async fn discard_draft(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let a = active(&state)?;
    if a.is_pop3() {
        return Ok(());
    }
    if a.is_ews() {
        crate::ews::delete_items(&a.ews()?, &[id.clone()]).await?;
        a.db.lock().unwrap_or_else(|p| p.into_inner()).delete_emails(&[id])?;
        return Ok(());
    }
    if a.mail().is_some() {
        let mut s = a.imap().await?;
        crate::smtp::destroy_draft(&mut s, &a.db, &id).await?;
        a.db.lock().unwrap_or_else(|p| p.into_inner()).delete_emails(&[id])?;
        return Ok(());
    }
    let s = a.session().await?;
    ops::draft_destroy(&s, &id).await.map_err(|e| e.to_string())
}

/// Isi satu percakapan, lintas folder. Tanpa koneksi memakai cache.
#[tauri::command]
pub async fn thread_emails(state: State<'_, AppState>, thread_id: String) -> Result<Vec<Email>, String> {
    let a = active(&state)?;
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
pub async fn load_older(app: AppHandle, state: State<'_, AppState>, mailbox: String) -> Result<usize, String> {
    let a = active(&state)?;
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

#[tauri::command]
pub async fn search(state: State<'_, AppState>, query: String) -> Result<Vec<Email>, String> {
    let a = active(&state)?;
    if a.is_pop3() || a.is_ews() {
        let f = crate::search::SearchFilter { text: query, ..Default::default() };
        let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        let boxes = db.mailboxes()?;
        return Ok(db.recent(5000)?.into_iter().filter(|m| crate::search::matches_local(&f, m, &boxes)).take(100).collect());
    }
    if a.mail().is_some() {
        let mut s = a.imap().await?;
        let found = crate::imap::search(&mut s, &a.db, &query).await?;
        return Ok(found);
    }
    let s = a.session().await?;
    Ok(sync::search(&s, &a.db, &query).await?)
}

fn safe_name(name: &str) -> String {
    let cleaned: String = name.chars().filter(|c| !c.is_control() && !"/\\:*?\"<>|".contains(*c)).collect();
    let cleaned = cleaned.trim().trim_start_matches('.').chars().take(180).collect::<String>();
    if cleaned.is_empty() { "lampiran".into() } else { cleaned }
}

/// Nama berkas yang belum dipakai di folder itu, mis. `laporan.pdf`, `1-laporan.pdf`.
fn unique_download_path(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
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
pub async fn save_attachment(app: AppHandle, state: State<'_, AppState>, email_id: String, blob_id: String) -> Result<String, String> {
    let a = active(&state)?;
    let body = a.db.lock().unwrap_or_else(|p| p.into_inner()).body(&email_id)?.ok_or("Email belum dibuka")?;
    let att = body.attachments.into_iter().find(|x| x.blob_id == blob_id).ok_or("Lampiran tidak ditemukan")?;
    let data = download_blob(&a, &att.blob_id, &safe_name(&att.name), &att.mime).await?;
    let dir = app.path().download_dir().map_err(|e| e.to_string())?;
    let path = unique_download_path(&dir, &safe_name(&att.name));
    std::fs::write(&path, data).map_err(|e| e.to_string())?;
    let _ = app.opener().reveal_item_in_dir(&path);
    Ok(path.display().to_string())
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
pub fn action_bulk(app: AppHandle, state: State<'_, AppState>, kind: String, ids: Vec<String>, value: Option<bool>, mailbox: Option<String>) -> Result<(), String> {
    bulk::validate_bulk(&kind, &ids, mailbox.as_deref())?;
    let a = active(&state)?;
    {
        let mut db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        bulk::apply_bulk_local(&mut db, &kind, &ids, value, mailbox.as_deref())?;
    }
    let _ = app.emit("changed", ());
    kick(&app, a);
    Ok(())
}

#[tauri::command]
pub async fn mark_folder_read(app: AppHandle, state: State<'_, AppState>, mailbox: String) -> Result<u32, String> {
    let a = active(&state)?;
    if a.mail().is_some() {
        let (total, ids) = {
            let mut db = a.db.lock().unwrap_or_else(|p| p.into_inner());
            let unread: Vec<Email> = db.emails_in(&mailbox, 1_000_000)?.into_iter().filter(|m| m.unread).map(|mut m| { m.unread = false; m.keywords.push("$seen".into()); m }).collect();
            db.upsert_emails(&unread)?;
            (unread.len() as u32, unread.into_iter().map(|m| m.id).collect::<Vec<_>>())
        };
        if a.is_ews() {
            crate::ews::mark_all_read(&a.ews()?, &ids).await?;
        } else if !a.is_pop3() {
            let mut s = a.imap().await?;
            crate::imap::flag_all(&mut s, &mailbox, "\\Seen").await?;
        }
        let _ = app.emit("changed", ());
        return Ok(total);
    }
    let s = a.session().await?;
    let total = crate::mail_remote::mark_folder_read(&s, &mailbox).await?;
    sync::run(&s, &a.db).await?;
    let _ = app.emit("changed", ());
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
pub fn identities(state: State<'_, AppState>) -> Result<Vec<Identity>, String> {
    let a = active(&state)?;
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
        reply_to: String::new(),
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

/// Batalkan pengiriman tertunda terakhir.
#[tauri::command]
pub async fn undo_send(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    let a = active(&state)?;
    if a.mail().is_some() {
        // Email tertunda masih di antrean lokal: cukup dibuang sebelum waktunya.
        let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        let held = db.ops()?.into_iter().rev().find(|o| o.kind == "send" && o.error.is_none() && !crate::imap::due(o));
        let op = held.ok_or("Tidak ada pengiriman yang bisa dibatalkan")?;
        db.delete_op(op.id)?;
        drop(db);
        let _ = app.emit("changed", ());
        return Ok(op.payload.to_string());
    }
    let s = a.session().await?;
    let draft = ops::undo_held(&s, &a.db).await?;
    sync::run(&s, &a.db).await?;
    let _ = app.emit("changed", ());
    Ok(draft)
}

/// Kirim tanda baca untuk satu email.
#[tauri::command]
pub async fn send_receipt(app: AppHandle, state: State<'_, AppState>, email_id: String) -> Result<(), String> {
    let a = active(&state)?;
    let s = a.session().await?;
    ops::send_mdn(&s, &a.db, &email_id).await?;
    sync::run(&s, &a.db).await?;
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
    mime: String,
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

/// Isi lampiran dari server, untuk akun apa pun: JMAP (blob), IMAP (`imap:`), atau POP3 (`pop:`).
async fn download_blob(a: &Active, blob_id: &str, name: &str, mime: &str) -> Result<Vec<u8>, String> {
    if let Some(rest) = blob_id.strip_prefix("pop:") {
        let (id, n) = rest.rsplit_once(':').ok_or("Lampiran tidak ditemukan")?;
        let raw = crate::pop3::raw(&a.db, id)?;
        let index: usize = n.parse().map_err(|_| "Lampiran tidak ditemukan")?;
        return crate::mime::attachment(&raw, index).map(|x| x.2).ok_or_else(|| "Lampiran tidak ditemukan".into());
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
pub async fn save_eml(app: AppHandle, state: State<'_, AppState>, email_id: String) -> Result<String, String> {
    let a = active(&state)?;
    let data = raw_email(&a, &email_id).await?;
    let dir = app.path().download_dir().map_err(|e| e.to_string())?;
    let subject = subject_of(&a, &email_id);
    let base = if subject.trim().is_empty() { "email".to_string() } else { safe_name(&subject) };
    let path = unique_download_path(&dir, &format!("{base}.eml"));
    std::fs::write(&path, data).map_err(|e| e.to_string())?;
    let _ = app.opener().reveal_item_in_dir(&path);
    Ok(path.display().to_string())
}

#[tauri::command]
pub async fn email_source(state: State<'_, AppState>, email_id: String) -> Result<EmailSource, String> {
    let a = active(&state)?;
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
pub async fn save_all_attachments(app: AppHandle, state: State<'_, AppState>, email_id: String) -> Result<SaveAll, String> {
    let a = active(&state)?;
    let body = a.db.lock().unwrap_or_else(|p| p.into_inner()).body(&email_id)?.ok_or("Email belum dibuka")?;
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
        if std::fs::write(&path, data).is_ok() {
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
pub async fn attachment_preview(state: State<'_, AppState>, email_id: String, blob_id: String) -> Result<Preview, String> {
    let a = active(&state)?;
    let body = a.db.lock().unwrap_or_else(|p| p.into_inner()).body(&email_id)?.ok_or("Email belum dibuka")?;
    let att = body.attachments.into_iter().find(|x| x.blob_id == blob_id).ok_or("Lampiran tidak ditemukan")?;
    let kind = preview_kind(&att.mime, att.size);
    if kind == "none" {
        return Ok(Preview { kind: kind.into(), mime: att.mime, data: String::new() });
    }
    let data = download_blob(&a, &att.blob_id, &safe_name(&att.name), &att.mime).await?;
    let isi = if kind == "image" {
        use base64::{Engine, engine::general_purpose::STANDARD};
        format!("data:{};base64,{}", att.mime, STANDARD.encode(&data))
    } else {
        String::from_utf8_lossy(&data).to_string()
    };
    Ok(Preview { kind: kind.into(), mime: att.mime, data: isi })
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
pub fn trusted_senders(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let a = active(&state)?;
    Ok(trusted_of(&a))
}

#[tauri::command]
pub fn trust_sender(state: State<'_, AppState>, email: String, trusted: bool) -> Result<Vec<String>, String> {
    let alamat = email.trim().to_lowercase();
    let valid = alamat.split_once('@').is_some_and(|(u, d)| !u.is_empty() && !d.is_empty() && !alamat.contains(char::is_whitespace));
    if !valid {
        return Err("Alamat email tidak valid".into());
    }
    let a = active(&state)?;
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

fn folder_names(a: &Active) -> Vec<String> {
    a.db.lock()
        .unwrap_or_else(|p| p.into_inner())
        .mailboxes()
        .map(|list| list.into_iter().map(|m| m.name).collect())
        .unwrap_or_default()
}

fn junk_folder_name(a: &Active) -> Option<String> {
    a.db.lock()
        .unwrap_or_else(|p| p.into_inner())
        .mailbox_by_role("junk")
        .ok()
        .flatten()
        .map(|m| m.name)
}

fn require_sieve(s: &jmap::Session) -> Result<(), String> {
    if s.supports(jmap::SIEVE) {
        Ok(())
    } else {
        Err("Server tidak mendukung aturan di server.".into())
    }
}

#[tauri::command]
pub async fn sieve_get(state: State<'_, AppState>) -> Result<SieveState, String> {
    let a = active(&state)?;
    let s = a.session().await?;
    require_sieve(&s)?;
    sieve_remote::load(&s).await
}

#[tauri::command]
pub async fn sieve_save(state: State<'_, AppState>, rules: Vec<Rule>, replace_active: bool) -> Result<(), String> {
    let a = active(&state)?;
    let s = a.session().await?;
    require_sieve(&s)?;
    sieve_remote::save(&s, &rules, &folder_names(&a), replace_active).await
}

#[tauri::command]
pub async fn sieve_block_sender(app: AppHandle, state: State<'_, AppState>, email: String) -> Result<(), String> {
    let a = active(&state)?;
    let s = a.session().await?;
    require_sieve(&s)?;
    sieve_remote::block_sender(&s, &email, &folder_names(&a), junk_folder_name(&a).as_deref()).await?;
    let _ = app.emit("changed", ());
    Ok(())
}

#[tauri::command]
pub async fn quota(state: State<'_, AppState>) -> Result<Vec<QuotaInfo>, String> {
    let a = active(&state)?;
    let s = a.session().await?;
    if !s.supports(jmap::QUOTA) {
        return Ok(Vec::new());
    }
    let r = s.call("Quota/get", json!({ "ids": Value::Null })).await?;
    Ok(crate::quota::parse_quota(&r))
}

fn labels_of(a: &Active) -> Vec<LabelDef> {
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    db.meta("labels")
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<Vec<LabelDef>>(&raw).ok())
        .unwrap_or_default()
}

fn write_labels(a: &Active, list: &[LabelDef]) -> Result<(), String> {
    let raw = serde_json::to_string(list).map_err(|e| e.to_string())?;
    a.db.lock().unwrap_or_else(|p| p.into_inner()).set_meta("labels", &raw)
}

#[tauri::command]
pub fn labels(state: State<'_, AppState>) -> Result<Vec<LabelDef>, String> {
    let a = active(&state)?;
    Ok(labels_of(&a))
}

#[tauri::command]
pub fn label_save(state: State<'_, AppState>, name: String, color: String) -> Result<LabelDef, String> {
    let a = active(&state)?;
    labels::validate_label(&name, &color)?;
    let mut list = labels_of(&a);
    if list.len() >= labels::max_labels() {
        return Err(format!("Paling banyak {} label", labels::max_labels()));
    }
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
    let existing = list.iter().find(|l| l.id == slug).cloned().ok_or("Label tidak ada")?;
    let warna = color.unwrap_or(existing.color);
    labels::validate_label(&name, &warna)?;
    let updated = LabelDef { id: existing.id, name: name.trim().to_string(), color: warna };
    for item in list.iter_mut() {
        if item.id == slug {
            *item = updated.clone();
        }
    }
    write_labels(&a, &list)?;
    Ok(updated)
}

#[tauri::command]
pub async fn label_delete(app: AppHandle, state: State<'_, AppState>, slug: String) -> Result<(), String> {
    let a = active(&state)?;
    let mut list = labels_of(&a);
    list.retain(|l| l.id != slug);
    write_labels(&a, &list)?;
    // Bersihkan keyword di server, lalu di cache.
    {
        let s = a.session().await?;
        let key = format!("$label-{slug}");
        let r = s.call("Email/query", json!({ "filter": { "hasKeyword": key }, "limit": 1000 })).await?;
        for chunk in bulk::chunk_ids(&bulk_ids(&r["ids"]), bulk::CHUNK) {
            let mut update = serde_json::Map::new();
            for id in &chunk {
                update.insert(id.clone(), json!({ format!("keywords/{key}"): Value::Null }));
            }
            if !update.is_empty() {
                s.call("Email/set", json!({ "update": update })).await.ok();
            }
        }
    }
    let a2 = active(&state)?;
    let cached: Vec<Email> = a2.db.lock().unwrap_or_else(|p| p.into_inner()).emails_with_keyword(&slug, 5000)?;
    for mail in cached {
        let _ = a2.db.lock().unwrap_or_else(|p| p.into_inner()).set_keyword(&mail.id, &format!("$label-{slug}"), false);
    }
    let _ = app.emit("changed", ());
    Ok(())
}

fn bulk_ids(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

#[tauri::command]
pub fn label_apply(app: AppHandle, state: State<'_, AppState>, ids: Vec<String>, slug: String, value: bool) -> Result<(), String> {
    if ids.is_empty() {
        return Err("Tidak ada email yang dipilih".into());
    }
    let a = active(&state)?;
    {
        let mut db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        for id in &ids {
            let payload = json!({ "id": id, "label": slug, "value": value });
            ops::apply_local(&mut db, "label", &payload)?;
            db.push_op("label", &payload)?;
        }
    }
    let _ = app.emit("changed", ());
    kick(&app, a);
    Ok(())
}

#[tauri::command]
pub async fn search_advanced(app: AppHandle, state: State<'_, AppState>, filter: SearchFilter) -> Result<Vec<Email>, String> {
    let a = active(&state)?;
    let mailboxes = { a.db.lock().unwrap_or_else(|p| p.into_inner()).mailboxes()? };
    if a.mail().is_some() {
        let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
        return Ok(db.recent(5000)?.into_iter().filter(|m| search::matches_local(&filter, m, &mailboxes)).take(300).collect());
    }
    let jmap_filter = search::build_filter(&filter, &mailboxes)?;
    let s = a.session().await?;
    let r = s.call("Email/query", json!({ "filter": jmap_filter, "limit": 300 })).await?;
    let ids = bulk_ids(&r["ids"]);
    let found = sync::fetch_ids(&s, &a.db, &ids).await?;
    let _ = app.emit("changed", ());
    Ok(found)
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
    let item = SavedSearch { id: format!("s{}", list.len() + 1), name: nama.to_string(), query: query.trim().to_string() };
    list.push(item.clone());
    write_saved(&a, &list)?;
    Ok(item)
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

fn setting_on(a: &Active, key: &str, default: bool) -> bool {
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
    if a.mail().is_some() {
        let _id = if a.is_ews() {
            crate::ews::folder_op(&a.ews()?, &a.db, "rename", &id, &name).await?
        } else {
            let mut s = a.imap().await?;
            crate::imap::folder_op(&mut s, &a.db, "rename", &id, &name).await?
        };
        let _ = app.emit("changed", ());
        return Ok(());
    }
    let s = a.session().await?;
    crate::mail_remote::folder_rename(&s, &id, &name).await?;
    sync::mailboxes(&s, &a.db).await?;
    let _ = app.emit("changed", ());
    Ok(())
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
    if a.mail().is_some() {
        let _id = if a.is_ews() {
            crate::ews::folder_op(&a.ews()?, &a.db, "delete", &id, "").await?
        } else {
            let mut s = a.imap().await?;
            crate::imap::folder_op(&mut s, &a.db, "delete", &id, "").await?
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
    a.db.lock()
        .unwrap_or_else(|p| p.into_inner())
        .event(&id)?
        .ok_or_else(|| "Acara tidak ditemukan".to_string())
}

#[tauri::command]
pub fn event_save(app: AppHandle, state: State<'_, AppState>, input: EventInput) -> Result<Event, String> {
    let a = active(&state)?;
    let mut input = input;
    if input.organizer_email.trim().is_empty() {
        input.organizer_email = a.account.email.clone();
    }
    calendar::validate(&input)?;
    let id = queue_save(&a, "event_save", serde_json::to_value(&input).map_err(|e| e.to_string())?)?;
    let event = a.db.lock().unwrap_or_else(|p| p.into_inner()).event(&id)?.ok_or("Acara tidak ditemukan")?;
    let _ = app.emit("changed", ());
    kick(&app, a);
    Ok(event)
}

#[tauri::command]
pub fn event_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    let a = active(&state)?;
    queue_delete(&a, "event_save", "event_delete", &id)?;
    let _ = app.emit("changed", ());
    kick(&app, a);
    Ok(())
}

#[tauri::command]
pub async fn invitation_respond(app: AppHandle, state: State<'_, AppState>, blob_id: String, status: String) -> Result<Event, String> {
    let a = active(&state)?;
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
    let mut alerts = std::collections::HashMap::new();
    let mut occurrences = Vec::new();
    let from = now - chrono::Duration::minutes(2) - (now - last_check);
    for e in events.iter().filter(|e| !e.alerts.is_empty()) {
        alerts.insert(e.id.clone(), e.alerts.clone());
        // Pengingat paling jauh 7 hari sebelum mulai, jadi cari acara sampai 7 hari ke depan.
        occurrences.extend(recurrence::expand(e, from, now + chrono::Duration::days(8)));
    }
    let due = reminders::due_alerts(&occurrences, &alerts, last_check, now, &fired);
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
        let _ = app.notification().builder().title(title).body(reminders::body(&d)).show();
    }
}

async fn reminder_loop(app: AppHandle, a: Arc<Active>) {
    let stored = a.db.lock().unwrap_or_else(|p| p.into_inner()).meta(reminders::CHECK_KEY).ok().flatten();
    let stored = stored.and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok()).map(|d| d.with_timezone(&chrono::Utc));
    let mut last = reminders::start_from(stored, chrono::Utc::now());
    loop {
        let now = chrono::Utc::now();
        check_reminders(&app, &a, last, now);
        last = now;
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    contacts: bool,
    calendars: bool,
    vacation: bool,
    sieve: bool,
}

fn cached_caps(a: &Active) -> Option<Capabilities> {
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    let raw = db.meta("capabilities").ok().flatten()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    Some(Capabilities {
        contacts: v["contacts"].as_bool().unwrap_or(false),
        calendars: v["calendars"].as_bool().unwrap_or(false),
        vacation: v["vacation"].as_bool().unwrap_or(false),
        sieve: v["sieve"].as_bool().unwrap_or(false),
    })
}

/// Kapabilitas server. Tanpa koneksi memakai jawaban terakhir yang disimpan.
#[tauri::command]
pub async fn capabilities(state: State<'_, AppState>) -> Result<Capabilities, String> {
    let a = active(&state)?;
    if a.is_ews() {
        return Ok(Capabilities { contacts: true, calendars: true, vacation: true, sieve: false });
    }
    let caps = match a.session().await {
        Ok(s) => Capabilities {
            contacts: s.supports(jmap::CONTACTS),
            calendars: s.supports(jmap::CALENDARS),
            vacation: s.supports(jmap::VACATION),
            sieve: s.supports(jmap::SIEVE),
        },
        Err(_) => return Ok(cached_caps(&a).unwrap_or(Capabilities { contacts: false, calendars: false, vacation: false, sieve: false })),
    };
    let raw = json!({
        "contacts": caps.contacts,
        "calendars": caps.calendars,
        "vacation": caps.vacation,
        "sieve": caps.sieve,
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

/// Simpan kontak atau acara lewat antrean: terapkan di cache dulu, kirim saat tersambung.
/// Mengubah item yang masih sementara memperbarui antrean pembuatannya, bukan menambah aksi baru.
fn queue_save(a: &Active, kind: &str, input: Value) -> Result<String, String> {
    let given = input["id"].as_str().unwrap_or_default().to_string();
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
    ops::apply_local(&mut db, kind, &payload)?;
    db.push_op(kind, &payload)?;
    Ok(id)
}

/// Hapus lewat antrean. Item sementara cukup dibuang dari antrean dan cache.
fn queue_delete(a: &Active, save_kind: &str, delete_kind: &str, id: &str) -> Result<(), String> {
    let mut db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    let payload = json!({ "id": id });
    if id.starts_with("local-") {
        for o in db.ops()?.into_iter().filter(|o| o.kind == save_kind && o.payload["tempId"].as_str() == Some(id)) {
            db.delete_op(o.id)?;
        }
        return ops::apply_local(&mut db, delete_kind, &payload);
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
    queue_delete(&a, "contact_save", "contact_delete", &id)?;
    let _ = app.emit("changed", ());
    kick(&app, a);
    Ok(())
}

#[tauri::command]
pub async fn contacts_import_vcf(app: AppHandle, state: State<'_, AppState>, data_base64: String) -> Result<contact_tools::ImportResult, String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    if data_base64.len() > contact_tools::MAX_VCF_BYTES * 4 / 3 + 8 {
        return Err("Berkas paling besar 2 MB".into());
    }
    let data = STANDARD.decode(data_base64.trim()).map_err(|_| "Berkas tidak bisa dibaca".to_string())?;
    let a = active(&state)?;
    let s = a.session().await?;
    if !s.supports(jmap::CONTACTS) {
        return Err("Server tidak mendukung buku alamat".into());
    }
    let result = contact_tools::import_vcf(&s, &a.db, &contact_account(&s), data).await?;
    let _ = app.emit("changed", ());
    Ok(result)
}

#[tauri::command]
pub fn contacts_export_vcf(state: State<'_, AppState>, ids: Option<Vec<String>>) -> Result<String, String> {
    let a = active(&state)?;
    let list = a.db.lock().unwrap_or_else(|p| p.into_inner()).contacts(None)?;
    Ok(contact_tools::export(&list, ids.as_deref()))
}

#[tauri::command]
pub fn contacts_duplicates(state: State<'_, AppState>) -> Result<Vec<Vec<Contact>>, String> {
    let a = active(&state)?;
    let list = a.db.lock().unwrap_or_else(|p| p.into_inner()).contacts(None)?;
    let groups = contact_tools::find_duplicates(&list);
    Ok(groups
        .into_iter()
        .map(|ids| ids.iter().filter_map(|id| list.iter().find(|c| &c.id == id).cloned()).collect())
        .collect())
}

#[tauri::command]
pub async fn contacts_merge(app: AppHandle, state: State<'_, AppState>, primary_id: String, other_ids: Vec<String>) -> Result<Contact, String> {
    if primary_id.starts_with("local-") || other_ids.iter().any(|o| o.starts_with("local-")) {
        return Err("Tunggu sampai semua kontak terkirim ke server, lalu gabungkan".into());
    }
    let a = active(&state)?;
    let s = a.session().await?;
    let merged = contact_tools::merge_remote(&s, &a.db, &contact_account(&s), &primary_id, &other_ids).await?;
    let _ = app.emit("changed", ());
    Ok(merged)
}

/// Setelan yang disimpan per akun di tabel `meta`.
const SETTING_KEYS: [&str; 2] = ["signature", "signatures"];
const SETTING_MAX: usize = 500;
/// Kumpulan tanda tangan (JSON) boleh lebih panjang dari setelan biasa: logo yang sudah
/// diperkecil disimpan sebagai data URL di dalamnya.
const SIGNATURES_MAX: usize = 1_000_000;

#[tauri::command]
pub fn settings(state: State<'_, AppState>) -> Result<BTreeMap<String, String>, String> {
    let a = active(&state)?;
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    let mut out = BTreeMap::new();
    for key in SETTING_KEYS {
        if let Some(value) = db.meta(key)? {
            out.insert(key.to_string(), value);
        }
    }
    Ok(out)
}

#[tauri::command]
pub fn set_setting(state: State<'_, AppState>, key: String, value: String) -> Result<(), String> {
    match crate::desktop::validate_setting(&key, &value)? {
        true => {}
        false => {
            if !SETTING_KEYS.contains(&key.as_str()) {
                return Err("Setelan tidak dikenal".into());
            }
        }
    }
    let max = if key == "signatures" { SIGNATURES_MAX } else { SETTING_MAX };
    if value.chars().count() > max {
        return Err(format!("Setelan paling banyak {max} karakter"));
    }
    let a = active(&state)?;
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    if value.trim().is_empty() {
        db.remove_meta(&key)?;
    } else {
        db.set_meta(&key, &value)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::safe_name;

    #[test]
    fn nama_lampiran_tidak_bisa_keluar_folder() {
        assert_eq!(safe_name("../../.zshrc"), "zshrc");
        assert_eq!(safe_name("a/b\\c.pdf"), "abc.pdf");
        assert_eq!(safe_name(".."), "lampiran");
    }
}

#[tauri::command]
pub fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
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
