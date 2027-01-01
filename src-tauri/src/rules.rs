//! Aturan email masuk untuk semua jenis akun: disimpan di server bila bisa (JMAP Sieve, ManageSieve),
//! selain itu disimpan di sini dan dijalankan Lettra tiap sinkron.
use crate::account::Active;
use crate::managesieve::ManageSieve;
use crate::sieve::{self, Action, Condition, Rule};
use crate::sieve_remote::{self, SieveState, SIEVE_NAME};
use crate::store::{Email, Mailbox, Store};
use crate::vacation::Vacation;
use serde_json::json;
use sha2::{Digest, Sha256};

const RULES: &str = "rules.local";
const SINCE: &str = "rules.since";
const DONE: &str = "rules.done";
/// Akun ini pernah memakai ManageSieve; gangguan sesaat tidak boleh memindahkan aturannya ke komputer ini.
const ON_SERVER: &str = "rules.server";
const VACATION: &str = "sieve.vacation";
const PROBED: &str = "sieve.probed";
/// Penanda lokal akun POP3. Tanggalnya dari pengirim, jadi tidak bisa dipakai untuk menentukan email baru.
const RULED: &str = "$lettra-ruled";
const WINDOW: usize = 2000;

pub(crate) fn db(a: &Active) -> std::sync::MutexGuard<'_, Store> {
    a.db.lock().unwrap_or_else(|p| p.into_inner())
}

pub(crate) enum Place {
    Jmap(Box<crate::jmap::Session>),
    Manage(Box<ManageSieve>),
    Local,
}

async fn manage(a: &Active) -> Result<ManageSieve, String> {
    let conf = a.mail().ok_or("Bukan akun IMAP")?;
    ManageSieve::connect(&conf.incoming, &a.password()?).await
}

pub(crate) async fn place(a: &Active) -> Result<Place, String> {
    if a.mail().is_none() {
        let s = a.session().await?;
        return Ok(if s.supports(crate::jmap::SIEVE) { Place::Jmap(Box::new(s)) } else { Place::Local });
    }
    if !a.is_imap() || !local(&db(a))?.is_empty() {
        return Ok(Place::Local);
    }
    match manage(a).await {
        Ok(m) => {
            db(a).set_meta(ON_SERVER, "1")?;
            Ok(Place::Manage(Box::new(m)))
        }
        Err(e) if db(a).meta(ON_SERVER)?.is_some() => Err(e),
        Err(_) => Ok(Place::Local),
    }
}

pub(crate) fn local(st: &Store) -> Result<Vec<Rule>, String> {
    Ok(st.meta(RULES)?.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default())
}

fn names(boxes: &[Mailbox]) -> Vec<String> {
    boxes.iter().map(|m| m.name.clone()).collect()
}

/// Jalur folder untuk skrip di server IMAP: id folder adalah nama mentahnya, sedangkan Sieve memakai UTF-8.
pub(crate) fn paths(rules: &[Rule], boxes: &[Mailbox]) -> Vec<Rule> {
    let mut out = rules.to_vec();
    for a in out.iter_mut().flat_map(|r| &mut r.actions) {
        if let Action::MoveTo { folder } = a {
            if let Some(m) = boxes.iter().find(|m| &m.name == folder) {
                *folder = utf7_imap::decode_utf7_imap(m.id.clone());
            }
        }
    }
    out
}

struct Script {
    state: SieveState,
    vacation: Option<Vacation>,
    active: bool,
}

async fn read(m: &mut ManageSieve) -> Result<Script, String> {
    let list = m.list().await?;
    let other_active = list.iter().find(|(n, on)| *on && n != SIEVE_NAME).map(|(n, _)| n.clone());
    let Some((_, active)) = list.iter().find(|(n, _)| n == SIEVE_NAME) else {
        return Ok(Script { state: SieveState { editable: true, other_active, ..Default::default() }, vacation: None, active: false });
    };
    let text = m.get(SIEVE_NAME).await?;
    Ok(Script { state: sieve_remote::state_of(&text, other_active), vacation: sieve::parse_vacation(&text), active: *active })
}

async fn write(m: &mut ManageSieve, rules: &[Rule], vacation: Option<&Vacation>, boxes: &[Mailbox], old: &Script, replace_active: bool) -> Result<(), String> {
    if let (Some(name), false) = (&old.state.other_active, replace_active) {
        return Err(format!("OTHER_ACTIVE:{name}"));
    }
    m.put(SIEVE_NAME, &sieve::generate_with(rules, &paths(rules, boxes), vacation)).await?;
    if !old.active {
        m.activate(SIEVE_NAME).await?;
    }
    Ok(())
}

