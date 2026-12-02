use crate::account::{self, Account, Active};
use crate::jmap::Error;
use crate::ops::{self, Outgoing};
use crate::calendar::{Calendar, Event, EventInput, Occurrence};
use crate::contacts::{Contact, ContactInput};
use crate::store::{Attachment, Email, Mailbox};
use crate::bulk;
use crate::identity::Identity;
use crate::vacation::Vacation;
use crate::{auth, calendar, contacts, discovery, folders, identity, jmap, ops, recurrence, sanitize, sync, vacation};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

#[derive(Default)]
pub struct AppState {
    active: Mutex<Option<Arc<Active>>>,
    tasks: Mutex<Vec<tauri::async_runtime::JoinHandle<()>>>,
}

#[derive(Serialize, Clone)]
pub struct AccountInfo {
    email: String,
    server: String,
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
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_data_dir().map_err(|e| e.to_string())
}

fn active(state: &AppState) -> Result<Arc<Active>, String> {
    lock(&state.active).clone().ok_or_else(|| "Belum masuk".into())
}

fn status(app: &AppHandle, error: Option<&Error>) {
    let s = match error {
        None => Status::default(),
        Some(e) => Status { offline: matches!(e, Error::Offline(_)), need_login: *e == Error::Unauthorized, message: Some(e.to_string()) },
    };
    let _ = app.emit("status", s);
}

/// Kirim antrean, lalu tarik perubahan dari server.
async fn refresh(app: &AppHandle, a: &Active) {
    let _busy = a.busy.lock().await;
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
    match result {
        Ok((problems, fresh, contact_problem, calendar_problem, identity_problem)) => {
            notify(app, a, &fresh);
            let shown = problems
                .first()
                .cloned()
                .or(contact_problem)
                .or(calendar_problem)
                .or(identity_problem)
                .map(Error::Rejected);
            status(app, shown.as_ref());
        }
        Err(e) => status(app, Some(&e)),
    }
    let _ = app.emit("changed", ());
}

fn notify(app: &AppHandle, a: &Active, fresh: &[Email]) {
    let inbox = a.db.lock().unwrap_or_else(|p| p.into_inner()).mailbox_by_role("inbox").ok().flatten();
    let Some(inbox) = inbox else { return };
    let new: Vec<&Email> = fresh.iter().filter(|m| m.unread && m.mailbox_ids.contains(&inbox.id)).collect();
    let (title, body) = match new.as_slice() {
        [] => return,
        [one] => (one.from_name.clone(), one.subject.clone()),
        many => ("Lettra".to_string(), format!("{} email baru", many.len())),
    };
    let _ = app.notification().builder().title(title).body(body).show();
}

fn kick(app: &AppHandle, a: Arc<Active>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move { refresh(&app, &a).await });
}

/// Push dari server, dan cek berkala 5 menit sebagai cadangan.
async fn push_loop(app: AppHandle, a: Arc<Active>) {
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
        tokio::time::sleep(Duration::from_secs(300)).await;
    }
}

fn stop(state: &AppState) {
    for t in lock(&state.tasks).drain(..) {
        t.abort();
    }
    *lock(&state.active) = None;
}

fn start(app: &AppHandle, state: &AppState, a: Arc<Active>) -> AccountInfo {
    stop(state);
    let info = AccountInfo { email: a.account.email.clone(), server: a.account.server.to_string().trim_end_matches('/').to_string() };
    *lock(&state.active) = Some(a.clone());
    let mut tasks = lock(&state.tasks);
    tasks.push(tauri::async_runtime::spawn(timer_loop(app.clone(), a.clone())));
    tasks.push(tauri::async_runtime::spawn(push_loop(app.clone(), a)));
    info
}

#[tauri::command]
pub async fn login(app: AppHandle, state: State<'_, AppState>, email: String, server: Option<String>) -> Result<AccountInfo, String> {
    let email = email.trim().to_ascii_lowercase();
    let url = discovery::discover(&email, server.as_deref()).await?;
    let tokens = auth::flow::login(&url, &email, |link| app.opener().open_url(link, None::<&str>).map_err(|e| e.to_string())).await?;
    let a = account::sign_in(&data_dir(&app)?, Account { email, server: url }, tokens)?;
    Ok(start(&app, &state, a))
}

#[tauri::command]
pub async fn restore(app: AppHandle, state: State<'_, AppState>) -> Result<Option<AccountInfo>, String> {
    if let Ok(a) = active(&state) {
        return Ok(Some(AccountInfo { email: a.account.email.clone(), server: a.account.server.to_string().trim_end_matches('/').to_string() }));
    }
    Ok(account::restore(&data_dir(&app)?)?.map(|a| start(&app, &state, a)))
}

