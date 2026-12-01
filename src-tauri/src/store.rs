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

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Mailbox {
    pub id: String,
    pub name: String,
    pub role: Option<String>,
    pub unread: u64,
    pub total: u64,
    pub sort: u64,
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
    pub mailbox_ids: Vec<String>,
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
}

#[derive(Serialize, Clone, Debug)]
pub struct Op {
    pub id: i64,
    pub kind: String,
    pub payload: Value,
    pub error: Option<String>,
}

pub struct Store {
    db: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        Self::init(Connection::open(path).map_err(e)?)
    }

    pub fn memory() -> Result<Store> {
        Self::init(Connection::open_in_memory().map_err(e)?)
    }

    fn init(db: Connection) -> Result<Store> {
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS mailboxes(id TEXT PRIMARY KEY, data TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS emails(id TEXT PRIMARY KEY, received_at TEXT NOT NULL, data TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS email_mailbox(email_id TEXT NOT NULL, mailbox_id TEXT NOT NULL, PRIMARY KEY(email_id, mailbox_id));
             CREATE INDEX IF NOT EXISTS email_mailbox_m ON email_mailbox(mailbox_id);
             CREATE TABLE IF NOT EXISTS bodies(email_id TEXT PRIMARY KEY, data TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS ops(id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, payload TEXT NOT NULL, error TEXT);",
        )
        .map_err(e)?;
        Ok(Store { db })
    }

    pub fn replace_mailboxes(&mut self, list: &[Mailbox]) -> Result<()> {
        let tx = self.db.transaction().map_err(e)?;
        tx.execute("DELETE FROM mailboxes", []).map_err(e)?;
        for m in list {
            tx.execute("INSERT INTO mailboxes VALUES(?1, ?2)", params![m.id, serde_json::to_string(m).map_err(e)?]).map_err(e)?;
        }
        tx.commit().map_err(e)
    }

    pub fn mailboxes(&self) -> Result<Vec<Mailbox>> {
        let mut out: Vec<Mailbox> = self.rows("SELECT data FROM mailboxes", [])?;
        out.sort_by(|a, b| a.sort.cmp(&b.sort).then_with(|| a.name.cmp(&b.name)));
        Ok(out)
    }

    pub fn mailbox_by_role(&self, role: &str) -> Result<Option<Mailbox>> {
        Ok(self.mailboxes()?.into_iter().find(|m| m.role.as_deref() == Some(role)))
    }

    pub fn upsert_emails(&mut self, list: &[Email]) -> Result<()> {
        let tx = self.db.transaction().map_err(e)?;
        for m in list {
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
            for sql in ["DELETE FROM emails WHERE id=?1", "DELETE FROM email_mailbox WHERE email_id=?1", "DELETE FROM bodies WHERE email_id=?1"] {
                tx.execute(sql, [id]).map_err(e)?;
            }
        }
        tx.commit().map_err(e)
    }

    pub fn clear_emails(&mut self) -> Result<()> {
        self.db.execute_batch("DELETE FROM emails; DELETE FROM email_mailbox; DELETE FROM bodies;").map_err(e)
    }

    pub fn email(&self, id: &str) -> Result<Option<Email>> {
        Ok(self.rows("SELECT data FROM emails WHERE id=?1", [id])?.pop())
    }

    pub fn emails_in(&self, mailbox_id: &str, limit: usize) -> Result<Vec<Email>> {
        self.rows(
            "SELECT e.data FROM emails e JOIN email_mailbox m ON m.email_id=e.id WHERE m.mailbox_id=?1 ORDER BY e.received_at DESC LIMIT ?2",
            params![mailbox_id, limit as i64],
        )
    }

    /// Semua email dalam satu percakapan, lintas folder, urut lama ke baru.
    pub fn emails_in_thread(&self, thread_id: &str) -> Result<Vec<Email>> {
        self.rows(
            "SELECT data FROM emails WHERE json_extract(data, '$.threadId')=?1 ORDER BY received_at ASC LIMIT 200",
            [thread_id],
        )
    }

    pub fn flagged(&self, limit: usize) -> Result<Vec<Email>> {
        self.rows(
            "SELECT data FROM emails WHERE json_extract(data, '$.flagged') = 1 ORDER BY received_at DESC LIMIT ?1",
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

    pub fn count_in(&self, mailbox_id: &str) -> Result<usize> {
        self.db
            .query_row("SELECT COUNT(*) FROM email_mailbox WHERE mailbox_id=?1", [mailbox_id], |r| r.get::<_, i64>(0))
            .map(|n| n as usize)
            .map_err(e)
    }

    /// Alamat yang pernah muncul di cache, untuk saran penerima.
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

    pub fn push_op(&self, kind: &str, payload: &Value) -> Result<i64> {
        self.db.execute("INSERT INTO ops(kind, payload) VALUES(?1, ?2)", params![kind, payload.to_string()]).map_err(e)?;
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
            out.push(Op { id, kind, payload: serde_json::from_str(&payload).map_err(e)?, error });
        }
        Ok(out)
    }

    pub fn set_op_error(&self, id: i64, error: &str) -> Result<()> {
        self.db.execute("UPDATE ops SET error=?2 WHERE id=?1", params![id, error]).map_err(e)?;
        Ok(())
    }

    pub fn clear_op_error(&self, id: i64) -> Result<()> {
        self.db.execute("UPDATE ops SET error=NULL WHERE id=?1", [id]).map_err(e)?;
        Ok(())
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
        assert_eq!(s.count_in("trash").unwrap(), 1);
        s.delete_emails(&["a".into(), "b".into()]).unwrap();
        assert_eq!(s.count_in("trash").unwrap(), 0);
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
}