pub async fn get(a: &Active) -> Result<SieveState, String> {
    match place(a).await? {
        Place::Jmap(s) => sieve_remote::load(&s).await,
        Place::Manage(mut m) => {
            let r = read(&mut m).await?.state;
            m.quit().await;
            Ok(r)
        }
        Place::Local => Ok(SieveState { rules: local(&db(a))?, editable: true, local: true, ..Default::default() }),
    }
}

pub async fn save(a: &Active, rules: &[Rule], replace_active: bool) -> Result<(), String> {
    let boxes = db(a).mailboxes()?;
    sieve::validate_rules(rules, &names(&boxes))?;
    match place(a).await? {
        Place::Jmap(s) => sieve_remote::save(&s, rules, &names(&boxes), replace_active).await,
        Place::Manage(mut m) => {
            let old = read(&mut m).await?;
            write(&mut m, rules, old.vacation.as_ref(), &boxes, &old, replace_active).await?;
            m.quit().await;
            Ok(())
        }
        Place::Local => save_local(&mut db(a), rules, a.is_pop3()),
    }
}

/// `OTHER_ACTIVE` hanya dimengerti layar Aturan; di tempat lain harus berupa kalimat.
fn explain(e: String) -> String {
    match e.strip_prefix("OTHER_ACTIVE:") {
        Some(name) => format!("Skrip Sieve lain sedang aktif di server: {name}. Simpan aturan di Pengaturan, Aturan untuk menggantinya."),
        None => e,
    }
}

pub async fn block(a: &Active, email: &str) -> Result<(), String> {
    let email = email.trim();
    if !email.contains('@') {
        return Err("Alamat email tidak valid".into());
    }
    let state = get(a).await?;
    if !state.editable {
        return Err("Aturan di server dibuat di tempat lain. Buka Pengaturan, Aturan.".into());
    }
    let mut rules = state.rules;
    let junk = db(a).mailbox_by_role("junk")?.map(|m| m.name);
    if !sieve::add_block(&mut rules, email, junk.as_deref()) && !state.outdated {
        return Ok(());
    }
    save(a, &rules, false).await.map_err(explain)
}

// ---------- folder yang ganti nama ----------

/// Folder yang diganti namanya, dengan nama lamanya di aturan.
pub struct Renamed {
    old: String,
    new: String,
    /// Aturan yang menyebut nama lama memang menuju folder ini, bukan folder lain dengan nama yang sama.
    first: bool,
}

impl Renamed {
    /// Dibuat sebelum namanya diganti.
    pub fn new(boxes: &[Mailbox], id: &str, name: &str) -> Option<Self> {
        let old = boxes.iter().find(|b| b.id == id)?.name.clone();
        let first = boxes.iter().find(|b| b.name == old).is_some_and(|b| b.id == id);
        Some(Renamed { old, new: name.trim().to_string(), first })
    }

    fn apply(&self, rules: &[Rule]) -> Vec<Rule> {
        let mut out = rules.to_vec();
        for a in out.iter_mut().flat_map(|r| &mut r.actions).filter(|_| self.first) {
            if let Action::MoveTo { folder } = a {
                if *folder == self.old {
                    folder.clone_from(&self.new);
                }
            }
        }
        out
    }

    /// Isi skrip Lettra yang baru. `None`: tidak ada yang berubah, atau skripnya dibuat di tempat lain.
    fn script(&self, old: &str, run: impl Fn(&[Rule]) -> Vec<Rule>) -> Option<String> {
        let rules = self.apply(&sieve::parse_header(old)?);
        Some(sieve::generate_with(&rules, &run(&rules), sieve::parse_vacation(old).as_ref())).filter(|text| text != old)
    }
}

/// Arahkan aturan ke nama folder yang baru. Dipanggil setelah folder di cache memakai nama barunya.
pub async fn rename_folder(a: &Active, r: &Renamed) -> Result<(), String> {
    match place(a).await? {
        Place::Jmap(s) => {
            let Some((id, old)) = sieve_remote::own(&s).await? else { return Ok(()) };
            match r.script(&old, <[Rule]>::to_vec) {
                Some(text) => sieve_remote::update(&s, &id, text).await,
                None => Ok(()),
            }
        }
        Place::Manage(mut m) => {
            if m.list().await?.iter().any(|(n, _)| n == SIEVE_NAME) {
                // Jalur subfolder ikut berubah bersama induknya, walau namanya sendiri tetap.
                let boxes = db(a).mailboxes()?;
                if let Some(text) = r.script(&m.get(SIEVE_NAME).await?, |rules| paths(rules, &boxes)) {
                    m.put(SIEVE_NAME, &text).await?;
                }
            }
            m.quit().await;
            Ok(())
        }
        Place::Local => {
            let st = db(a);
            let old = local(&st)?;
            let next = r.apply(&old);
            if next != old {
                st.set_meta(RULES, &serde_json::to_string(&next).map_err(|e| e.to_string())?)?;
            }
            Ok(())
        }
    }
}

