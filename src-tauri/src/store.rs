//! Cache lokal di SQLite. UI hanya membaca dari sini.
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

pub type Result<T> = std::result::Result<T, String>;

fn e(err: impl std::fmt::Display) -> String {
    format!("Database: {err}")
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Mailbox {
    pub id: String,
    pub name: String,
    pub role: Option<String>,
    pub unread: u64,
    pub total: u64,
    pub sort: u64,
    /// Kedalaman folder bertingkat (IMAP); 0 untuk folder teratas.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub depth: u32,
    /// Jalur lengkap untuk urutan, mis. "INBOX/Billing". Kosong berarti pakai `name`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Email {
    pub id: String,
    pub thread_id: String,
    pub from_name: String,
    pub from_email: String,
    pub to: String,
    pub cc: String,
    pub reply_to: String,
    pub subject: String,
    pub preview: String,
    pub received_at: String,
    pub unread: bool,
    pub flagged: bool,
    pub has_attachment: bool,
    /// Isinya terenkripsi, jadi tidak ada pratinjau.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub encrypted: bool,
    /// Ukuran email dalam byte (JMAP `size`), untuk urutan berdasarkan ukuran.
    #[serde(default)]
    pub size: u64,
    pub mailbox_ids: Vec<String>,
    /// Keyword JMAP, termasuk label `$label-<slug>`.
    #[serde(default)]
    pub keywords: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub blob_id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// Content-ID untuk gambar yang ditempel di badan email.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cid: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Body {
    /// HTML asli. Selalu disanitasi sebelum dikirim ke UI.
    pub html: String,
    pub text: String,
    pub attachments: Vec<Attachment>,
    pub message_id: String,
    /// Gambar tertanam: cid menjadi data URL, diunduh saat isi email diambil.
    #[serde(default)]
    pub inline: BTreeMap<String, String>,
    /// Pengirim meminta tanda baca (header Disposition-Notification-To).
    #[serde(default)]
    pub receipt_requested: bool,
    /// Tautan berhenti berlangganan dari header List-Unsubscribe.
    #[serde(default)]
    pub unsubscribe: Option<crate::labels::Unsubscribe>,
    /// Isi undangan (.ics) per lampiran, supaya kartunya tetap ada saat offline (akun IMAP).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub calendars: BTreeMap<String, String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Op {
    pub id: i64,
    pub kind: String,
    pub payload: Value,
    pub error: Option<String>,
}

impl Op {
    /// Arahkan aksi ke id baru emailnya.
    pub fn rename(&mut self, id: &str) {
        self.payload["id"] = id.into();
        if self.payload["before"].is_object() {
            self.payload["before"]["id"] = id.into();
        }
    }
}

/// Satu tugas atau catatan di penyimpanan lokal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PimRow {
    pub uid: String,
    /// Id pesan di server; kosong bila belum pernah terkirim.
    pub server_id: String,
    /// Folder tempat `server_id` berada. Bila folder akun berganti, item dikirim ulang ke folder baru.
    pub folder: String,
    /// Salinan lama di server yang masih harus dihapus.
    pub stale: Vec<String>,
    pub updated: String,
    pub data: String,
    /// Nomor perubahan lokal yang belum terkirim; 0 berarti sama dengan server.
    pub dirty: i64,
    pub deleted: bool,
    pub error: Option<String>,
}

/// Daftar migrasi. Nomor versi database (`PRAGMA user_version`) adalah jumlah langkah yang sudah dijalankan.
///
/// Aturan menambah migrasi:
/// * Tambahkan langkah baru di AKHIR daftar. Jangan mengubah atau menghapus langkah yang sudah dirilis.
/// * Satu langkah berjalan dalam satu transaksi, jadi gagal berarti dibatalkan seluruhnya.
/// * Jangan menghapus tabel `ops` dan `meta` (antrean kirim, tanda tangan). Isinya tidak ada di server.
/// * Kalau data cache berubah bentuk, hapus `emailState` di `meta` supaya sync berikutnya mengambil ulang.
const MIGRATIONS: &[&str] = &[
    // 1: skema awal. IF NOT EXISTS supaya database dari versi sebelum ada nomor versi ikut diterima.
    "CREATE TABLE IF NOT EXISTS mailboxes(id TEXT PRIMARY KEY, data TEXT NOT NULL);
     CREATE TABLE IF NOT EXISTS emails(id TEXT PRIMARY KEY, received_at TEXT NOT NULL, data TEXT NOT NULL);
     CREATE TABLE IF NOT EXISTS email_mailbox(email_id TEXT NOT NULL, mailbox_id TEXT NOT NULL, PRIMARY KEY(email_id, mailbox_id));
     CREATE INDEX IF NOT EXISTS email_mailbox_m ON email_mailbox(mailbox_id);
     CREATE TABLE IF NOT EXISTS bodies(email_id TEXT PRIMARY KEY, data TEXT NOT NULL);
     CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
     CREATE TABLE IF NOT EXISTS ops(id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, payload TEXT NOT NULL, error TEXT);",
    // 2: buku alamat, cache dari server (isi sebenarnya ada di server).
    "CREATE TABLE IF NOT EXISTS contacts(id TEXT PRIMARY KEY, sort_name TEXT NOT NULL, data TEXT NOT NULL);
     CREATE INDEX IF NOT EXISTS contacts_sort ON contacts(sort_name);",
    // 3: kalender dan acara, cache dari server.
    "CREATE TABLE IF NOT EXISTS calendars(id TEXT PRIMARY KEY, data TEXT NOT NULL);
     CREATE TABLE IF NOT EXISTS events(id TEXT PRIMARY KEY, data TEXT NOT NULL);",
    // 4: email sekarang menyimpan keyword; state sync dibuang supaya diambil ulang.
    "DELETE FROM meta WHERE key = 'emailState';",
    // 5: acara sekarang menyimpan peserta dan pengingat; ambil ulang semua acara.
    "DELETE FROM meta WHERE key = 'eventState';",
    // 6: index untuk percakapan, email berbintang, dan urutan tanggal.
    "CREATE INDEX IF NOT EXISTS emails_thread ON emails(json_extract(data, '$.threadId'));
     CREATE INDEX IF NOT EXISTS emails_flagged ON emails(json_extract(data, '$.flagged'), received_at);
     CREATE INDEX IF NOT EXISTS emails_received ON emails(received_at);",
    // 7: email sekarang menyimpan ukuran; state sync dibuang supaya diambil ulang.
    "DELETE FROM meta WHERE key = 'emailState';",
    // 8: tugas dan catatan. Baris dengan dirty > 0 belum sampai ke server, jadi tabel ini bukan sekadar cache.
    "CREATE TABLE IF NOT EXISTS pim(kind TEXT NOT NULL, uid TEXT NOT NULL, server_id TEXT NOT NULL DEFAULT '', folder TEXT NOT NULL DEFAULT '', stale TEXT NOT NULL DEFAULT '[]',
       updated TEXT NOT NULL, data TEXT NOT NULL, raw BLOB NOT NULL, dirty INTEGER NOT NULL DEFAULT 0, deleted INTEGER NOT NULL DEFAULT 0,
       error TEXT, PRIMARY KEY(kind, uid));",
    // 9: cari isi email menurut Message-ID (Buka email dari tugas).
    "CREATE INDEX IF NOT EXISTS bodies_message_id ON bodies(json_extract(data, '$.messageId'));",
    // 10: email yang ditunda. Hanya ada di komputer ini, jadi bukan cache.
    "CREATE TABLE IF NOT EXISTS snoozed(email_id TEXT PRIMARY KEY, print TEXT NOT NULL, until TEXT NOT NULL, returned INTEGER NOT NULL DEFAULT 0);",
    // 11: email mentah yang dienkripsi atau ditandatangani. Isi yang sudah dibuka tidak pernah disimpan.
    "CREATE TABLE IF NOT EXISTS sealed(email_id TEXT PRIMARY KEY, raw BLOB NOT NULL);",
];