#[tauri::command]
pub async fn logout(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let a = active(&state)?;
    stop(&state);
    account::sign_out(&data_dir(&app)?, &a.account.email)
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
        .filter(|o| o.kind == "send")
        .map(|o| Pending {
            id: o.id,
            to: o.payload["to"].as_str().unwrap_or_default().to_string(),
            subject: o.payload["subject"].as_str().unwrap_or_default().to_string(),
            error: o.error,
        })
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
        None => {
            let s = a.session().await?;
            sync::body(Some(&s), &a.db, &id).await?
        }
    };
    let html = sanitize::clean(&body.html, allow_remote);
    let html = sanitize::resolve_cid(&html, &body.inline);
    let has_remote = sanitize::clean(&body.html, true) != sanitize::clean(&body.html, false);
    Ok(Opened {
        links: sanitize::links(&html),
        has_remote,
        html,
        text: body.text,
        attachments: body.attachments,
        message_id: body.message_id,
        receipt_requested: body.receipt_requested,
    })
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
    let payload = serde_json::to_value(&message).map_err(|e| e.to_string())?;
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

#[tauri::command]
pub async fn load_older(app: AppHandle, state: State<'_, AppState>, mailbox: String) -> Result<usize, String> {
    let a = active(&state)?;
    let s = a.session().await?;
    let n = sync::older(&s, &a.db, &mailbox).await?;
    let _ = app.emit("changed", ());
    Ok(n)
}

#[tauri::command]
pub async fn search(state: State<'_, AppState>, query: String) -> Result<Vec<Email>, String> {
    let a = active(&state)?;
    let s = a.session().await?;
    Ok(sync::search(&s, &a.db, &query).await?)
}

fn safe_name(name: &str) -> String {
    let cleaned: String = name.chars().filter(|c| !c.is_control() && !"/\\:*?\"<>|".contains(*c)).collect();
    let cleaned = cleaned.trim().trim_start_matches('.').chars().take(180).collect::<String>();
    if cleaned.is_empty() { "lampiran".into() } else { cleaned }
}

/// Simpan ke folder Unduhan lalu tunjukkan di Finder atau Explorer. Berkas tidak dijalankan.
#[tauri::command]
pub async fn save_attachment(app: AppHandle, state: State<'_, AppState>, email_id: String, blob_id: String) -> Result<String, String> {
    let a = active(&state)?;
    let body = a.db.lock().unwrap_or_else(|p| p.into_inner()).body(&email_id)?.ok_or("Email belum dibuka")?;
    let att = body.attachments.into_iter().find(|x| x.blob_id == blob_id).ok_or("Lampiran tidak ditemukan")?;
    let data = a.session().await?.download(&att.blob_id, &safe_name(&att.name), &att.mime).await?;
    let dir = app.path().download_dir().map_err(|e| e.to_string())?;
    let name = safe_name(&att.name);
    let mut path = dir.join(&name);
    let mut n = 1;
    while path.exists() {
        path = dir.join(format!("{n}-{name}"));
        n += 1;
    }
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
    kick(app, a);
    Ok(())
}

/// Kumpulkan id email pada satu folder, dipakai penandaan dan pengosongan.
async fn folder_ids(s: &jmap::Session, filter: Value) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    loop {
        let r = s
            .call("Email/query", json!({ "filter": filter, "position": out.len(), "limit": bulk::CHUNK }))
            .await
            .map_err(|e| e.to_string())?;
        let page: Vec<String> = r["ids"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
        let got = page.len();
        out.extend(page);
        if got < bulk::CHUNK {
            break;
        }
    }
    Ok(out)
}

#[tauri::command]
pub async fn mark_folder_read(app: AppHandle, state: State<'_, AppState>, mailbox: String) -> Result<u32, String> {
    let a = active(&state)?;
    let s = a.session().await?;
    let filter = json!({ "operator": "AND", "conditions": [{ "inMailbox": mailbox }, { "notKeyword": "$seen" }] });
    let ids = folder_ids(&s, filter).await?;
    let mut total = 0u32;
    for chunk in bulk::chunk_ids(&ids, bulk::CHUNK) {
        let mut update = serde_json::Map::new();
        for id in &chunk {
            update.insert(id.clone(), json!({ "keywords/$seen": true }));
        }
        if update.is_empty() {
            continue;
        }
        s.call("Email/set", json!({ "update": update })).await.map_err(|e| e.to_string())?;
        total += chunk.len() as u32;
    }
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
    let s = a.session().await?;
    let ids = folder_ids(&s, json!({ "inMailbox": mailbox })).await?;
    let mut total = 0u32;
    for chunk in bulk::chunk_ids(&ids, bulk::CHUNK) {
        s.call("Email/set", json!({ "destroy": chunk })).await.map_err(|e| e.to_string())?;
        total += chunk.len() as u32;
    }
    sync::run(&s, &a.db).await?;
    let _ = app.emit("changed", ());
    Ok(total)
}