// ---------- balasan cuti lewat ManageSieve ----------

pub async fn vacation_get(a: &Active) -> Result<Vacation, String> {
    let mut m = manage(a).await?;
    let v = read(&mut m).await?.vacation.unwrap_or_default();
    m.quit().await;
    Ok(v)
}

pub async fn vacation_set(a: &Active, v: &Vacation) -> Result<(), String> {
    crate::vacation::validate(v)?;
    let mut m = manage(a).await?;
    let old = read(&mut m).await?;
    if !old.state.editable {
        return Err("Aturan di server dibuat di tempat lain. Buka Pengaturan, Aturan.".into());
    }
    let boxes = db(a).mailboxes()?;
    write(&mut m, &old.state.rules, Some(v), &boxes, &old, false).await.map_err(explain)?;
    m.quit().await;
    Ok(())
}

/// Server IMAP ini bisa menyimpan balasan cuti? Hasil pemeriksaan terakhir.
pub fn has_vacation(a: &Active) -> bool {
    db(a).meta(VACATION).ok().flatten().as_deref() == Some("1")
}

/// Periksa ManageSieve paling sering sekali sehari, di luar layar yang ditunggu pengguna.
pub async fn probe(a: &Active) {
    let now = chrono::Utc::now().timestamp();
    let last = db(a).meta(PROBED).ok().flatten().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
    if !a.is_imap() || (0..86_400).contains(&(now - last)) {
        return;
    }
    let found = match manage(a).await {
        Ok(m) => {
            let yes = m.extensions.iter().any(|e| e == "vacation");
            m.quit().await;
            Some(yes)
        }
        Err(_) => None,
    };
    let st = db(a);
    let _ = st.set_meta(PROBED, &now.to_string());
    if let Some(yes) = found {
        let _ = st.set_meta(VACATION, if yes { "1" } else { "0" });
    }
}

// ---------- aturan yang dijalankan Lettra ----------

pub(crate) fn save_local(st: &mut Store, rules: &[Rule], pop3: bool) -> Result<(), String> {
    // Aturan hanya berlaku untuk email yang datang setelah aturan pertama dibuat.
    if local(st)?.is_empty() {
        st.set_meta(SINCE, &chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true))?;
        if pop3 {
            let old: Vec<Email> = inbox(st, usize::MAX >> 1)?.into_iter().map(ruled).collect();
            st.upsert_emails(&old)?;
        }
    }
    st.set_meta(RULES, &serde_json::to_string(rules).map_err(|e| e.to_string())?)
}

fn ruled(mut m: Email) -> Email {
    if !m.keywords.iter().any(|k| k == RULED) {
        m.keywords.push(RULED.into());
    }
    m
}

fn inbox(st: &Store, limit: usize) -> Result<Vec<Email>, String> {
    match st.mailbox_by_role("inbox")? {
        Some(m) => st.emails_in(&m.id, limit),
        None => Ok(Vec::new()),
    }
}

/// Tetap sama walau email dipindah ke folder lain lalu dikembalikan (id-nya berubah di IMAP dan Exchange).
pub(crate) fn key(m: &Email) -> String {
    let h = Sha256::digest(format!("{}\n{}\n{}\n{}", m.received_at, m.from_email, m.subject, m.size));
    h[..8].iter().map(|b| format!("{b:02x}")).collect()
}

fn text_matches(op: &str, value: &str, whole: &[&str], part: &[&str]) -> bool {
    let want = value.trim().to_lowercase();
    let hit = |list: &[&str], f: &dyn Fn(&str) -> bool| list.iter().any(|t| f(&t.to_lowercase()));
    match op {
        "is" => hit(whole, &|t| t == want),
        "startsWith" => hit(whole, &|t| t.starts_with(&want)),
        "endsWith" => hit(whole, &|t| t.ends_with(&want)),
        _ => hit(part, &|t| t.contains(&want)),
    }
}

/// Alamat dari teks "Nama <a@b>, c@d".
fn addresses(list: &str) -> Vec<&str> {
    list.split([',', '<', '>', ' ', ';']).filter(|w| w.contains('@')).collect()
}

