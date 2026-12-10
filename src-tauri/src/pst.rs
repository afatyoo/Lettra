//! Membaca berkas Outlook .pst (format Unicode) dan menyusun tiap email jadi MIME
//! supaya bisa diunggah ke akun mana pun: JMAP Email/import, IMAP APPEND, EWS CreateItem.
//! PST menyimpan properti MAPI, bukan MIME, jadi header dan isi disusun ulang di sini.
//! Semua tipe dari crate outlook-pst memakai Rc, jadi fungsi ini dijalankan di thread biasa.
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::{DateTime, TimeZone, Utc};
use outlook_pst::ltp::prop_context::PropertyValue;
use outlook_pst::messaging::attachment::{Attachment, AttachmentData, UnicodeAttachment};
use outlook_pst::messaging::folder::Folder;
use outlook_pst::messaging::message::{Message, UnicodeMessage};
use outlook_pst::messaging::store::{Store, UnicodeStore};
use outlook_pst::ndb::node_id::NodeId;
use outlook_pst::UnicodePstFile;
use serde::Serialize;
use std::path::Path;
use std::rc::Rc;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PstFolder {
    /// Jalur folder dalam PST, digabung "/" (nama yang mengandung "/" diganti "∕").
    pub id: String,
    pub name: String,
    pub depth: u32,
    pub count: u32,
    /// Peran folder tujuan yang cocok (inbox, sent, ...), kalau namanya dikenali.
    pub role: Option<String>,
    /// Folder berisi email (bukan kontak, kalender, tugas).
    pub mail: bool,
    /// "mail", "contacts", "calendar", atau "other" (tugas, catatan, jurnal).
    pub kind: String,
}

/// Satu email yang siap diunggah.
#[derive(Debug, Clone, Default)]
pub struct PstMail {
    pub raw: Vec<u8>,
    pub seen: bool,
    pub flagged: bool,
    pub draft: bool,
    pub received: Option<DateTime<Utc>>,
    /// Message-ID tanpa kurung sudut, untuk mencegah duplikat.
    pub message_id: Option<String>,
}

/// Bahan MIME yang dibaca dari properti MAPI; dipisah supaya bisa diuji tanpa berkas PST.
#[derive(Debug, Clone, Default)]
pub struct Parts {
    pub headers: Option<String>,
    pub subject: String,
    pub from: Option<(String, String)>,
    pub to: Vec<(String, String)>,
    pub cc: Vec<(String, String)>,
    pub bcc: Vec<(String, String)>,
    pub date: Option<DateTime<Utc>>,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Option<String>,
    pub text: Option<String>,
    /// Isi HTML apa adanya, dengan nama charset-nya.
    pub html: Option<(Vec<u8>, String)>,
    pub files: Vec<File>,
}

#[derive(Debug, Clone, Default)]
pub struct File {
    pub name: String,
    pub mime: String,
    pub data: Vec<u8>,
    pub cid: Option<String>,
    /// Lampiran berupa email lain (message/rfc822).
    pub message: bool,
}

const MSGFLAG_READ: i32 = 0x1;
const MSGFLAG_UNSENT: i32 = 0x8;

fn err(e: impl std::fmt::Display) -> String {
    format!("Berkas PST tidak bisa dibaca: {e}")
}

fn open(path: &Path) -> Result<Rc<UnicodeStore>, String> {
    let file = match UnicodePstFile::open(path) {
        Ok(f) => f,
        Err(_) if outlook_pst::AnsiPstFile::open(path).is_ok() => {
            return Err("Format PST lama (ANSI, Outlook 97-2002) belum didukung. Simpan ulang sebagai PST Unicode dari Outlook.".into())
        }
        Err(e) => return Err(err(e)),
    };
    UnicodeStore::read(Rc::new(file)).map_err(err)
}

fn text(v: Option<&PropertyValue>) -> Option<String> {
    let s = match v? {
        PropertyValue::Unicode(x) => x.to_string(),
        PropertyValue::String8(x) => x.to_string(),
        _ => return None,
    };
    let s = clean(&s);
    (!s.is_empty()).then_some(s)
}

/// Buang NUL di akhir dan penanda awalan subjek Outlook (\u{1} lalu satu karakter panjang awalan).
fn clean(s: &str) -> String {
    let s = s.trim_end_matches('\0');
    match s.strip_prefix('\u{1}') {
        Some(rest) => rest.chars().skip(1).collect(),
        None => s.to_string(),
    }
}

