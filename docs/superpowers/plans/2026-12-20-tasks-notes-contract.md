# Tasks and Notes: shared contract for parallel work

Spec: `docs/superpowers/specs/2026-12-11-tasks-notes-design.md`. Where this file differs from the spec, this file wins.

## Ground rules for every agent

- Work only in your own copy of the repo. Touch only the files you own. No git commit, push, stash, checkout. No dev server. No network calls to real mail servers.
- Code comments short, in Indonesian, like the existing code. UI strings are Indonesian keys passed to `t("...")`; list every new key with its English text in your report (and in the locale fragment you own). Rust error strings are Indonesian; list them with English too.
- No new dependencies unless your brief says so. Write tests. Report what you could not verify.

## Decisions

- **Identity is `uid`.** The server message id changes on each save, so commands, UI keys and store rows use `uid`.
- **Folder choice.** Candidate names: JMAP/IMAP "Tasks"/"Notes", EWS "Lettra Tasks"/"Lettra Notes". An existing candidate is used only if it is empty or holds only our items (Tasks: header `X-Lettra-Type: task`; Notes: `X-Uniform-Type-Identifier: com.apple.mail-note`). If it holds ordinary mail, fall back to "Lettra Tasks"/"Lettra Notes", so a user's own folder is never hidden or changed. The chosen folder id is remembered in store meta `pim.folder.tasks` / `pim.folder.notes`; only that folder is hidden from the mail UI.
- **Folders are created on the first save only**, never by a sync.
- **Never delete a message that does not carry our marker and the same uid.** Upload first, delete the old copy only after the upload succeeded.
- **Foreign or broken items** are left untouched on the server.

## Rust types (serde camelCase)

```rust
// tasks.rs
pub struct Task {
  pub uid: String, pub id: String,          // id = server message id, "" while not uploaded
  pub title: String, pub notes: String,
  pub due: Option<String>,                  // "YYYY-MM-DD" or local "YYYY-MM-DDTHH:MM:SS"
  pub start: Option<String>,                // same forms
  pub time_zone: Option<String>,            // IANA, only with a timed due
  pub priority: String,                     // "high" | "normal" | "low"
  pub status: String,                       // "todo" | "doing" | "done"
  pub percent: u32, pub completed_at: Option<String>, // RFC 3339 UTC
  pub list: String,                         // "" = no list
  pub rule: Option<crate::calendar::Rule>,
  pub alert_minutes: Option<u32>,           // before due; date-only due counts from 09:00 local
  pub parent: Option<String>,               // parent uid, one level
  pub order: i64,                           // X-LETTRA-ORDER
  pub email_id: Option<String>,             // Message-ID without <>
  pub created: String, pub updated: String, // RFC 3339 UTC
  pub extra: Vec<String>,                   // unknown VTODO lines kept verbatim (unfolded)
}
pub fn parse_message(raw: &[u8], id: &str) -> Option<Task>;   // None = not a task
pub fn build_message(t: &Task, from: &str) -> Vec<u8>;
pub fn validate(t: &Task) -> Result<(), String>;
/// Next task of a repeating one; None when the rule has ended.
pub fn next_task(done: &Task, new_uid: &str, now: DateTime<Utc>) -> Option<Task>;
pub fn due_at(t: &Task) -> Option<DateTime<Utc>>;

// notes.rs
pub struct Note {
  pub uid: String, pub id: String,
  pub title: String, pub html: String,      // sanitized body; inline images as <img data-cid="...">
  pub text: String,                         // plain text, for search and preview
  pub labels: Vec<String>, pub pinned: bool,
  pub created: String, pub updated: String, // RFC 3339 UTC
  pub files: Vec<NoteFile>, pub read_only: bool,
}
pub struct NoteFile { pub name: String, pub mime: String, pub size: usize, pub cid: Option<String>, pub data: Option<String> } // data = base64, omitted in lists
pub struct NoteInput { pub uid: Option<String>, pub html: String, pub labels: Vec<String>, pub pinned: bool, pub files: Vec<NoteFile> }
pub fn parse_message(raw: &[u8], id: &str, with_data: bool) -> Option<Note>; // None = not a note
pub fn build_message(input: &NoteInput, uid: &str, created: &str, now: &str, from: &str, old_raw: Option<&[u8]>) -> Result<Vec<u8>, String>;

// pim_folder.rs
pub enum Kind { Tasks, Notes }
pub async fn find(a: &Active, kind: Kind) -> Result<Option<String>, Error>;   // remembered or usable existing folder
pub async fn ensure(a: &Active, kind: Kind) -> Result<String, Error>;         // find or create
pub async fn list(a: &Active, folder: &str) -> Result<Vec<String>, Error>;    // all message ids
pub async fn fetch(a: &Active, folder: &str, ids: &[String]) -> Result<Vec<(String, Vec<u8>)>, Error>;
pub async fn upload(a: &Active, folder: &str, raw: &[u8], kind: Kind, uid: &str) -> Result<String, Error>;
pub async fn delete(a: &Active, folder: &str, ids: &[String]) -> Result<(), Error>; // permanent
pub fn hidden(db: &Store) -> Vec<String>;                                     // folder ids hidden from mail
```

## TypeScript (`src/data/pim.ts`, already written)

UI components take `backend: TasksApi` / `NotesApi` from that file, not the whole Backend.

## Commands (wired by the integrator)

`tasks_list`, `task_save(input)`, `task_delete(uid)`, `task_toggle(uid, done)`, `task_lists_rename(from, to)`, `notes_list`, `note_get(uid)`, `note_save(input)`, `note_delete(uid)`, `note_labels_rename(from, to)`, `email_open_by_message_id(messageId)`.