fn user_version(db: &Connection) -> Result<i64> {
    db.pragma_query_value(None, "user_version", |r| r.get(0)).map_err(e)
}

fn has_tables(db: &Connection) -> Result<bool> {
    db.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table'", [], |r| r.get::<_, i64>(0)).map(|n| n > 0).map_err(e)
}

fn migrate(db: &mut Connection, steps: &[&str]) -> Result<()> {
    let current = user_version(db)?;
    if current > steps.len() as i64 {
        return Err(format!(
            "Database ini dibuat oleh Lettra yang lebih baru (versi {current}, aplikasi ini mengenal sampai {}). Perbarui Lettra.",
            steps.len()
        ));
    }
    for (i, sql) in steps.iter().enumerate().skip(current as usize) {
        let tx = db.transaction().map_err(e)?;
        tx.execute_batch(sql).map_err(|err| format!("Migrasi database {} gagal: {err}", i + 1))?;
        tx.execute_batch(&format!("PRAGMA user_version = {}", i + 1)).map_err(e)?;
        tx.commit().map_err(e)?;
    }
    Ok(())
}

const DELETE_EMAIL: [&str; 5] = [
    "DELETE FROM emails WHERE id=?1",
    "DELETE FROM email_mailbox WHERE email_id=?1",
    "DELETE FROM bodies WHERE email_id=?1",
    "DELETE FROM sealed WHERE email_id=?1",
    // Email mentah milik akun POP3.
    "DELETE FROM meta WHERE key='pop.raw.' || ?1",
];

/// Isi antrean untuk disimpan. Email yang akan dienkripsi disegel; yang tetap terbaca hanya waktu kirimnya dan
/// lampiran mana yang masih harus diunduh, karena dipakai saat mencari di database.
fn pack(payload: &Value) -> Result<String> {
    if payload["protect"]["encrypt"] != true {
        return Ok(payload.to_string());
    }
    let mut out = serde_json::json!({ "sealed": crate::crypt::ring::global()?.seal_text("outbox", &payload.to_string())? });
    for k in ["sendAfter", "sendAt"] {
        if payload[k].is_string() {
            out[k] = payload[k].clone();
        }
    }
    let missing = |f: &Value| f["blobId"].as_str().is_some_and(|b| !b.is_empty()) && f["data"].as_str().unwrap_or_default().is_empty();
    if payload["attachments"].as_array().into_iter().flatten().any(missing) {
        out["attachments"] = serde_json::json!([{ "blobId": "x" }]);
    }
    Ok(out.to_string())
}

fn unpack(payload: Value) -> (Value, Option<String>) {
    let Some(sealed) = payload["sealed"].as_str() else { return (payload, None) };
    let open = || serde_json::from_str(&crate::crypt::ring::global()?.open_text("outbox", sealed)?).map_err(e);
    match open() {
        Ok(p) => (p, None),
        Err(m) => (payload, Some(m)),
    }
}

/// Galat bila isi antrean ini masih tersegel.
pub fn readable(payload: &Value) -> Result<()> {
    if payload["sealed"].is_string() { Err(crate::crypt::ring::UNREADABLE.into()) } else { Ok(()) }
}

pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        let mut db = Connection::open(path).map_err(e)?;
        let current = user_version(&db)?;
        // Cache bisa dibangun ulang, tetapi antrean kirim dan pengaturan tidak. Simpan cadangan
        // sebelum skema berubah supaya update aplikasi tidak bisa menghilangkan email yang belum terkirim.
        if current < MIGRATIONS.len() as i64 && has_tables(&db)? {
            db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").map_err(e)?;
            let mut backup = path.as_os_str().to_owned();
            backup.push(format!(".bak-v{current}"));
            std::fs::copy(path, &backup).map_err(|err| format!("Gagal membuat cadangan database: {err}"))?;
        }
        Self::init(&mut db)?;
        Ok(Store { db })
    }

    pub fn memory() -> Result<Store> {
        let mut db = Connection::open_in_memory().map_err(e)?;
        Self::init(&mut db)?;
        Ok(Store { db })
    }

    fn init(db: &mut Connection) -> Result<()> {
        db.execute_batch("PRAGMA journal_mode=WAL;").map_err(e)?;
        migrate(db, MIGRATIONS)
    }

    pub fn replace_mailboxes(&mut self, list: &[Mailbox]) -> Result<()> {
        let tx = self.db.transaction().map_err(e)?;
        tx.execute("DELETE FROM mailboxes", []).map_err(e)?;
        for m in list {
            tx.execute("INSERT INTO mailboxes VALUES(?1, ?2)", params![m.id, serde_json::to_string(m).map_err(e)?]).map_err(e)?;
        }
        tx.commit().map_err(e)
    }

    /// Folder email, tanpa folder Tugas dan Catatan.
    pub fn mailboxes(&self) -> Result<Vec<Mailbox>> {
        let mut out: Vec<Mailbox> = self.rows("SELECT data FROM mailboxes", [])?;
        let hide = crate::pim_folder::hidden(self);
        out.retain(|m| !hide.contains(&m.id));
        out.sort_by(|a, b| {
            let key = |m: &Mailbox| if m.path.is_empty() { m.name.to_lowercase() } else { m.path.to_lowercase() };
            a.sort.cmp(&b.sort).then_with(|| key(a).cmp(&key(b)))
        });
        Ok(out)
    }

    pub fn mailbox_by_role(&self, role: &str) -> Result<Option<Mailbox>> {
        Ok(self.mailboxes()?.into_iter().find(|m| m.role.as_deref() == Some(role)))
    }

    /// Simpan email. Folder Tugas dan Catatan tidak ikut dicatat; pesan yang hanya ada di sana
    /// bukan email, jadi dibuang dari cache.
    pub fn upsert_emails(&mut self, list: &[Email]) -> Result<()> {
        let hide = crate::pim_folder::hidden(self);
        let tx = self.db.transaction().map_err(e)?;
        for m in list {
            let mut visible = std::borrow::Cow::Borrowed(m);
            if m.mailbox_ids.iter().any(|b| hide.contains(b)) {
                visible.to_mut().mailbox_ids.retain(|b| !hide.contains(b));
                if visible.mailbox_ids.is_empty() {
                    for sql in DELETE_EMAIL {
                        tx.execute(sql, [&m.id]).map_err(e)?;
                    }
                    continue;
                }
            }
            let m = visible.as_ref();
            tx.execute(
                "INSERT INTO emails VALUES(?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET received_at=?2, data=?3",
                params![m.id, m.received_at, serde_json::to_string(m).map_err(e)?],
            )
            .map_err(e)?;
            tx.execute("DELETE FROM email_mailbox WHERE email_id=?1", [&m.id]).map_err(e)?;
            for mb in &m.mailbox_ids {
                tx.execute("INSERT OR IGNORE INTO email_mailbox VALUES(?1, ?2)", params![m.id, mb]).map_err(e)?;
            }
        }
        tx.commit().map_err(e)
    }

    pub fn delete_emails(&mut self, ids: &[String]) -> Result<()> {
        let tx = self.db.transaction().map_err(e)?;
        for id in ids {
            for sql in DELETE_EMAIL {
                tx.execute(sql, [id]).map_err(e)?;
            }
        }
        tx.commit().map_err(e)
    }

    /// Id email berubah di server. Isinya diunduh lagi, karena id lampirannya ikut berubah.
    pub fn rename_email(&mut self, old: &str, new: &str) -> Result<()> {
        if let Some(mut m) = self.email(old)? {
            m.id = new.to_string();
            self.upsert_emails(&[m])?;
            self.delete_emails(&[old.to_string()])?;
        }
        for mut op in self.ops()?.into_iter().filter(|o| o.payload["id"] == old) {
            op.rename(new);
            self.set_op_payload(op.id, &op.payload)?;
        }
        Ok(())
    }

    pub fn clear_emails(&mut self) -> Result<()> {
        self.db.execute_batch("DELETE FROM emails; DELETE FROM email_mailbox; DELETE FROM bodies; DELETE FROM sealed;").map_err(e)
    }

    pub fn email(&self, id: &str) -> Result<Option<Email>> {
        Ok(self.rows("SELECT data FROM emails WHERE id=?1", [id])?.pop())
    }

    pub fn emails_in(&self, mailbox_id: &str, limit: usize) -> Result<Vec<Email>> {
        self.rows(
            "SELECT e.data FROM emails e JOIN email_mailbox m ON m.email_id=e.id WHERE m.mailbox_id=?1 ORDER BY e.received_at DESC, e.id DESC LIMIT ?2",
            params![mailbox_id, limit as i64],
        )
    }

    pub fn emails_with_keyword(&self, slug: &str, limit: usize) -> Result<Vec<Email>> {
        let key = format!("$label-{slug}");
        self.rows(
            "SELECT data FROM emails WHERE EXISTS (SELECT 1 FROM json_each(data, '$.keywords') WHERE value = ?1) ORDER BY received_at DESC, id DESC LIMIT ?2",
            params![key, limit as i64],
        )
    }

    /// Ubah satu keyword pada email di cache.
    pub fn set_keyword(&mut self, id: &str, keyword: &str, value: bool) -> Result<()> {
        let key = keyword.to_string();
        let mut email = self.email(id)?.ok_or("Email tidak ada di cache")?;
        let ada = email.keywords.iter().any(|k| k == &key);
        if value && !ada {
            email.keywords.push(key.clone());
        }
        if !value && ada {
            email.keywords.retain(|k| k != &key);
        }
        self.upsert_emails(&[email]).map_err(e)
    }

    /// Lepas satu keyword dari semua email di cache. Mengembalikan id email yang berubah.
    pub fn clear_keyword(&mut self, keyword: &str) -> Result<Vec<String>> {
        let mut list: Vec<Email> = self.rows("SELECT data FROM emails WHERE EXISTS (SELECT 1 FROM json_each(data, '$.keywords') WHERE value = ?1)", [keyword])?;
        for m in &mut list {
            m.keywords.retain(|k| k != keyword);
        }
        self.upsert_emails(&list)?;
        Ok(list.into_iter().map(|m| m.id).collect())
    }

    pub fn emails_in_thread(&self, thread_id: &str) -> Result<Vec<Email>> {
        self.rows(
            "SELECT data FROM emails WHERE json_extract(data, '$.threadId')=?1 ORDER BY received_at ASC LIMIT 200",
            [thread_id],
        )
    }

    /// Email satu percakapan di satu folder.
    pub fn thread_in(&self, thread_id: &str, mailbox_id: &str) -> Result<Vec<Email>> {
        self.rows(
            "SELECT e.data FROM emails e JOIN email_mailbox m ON m.email_id=e.id WHERE json_extract(e.data, '$.threadId')=?1 AND m.mailbox_id=?2",
            [thread_id, mailbox_id],
        )
    }

    /// Email yang masih ditunda di satu folder, yang paling cepat kembali dulu.
    pub fn snoozed_in(&self, mailbox_id: &str) -> Result<Vec<Email>> {
        self.rows(
            "SELECT e.data FROM snoozed s JOIN emails e ON e.id=s.email_id JOIN email_mailbox m ON m.email_id=e.id WHERE s.returned=0 AND m.mailbox_id=?1 ORDER BY s.until, e.received_at DESC",
            [mailbox_id],
        )
    }

    pub fn snooze_rows(&self) -> Result<Vec<crate::snooze::Row>> {
        let mut q = self.db.prepare("SELECT email_id, print, until, returned FROM snoozed ORDER BY until, email_id").map_err(e)?;
        let rows = q.query_map([], |r| Ok(crate::snooze::Row { email_id: r.get(0)?, print: r.get(1)?, until: r.get(2)?, returned: r.get(3)? })).map_err(e)?;
        rows.collect::<std::result::Result<_, _>>().map_err(e)
    }

    /// Waktu kembali terdekat setelah `now`.
    pub fn snooze_next(&self, now: &str) -> Result<Option<String>> {
        self.db.query_row("SELECT min(until) FROM snoozed WHERE returned=0 AND until > ?1", [now], |r| r.get(0)).map_err(e)
    }

    pub fn snooze_put(&self, r: &crate::snooze::Row) -> Result<()> {
        self.db.execute("INSERT OR REPLACE INTO snoozed VALUES(?1, ?2, ?3, ?4)", params![r.email_id, r.print, r.until, r.returned]).map(|_| ()).map_err(e)
    }

    pub fn snooze_remove(&self, email_id: &str) -> Result<()> {
        self.db.execute("DELETE FROM snoozed WHERE email_id=?1", [email_id]).map(|_| ()).map_err(e)
    }

    pub fn flagged(&self, limit: usize) -> Result<Vec<Email>> {
        self.rows(
            "SELECT data FROM emails WHERE json_extract(data, '$.flagged') = 1 ORDER BY received_at DESC, id DESC LIMIT ?1",
            [limit as i64],
        )
    }

    pub fn by_ids(&self, ids: &[String]) -> Result<Vec<Email>> {
        let mut out = Vec::new();
        for id in ids {
            out.extend(self.email(id)?);
        }
        Ok(out)
    }

    /// Tanggal email terlama di satu folder.
    pub fn oldest_in(&self, mailbox_id: &str) -> Result<Option<String>> {
        self.db
            .query_row(
                "SELECT MIN(e.received_at) FROM emails e JOIN email_mailbox m ON m.email_id=e.id WHERE m.mailbox_id=?1",
                [mailbox_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .map_err(e)
    }

    pub fn replace_calendars(&mut self, list: &[crate::calendar::Calendar]) -> Result<()> {
        let tx = self.db.transaction().map_err(e)?;
        tx.execute("DELETE FROM calendars", []).map_err(e)?;
        for c in list {
            let data = serde_json::to_string(c).map_err(e)?;
            tx.execute("INSERT OR REPLACE INTO calendars(id, data) VALUES(?1, ?2)", params![c.id, data]).map_err(e)?;
        }
        tx.commit().map_err(e)
    }

    pub fn calendars(&self) -> Result<Vec<crate::calendar::Calendar>> {
        self.rows("SELECT data FROM calendars ORDER BY data", [])
    }

    pub fn replace_events(&mut self, list: &[crate::calendar::Event]) -> Result<()> {
        let tx = self.db.transaction().map_err(e)?;
        tx.execute("DELETE FROM events", []).map_err(e)?;
        for ev in list {
            let data = serde_json::to_string(ev).map_err(e)?;
            tx.execute("INSERT OR REPLACE INTO events(id, data) VALUES(?1, ?2)", params![ev.id, data]).map_err(e)?;
        }
        tx.commit().map_err(e)
    }

    pub fn upsert_events(&mut self, list: &[crate::calendar::Event]) -> Result<()> {
        let tx = self.db.transaction().map_err(e)?;
        for ev in list {
            let data = serde_json::to_string(ev).map_err(e)?;
            tx.execute("INSERT OR REPLACE INTO events(id, data) VALUES(?1, ?2)", params![ev.id, data]).map_err(e)?;
        }
        tx.commit().map_err(e)
    }

    pub fn delete_events(&mut self, ids: &[String]) -> Result<()> {
        let tx = self.db.transaction().map_err(e)?;
        for id in ids {
            tx.execute("DELETE FROM events WHERE id=?1", params![id]).map_err(e)?;
        }
        tx.commit().map_err(e)
    }

    pub fn clear_events(&mut self) -> Result<()> {
        self.db.execute("DELETE FROM events", []).map_err(e)?;
        Ok(())
    }

    pub fn event(&self, id: &str) -> Result<Option<crate::calendar::Event>> {
        Ok(self.rows("SELECT data FROM events WHERE id=?1", [id])?.pop())
    }

    pub fn events(&self) -> Result<Vec<crate::calendar::Event>> {
        self.rows("SELECT data FROM events", [])
    }

    pub fn replace_contacts(&mut self, list: &[crate::contacts::Contact]) -> Result<()> {
        let tx = self.db.transaction().map_err(e)?;
        tx.execute("DELETE FROM contacts", []).map_err(e)?;
        for c in list {
            let data = serde_json::to_string(c).map_err(e)?;
            tx.execute(
                "INSERT OR REPLACE INTO contacts(id, sort_name, data) VALUES(?1, ?2, ?3)",
                params![c.id, crate::contacts::sort_key(&c.name), data],
            )
            .map_err(e)?;
        }
        tx.commit().map_err(e)
    }

    pub fn upsert_contacts(&mut self, list: &[crate::contacts::Contact]) -> Result<()> {
        let tx = self.db.transaction().map_err(e)?;
        for c in list {
            let data = serde_json::to_string(c).map_err(e)?;
            tx.execute(
                "INSERT OR REPLACE INTO contacts(id, sort_name, data) VALUES(?1, ?2, ?3)",
                params![c.id, crate::contacts::sort_key(&c.name), data],
            )
            .map_err(e)?;
        }
        tx.commit().map_err(e)
    }

    pub fn delete_contacts(&mut self, ids: &[String]) -> Result<()> {
        let tx = self.db.transaction().map_err(e)?;
        for id in ids {
            tx.execute("DELETE FROM contacts WHERE id=?1", params![id]).map_err(e)?;
        }
        tx.commit().map_err(e)
    }

    pub fn clear_contacts(&mut self) -> Result<()> {
        self.db.execute("DELETE FROM contacts", []).map_err(e)?;
        Ok(())
    }

    /// Cari kontak berdasarkan nama, email, atau organisasi (tanpa beda huruf besar-kecil).
    pub fn contacts(&self, query: Option<&str>) -> Result<Vec<crate::contacts::Contact>> {
        let all: Vec<crate::contacts::Contact> = self.rows("SELECT data FROM contacts ORDER BY sort_name", [])?;
        let Some(q) = query.map(str::trim).filter(|q| !q.is_empty()) else { return Ok(all) };
        let q = q.to_lowercase();
        Ok(all
            .into_iter()
            .filter(|c| {
                c.name.to_lowercase().contains(&q)
                    || c.organization.to_lowercase().contains(&q)
                    || c.emails.iter().any(|e| e.value.to_lowercase().contains(&q))
                    || c.phones.iter().any(|p| p.value.to_lowercase().contains(&q))
            })
            .collect())
    }

    /// Alamat email kontak, unik tanpa beda huruf, urut nama.
    pub fn contact_emails(&self) -> Result<Vec<String>> {
        let list: Vec<crate::contacts::Contact> = self.rows("SELECT data FROM contacts ORDER BY sort_name", [])?;
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for c in list {
            for e in c.emails {
                let key = e.value.to_lowercase();
                if !key.is_empty() && seen.insert(key) {
                    out.push(e.value);
                }
            }
        }
        Ok(out)
    }

    /// Email terbaru di cache, untuk pencarian lokal akun IMAP/POP3.
    pub fn recent(&self, limit: usize) -> Result<Vec<Email>> {
        self.rows("SELECT data FROM emails ORDER BY received_at DESC LIMIT ?1", [limit as i64])
    }

    pub fn addresses(&self) -> Result<Vec<String>> {
        let all: Vec<Email> = self.rows("SELECT data FROM emails ORDER BY received_at DESC LIMIT 2000", [])?;
        let mut out: Vec<String> = Vec::new();
        for m in all {
            for part in std::iter::once(m.from_email.as_str()).chain(m.to.split(',')).chain(m.cc.split(',')) {
                let addr = part.rsplit('<').next().unwrap_or("").trim_end_matches('>').trim();
                if addr.contains('@') && !out.iter().any(|a| a == addr) {
                    out.push(addr.to_string());
                }
            }
        }
        out.truncate(300);
        Ok(out)
    }

    pub fn set_body(&self, email_id: &str, body: &Body) -> Result<()> {
        self.db
            .execute("INSERT OR REPLACE INTO bodies VALUES(?1, ?2)", params![email_id, serde_json::to_string(body).map_err(e)?])
            .map_err(e)?;
        Ok(())
    }

    pub fn body(&self, email_id: &str) -> Result<Option<Body>> {
        Ok(self.rows("SELECT data FROM bodies WHERE email_id=?1", [email_id])?.pop())
    }

    /// Email mentah yang dienkripsi atau ditandatangani, dalam bentuk aslinya dari server.
    pub fn sealed(&self, email_id: &str) -> Result<Option<Vec<u8>>> {
        use rusqlite::OptionalExtension;
        self.db.query_row("SELECT raw FROM sealed WHERE email_id=?1", [email_id], |r| r.get(0)).optional().map_err(e)
    }

    pub fn set_sealed(&self, email_id: &str, raw: &[u8]) -> Result<()> {
        self.db.execute("INSERT OR REPLACE INTO sealed VALUES(?1, ?2)", params![email_id, raw]).map(|_| ()).map_err(e)
    }

    /// Email di cache yang isinya punya Message-ID ini (tanpa kurung sudut). Sampah dan Junk dipilih terakhir.
    pub fn email_by_message_id(&self, message_id: &str, avoid: &[String]) -> Result<Option<Email>> {
        let found: Vec<Email> = self.rows(
            "SELECT e.data FROM bodies b JOIN emails e ON e.id = b.email_id WHERE json_extract(b.data, '$.messageId') = ?1 ORDER BY e.received_at DESC LIMIT 20",
            [message_id],
        )?;
        let pos = found.iter().position(|m| !m.mailbox_ids.iter().any(|b| avoid.contains(b))).unwrap_or(0);
        Ok(found.into_iter().nth(pos))
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.db.execute("INSERT OR REPLACE INTO meta VALUES(?1, ?2)", params![key, value]).map_err(e)?;
        Ok(())
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        self.db.query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0)).optional().map_err(e)
    }

    pub fn remove_meta(&self, key: &str) -> Result<()> {
        self.db.execute("DELETE FROM meta WHERE key=?1", [key]).map_err(e)?;
        Ok(())
    }

    fn pim_query(&self, filter: &str, args: &[&str]) -> Result<Vec<PimRow>> {
        let sql = format!("SELECT uid, server_id, folder, stale, updated, data, dirty, deleted, error FROM pim WHERE {filter} ORDER BY uid");
        let mut q = self.db.prepare(&sql).map_err(e)?;
        let rows = q
            .query_map(rusqlite::params_from_iter(args), |r| {
                Ok(PimRow {
                    uid: r.get(0)?,
                    server_id: r.get(1)?,
                    folder: r.get(2)?,
                    stale: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(),
                    updated: r.get(4)?,
                    data: r.get(5)?,
                    dirty: r.get(6)?,
                    deleted: r.get(7)?,
                    error: r.get(8)?,
                })
            })
            .map_err(e)?;
        rows.collect::<std::result::Result<_, _>>().map_err(e)
    }

    /// Semua baris satu jenis, tanpa isi pesannya (bisa besar).
    pub fn pim_rows(&self, kind: &str) -> Result<Vec<PimRow>> {
        self.pim_query("kind = ?1", &[kind])
    }

    pub fn pim_row(&self, kind: &str, uid: &str) -> Result<Option<PimRow>> {
        Ok(self.pim_query("kind = ?1 AND uid = ?2", &[kind, uid])?.pop())
    }

    pub fn pim_raw(&self, kind: &str, uid: &str) -> Result<Option<Vec<u8>>> {
        self.db
            .query_row("SELECT raw FROM pim WHERE kind = ?1 AND uid = ?2", [kind, uid], |r| r.get(0))
            .optional()
            .map_err(e)
    }

    /// Simpan baris. `raw` kosong berarti isi pesan yang sudah ada dipertahankan.
    pub fn pim_put(&self, kind: &str, row: &PimRow, raw: Option<&[u8]>) -> Result<()> {
        let stale = serde_json::to_string(&row.stale).map_err(|x| x.to_string())?;
        self.db
            .execute(
                "INSERT INTO pim(kind, uid, server_id, stale, updated, data, raw, dirty, deleted, error, folder)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, COALESCE(?7, x''), ?8, ?9, ?10, ?11)
                 ON CONFLICT(kind, uid) DO UPDATE SET server_id = excluded.server_id, folder = excluded.folder, stale = excluded.stale, updated = excluded.updated,
                   data = excluded.data, raw = COALESCE(?7, raw), dirty = excluded.dirty, deleted = excluded.deleted, error = excluded.error",
                rusqlite::params![kind, row.uid, row.server_id, stale, row.updated, row.data, raw, row.dirty, row.deleted, row.error, row.folder],
            )
            .map(|_| ())
            .map_err(e)
    }

    /// Jalankan `f` dalam satu transaksi; galat membatalkan semuanya.
    pub fn pim_batch<T>(&self, f: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
        let tx = self.db.unchecked_transaction().map_err(e)?;
        let out = f(self)?;
        tx.commit().map_err(e)?;
        Ok(out)
    }

    pub fn pim_remove(&self, kind: &str, uid: &str) -> Result<()> {
        self.db.execute("DELETE FROM pim WHERE kind = ?1 AND uid = ?2", [kind, uid]).map(|_| ()).map_err(e)
    }

    pub fn push_op(&self, kind: &str, payload: &Value) -> Result<i64> {
        self.db.execute("INSERT INTO ops(kind, payload) VALUES(?1, ?2)", params![kind, pack(payload)?]).map_err(e)?;
        Ok(self.db.last_insert_rowid())
    }

    pub fn ops(&self) -> Result<Vec<Op>> {
        let mut stmt = self.db.prepare("SELECT id, kind, payload, error FROM ops ORDER BY id").map_err(e)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?)))
            .map_err(e)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, kind, payload, error) = row.map_err(e)?;
            let (payload, locked) = unpack(serde_json::from_str(&payload).map_err(e)?);
            out.push(Op { id, kind, payload, error: locked.or(error) });
        }
        Ok(out)
    }

    /// Email yang belum terkirim (id, waktu boleh dikirim), tanpa memuat isi dan lampirannya.
    pub fn pending_sends(&self) -> Result<Vec<(i64, chrono::DateTime<chrono::Utc>)>> {
        let mut stmt = self.db.prepare("SELECT id, coalesce(json_extract(payload, '$.sendAfter'), '1970-01-01T00:00:00Z') FROM ops WHERE kind='send' AND error IS NULL").map_err(e)?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).map_err(e)?;
        let mut out = Vec::new();
        for row in rows {
            let (id, at) = row.map_err(e)?;
            out.push((id, chrono::DateTime::parse_from_rfc3339(&at).map_err(e)?.to_utc()));
        }
        Ok(out)
    }

    /// Email yang belum terkirim: (semua, yang terjadwal).
    pub fn unsent(&self) -> Result<(u32, u32)> {
        self.db.query_row("SELECT count(*), count(CASE WHEN error IS NULL THEN json_extract(payload, '$.sendAt') END) FROM ops WHERE kind='send'", [], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)
    }

    /// Email terjadwal yang lampirannya masih menunjuk email lain di server.
    pub fn unsecured_sends(&self) -> Result<Vec<i64>> {
        let mut stmt = self.db.prepare("SELECT id FROM ops WHERE kind='send' AND error IS NULL AND json_extract(payload, '$.sendAt') IS NOT NULL AND EXISTS(SELECT 1 FROM json_each(payload, '$.attachments') WHERE coalesce(json_extract(value, '$.blobId'), '') <> '' AND coalesce(json_extract(value, '$.data'), '') = '')").map_err(e)?;
        let rows = stmt.query_map([], |r| r.get(0)).map_err(e)?;
        rows.collect::<std::result::Result<_, _>>().map_err(e)
    }

    pub fn set_op_error(&self, id: i64, error: &str) -> Result<()> {
        self.db.execute("UPDATE ops SET error=?2 WHERE id=?1", params![id, error]).map_err(e)?;
        Ok(())
    }

    pub fn clear_op_error(&self, id: i64) -> Result<()> {
        self.db.execute("UPDATE ops SET error=NULL WHERE id=?1", [id]).map_err(e)?;
        Ok(())
    }

    pub fn set_op_payload(&self, id: i64, payload: &Value) -> Result<()> {
        readable(payload)?;
        self.db.execute("UPDATE ops SET payload=?2 WHERE id=?1", params![id, pack(payload)?]).map_err(e)?;
        Ok(())
    }

    /// Segel email terenkripsi yang diantrekan versi lama.
    pub fn seal_old(&self) -> Result<()> {
        let mut stmt = self.db.prepare("SELECT id, payload FROM ops WHERE kind='send' AND json_extract(payload, '$.protect.encrypt') = 1").map_err(e)?;
        let old: Vec<(i64, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?.collect::<std::result::Result<_, _>>().map_err(e)?;
        if old.is_empty() {
            return Ok(());
        }
        // Isi lama ditimpa nol, bukan hanya ditandai kosong.
        self.db.execute_batch("PRAGMA secure_delete=ON;").map_err(e)?;
        for (id, payload) in old {
            self.set_op_payload(id, &serde_json::from_str(&payload).map_err(e)?)?;
        }
        self.db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA secure_delete=OFF;").map_err(e)
    }

    pub fn delete_op(&self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM ops WHERE id=?1", [id]).map_err(e)?;
        Ok(())
    }

    fn rows<T: for<'a> Deserialize<'a>>(&self, sql: &str, p: impl rusqlite::Params) -> Result<Vec<T>> {
        let mut stmt = self.db.prepare(sql).map_err(e)?;
        let rows = stmt.query_map(p, |r| r.get::<_, String>(0)).map_err(e)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(serde_json::from_str(&row.map_err(e)?).map_err(e)?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn email(id: &str, at: &str, mb: &str) -> Email {
        Email { id: id.into(), received_at: at.into(), mailbox_ids: vec![mb.into()], from_email: format!("{id}@x.test"), ..Default::default() }
    }

    #[test]
    fn email_terurut_terbaru_dan_pindah_folder() {
        let mut s = Store::memory().unwrap();
        s.upsert_emails(&[email("a", "2026-01-01T00:00:00Z", "in"), email("b", "2026-02-01T00:00:00Z", "in")]).unwrap();
        let ids: Vec<_> = s.emails_in("in", 10).unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(ids, ["b", "a"]);
        s.upsert_emails(&[email("b", "2026-02-01T00:00:00Z", "trash")]).unwrap();
        assert_eq!(s.emails_in("in", 10).unwrap().len(), 1);
        assert_eq!(s.emails_in("trash", 10).unwrap().len(), 1);
        s.delete_emails(&["a".into(), "b".into()]).unwrap();
        assert_eq!(s.emails_in("trash", 10).unwrap().len(), 0);
    }

    #[test]
    fn email_dicari_menurut_message_id() {
        let mut s = Store::memory().unwrap();
        s.upsert_emails(&[email("a", "2026-01-02T00:00:00Z", "trash"), email("b", "2026-01-01T00:00:00Z", "in"), email("c", "2026-01-01T00:00:00Z", "in")]).unwrap();
        let body = |mid: &str| Body { message_id: mid.into(), ..Default::default() };
        s.set_body("a", &body("x@y")).unwrap();
        s.set_body("b", &body("x@y")).unwrap();
        s.set_body("c", &body("lain@y")).unwrap();
        assert_eq!(s.email_by_message_id("x@y", &["trash".into()]).unwrap().unwrap().id, "b");
        assert_eq!(s.email_by_message_id("x@y", &[]).unwrap().unwrap().id, "a");
        assert!(s.email_by_message_id("tidak@ada", &[]).unwrap().is_none());
    }

    #[test]
    fn meta_antrean_dan_alamat() {
        let mut s = Store::memory().unwrap();
        assert_eq!(s.meta("x").unwrap(), None);
        s.set_meta("x", "1").unwrap();
        assert_eq!(s.meta("x").unwrap().as_deref(), Some("1"));
        let id = s.push_op("flag", &json!({"id": "a"})).unwrap();
        s.set_op_error(id, "gagal").unwrap();
        assert_eq!(s.ops().unwrap()[0].error.as_deref(), Some("gagal"));
        s.delete_op(id).unwrap();
        assert!(s.ops().unwrap().is_empty());
        let mut m = email("a", "2026-01-01T00:00:00Z", "in");
        m.to = "Budi <budi@x.test>, c@x.test".into();
        s.upsert_emails(&[m]).unwrap();
        assert_eq!(s.addresses().unwrap(), ["a@x.test", "budi@x.test", "c@x.test"]);
    }

    /// Email yang akan dienkripsi tidak boleh terbaca dari berkas database selama menunggu.
    #[test]
    fn email_terenkripsi_di_antrean_tersegel() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        let secret = json!({ "to": "budi@x.test", "subject": "RahasiaSubjek", "html": "RahasiaIsi", "sendAfter": "2030-01-01T00:00:00Z", "sendAt": "2030-01-01T00:00:00Z",
            "attachments": [{ "blobId": "b1", "name": "RahasiaBerkas.pdf", "data": "" }], "protect": { "method": "pgp", "sign": true, "encrypt": true } });
        let s = Store::open(&path).unwrap();
        let id = s.push_op("send", &secret).unwrap();
        // Antrean dari versi lama, masih terbuka.
        s.db.execute("INSERT INTO ops(kind, payload) VALUES('send', ?1)", [secret.to_string()]).unwrap();
        s.seal_old().unwrap();
        drop(s);
        for f in std::fs::read_dir(dir.path()).unwrap() {
            let raw = String::from_utf8_lossy(&std::fs::read(f.unwrap().path()).unwrap()).to_string();
            assert!(!raw.contains("Rahasia") && !raw.contains("budi@x.test"));
        }
        let s = Store::open(&path).unwrap();
        assert!(s.ops().unwrap().iter().all(|o| o.payload == secret && o.error.is_none()));
        assert_eq!((s.pending_sends().unwrap().len(), s.unsent().unwrap(), s.unsecured_sends().unwrap().len()), (2, (2, 2), 2));
        let mut full = secret.clone();
        full["attachments"][0]["data"] = json!("QQ==");
        s.set_op_payload(id, &full).unwrap();
        assert_eq!(s.unsecured_sends().unwrap().len(), 1);
        // Kunci hilang: isinya tidak bisa dibuka, tidak terkirim kosong, dan tidak tertimpa.
        s.db.execute("UPDATE ops SET payload=json_set(payload, '$.sealed', 'AAAA') WHERE id=?1", [id]).unwrap();
        let op = s.ops().unwrap().remove(0);
        assert_eq!(op.error.as_deref(), Some(crate::crypt::ring::UNREADABLE));
        assert!(s.set_op_payload(id, &op.payload).is_err() && crate::ops::cancel_send(&s, id).is_err() && crate::outbox::send_now(&s, id).is_err());
        assert!(crate::outbox::due(&s).unwrap().iter().all(|o| o.id != id));
        s.delete_op(id).unwrap();
        // Email biasa tetap seperti semula.
        let id = s.push_op("send", &json!({ "subject": "Biasa" })).unwrap();
        assert_eq!(s.db.query_row("SELECT payload FROM ops WHERE id=?1", [id], |r| r.get::<_, String>(0)).unwrap(), r#"{"subject":"Biasa"}"#);
    }

    const OLD_SCHEMA: &str = "CREATE TABLE mailboxes(id TEXT PRIMARY KEY, data TEXT NOT NULL);
        CREATE TABLE emails(id TEXT PRIMARY KEY, received_at TEXT NOT NULL, data TEXT NOT NULL);
        CREATE TABLE email_mailbox(email_id TEXT NOT NULL, mailbox_id TEXT NOT NULL, PRIMARY KEY(email_id, mailbox_id));
        CREATE TABLE bodies(email_id TEXT PRIMARY KEY, data TEXT NOT NULL);
        CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
        CREATE TABLE ops(id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, payload TEXT NOT NULL, error TEXT);";

    fn version(db: &Connection) -> i64 {
        db.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap()
    }

    #[test]
    fn database_baru_langsung_di_versi_terbaru() {
        let s = Store::memory().unwrap();
        assert_eq!(version(&s.db), MIGRATIONS.len() as i64);
    }

    #[test]
    fn database_lama_tanpa_versi_dipertahankan_isinya() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lama.db");
        {
            // Database dari aplikasi sebelum ada nomor versi.
            let db = Connection::open(&path).unwrap();
            db.execute_batch(OLD_SCHEMA).unwrap();
            db.execute("INSERT INTO ops(kind, payload) VALUES('send', '{\"subject\":\"belum terkirim\"}')", []).unwrap();
            db.execute("INSERT INTO meta VALUES('signature', 'Salam')", []).unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.ops().unwrap()[0].payload["subject"], "belum terkirim");
        assert_eq!(s.meta("signature").unwrap().as_deref(), Some("Salam"));
        assert_eq!(version(&s.db), MIGRATIONS.len() as i64);
        assert!(dir.path().join("lama.db.bak-v0").exists(), "cadangan sebelum migrasi");
    }

    #[test]
    fn membuka_dua_kali_tidak_membuat_cadangan_baru() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        drop(Store::open(&path).unwrap());
        drop(Store::open(&path).unwrap());
        assert!(std::fs::read_dir(dir.path()).unwrap().all(|f| !f.unwrap().file_name().to_string_lossy().contains(".bak")));
    }

    #[test]
    fn database_dari_versi_lebih_baru_ditolak_tanpa_diubah() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("baru.db");
        {
            let db = Connection::open(&path).unwrap();
            db.execute_batch("CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);").unwrap();
            db.pragma_update(None, "user_version", 99).unwrap();
        }
        let err = Store::open(&path).err().unwrap();
        assert!(err.contains("lebih baru"), "{err}");
        assert_eq!(version(&Connection::open(&path).unwrap()), 99);
    }

    #[test]
    fn migrasi_yang_gagal_dibatalkan_seluruhnya() {
        let mut db = Connection::open_in_memory().unwrap();
        let steps = ["CREATE TABLE a(x); INSERT INTO a VALUES(1);", "CREATE TABLE b(x); INSERT INTO tidak_ada VALUES(1);"];
        assert!(migrate(&mut db, &steps).is_err());
        assert_eq!(version(&db), 1, "langkah 1 tersimpan");
        assert!(db.prepare("SELECT 1 FROM b").is_err(), "langkah 2 tidak setengah jalan");
        assert!(migrate(&mut db, &steps[..1]).is_ok());
    }

    #[test]
    fn migrasi_kedua_menambah_tabel_kontak_tanpa_menghapus_antrean() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.db");
        {
            // Database yang baru menjalankan migrasi pertama.
            let db = Connection::open(&path).unwrap();
            db.execute_batch(OLD_SCHEMA).unwrap();
            db.execute_batch("CREATE INDEX email_mailbox_m ON email_mailbox(mailbox_id);").unwrap();
            db.pragma_update(None, "user_version", 1).unwrap();
            db.execute("INSERT INTO ops(kind, payload) VALUES('send', '{\"subject\":\"tetap ada\"}')", []).unwrap();
            db.execute("INSERT INTO meta VALUES('signature', 'Salam')", []).unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(version(&s.db), MIGRATIONS.len() as i64);
        assert!(MIGRATIONS.len() >= 2, "migrasi kedua ada");
        assert_eq!(s.ops().unwrap()[0].payload["subject"], "tetap ada");
        assert_eq!(s.meta("signature").unwrap().as_deref(), Some("Salam"));
        assert!(s.contacts(None).unwrap().is_empty());
        assert!(dir.path().join("v1.db.bak-v1").exists(), "cadangan sebelum migrasi kedua");
    }
}