fn int(v: Option<&PropertyValue>) -> Option<i32> {
    match v? {
        PropertyValue::Integer32(n) => Some(*n),
        _ => None,
    }
}

/// FILETIME (100 ns sejak 1601) ke waktu UTC.
pub fn filetime(v: i64) -> Option<DateTime<Utc>> {
    let secs = v / 10_000_000 - 11_644_473_600;
    (secs > 0).then(|| Utc.timestamp_opt(secs, 0).single()).flatten()
}

fn time(v: Option<&PropertyValue>) -> Option<DateTime<Utc>> {
    match v? {
        PropertyValue::Time(t) => filetime(*t),
        _ => None,
    }
}

fn binary(v: Option<&PropertyValue>) -> Option<Vec<u8>> {
    match v? {
        PropertyValue::Binary(b) => Some(b.buffer().to_vec()),
        _ => None,
    }
}

/// Nama charset MIME untuk code page Windows. Isi HTML tidak diubah, cukup diberi label.
pub fn charset(cp: Option<i32>) -> &'static str {
    match cp {
        Some(20127) => "us-ascii",
        Some(28591) => "iso-8859-1",
        Some(28592) => "iso-8859-2",
        Some(28595) => "iso-8859-5",
        Some(28597) => "iso-8859-7",
        Some(28599) => "iso-8859-9",
        Some(28605) => "iso-8859-15",
        Some(n @ 1250..=1258) => ["windows-1250", "windows-1251", "windows-1252", "windows-1253", "windows-1254", "windows-1255", "windows-1256", "windows-1257", "windows-1258"][(n - 1250) as usize],
        Some(874) => "windows-874",
        Some(932) => "shift_jis",
        Some(936) => "gb2312",
        Some(949) => "ks_c_5601-1987",
        Some(950) => "big5",
        Some(50220) | Some(50221) | Some(50222) => "iso-2022-jp",
        Some(51932) => "euc-jp",
        Some(52936) => "hz-gb-2312",
        Some(54936) => "gb18030",
        Some(20866) => "koi8-r",
        _ => "utf-8",
    }
}

/// Peran folder tujuan dari nama folder Outlook (Inggris dan Indonesia).
pub fn role_for(name: &str) -> Option<&'static str> {
    match name.trim().to_lowercase().as_str() {
        "inbox" | "kotak masuk" => Some("inbox"),
        "sent items" | "sent" | "sent mail" | "item terkirim" | "terkirim" => Some("sent"),
        "deleted items" | "trash" | "item terhapus" | "sampah" => Some("trash"),
        "drafts" | "draft" | "konsep" => Some("drafts"),
        "junk email" | "junk e-mail" | "junk" | "spam" | "email sampah" => Some("junk"),
        "archive" | "arsip" => Some("archive"),
        _ => None,
    }
}

fn folder_id(path: &[String]) -> String {
    path.iter().map(|p| p.replace('/', "∕")).collect::<Vec<_>>().join("/")
}

fn sub_folders(store: &Rc<UnicodeStore>, f: &Rc<dyn Folder>) -> Vec<Rc<dyn Folder>> {
    let Some(table) = f.hierarchy_table() else { return Vec::new() };
    table
        .rows_matrix()
        .filter_map(|row| {
            let eid = store.properties().make_entry_id(NodeId::from(u32::from(row.id()))).ok()?;
            store.open_folder(&eid).ok()
        })
        .collect()
}

type Found = Vec<(Vec<String>, Rc<dyn Folder>)>;

fn walk(store: &Rc<UnicodeStore>, f: &Rc<dyn Folder>, path: &mut Vec<String>, out: &mut Found) {
    for sub in sub_folders(store, f) {
        let name = sub.properties().display_name().unwrap_or_default();
        path.push(name);
        out.push((path.clone(), sub.clone()));
        walk(store, &sub, path, out);
        path.pop();
    }
}

fn all_folders(store: &Rc<UnicodeStore>) -> Result<Found, String> {
    let root = store.properties().ipm_sub_tree_entry_id().map_err(err)?;
    let root = store.open_folder(&root).map_err(err)?;
    let mut out = Vec::new();
    walk(store, &root, &mut Vec::new(), &mut out);
    Ok(out)
}