fn condition(c: &Condition, m: &Email) -> bool {
    match c {
        Condition::From { op, value } => text_matches(op, value, &[&m.from_email], &[&m.from_email, &m.from_name]),
        Condition::To { op, value } => {
            let all: Vec<&str> = addresses(&m.to).into_iter().chain(addresses(&m.cc)).collect();
            text_matches(op, value, &all, &[&m.to, &m.cc])
        }
        Condition::Subject { op, value } => text_matches(op, value, &[&m.subject], &[&m.subject]),
        Condition::HasAttachment => m.has_attachment,
        Condition::SizeOver { value } => value.trim().parse::<u64>().is_ok_and(|kb| m.size > kb * 1024),
    }
}

fn matches(r: &Rule, m: &Email) -> bool {
    let mut each = r.conditions.iter().map(|c| condition(c, m));
    r.enabled && !r.conditions.is_empty() && if r.match_all { each.all(|x| x) } else { each.any(|x| x) }
}

fn act(st: &mut Store, kind: &str, payload: serde_json::Value) -> Result<(), String> {
    crate::ops::queue_email(st, kind, payload, false)
}

/// Terapkan semua aturan ke satu email. Pindah selalu terakhir karena id email berubah setelahnya.
fn run_one(st: &mut Store, rules: &[Rule], boxes: &[Mailbox], m: &Email) -> Result<bool, String> {
    let (mut target, mut discard, mut any) = (None, false, false);
    for r in rules.iter().filter(|r| matches(r, m)) {
        any = true;
        for a in &r.actions {
            match a {
                Action::MarkRead => act(st, "seen", json!({ "id": m.id, "value": true, "mailbox": null }))?,
                Action::Flag => act(st, "flag", json!({ "id": m.id, "value": true, "mailbox": null }))?,
                Action::Label { slug } => act(st, "label", json!({ "id": m.id, "label": slug, "value": true }))?,
                Action::MoveTo { folder } => target = target.or_else(|| boxes.iter().find(|b| &b.name == folder)),
                Action::Discard => discard = true,
            }
        }
        if r.stop {
            break;
        }
    }
    if discard && target.is_none() {
        target = boxes.iter().find(|b| b.role.as_deref() == Some("trash"));
        if target.is_none() {
            act(st, "destroy", json!({ "id": m.id }))?;
        }
    }
    if let Some(t) = target.filter(|t| !m.mailbox_ids.contains(&t.id)) {
        act(st, "move", json!({ "id": m.id, "value": null, "mailbox": t.id }))?;
    }
    Ok(any)
}

/// Jalankan aturan lokal pada email di Kotak Masuk yang belum pernah diperiksa. `true` bila ada yang harus dikirim ke server.
pub fn run(st: &mut Store, pop3: bool) -> Result<bool, String> {
    let rules = local(st)?;
    if rules.is_empty() {
        return Ok(false);
    }
    let since = st.meta(SINCE)?.unwrap_or_default();
    let mut done: Vec<String> = st.meta(DONE)?.and_then(|d| serde_json::from_str(&d).ok()).unwrap_or_default();
    let known: std::collections::HashSet<String> = done.iter().cloned().collect();
    let boxes = st.mailboxes()?;
    let todo: Vec<Email> = inbox(st, if pop3 { usize::MAX >> 1 } else { WINDOW })?
        .into_iter()
        .filter(|m| if pop3 { !m.keywords.iter().any(|k| k == RULED) } else { m.received_at >= since && !known.contains(&key(m)) })
        .collect();
    if todo.is_empty() {
        return Ok(false);
    }
    let mut changed = false;
    for m in &todo {
        if pop3 {
            st.upsert_emails(&[ruled(m.clone())])?;
        } else {
            done.push(key(m));
        }
        changed |= run_one(st, &rules, &boxes, m)?;
    }
    if !pop3 {
        // Yang masih di Kotak Masuk selalu diingat, supaya tidak diperiksa dua kali.
        let here: std::collections::HashSet<String> = inbox(st, usize::MAX >> 1)?.iter().map(key).collect();
        let skip = done.len().saturating_sub(WINDOW * 2);
        let done: Vec<&String> = done.iter().enumerate().filter(|(i, k)| *i >= skip || here.contains(*k)).map(|(_, k)| k).collect();
        st.set_meta(DONE, &serde_json::to_string(&done).map_err(|e| e.to_string())?)?;
    }
    Ok(changed)
}

/// Jalankan aturan lokal, lalu kembalikan `fresh` sesuai keadaan sesudahnya, supaya email yang dibuang tidak diberitahukan.
pub fn apply(a: &Active, fresh: Vec<Email>) -> (Vec<Email>, bool) {
    let mut st = db(a);
    match run(&mut st, a.is_pop3()) {
        Ok(true) => (fresh.into_iter().filter_map(|m| st.email(&m.id).ok().flatten()).collect(), true),
        _ => (fresh, false),
    }
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