#[tauri::command]
pub fn identities(state: State<'_, AppState>) -> Result<Vec<Identity>, String> {
    let a = active(&state)?;
    Ok(identity::cached(&a.db))
}

#[tauri::command]
pub async fn identity_update(app: AppHandle, state: State<'_, AppState>, id: String, name: String, text_signature: String) -> Result<Identity, String> {
    let a = active(&state)?;
    let s = a.session().await?;
    let updated = identity::update(&s, &a.db, &id, &name, &text_signature).await?;
    let _ = app.emit("changed", ());
    Ok(updated)
}

/// Batalkan pengiriman tertunda terakhir.
#[tauri::command]
pub async fn undo_send(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    let a = active(&state)?;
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
    let identity = identity::cached(&a.db)
        .into_iter()
        .next()
        .ok_or_else(|| "Identitas pengirim belum ada".to_string())?;
    let mdn = json!({
        "forEmailId": email_id,
        "subject": "Tanda baca",
        "textBody": "Email Anda sudah dibaca.",
    });
    s.call("MDN/send", json!({ "identityId": identity.id, "send": { "m1": mdn } })).await?;
    let r = s.call("Email/set", json!({ "update": { email_id.clone(): { "keywords/$mdnsent": true } } })).await?;
    if !r["notUpdated"].as_object().map(|m| m.is_empty()).unwrap_or(true) {
        return Err("Tanda baca terkirim, tapi penanda $mdnsent gagal disimpan".into());
    }
    sync::run(&s, &a.db).await?;
    let _ = app.emit("changed", ());
    Ok(())
}

fn vacation_account(s: &jmap::Session) -> String {
    s.account_for(jmap::VACATION).unwrap_or(&s.account_id).to_string()
}

#[tauri::command]
pub async fn vacation_get(state: State<'_, AppState>) -> Result<Vacation, String> {
    let a = active(&state)?;
    let s = a.session().await?;
    if !s.supports(jmap::VACATION) {
        return Err("Server tidak mendukung balasan otomatis.".into());
    }
    let account = vacation_account(&s);
    let r = s.call("VacationResponse/get", json!({ "accountId": account })).await?;
    Ok(vacation::parse_vacation(&r))
}

#[tauri::command]
pub async fn vacation_set(state: State<'_, AppState>, vacation: Vacation) -> Result<(), String> {
    let a = active(&state)?;
    let s = a.session().await?;
    if !s.supports(jmap::VACATION) {
        return Err("Server tidak mendukung balasan otomatis.".into());
    }
    vacation::validate(&vacation)?;
    let account = vacation_account(&s);
    let r = s
        .call(
            "VacationResponse/set",
            json!({ "accountId": account, "update": { "singleton": vacation::build_update(&vacation) } }),
        )
        .await?;
    if !r["notUpdated"].as_object().map(|m| m.is_empty()).unwrap_or(true) {
        let detail = r["notUpdated"]["singleton"]["description"].as_str().unwrap_or("");
        return Err(if detail.is_empty() { "Server menolak balasan otomatis".to_string() } else { detail.to_string() });
    }
    Ok(())
}

/// Nama folder dari cache, dipakai untuk menolak perubahan pada folder sistem.
fn cached_folder(state: &State<'_, AppState>, id: &str) -> Result<Option<Mailbox>, String> {
    let a = active(state)?;
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    Ok(db.mailboxes()?.into_iter().find(|m| m.id == id))
}

#[tauri::command]
pub async fn folder_create(app: AppHandle, state: State<'_, AppState>, name: String) -> Result<String, String> {
    let name = folders::validate_folder_name(&name)?;
    let a = active(&state)?;
    let s = a.session().await?;
    let r = s.call("Mailbox/set", json!({ "create": { "f": { "name": name } } })).await?;
    let id = r["created"]["f"]["id"]
        .as_str()
        .ok_or_else(|| "Server tidak mengembalikan folder baru".to_string())?
        .to_string();
    sync::mailboxes(&s, &a.db).await?;
    let _ = app.emit("changed", ());
    Ok(id)
}