/// Daftar folder di PST beserta jumlah item.
pub fn scan(path: &Path) -> Result<Vec<PstFolder>, String> {
    let store = open(path)?;
    Ok(all_folders(&store)?
        .into_iter()
        .map(|(path, f)| {
            let p = f.properties();
            let class = text(p.get(0x3613)).unwrap_or_default();
            let name = path.last().cloned().unwrap_or_default();
            PstFolder {
                id: folder_id(&path),
                depth: path.len().saturating_sub(1) as u32,
                count: p.content_count().unwrap_or(0).max(0) as u32,
                role: if path.len() == 1 { role_for(&name).map(str::to_string) } else { None },
                mail: class.is_empty() || class.starts_with("IPF.Note"),
                kind: folder_kind(&class).into(),
                name,
            }
        })
        .collect())
}

pub fn folder_kind(class: &str) -> &'static str {
    if class.is_empty() || class.starts_with("IPF.Note") {
        "mail"
    } else if class.starts_with("IPF.Contact") {
        "contacts"
    } else if class.starts_with("IPF.Appointment") {
        "calendar"
    } else {
        "other"
    }
}

// ---------- Kontak dan kalender ----------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PstContact {
    pub name: String,
    pub emails: Vec<String>,
    /// (nomor, label: work, home, mobile)
    pub phones: Vec<(String, String)>,
    pub organization: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PstEvent {
    pub title: String,
    pub description: String,
    pub location: String,
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
    pub all_day: bool,
}

type Guid = (u32, u16, u16, [u8; 8]);

const PSETID_ADDRESS: Guid = (0x0006_2004, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const PSETID_APPOINTMENT: Guid = (0x0006_2002, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);

/// Peta (GUID, LID) -> id properti untuk properti bernama di PST ini.
struct Named(std::collections::HashMap<(Guid, u32), u16>);

impl Named {
    fn load(store: &Rc<UnicodeStore>) -> Named {
        use outlook_pst::messaging::named_prop::{NamedPropertyGuid, NamedPropertyId};
        let mut map = std::collections::HashMap::new();
        let Ok(np) = store.named_property_map() else { return Named(map) };
        let props = np.properties();
        let guids = props.stream_guid().unwrap_or_default();
        for e in props.stream_entry().unwrap_or_default() {
            let (NamedPropertyId::Number(lid), NamedPropertyGuid::GuidIndex(gi)) = (e.id(), e.guid()) else { continue };
            let Some(g) = guids.get(gi as usize) else { continue };
            let pid = e.prop_id();
            map.insert(((g.data1(), g.data2(), g.data3(), *g.data4()), lid), if pid >= 0x8000 { pid } else { 0x8000 + pid });
        }
        Named(map)
    }
    fn id(&self, set: Guid, lid: u32) -> Option<u16> {
        self.0.get(&(set, lid)).copied()
    }
}

/// Mengembalikan jumlah item yang tidak bisa dibaca library.
fn items(store: &Rc<UnicodeStore>, id: &str, mut each: impl FnMut(&Rc<UnicodeMessage>)) -> Result<usize, String> {
    let Some((_, folder)) = all_folders(store)?.into_iter().find(|(p, _)| folder_id(p) == id) else {
        return Err("Folder tidak ada di berkas PST".into());
    };
    let Some(table) = folder.contents_table() else { return Ok(0) };
    let mut unreadable = 0;
    for row in table.rows_matrix() {
        let Ok(eid) = store.properties().make_entry_id(NodeId::from(u32::from(row.id()))) else {
            unreadable += 1;
            continue;
        };
        match UnicodeMessage::read(store.clone(), &eid, None) {
            Ok(m) => each(&m),
            Err(_) => unreadable += 1,
        }
    }
    Ok(unreadable)
}

/// Kontak (IPM.Contact) di satu folder PST.
/// Mengembalikan (kontak, item tak terbaca).
pub fn read_contacts(path: &Path, id: &str) -> Result<(Vec<PstContact>, usize), String> {
    let store = open(path)?;
    let named = Named::load(&store);
    let email_ids: Vec<u16> = [0x8083, 0x8093, 0x80A3].iter().filter_map(|l| named.id(PSETID_ADDRESS, *l)).collect();
    let mut out = Vec::new();
    let bad = items(&store, id, |m| {
        let p = m.properties();
        if !text(p.get(0x001A)).unwrap_or_default().starts_with("IPM.Contact") {
            return;
        }
        let name = text(p.get(0x3001))
            .or_else(|| {
                let full = [text(p.get(0x3A06)), text(p.get(0x3A11))].into_iter().flatten().collect::<Vec<_>>().join(" ");
                (!full.is_empty()).then_some(full)
            })
            .unwrap_or_default();
        let mut emails: Vec<String> = email_ids.iter().filter_map(|i| text(p.get(*i))).filter(|e| e.contains('@')).collect();
        emails.dedup();
        let phones = [(0x3A08, "work"), (0x3A09, "home"), (0x3A1C, "mobile")]
            .into_iter()
            .filter_map(|(tag, label)| text(p.get(tag)).map(|n| (n, label.to_string())))
            .collect();
        let c = PstContact { name, emails, phones, organization: text(p.get(0x3A16)).unwrap_or_default() };
        if !c.name.is_empty() || !c.emails.is_empty() {
            out.push(c);
        }
    })?;
    Ok((out, bad))
}

/// Acara (IPM.Appointment) di satu folder PST. Pengulangan belum dibaca: tiap acara satu kejadian.
/// Mengembalikan (acara, item tak terbaca).
pub fn read_events(path: &Path, id: &str) -> Result<(Vec<PstEvent>, usize), String> {
    let store = open(path)?;
    let named = Named::load(&store);
    let start_id = named.id(PSETID_APPOINTMENT, 0x820D);
    let end_id = named.id(PSETID_APPOINTMENT, 0x820E);
    let all_day_id = named.id(PSETID_APPOINTMENT, 0x8215);
    let location_id = named.id(PSETID_APPOINTMENT, 0x8208);
    let mut out = Vec::new();
    let bad = items(&store, id, |m| {
        let p = m.properties();
        if !text(p.get(0x001A)).unwrap_or_default().starts_with("IPM.Appointment") {
            return;
        }
        let start = start_id.and_then(|i| time(p.get(i))).or_else(|| time(p.get(0x0060)));
        let end = end_id.and_then(|i| time(p.get(i))).or_else(|| time(p.get(0x0061)));
        let all_day = all_day_id.is_some_and(|i| matches!(p.get(i), Some(PropertyValue::Boolean(true))));
        out.push(PstEvent {
            title: text(p.get(0x0037)).unwrap_or_default(),
            description: text(p.get(0x1000)).unwrap_or_default(),
            location: location_id.and_then(|i| text(p.get(i))).unwrap_or_default(),
            start,
            end,
            all_day,
        });
    })?;
    Ok((out, bad))
}

fn recipients(m: &dyn Message) -> [Vec<(String, String)>; 3] {
    let mut out: [Vec<(String, String)>; 3] = Default::default();
    let Some(table) = m.recipient_table() else { return out };
    let ctx = table.context();
    for row in table.rows_matrix() {
        let Ok(cols) = row.columns(ctx) else { continue };
        let get = |id: u16| {
            ctx.columns().iter().zip(cols.iter()).find(|(c, _)| c.prop_id() == id).and_then(|(c, v)| table.read_column(v.as_ref()?, c.prop_type()).ok())
        };
        let kind = int(get(0x0C15).as_ref()).unwrap_or(1);
        let name = text(get(0x3001).as_ref()).unwrap_or_default();
        let addr = text(get(0x39FE).as_ref()).or_else(|| text(get(0x3003).as_ref()).filter(|a| a.contains('@'))).unwrap_or_default();
        if name.is_empty() && addr.is_empty() {
            continue;
        }
        let i = match kind {
            2 => 1,
            3 => 2,
            _ => 0,
        };
        out[i].push((name, addr));
    }
    out
}

fn attachments(m: &Rc<UnicodeMessage>) -> Vec<File> {
    let Some(table) = m.attachment_table() else { return Vec::new() };
    let mut out = Vec::new();
    for row in table.rows_matrix() {
        let Ok(a) = UnicodeAttachment::read(m.clone(), NodeId::from(u32::from(row.id())), None) else { continue };
        let p = a.properties();
        let name = text(p.get(0x3707)).or_else(|| text(p.get(0x3704))).or_else(|| text(p.get(0x3001))).unwrap_or_else(|| "lampiran".into());
        let cid = text(p.get(0x3712));
        match a.data() {
            Some(AttachmentData::Binary(b)) => out.push(File {
                mime: text(p.get(0x370E)).unwrap_or_else(|| "application/octet-stream".into()),
                data: b.buffer().to_vec(),
                name,
                cid,
                message: false,
            }),
            Some(AttachmentData::Message(inner)) => {
                // Email terlampir: disusun tanpa lampirannya sendiri (crate tidak membukanya).
                let parts = parts_of(inner.as_ref(), Vec::new());
                let name = if name.to_lowercase().ends_with(".eml") { name } else { format!("{name}.eml") };
                out.push(File { name, mime: "message/rfc822".into(), data: build(&parts), cid: None, message: true });
            }
            None => {}
        }
    }
    out
}

fn parts_of(m: &dyn Message, files: Vec<File>) -> Parts {
    let p = m.properties();
    let [to, cc, bcc] = recipients(m);
    let from_addr = text(p.get(0x5D01)).or_else(|| text(p.get(0x0C1F)).filter(|a| a.contains('@'))).or_else(|| text(p.get(0x0065)).filter(|a| a.contains('@')));
    let from_name = text(p.get(0x0C1A)).or_else(|| text(p.get(0x0042)));
    let html = binary(p.get(0x1013)).map(|b| (b, charset(int(p.get(0x3FDE))).to_string())).or_else(|| text(p.get(0x1013)).map(|s| (s.into_bytes(), "utf-8".into())));
    let mut text_body = text(p.get(0x1000));
    let mut html = html;
    if html.is_none() {
        // Hanya RTF: kembalikan HTML aslinya, atau jadikan teks kalau isi teks juga kosong.
        if let Some(rtf) = binary(p.get(0x1009)).and_then(|b| crate::rtf::decompress(&b)) {
            match crate::rtf::convert(&rtf) {
                crate::rtf::Body::Html(h) => html = Some((h.into_bytes(), "utf-8".into())),
                crate::rtf::Body::Text(t) if text_body.is_none() && !t.is_empty() => text_body = Some(t),
                _ => {}
            }
        }
    }
    Parts {
        headers: text(p.get(0x007D)),
        subject: text(p.get(0x0037)).unwrap_or_default(),
        from: (from_addr.is_some() || from_name.is_some()).then(|| (from_name.unwrap_or_default(), from_addr.unwrap_or_default())),
        to,
        cc,
        bcc,
        date: time(p.get(0x0039)).or_else(|| time(p.get(0x0E06))).or_else(|| time(p.get(0x3007))),
        message_id: text(p.get(0x1035)),
        in_reply_to: text(p.get(0x1042)),
        references: text(p.get(0x1039)),
        text: text_body,
        html,
        files,
    }
}

/// Baca email di satu folder PST. `each` dipanggil per email; kembalikan false untuk berhenti.
/// Item yang bukan email (kontak, acara) dilewati. Mengembalikan (jumlah dilewati, jumlah gagal dibaca).
pub fn read_folder(path: &Path, id: &str, mut each: impl FnMut(PstMail) -> bool) -> Result<(usize, usize), String> {
    let store = open(path)?;
    let Some((_, folder)) = all_folders(&store)?.into_iter().find(|(p, _)| folder_id(p) == id) else {
        return Err("Folder tidak ada di berkas PST".into());
    };
    let (mut skipped, mut failed) = (0, 0);
    let Some(table) = folder.contents_table() else { return Ok((0, 0)) };
    for row in table.rows_matrix() {
        let Ok(eid) = store.properties().make_entry_id(NodeId::from(u32::from(row.id()))) else {
            failed += 1;
            continue;
        };
        let Ok(m) = UnicodeMessage::read(store.clone(), &eid, None) else {
            failed += 1;
            continue;
        };
        let p = m.properties();
        let class = text(p.get(0x001A)).unwrap_or_else(|| "IPM.Note".into());
        if !(class.starts_with("IPM.Note") || class.starts_with("IPM.Schedule.Meeting") || class.starts_with("REPORT.IPM.Note") || class == "IPM") {
            skipped += 1;
            continue;
        }
        let flags = int(p.get(0x0E07)).unwrap_or(0);
        let parts = parts_of(m.as_ref(), attachments(&m));
        let mail = PstMail {
            message_id: parts.message_id.as_deref().map(|i| i.trim().trim_matches(['<', '>']).to_string()).filter(|i| !i.is_empty()),
            seen: flags & MSGFLAG_READ != 0,
            draft: flags & MSGFLAG_UNSENT != 0,
            flagged: int(p.get(0x1090)) == Some(2),
            received: time(p.get(0x0E06)).or_else(|| time(p.get(0x0039))),
            raw: build(&parts),
        };
        if !each(mail) {
            break;
        }
    }
    Ok((skipped, failed))
}

// ---------- Penyusun MIME ----------

fn is_ascii_clean(s: &str) -> bool {
    s.bytes().all(|b| (0x20..0x7f).contains(&b))
}

/// Encoded-word RFC 2047 bila perlu, dipotong supaya tiap kata tidak melewati 75 karakter.
pub fn encode_word(s: &str) -> String {
    if is_ascii_clean(s) {
        return s.to_string();
    }
    let mut words = Vec::new();
    let mut chunk = String::new();
    for c in s.chars() {
        if chunk.len() + c.len_utf8() > 45 {
            words.push(format!("=?UTF-8?B?{}?=", STANDARD.encode(&chunk)));
            chunk.clear();
        }
        chunk.push(c);
    }
    if !chunk.is_empty() {
        words.push(format!("=?UTF-8?B?{}?=", STANDARD.encode(&chunk)));
    }
    words.join("\r\n ")
}

fn address(name: &str, addr: &str) -> String {
    let name = name.trim();
    if name.is_empty() || name == addr {
        return if addr.is_empty() { "undisclosed-recipients:;".into() } else { format!("<{addr}>") };
    }
    let shown = if is_ascii_clean(name) { format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\"")) } else { encode_word(name) };
    if addr.is_empty() { format!("{shown} <>") } else { format!("{shown} <{addr}>") }
}