#[tauri::command]
pub async fn folder_rename(app: AppHandle, state: State<'_, AppState>, id: String, name: String) -> Result<(), String> {
    let name = folders::validate_folder_name(&name)?;
    if cached_folder(&state, &id)?.and_then(|m| m.role).is_some() {
        return Err("Hanya folder buatan sendiri yang bisa diubah.".into());
    }
    let a = active(&state)?;
    let s = a.session().await?;
    let r = s
        .call("Mailbox/set", json!({ "update": { id.clone(): { "name": name } } }))
        .await?;
    if !r["notUpdated"].as_object().map(|m| m.is_empty()).unwrap_or(true) {
        return Err("Server menolak perubahan nama folder".into());
    }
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
    let s = a.session().await?;
    let r = s.call("Mailbox/set", json!({ "destroy": [id.clone()] })).await?;
    if let Some(err) = r["notDestroyed"].get(&id) {
        let kind = err["type"].as_str().unwrap_or_default();
        return Err(if kind == "mailboxHasEmail" {
            "Folder masih berisi email. Pindahkan atau hapus emailnya dulu.".into()
        } else {
            "Server menolak menghapus folder".to_string()
        });
    }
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
pub async fn event_save(app: AppHandle, state: State<'_, AppState>, input: EventInput) -> Result<Event, String> {
    let a = active(&state)?;
    let s = a.session().await?;
    let account = calendar_account(&s);
    let event = calendar::save(&s, &a.db, &account, &input).await?;
    let _ = app.emit("changed", ());
    Ok(event)
}

#[tauri::command]
pub async fn event_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    let a = active(&state)?;
    let s = a.session().await?;
    let account = calendar_account(&s);
    calendar::delete(&s, &a.db, &account, &id).await?;
    let _ = app.emit("changed", ());
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    contacts: bool,
    calendars: bool,
    vacation: bool,
}

fn cached_caps(a: &Active) -> Option<Capabilities> {
    let db = a.db.lock().unwrap_or_else(|p| p.into_inner());
    let raw = db.meta("capabilities").ok().flatten()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    Some(Capabilities {
        contacts: v["contacts"].as_bool().unwrap_or(false),
        calendars: v["calendars"].as_bool().unwrap_or(false),
        vacation: v["vacation"].as_bool().unwrap_or(false),
    })
}

/// Kapabilitas server. Tanpa koneksi memakai jawaban terakhir yang disimpan.
#[tauri::command]
pub async fn capabilities(state: State<'_, AppState>) -> Result<Capabilities, String> {
    let a = active(&state)?;
    let caps = match a.session().await {
        Ok(s) => Capabilities {
            contacts: s.supports(jmap::CONTACTS),
            calendars: s.supports(jmap::CALENDARS),
            vacation: s.supports(jmap::VACATION),
        },
        Err(_) => return Ok(cached_caps(&a).unwrap_or(Capabilities { contacts: false, calendars: false, vacation: false })),
    };
    let raw = json!({ "contacts": caps.contacts, "calendars": caps.calendars, "vacation": caps.vacation }).to_string();
    a.db.lock().unwrap_or_else(|p| p.into_inner()).set_meta("capabilities", &raw)?;
    Ok(caps)
}

fn contact_account(s: &jmap::Session) -> String {
    s.account_for(jmap::CONTACTS).unwrap_or(&s.account_id).to_string()
}

#[tauri::command]
pub fn contacts_list(state: State<'_, AppState>, query: Option<String>) -> Result<Vec<Contact>, String> {
    let a = active(&state)?;
    a.db.lock().unwrap_or_else(|p| p.into_inner()).contacts(query.as_deref())
}

#[tauri::command]
pub async fn contact_save(app: AppHandle, state: State<'_, AppState>, input: ContactInput) -> Result<Contact, String> {
    let a = active(&state)?;
    let s = a.session().await?;
    let account = contact_account(&s);
    let contact = contacts::save(&s, &a.db, &account, &input).await?;
    let _ = app.emit("changed", ());
    Ok(contact)
}

#[tauri::command]
pub async fn contact_delete(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    let a = active(&state)?;
    let s = a.session().await?;
    let account = contact_account(&s);
    contacts::delete(&s, &a.db, &account, &id).await?;
    let _ = app.emit("changed", ());
    Ok(())
}

/// Setelan yang disimpan per akun di tabel `meta`.
const SETTING_KEYS: [&str; 1] = ["signature"];
const SETTING_MAX: usize = 500;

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
    if !SETTING_KEYS.contains(&key.as_str()) {
        return Err("Setelan tidak dikenal".into());
    }
    if value.chars().count() > SETTING_MAX {
        return Err(format!("Setelan paling banyak {SETTING_MAX} karakter"));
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