fn address_list(list: &[(String, String)]) -> String {
    list.iter().map(|(n, a)| address(n, a)).collect::<Vec<_>>().join(",\r\n ")
}

/// Header asli dari server, tanpa bagian MIME (disusun ulang di bawah).
fn kept_headers(raw: &str) -> String {
    const DROP: [&str; 4] = ["content-type", "content-transfer-encoding", "mime-version", "content-disposition"];
    let mut out = String::new();
    let mut keep = false;
    for line in raw.replace("\r\n", "\n").split('\n') {
        if line.is_empty() {
            break;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            if keep {
                out.push_str(line);
                out.push_str("\r\n");
            }
            continue;
        }
        let name = line.split(':').next().unwrap_or("").trim().to_lowercase();
        keep = line.contains(':') && !DROP.contains(&name.as_str());
        if keep {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    out
}

fn has_header(headers: &str, name: &str) -> bool {
    let want = format!("{}:", name.to_lowercase());
    headers.lines().any(|l| l.to_lowercase().starts_with(&want))
}

fn b64_lines(data: &[u8]) -> String {
    let enc = STANDARD.encode(data);
    let mut out = String::with_capacity(enc.len() + enc.len() / 76 * 2 + 2);
    for chunk in enc.as_bytes().chunks(76) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or(""));
        out.push_str("\r\n");
    }
    out
}

fn boundary(n: usize, seed: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in seed {
        h = (h ^ *b as u64).wrapping_mul(0x100000001b3);
    }
    format!("----=_LettraPst_{n}_{h:016x}")
}

fn param(name: &str) -> String {
    if is_ascii_clean(name) && !name.contains('"') {
        format!("\"{name}\"")
    } else {
        format!("\"{}\"", encode_word(name).replace("\r\n ", " "))
    }
}

/// Satu bagian MIME: header bagian + isi.
fn leaf(ctype: &str, extra: &str, data: &[u8]) -> String {
    format!("Content-Type: {ctype}\r\nContent-Transfer-Encoding: base64\r\n{extra}\r\n{}", b64_lines(data))
}

fn multipart(kind: &str, parts: Vec<String>, n: usize, seed: &[u8]) -> String {
    if parts.len() == 1 {
        return parts.into_iter().next().unwrap_or_default();
    }
    let b = boundary(n, seed);
    let mut out = format!("Content-Type: multipart/{kind}; boundary=\"{b}\"\r\n\r\n");
    for p in parts {
        out.push_str(&format!("--{b}\r\n{p}\r\n"));
    }
    out.push_str(&format!("--{b}--\r\n"));
    out
}

/// Susun email MIME lengkap dari bahan PST.
pub fn build(p: &Parts) -> Vec<u8> {
    let seed = format!("{}{}{:?}", p.subject, p.message_id.clone().unwrap_or_default(), p.date);
    let seed = seed.as_bytes();
    let mut head = p.headers.as_deref().map(kept_headers).unwrap_or_default();
    let mut add = |name: &str, value: String| {
        if !value.is_empty() && !has_header(&head, name) {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
    };
    if let Some((n, a)) = &p.from {
        add("From", address(n, a));
    }
    add("To", address_list(&p.to));
    add("Cc", address_list(&p.cc));
    add("Bcc", address_list(&p.bcc));
    add("Subject", encode_word(&p.subject));
    add("Date", p.date.map(|d| d.to_rfc2822()).unwrap_or_default());
    add("Message-ID", p.message_id.clone().unwrap_or_default());
    add("In-Reply-To", p.in_reply_to.clone().unwrap_or_default());
    add("References", p.references.clone().unwrap_or_default());
    head.push_str("MIME-Version: 1.0\r\n");

    let html_text = p.html.as_ref().map(|(b, _)| String::from_utf8_lossy(b).to_lowercase()).unwrap_or_default();
    let (inline, attached): (Vec<&File>, Vec<&File>) = p.files.iter().partition(|f| {
        p.html.is_some() && f.cid.as_ref().is_some_and(|c| html_text.contains(&format!("cid:{}", c.trim_matches(['<', '>']).to_lowercase())))
    });

    let mut alt = Vec::new();
    if let Some(t) = &p.text {
        alt.push(leaf("text/plain; charset=\"utf-8\"", "", t.as_bytes()));
    }
    if let Some((h, cs)) = &p.html {
        alt.push(leaf(&format!("text/html; charset=\"{cs}\""), "", h));
    }
    if alt.is_empty() {
        alt.push(leaf("text/plain; charset=\"utf-8\"", "", b""));
    }
    let mut related = vec![multipart("alternative", alt, 1, seed)];
    for f in &inline {
        let cid = f.cid.clone().unwrap_or_default();
        let extra = format!("Content-ID: <{}>\r\nContent-Disposition: inline; filename={}\r\n", cid.trim_matches(['<', '>']), param(&f.name));
        related.push(leaf(&format!("{}; name={}", f.mime, param(&f.name)), &extra, &f.data));
    }
    let mut mixed = vec![multipart("related", related, 2, seed)];
    for f in &attached {
        if f.message {
            mixed.push(format!("Content-Type: message/rfc822\r\nContent-Disposition: attachment; filename={}\r\n\r\n{}\r\n", param(&f.name), String::from_utf8_lossy(&f.data)));
        } else {
            mixed.push(leaf(&format!("{}; name={}", f.mime, param(&f.name)), &format!("Content-Disposition: attachment; filename={}\r\n", param(&f.name)), &f.data));
        }
    }
    let body = multipart("mixed", mixed, 3, seed);
    let mut out = head.into_bytes();
    out.extend_from_slice(body.as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use mail_parser::MimeHeaders;

    fn parse(raw: &[u8]) -> mail_parser::Message<'_> {
        mail_parser::MessageParser::default().parse(raw).expect("MIME valid")
    }

    #[test]
    fn builds_from_scratch() {
        let p = Parts {
            subject: "Halo 日本 🎉".into(),
            from: Some(("Budi Santoso".into(), "budi@example.com".into())),
            to: vec![("".into(), "ani@example.com".into()), ("Çağrı".into(), "c@example.com".into())],
            date: Utc.timestamp_opt(1_700_000_000, 0).single(),
            message_id: Some("<abc@example.com>".into()),
            text: Some("isi teks".into()),
            html: Some((b"<p>isi <img src=\"cid:img1\"></p>".to_vec(), "utf-8".into())),
            files: vec![
                File { name: "gambar.png".into(), mime: "image/png".into(), data: vec![1, 2, 3], cid: Some("img1".into()), message: false },
                File { name: "laporan Q3.pdf".into(), mime: "application/pdf".into(), data: vec![9; 200], cid: None, message: false },
            ],
            ..Default::default()
        };
        let raw = build(&p);
        let m = parse(&raw);
        assert_eq!(m.subject(), Some("Halo 日本 🎉"));
        assert_eq!(m.from().and_then(|a| a.first()).and_then(|a| a.address()), Some("budi@example.com"));
        assert_eq!(m.to().map(|a| a.iter().count()), Some(2));
        assert_eq!(m.message_id(), Some("abc@example.com"));
        assert_eq!(m.body_text(0).as_deref(), Some("isi teks"));
        assert!(m.body_html(0).unwrap().contains("cid:img1"));
        assert_eq!(m.attachment_count(), 2);
        let names: Vec<_> = m.attachments().map(|a| a.attachment_name().unwrap_or("").to_string()).collect();
        assert!(names.contains(&"laporan Q3.pdf".to_string()));
        assert_eq!(m.date().map(|d| d.to_timestamp()), Some(1_700_000_000));
    }

    #[test]
    fn keeps_original_headers_but_rebuilds_mime() {
        let p = Parts {
            headers: Some("Received: from a\r\n\tby b\r\nFrom: \"X\" <x@a.com>\r\nSubject: Asli\r\nContent-Type: multipart/alternative;\r\n\tboundary=\"zzz\"\r\nMIME-Version: 1.0\r\nX-Custom: 1\r\n\r\n".into()),
            subject: "Beda".into(),
            text: Some("halo".into()),
            ..Default::default()
        };
        let raw = String::from_utf8(build(&p)).unwrap();
        assert!(raw.contains("Received: from a\r\n\tby b\r\n"));
        assert!(raw.contains("Subject: Asli"));
        assert!(!raw.contains("Subject: Beda"));
        assert!(!raw.contains("zzz"));
        assert_eq!(raw.matches("MIME-Version").count(), 1);
        assert_eq!(parse(raw.as_bytes()).body_text(0).as_deref(), Some("halo"));
    }

    #[test]
    fn html_keeps_codepage_label() {
        let p = Parts { html: Some((vec![b'<', b'p', b'>', 0xE9, b'<', b'/', b'p', b'>'], charset(Some(1252)).into())), ..Default::default() };
        let m = parse(&build(&p)).body_html(0).unwrap().to_string();
        assert!(m.contains('é'));
    }

    #[test]
    fn roles_and_time() {
        assert_eq!(role_for("Sent Items"), Some("sent"));
        assert_eq!(role_for("Kotak Masuk"), Some("inbox"));
        assert_eq!(role_for("Proyek"), None);
        assert_eq!(filetime(134_217_470_532_567_378).map(|d| d.format("%Y").to_string()), Some("2026".into()));
        assert_eq!(charset(Some(1251)), "windows-1251");
        assert_eq!(charset(None), "utf-8");
    }

    /// Jalankan dengan LETTRA_PST=/jalur/berkas.pst cargo test pst::tests::real_file -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_file() {
        let path = std::env::var("LETTRA_PST").expect("LETTRA_PST");
        let folders = scan(Path::new(&path)).unwrap();
        let named = Named::load(&open(Path::new(&path)).unwrap());
        println!("named props: {} (Address email1: {:?}, Appt start: {:?})", named.0.len(), named.id(PSETID_ADDRESS, 0x8083), named.id(PSETID_APPOINTMENT, 0x820D));
        for f in &folders {
            println!("{:?}", f);
            if f.kind == "contacts" {
                let (c, bad) = read_contacts(Path::new(&path), &f.id).unwrap();
                println!("  contacts={} unreadable={bad}", c.len());
                for x in c.iter().take(5) { println!("  {:?}", x); }
            }
            if f.kind == "calendar" {
                let (e, bad) = read_events(Path::new(&path), &f.id).unwrap();
                println!("  events={} unreadable={bad} no_start={}", e.len(), e.iter().filter(|x| x.start.is_none()).count());
                for x in e.iter().take(5) { println!("  {:?} {:?} {:?} allday={} loc={:?}", x.title, x.start, x.end, x.all_day, x.location); }
            }
            if !f.mail {
                continue;
            }
            let mut n = 0;
            let (skipped, failed) = read_folder(Path::new(&path), &f.id, |m| {
                let msg = parse(&m.raw);
                assert!(msg.subject().is_some() || msg.body_text(0).is_some());
                if n < 3 {
                    println!("  {:?} seen={} att={} bytes={}", msg.subject(), m.seen, msg.attachment_count(), m.raw.len());
                }
                n += 1;
                true
            })
            .unwrap();
            println!("  read={n} skipped={skipped} failed={failed}");
        }
    }
}


#[cfg(test)]
mod subject_tests {
    use super::*;
    #[test]
    fn strips_outlook_subject_prefix_marker() {
        assert_eq!(clean("\u{1}\u{1}TOWN HALL\0"), "TOWN HALL");
        assert_eq!(clean("Rapat"), "Rapat");
    }
}
