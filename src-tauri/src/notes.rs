//! Catatan sebagai email, sama bentuknya dengan Apple Notes di akun IMAP.
//! Modul murni: hanya mengurai dan menyusun email, tanpa jaringan.
use crate::sanitize::{cid_key, image_mime_ok};
use ammonia::{Builder, UrlRelative};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, SecondsFormat, Utc};
use mail_parser::{Encoding, Message, MessagePart, MimeHeaders, PartType, parsers::MessageStream};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

const NOTE_TYPE: &str = "com.apple.mail-note";
const DEFAULT_TITLE: &str = "Catatan baru";
const TITLE_MAX: usize = 200;
const FILES_MAX: usize = 25 * 1024 * 1024;
const LABELS_MAX: usize = 50;
const LABEL_LEN_MAX: usize = 50;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub uid: String,
    /// Id email di server, berubah tiap kali disimpan.
    pub id: String,
    pub title: String,
    /// Sudah disanitasi; gambar tertanam berbentuk `<img data-cid="...">`.
    pub html: String,
    pub text: String,
    pub labels: Vec<String>,
    pub pinned: bool,
    pub created: String,
    pub updated: String,
    pub files: Vec<NoteFile>,
    pub read_only: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NoteFile {
    pub name: String,
    pub mime: String,
    pub size: usize,
    /// Terisi hanya untuk gambar yang dipakai di dalam isi.
    pub cid: Option<String>,
    /// Base64; kosong di daftar catatan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NoteInput {
    pub uid: Option<String>,
    pub html: String,
    pub labels: Vec<String>,
    pub pinned: bool,
    pub files: Vec<NoteFile>,
    /// Waktu ubah versi yang sedang disunting. Bila tidak sama lagi, catatan sudah diubah di tempat lain.
    #[serde(default)]
    pub base: Option<String>,
}

// ---------- HTML ----------

/// CID yang aman dipakai di header, URL, dan atribut tanpa perlu di-escape.
fn safe_cid(cid: &str) -> bool {
    !cid.is_empty() && cid.len() <= 200 && cid.chars().all(|c| c.is_ascii_alphanumeric() || "._-@+$=~".contains(c))
}

fn strip_cid_scheme(value: &str) -> Option<&str> {
    let v = value.trim();
    v.get(..4).filter(|p| p.eq_ignore_ascii_case("cid:")).map(|_| &v[4..])
}

/// Sanitasi ketat: tanpa style, tanpa gambar luar. `wire` = bentuk di email (`src="cid:"`),
/// selain itu bentuk di Lettra (`data-cid`). Atribut tambahan hanya yang nilainya tertutup.
fn clean(html: &str, wire: bool) -> String {
    let mut b = Builder::default();
    b.url_schemes(HashSet::from(["http", "https", "mailto", "tel", "cid"]))
        .url_relative(UrlRelative::Deny)
        .add_clean_content_tags(["title"])
        .add_allowed_classes("ul", ["checklist"])
        .add_tag_attribute_values("li", "data-checked", ["true", "false"])
        .attribute_filter(move |element, attribute, value| {
            let keep = match (element, attribute) {
                ("img", "src") => wire && strip_cid_scheme(value).is_some(),
                ("img", "data-cid") => !wire,
                // cid: hanya boleh untuk gambar.
                (_, "href" | "cite") => strip_cid_scheme(value).is_none(),
                _ => true,
            };
            keep.then_some(Cow::Borrowed(value))
        });
    if !wire {
        b.add_tag_attributes("img", ["data-cid"]);
    }
    b.clean(html).to_string()
}

fn decode_entities(value: &str) -> String {
    value
        .replace("&nbsp;", "\u{a0}")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

enum Token<'a> {
    Text(&'a str),
    Tag(&'a str),
}

/// Memecah HTML hasil ammonia (sudah baku: atribut selalu dikutip ganda) menjadi teks dan tag.
fn tokens(html: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        if start > 0 {
            out.push(Token::Text(&rest[..start]));
        }
        rest = &rest[start..];
        let mut quoted = false;
        let end = rest.bytes().position(|b| {
            if b == b'"' {
                quoted = !quoted;
            }
            b == b'>' && !quoted
        });
        let Some(end) = end else { return out };
        out.push(Token::Tag(&rest[..=end]));
        rest = &rest[end + 1..];
    }
    if !rest.is_empty() {
        out.push(Token::Text(rest));
    }
    out
}

/// Nama tag huruf kecil, dengan `/` di depan untuk tag penutup.
fn tag_name(tag: &str) -> &str {
    tag[1..].split([' ', '>']).next().unwrap_or("")
}

/// Pasangan atribut dari satu tag baku; nilainya masih dalam bentuk ter-escape.
fn attributes(tag: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = tag.split_once(' ').map(|(_, r)| r).unwrap_or("");
    while let Some((name, after)) = rest.split_once("=\"") {
        let Some((value, next)) = after.split_once('"') else { break };
        out.push((name.trim(), value));
        rest = next;
    }
    out
}

/// Menukar atribut `from` pada setiap `<img>`. `map` mengembalikan atribut pengganti,
/// atau None supaya gambarnya dibuang.
fn rewrite_images(html: &str, from: &str, mut map: impl FnMut(&str) -> Option<(&'static str, String)>) -> String {
    let mut out = String::with_capacity(html.len());
    for token in tokens(html) {
        match token {
            Token::Tag(tag) if tag_name(tag) == "img" => {
                let attrs = attributes(tag);
                let source = attrs.iter().find(|(n, _)| *n == from).map(|(_, v)| decode_entities(v));
                let Some((name, value)) = source.and_then(|s| map(&s)) else { continue };
                out.push_str(&format!("<img {name}=\"{}\"", escape(&value)));
                for (n, v) in attrs.iter().filter(|(n, _)| *n != from) {
                    out.push_str(&format!(" {n}=\"{v}\""));
                }
                out.push('>');
            }
            Token::Tag(s) | Token::Text(s) => out.push_str(s),
        }
    }
    out
}

/// Teks biasa dari HTML yang sudah disanitasi, untuk pencarian, pratinjau, dan judul.
fn to_text(html: &str) -> String {
    let mut raw = String::new();
    let mut pre = 0usize;
    for token in tokens(html) {
        match token {
            Token::Text(t) => {
                let t = decode_entities(t);
                if pre > 0 {
                    raw.push_str(&t);
                } else {
                    raw.push_str(&t.replace(['\r', '\n', '\t'], " "));
                }
            }
            Token::Tag(tag) => {
                let name = tag_name(tag);
                match name {
                    "pre" => pre += 1,
                    "/pre" => pre = pre.saturating_sub(1),
                    _ => {}
                }
                match name.trim_start_matches('/') {
                    "br" | "p" | "div" | "li" | "ul" | "ol" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "tr" | "table" | "blockquote"
                    | "pre" | "hr" | "dl" | "dt" | "dd" | "article" | "section" | "header" | "footer" | "aside" | "nav" | "figure"
                    | "figcaption" | "details" | "summary" | "center" | "caption" | "thead" | "tbody" | "tfoot" => raw.push('\n'),
                    "td" | "th" => raw.push(' '),
                    _ => {}
                }
            }
        }
    }
    raw.lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Baris pertama yang berisi, tanpa karakter kendali.
fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(|l| l.chars().filter(|c| !c.is_control()).collect::<String>())
        .map(|l| l.trim().chars().take(TITLE_MAX).collect::<String>().trim().to_string())
        .find(|l| !l.is_empty())
}

// ---------- Membaca ----------

fn raw_header(msg: &Message, name: &'static str) -> Option<String> {
    msg.header_raw(name).map(|v| v.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|v| !v.is_empty())
}

/// Header bebas yang mungkin memakai encoded word RFC 2047.
fn text_header(msg: &Message, name: &'static str) -> Option<String> {
    let raw = format!("{}\n", msg.header_raw(name)?.trim());
    MessageStream::new(raw.as_bytes()).parse_unstructured().into_text().map(|t| t.into_owned())
}

fn utc(d: &mail_parser::DateTime) -> Option<String> {
    if !d.is_valid() {
        return None;
    }
    DateTime::<Utc>::from_timestamp(d.to_timestamp(), 0).map(rfc3339)
}

fn rfc3339(d: DateTime<Utc>) -> String {
    d.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn valid_uid(uid: &str) -> bool {
    !uid.is_empty() && uid.len() <= 200 && uid.bytes().all(|b| b.is_ascii_graphic())
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .filter(|h| h.bytes().all(|c| c.is_ascii_hexdigit()))
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Nama file tanpa karakter kendali dan pemisah folder.
fn file_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if matches!(c, '/' | '\\') { '_' } else { c })
        .take(200)
        .collect();
    let clean = clean.trim();
    if clean.is_empty() || clean.chars().all(|c| c == '.') { "lampiran".into() } else { clean.to_string() }
}

/// Tipe MIME `a/b` yang sah, selain itu octet-stream.
fn safe_mime(mime: &str) -> String {
    let m = mime.trim().to_ascii_lowercase();
    let token = |s: &str| !s.is_empty() && s.len() <= 100 && s.chars().all(|c| c.is_ascii_alphanumeric() || ".+-_".contains(c));
    match m.split_once('/') {
        Some((a, b)) if token(a) && token(b) => m,
        _ => "application/octet-stream".into(),
    }
}

/// Isi bagian persis seperti aslinya. Teks dan email terlampir diambil dari byte mentah,
/// karena mail-parser sudah mengubahnya ke UTF-8.
fn part_bytes<'a>(raw: &'a [u8], part: &'a MessagePart) -> Cow<'a, [u8]> {
    if matches!(part.body, PartType::Binary(_) | PartType::InlineBinary(_)) {
        return Cow::Borrowed(part.contents());
    }
    let slice = raw.get(part.raw_body_offset() as usize..part.raw_end_offset() as usize);
    let exact = slice.and_then(|s| match part.encoding {
        Encoding::None => Some(Cow::Borrowed(s)),
        Encoding::Base64 => {
            let packed: Vec<u8> = s.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
            STANDARD.decode(packed).ok().map(Cow::Owned)
        }
        Encoding::QuotedPrintable => mail_parser::decoders::quoted_printable::quoted_printable_decode(s).map(Cow::Owned),
    });
    exact.unwrap_or_else(|| Cow::Borrowed(part.contents()))
}

fn plain_to_html(text: &str) -> String {
    escape(text.replace("\r\n", "\n").trim_end()).replace("  ", "&nbsp; ").replace('\n', "<br>")
}

/// Mengurai email menjadi catatan. None = bukan catatan.
pub fn parse_message(raw: &[u8], id: &str, with_data: bool) -> Option<Note> {
    use sha2::{Digest, Sha256};
    let msg = crate::mime::parse(raw)?;
    if !raw_header(&msg, "X-Uniform-Type-Identifier")?.eq_ignore_ascii_case(NOTE_TYPE) {
        return None;
    }
    let own_uid = raw_header(&msg, "X-Universally-Unique-Identifier").filter(|u| valid_uid(u));
    let read_only = own_uid.is_none();
    let uid = own_uid.unwrap_or_else(|| {
        let digest = match msg.message_id().filter(|m| !m.is_empty()) {
            Some(m) => Sha256::digest(m.as_bytes()),
            None => Sha256::digest(raw),
        };
        let hex: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
        format!("msg-{hex}")
    });

    let body: String = msg
        .html_bodies()
        .filter_map(|p| match &p.body {
            PartType::Html(h) => Some(h.to_string()),
            PartType::Text(t) => Some(plain_to_html(t)),
            _ => None,
        })
        .collect();

    struct Found {
        cid: String,
        file: NoteFile,
    }
    let mut found: Vec<Found> = msg
        .attachments()
        .map(|part| {
            let mime = part.content_type().map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or(""))).unwrap_or_default();
            let mime = safe_mime(&mime);
            let bytes = part_bytes(raw, part);
            let fallback = if mime == "message/rfc822" { "lampiran.eml" } else { "lampiran" };
            Found {
                cid: part.content_id().map(cid_key).unwrap_or_default(),
                file: NoteFile {
                    name: file_name(part.attachment_name().unwrap_or(fallback)),
                    mime,
                    size: bytes.len(),
                    cid: None,
                    data: with_data.then(|| STANDARD.encode(&bytes)),
                },
            }
        })
        .collect();

    // Hanya gambar yang benar-benar dipakai di isi yang dianggap tertanam; sisanya lampiran.
    let mut used: HashSet<String> = found.iter().map(|f| f.cid.clone()).collect();
    let html = rewrite_images(&clean(&body, true), "src", |src| {
        let want = strip_cid_scheme(src)?.trim();
        let decoded = percent_decode(want);
        let hit = found.iter_mut().find(|f| !f.cid.is_empty() && (f.cid == want || f.cid == decoded) && image_mime_ok(&f.file.mime))?;
        if hit.file.cid.is_none() {
            let mut name = hit.cid.clone();
            let mut n = 1;
            // CID aneh diganti nama pendek yang aman.
            while !safe_cid(&name) || (name != hit.cid && used.contains(&name)) {
                name = format!("gambar-{n}@lettra");
                n += 1;
            }
            used.insert(name.clone());
            hit.file.cid = Some(name);
        }
        hit.file.cid.clone().map(|c| ("data-cid", c))
    });

    let text = to_text(&html);
    let title = first_line(&text)
        .or_else(|| msg.subject().and_then(first_line))
        .unwrap_or_else(|| DEFAULT_TITLE.into());
    let mut labels: Vec<String> = Vec::new();
    for l in text_header(&msg, "X-Lettra-Labels").unwrap_or_default().split(',') {
        let l: String = l.chars().filter(|c| !c.is_control()).collect();
        let l = l.trim().to_string();
        if !l.is_empty() && !labels.contains(&l) {
            labels.push(l);
        }
    }
    let date = msg.date().and_then(utc);
    let made = msg.header_raw("X-Mail-Created-Date").and_then(|v| {
        let line = format!("{}\n", v.trim());
        MessageStream::new(line.as_bytes()).parse_date().into_datetime().as_ref().and_then(utc)
    });
    let epoch = || rfc3339(DateTime::<Utc>::UNIX_EPOCH);
    Some(Note {
        uid,
        id: id.into(),
        title,
        html,
        text,
        labels,
        pinned: raw_header(&msg, "X-Lettra-Pinned").is_some_and(|v| v.eq_ignore_ascii_case("yes")),
        created: made.clone().or_else(|| date.clone()).unwrap_or_else(epoch),
        updated: date.or(made).unwrap_or_else(epoch),
        files: found.into_iter().map(|f| f.file).collect(),
        read_only,
    })
}

// ---------- Menulis ----------

fn decode_files(files: &[NoteFile]) -> Result<Vec<Vec<u8>>, String> {
    const TOO_BIG: &str = "Lampiran dan gambar dalam satu catatan maksimal 25 MB";
    // Perkiraan dulu, supaya file raksasa tidak sempat didekode.
    let estimate: usize = files.iter().filter_map(|f| f.data.as_ref()).map(|d| (d.len() / 4 * 3).saturating_sub(2)).sum();
    if estimate > FILES_MAX {
        return Err(TOO_BIG.into());
    }
    let mut out = Vec::with_capacity(files.len());
    for f in files {
        let data = f.data.as_ref().ok_or("Isi lampiran catatan belum dimuat")?;
        out.push(STANDARD.decode(data).map_err(|_| "Isi lampiran catatan rusak")?);
    }
    if out.iter().map(Vec::len).sum::<usize>() > FILES_MAX {
        return Err(TOO_BIG.into());
    }
    Ok(out)
}

fn validate_labels(labels: &[String]) -> Result<(), String> {
    if labels.len() > LABELS_MAX {
        return Err("Satu catatan maksimal 50 label".into());
    }
    for l in labels {
        if l.trim().chars().count() > LABEL_LEN_MAX {
            return Err("Nama label maksimal 50 karakter".into());
        }
        if l.chars().any(|c| c == ',' || c.is_control()) {
            return Err("Nama label tidak boleh berisi koma atau baris baru".into());
        }
    }
    Ok(())
}

pub fn validate(input: &NoteInput) -> Result<(), String> {
    validate_labels(&input.labels)?;
    decode_files(&input.files).map(|_| ())
}

/// Encoded word RFC 2047, dilipat per kata dan tidak memotong karakter.
fn encoded_words(value: &str) -> String {
    let mut words = Vec::new();
    let mut chunk = String::new();
    for c in value.chars() {
        if chunk.len() + c.len_utf8() > 30 {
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

/// Nilai header bebas: apa adanya kalau ASCII pendek, selain itu dienkode.
fn header_text(value: &str) -> String {
    let value: String = value.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let value = value.trim();
    if value.is_ascii() && value.len() <= 55 && !value.contains("=?") && !value.contains("  ") {
        value.to_string()
    } else {
        encoded_words(value)
    }
}

/// `From` dari "Nama <alamat>" atau alamat saja. Mengembalikan (nilai header, domain).
fn sender(from: &str) -> (String, String) {
    let (name, addr) = match from.trim().strip_suffix('>').and_then(|f| f.rsplit_once('<')) {
        Some((n, a)) => (n.trim().trim_matches('"').trim(), a),
        None => ("", from),
    };
    let addr: String = addr.chars().filter(|c| !c.is_control() && !c.is_whitespace() && !"<>,;:\"()\\[]".contains(*c)).collect();
    let addr = if addr.is_empty() { "lettra@localhost".to_string() } else { addr };
    let domain = addr
        .rsplit_once('@')
        .map(|(_, d)| d)
        .filter(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_alphanumeric() || ".-".contains(c)))
        .unwrap_or("localhost")
        .to_string();
    let plain = name.len() <= 55 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ');
    let value = match name {
        "" => addr,
        n if plain => format!("{n} <{addr}>"),
        n => format!("{}\r\n <{addr}>", encoded_words(&n.chars().filter(|c| !c.is_control()).collect::<String>())),
    };
    (value, domain)
}

/// Header lama yang tidak dikenal Lettra, dipertahankan apa adanya.
fn kept_headers(old: &[u8]) -> Vec<u8> {
    const DROP: [&str; 22] = [
        "mime-version", "subject", "date", "from", "message-id", "x-uniform-type-identifier",
        "x-universally-unique-identifier", "x-mail-created-date", "x-lettra-pinned", "x-lettra-labels", "x-lettra-type",
        // Jejak pengiriman: tidak berlaku lagi untuk salinan baru.
        "received", "return-path", "dkim-signature", "domainkey-signature", "x-google-dkim-signature", "received-spf",
        "x-received", "authentication-results", "delivered-to", "x-original-to", "envelope-to",
    ];
    fn flush(out: &mut Vec<u8>, lines: &mut Vec<Vec<u8>>) {
        // Baris di atas batas RFC 5322 akan ditolak server.
        if lines.iter().all(|l| l.len() <= 998) {
            for l in lines.iter() {
                out.extend_from_slice(l);
                out.extend_from_slice(b"\r\n");
            }
        }
        lines.clear();
    }
    let mut out = Vec::new();
    let mut current: Vec<Vec<u8>> = Vec::new();
    let mut keep = false;
    for line in old.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            break;
        }
        let safe: Vec<u8> = line.iter().map(|b| if matches!(b, b'\r' | 0) { b' ' } else { *b }).collect();
        if matches!(safe[0], b' ' | b'\t') {
            if keep && !safe.iter().all(u8::is_ascii_whitespace) {
                current.push(safe);
            }
            continue;
        }
        flush(&mut out, &mut current);
        let name = safe.split(|b| *b == b':').next().unwrap_or_default();
        let lower = String::from_utf8_lossy(name).trim_end().to_ascii_lowercase();
        keep = name.len() < safe.len()
            && !lower.is_empty()
            && lower.bytes().all(|b| b.is_ascii_graphic())
            && !lower.starts_with("content-")
            && !lower.starts_with("arc-")
            && !DROP.contains(&lower.as_str());
        if keep {
            current.push(safe);
        }
    }
    flush(&mut out, &mut current);
    out
}

/// Parameter `filename`, RFC 2231 kalau perlu, dipotong per bagian supaya barisnya pendek.
fn filename_param(name: &str) -> String {
    if name.len() <= 60 && !name.contains("=?") && name.chars().all(|c| (c.is_ascii_graphic() || c == ' ') && !"\"\\".contains(c)) {
        return format!("filename=\"{name}\"");
    }
    let mut pieces = vec![String::new()];
    // Dipotong di batas karakter: beberapa pembaca mendekode tiap bagian sendiri-sendiri.
    for c in name.chars() {
        let enc: String = if c.is_ascii_alphanumeric() || "._-".contains(c) {
            c.to_string()
        } else {
            c.encode_utf8(&mut [0; 4]).bytes().map(|b| format!("%{b:02X}")).collect()
        };
        match pieces.last_mut() {
            Some(p) if p.len() + enc.len() <= 54 => p.push_str(&enc),
            _ => pieces.push(enc),
        }
    }
    if let [one] = pieces.as_slice() {
        return format!("filename*=utf-8''{one}");
    }
    pieces
        .iter()
        .enumerate()
        .map(|(i, p)| format!("filename*{i}*={}{p}", if i == 0 { "utf-8''" } else { "" }))
        .collect::<Vec<_>>()
        .join(";\r\n ")
}

/// Satu bagian MIME base64: header bagian, baris kosong, isi.
fn leaf(mime: &str, extra: &str, data: &[u8]) -> String {
    let enc = STANDARD.encode(data);
    let mut out = format!("Content-Type: {mime}\r\nContent-Transfer-Encoding: base64\r\n{extra}\r\n");
    out.reserve(enc.len() + enc.len() / 38 + 2);
    let mut rest = enc.as_str();
    while !rest.is_empty() {
        let (line, next) = rest.split_at(rest.len().min(76));
        out.push_str(line);
        out.push_str("\r\n");
        rest = next;
    }
    out
}

fn multipart(kind: &str, parts: Vec<String>) -> String {
    let b = format!("=_lettra_{:032x}", rand::random::<u128>());
    let mut out = format!("Content-Type: multipart/{kind};\r\n boundary=\"{b}\"\r\n\r\n");
    for p in parts {
        out.push_str(&format!("--{b}\r\n{p}\r\n"));
    }
    out.push_str(&format!("--{b}--\r\n"));
    out
}

/// Menyusun email catatan. `created` dan `now` dalam RFC 3339; `old_raw` = versi sebelumnya.
pub fn build_message(input: &NoteInput, uid: &str, created: &str, now: &str, from: &str, old_raw: Option<&[u8]>) -> Result<Vec<u8>, String> {
    validate_labels(&input.labels)?;
    let data = decode_files(&input.files)?;
    if !valid_uid(uid) {
        return Err("ID catatan tidak valid".into());
    }
    let parse_date = |s: &str| DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc));
    let now = parse_date(now).ok_or("Tanggal catatan tidak valid")?;
    let created = parse_date(created).unwrap_or(now);

    // CID → nomor file; yang pertama menang kalau ada yang sama.
    let mut images: HashMap<String, usize> = HashMap::new();
    for (i, f) in input.files.iter().enumerate() {
        if let Some(cid) = f.cid.as_deref().map(cid_key).filter(|c| safe_cid(c) && image_mime_ok(&f.mime)) {
            images.entry(cid).or_insert(i);
        }
    }
    let mut inline: Vec<(usize, String)> = Vec::new();
    let html = rewrite_images(&clean(&input.html, false), "data-cid", |v| {
        let cid = cid_key(v);
        let i = *images.get(&cid)?;
        if !inline.iter().any(|(n, _)| *n == i) {
            inline.push((i, cid.clone()));
        }
        Some(("src", format!("cid:{cid}")))
    });
    let title = first_line(&to_text(&html)).unwrap_or_else(|| DEFAULT_TITLE.into());

    let mut related = vec![leaf("text/html; charset=utf-8", "", format!("<html><head></head><body>{html}</body></html>").as_bytes())];
    for (i, cid) in &inline {
        let f = &input.files[*i];
        let extra = format!("Content-ID: <{cid}>\r\nContent-Disposition: inline;\r\n {}\r\n", filename_param(&file_name(&f.name)));
        related.push(leaf(&safe_mime(&f.mime), &extra, &data[*i]));
    }
    let body = if related.len() > 1 { multipart("related; type=\"text/html\"", related) } else { related.remove(0) };
    let mut mixed = vec![body];
    for (f, bytes) in input.files.iter().zip(&data) {
        // Gambar bertanda cid yang tidak dipakai lagi di isi ikut dibuang.
        if f.cid.as_deref().is_some_and(|c| !c.trim().is_empty()) && image_mime_ok(&f.mime) {
            continue;
        }
        let mut mime = safe_mime(&f.mime);
        // Tipe gabungan tidak boleh memakai base64 (RFC 2046).
        if mime.starts_with("message/") || mime.starts_with("multipart/") {
            mime = "application/octet-stream".into();
        }
        let extra = format!("Content-Disposition: attachment;\r\n {}\r\n", filename_param(&file_name(&f.name)));
        mixed.push(leaf(&mime, &extra, bytes));
    }
    let body = if mixed.len() > 1 { multipart("mixed", mixed) } else { mixed.remove(0) };

    let (from, domain) = sender(from);
    let mut head = format!(
        "From: {from}\r\nSubject: {}\r\nDate: {}\r\nMessage-ID: <{:032x}@{domain}>\r\nX-Uniform-Type-Identifier: {NOTE_TYPE}\r\nX-Universally-Unique-Identifier: {uid}\r\nX-Mail-Created-Date: {}\r\n",
        header_text(&title),
        now.to_rfc2822(),
        rand::random::<u128>(),
        created.to_rfc2822(),
    );
    if input.pinned {
        head.push_str("X-Lettra-Pinned: yes\r\n");
    }
    let mut labels: Vec<&str> = Vec::new();
    for l in input.labels.iter().map(|l| l.trim()).filter(|l| !l.is_empty()) {
        if !labels.contains(&l) {
            labels.push(l);
        }
    }
    if !labels.is_empty() {
        head.push_str(&format!("X-Lettra-Labels: {}\r\n", header_text(&labels.join(", "))));
    }
    let mut out = head.into_bytes();
    if let Some(old) = old_raw {
        out.extend(kept_headers(old));
    }
    out.extend_from_slice(b"MIME-Version: 1.0\r\n");
    out.extend_from_slice(body.as_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mail_parser::MessageParser;

    const CREATED: &str = "2026-12-01T08:00:00Z";
    const NOW: &str = "2026-12-20T10:11:12Z";
    const UID: &str = "6F1C2D3E-0000-4000-8000-ABCDEF012345";
    const FROM: &str = "budi@contoh.test";

    fn input(html: &str) -> NoteInput {
        NoteInput { html: html.into(), ..Default::default() }
    }

    fn file(name: &str, mime: &str, cid: Option<&str>, data: &[u8]) -> NoteFile {
        NoteFile { name: name.into(), mime: mime.into(), size: data.len(), cid: cid.map(Into::into), data: Some(STANDARD.encode(data)) }
    }

    fn build(i: &NoteInput) -> Vec<u8> {
        build_message(i, UID, CREATED, NOW, FROM, None).unwrap()
    }

    fn round(i: &NoteInput) -> Note {
        parse_message(&build(i), "m1", true).unwrap()
    }

    fn head(raw: &[u8]) -> String {
        String::from_utf8_lossy(raw).split("\r\n\r\n").next().unwrap().to_string()
    }

    /// Email catatan dengan isi HTML mentah, seolah ditulis aplikasi lain.
    fn foreign(html: &str) -> Vec<u8> {
        format!("Subject: x\r\nX-Uniform-Type-Identifier: com.apple.mail-note\r\nX-Universally-Unique-Identifier: u1\r\nContent-Type: text/html; charset=utf-8\r\n\r\n{html}").into_bytes()
    }

    #[test]
    fn bolak_balik_lengkap() {
        let html = r#"<h1>Rapat café 日本 🎉</h1><div><b>b</b><i>i</i><u>u</u><s>s</s> &amp; &lt;x&gt;</div><ul class="checklist"><li data-checked="true">beli</li><li data-checked="false">jual</li></ul><ol><li>satu</li></ol><p><a href="https://a.test/?x=1&amp;y=2" rel="noopener noreferrer">t</a></p><img data-cid="g1@lettra" alt="foto" width="20">"#;
        let i = NoteInput {
            uid: None, base: None,
            html: html.into(),
            labels: vec!["Kerja".into(), "Idé 日本".into()],
            pinned: true,
            files: vec![
                file("foto liburan.png", "image/png", Some("g1@lettra"), &[0, 159, 146, 150, 13, 10]),
                file("laporan é 日本語のとても長いファイル名のテスト.pdf", "application/pdf", None, b"%PDF"),
                file("latin.txt", "text/plain", None, &[0xe9, 0xff, b'\r', b'\n', b'\n']),
                file("hal.html", "text/html", None, b"<script>alert(1)</script>"),
                file("kosong.bin", "application/octet-stream", None, b""),
            ],
        };
        let n = round(&i);
        assert_eq!(n.html, html);
        assert_eq!(n.title, "Rapat café 日本 🎉");
        assert_eq!(n.text, "Rapat café 日本 🎉\nbius & <x>\nbeli\njual\nsatu\nt");
        assert_eq!(n.labels, i.labels);
        assert_eq!(n.files, i.files);
        assert_eq!((n.uid.as_str(), n.id.as_str()), (UID, "m1"));
        assert_eq!((n.created.as_str(), n.updated.as_str()), (CREATED, NOW));
        assert!(n.pinned && !n.read_only);

        // Simpan ulang hasil bacaan tidak mengubah apa pun.
        let again = NoteInput { uid: Some(n.uid.clone()), html: n.html.clone(), labels: n.labels.clone(), pinned: n.pinned, files: n.files.clone(), base: None };
        assert_eq!(round(&again), n);
    }

    #[test]
    fn daftar_tanpa_isi_file() {
        let i = NoteInput { files: vec![file("a.bin", "application/zip", None, b"1234")], ..input("<p>a</p>") };
        let n = parse_message(&build(&i), "m", false).unwrap();
        assert_eq!((n.files[0].size, n.files[0].data.clone()), (4, None));
        let json = serde_json::to_value(&n).unwrap();
        assert_eq!(json["readOnly"], false);
        assert!(json["files"][0].get("data").is_none());
        assert!(json["files"][0]["cid"].is_null());
    }

    #[test]
    fn struktur_mime() {
        let img = file("a.png", "image/png", Some("g"), b"x");
        let att = file("a.pdf", "application/pdf", None, b"x");
        let shape = |html: &str, files: Vec<NoteFile>| {
            let raw = build(&NoteInput { files, ..input(html) });
            let m = MessageParser::default().parse(&raw).unwrap();
            m.parts.iter().map(|p| p.content_type().map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap())).unwrap()).collect::<Vec<_>>()
        };
        let tag = r#"<img data-cid="g">"#;
        assert_eq!(shape("<p>a</p>", vec![]), ["text/html"]);
        assert_eq!(shape(tag, vec![img.clone()]), ["multipart/related", "text/html", "image/png"]);
        assert_eq!(shape("<p>a</p>", vec![att.clone()]), ["multipart/mixed", "text/html", "application/pdf"]);
        assert_eq!(shape(tag, vec![att, img]), ["multipart/mixed", "multipart/related", "text/html", "image/png", "application/pdf"]);
    }

    #[test]
    fn baris_crlf_dan_pendek() {
        let i = NoteInput {
            labels: (0..50).map(|n| format!("{n:02}{}", "é".repeat(48))).collect(),
            files: vec![file(&"é".repeat(300), "image/png", None, &[7; 5000])],
            ..input(&format!("<p>{}</p>", "kata ".repeat(500)))
        };
        let raw = build(&i);
        let s = String::from_utf8(raw.clone()).unwrap();
        assert!(s.is_ascii());
        for l in s.split("\r\n") {
            assert!(!l.contains(['\r', '\n']) && l.len() <= 78, "{l:?}");
        }
        let n = parse_message(&raw, "m", true).unwrap();
        assert_eq!(n.labels, i.labels);
        assert_eq!(n.files[0].name, "é".repeat(200));
        assert!(n.title.chars().count() <= 200);
    }

    #[test]
    fn header_di_email() {
        let raw = build(&NoteInput { labels: vec!["Kerja".into(), " Ide ".into(), "Ide".into(), " ".into()], pinned: true, ..input("<div>Halo</div><div>isi</div>") });
        let h = head(&raw);
        for want in [
            "From: budi@contoh.test", "Subject: Halo", "Date: Sun, 20 Dec 2026 10:11:12 +0000",
            "X-Uniform-Type-Identifier: com.apple.mail-note", "X-Mail-Created-Date: Tue, 1 Dec 2026 08:00:00 +0000",
            "X-Lettra-Pinned: yes", "X-Lettra-Labels: Kerja, Ide", "MIME-Version: 1.0",
        ] {
            assert!(h.lines().any(|l| l == want), "{want}\n{h}");
        }
        let plain = head(&build(&input("<p>a</p>")));
        assert!(!plain.contains("X-Lettra-"), "{plain}");
        let id = |r: &[u8]| head(r).lines().find(|l| l.starts_with("Message-ID:")).unwrap().to_string();
        assert!(id(&raw).ends_with("@contoh.test>"));
        assert_ne!(id(&raw), id(&build(&input("<p>a</p>"))));
    }

    #[test]
    fn judul() {
        assert_eq!(round(&input("<div><br></div><div>&nbsp;</div><div>Satu\ndua</div><div>tiga</div>")).title, "Satu dua");
        assert_eq!(round(&input("")).title, DEFAULT_TITLE);
        assert_eq!(round(&input(&format!("<p>{}</p>", "é".repeat(300)))).title, "é".repeat(200));
        assert_eq!(round(&input("teks<br>lain")).title, "teks");
        assert_eq!(round(&input("<p>=?UTF-8?Q?x?=</p>")).title, "=?UTF-8?Q?x?=");
        for t in ["Satu", "=?UTF-8?Q?x?=", "café 🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉 akhir"] {
            let raw = build(&input(&format!("<p>{t}</p>")));
            assert_eq!(MessageParser::default().parse(&raw).unwrap().subject(), Some(t));
        }
    }

    const XSS: [&str; 18] = [
        r#"<script>alert(1)</script>"#,
        r#"<img src=x onerror=alert(1)>"#,
        r#"<img src="https://jahat.test/p.gif">"#,
        r#"<img src="//jahat.test/p.gif" srcset="https://jahat.test/q 2x">"#,
        r#"<img src="data:image/svg+xml;base64,AAAA">"#,
        r#"<img src="cid:g" onload="alert(1)" style="background:url(https://jahat.test)">"#,
        r#"<img data-cid="g" src="https://jahat.test/x" onerror="alert(1)">"#,
        r#"<img data-cid='g" onerror="alert(1)'>"#,
        r#"<img src='cid:g" onerror="alert(1)'>"#,
        r#"<a href="javascript:alert(1)">a</a><a href=" JaVa&#9;script:alert(1)">b</a>"#,
        r#"<a href="data:text/html,<script>alert(1)</script>">a</a><a href="cid:g">b</a>"#,
        r#"<ul class="checklist jahat" onclick="alert(1)"><li data-checked="true&quot; onclick=&quot;alert(1)">x</li></ul>"#,
        r#"<svg><style><img src=x onerror=alert(1)></style></svg><math><mtext></form><form><mglyph><style></math><img src onerror=alert(1)>"#,
        r#"<iframe src="https://jahat.test"></iframe><object data="https://jahat.test"></object><embed src="https://jahat.test">"#,
        r#"<div style="background:url(https://jahat.test/a)">x</div><style>@import 'https://jahat.test'</style>"#,
        r#"<form action="https://jahat.test"><input onfocus=alert(1) autofocus></form><base href="https://jahat.test">"#,
        r#"<video src="https://jahat.test/v" poster="https://jahat.test/p"></video><link rel=stylesheet href="https://jahat.test">"#,
        r#"<meta http-equiv="refresh" content="0;url=https://jahat.test"><!-- <img src=x onerror=alert(1)> -->"#,
    ];

    /// Memeriksa tag hasil, bukan teks: `onerror=` di dalam teks biasa tidak berbahaya.
    fn assert_safe(html: &str) {
        for t in tokens(html) {
            let Token::Tag(tag) = t else { continue };
            assert!(!matches!(tag_name(tag), "script" | "style" | "iframe" | "object" | "embed" | "svg" | "math" | "form" | "input" | "base" | "video" | "link" | "meta"), "{html}");
            for (n, v) in attributes(tag) {
                assert!(!n.starts_with("on") && n != "style" && n != "srcset", "{html}");
                let v = v.to_ascii_lowercase();
                assert!(!v.contains("jahat.test") && !v.contains("script:") && !v.starts_with("data:"), "{html}");
                if n == "src" || n == "data-cid" {
                    assert_eq!(v.trim_start_matches("cid:"), "g", "{html}");
                }
            }
        }
    }

    #[test]
    fn xss_dibuang_saat_membaca_dan_menulis() {
        for x in XSS {
            let i = NoteInput { files: vec![file("g.png", "image/png", Some("g"), b"x")], ..input(&format!("<p>hai</p>{x}")) };
            let raw = build(&i);
            let wire = MessageParser::default().parse(&raw).unwrap().body_html(0).unwrap().replace("<html><head></head><body>", "").replace("</body></html>", "");
            assert_safe(&wire);
            assert_safe(&parse_message(&raw, "m", true).unwrap().html);

            let b = format!("Subject: x\r\nX-Uniform-Type-Identifier: com.apple.mail-note\r\nContent-Type: multipart/related; boundary=b\r\n\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>hai</p>{x}\r\n--b\r\nContent-Type: image/png\r\nContent-ID: <g>\r\nContent-Transfer-Encoding: base64\r\n\r\nAAAA\r\n--b--\r\n");
            let n = parse_message(b.as_bytes(), "m", true).unwrap();
            assert!(n.text.starts_with("hai"), "{}", n.text);
            assert_safe(&n.html);
        }
    }

    #[test]
    fn teks_mirip_tag_gambar_tidak_berubah_jadi_tag() {
        let html = r#"<p title="<img src=&quot;cid:g&quot;>">a &lt;img src="cid:g"&gt; data-cid="g"</p>"#;
        let n = round(&input(html));
        assert!(!tokens(&n.html).iter().any(|t| matches!(t, Token::Tag(t) if tag_name(t) == "img")), "{}", n.html);
        assert_eq!(n.text, r#"a <img src="cid:g"> data-cid="g""#);
    }

    #[test]
    fn data_cid_dari_luar_tidak_dipercaya() {
        let n = parse_message(&foreign(r#"<p>a</p><img data-cid="g"><img src="cid:tidakada">"#), "m", true).unwrap();
        assert_eq!(n.html, "<p>a</p>");
    }

    #[test]
    fn gambar_tanpa_file_dan_file_tanpa_gambar_dibuang() {
        let i = NoteInput {
            files: vec![
                file("a.png", "image/png", Some("a"), b"a"),
                file("b.png", "image/png", Some("b"), b"b"),
                file("c.pdf", "application/pdf", Some("c"), b"c"),
            ],
            ..input(r#"<p>x</p><img data-cid="a"><img data-cid="a"><img data-cid="hilang"><img data-cid="c">"#)
        };
        let n = round(&i);
        assert_eq!(n.html, r#"<p>x</p><img data-cid="a"><img data-cid="a">"#);
        // PDF bukan gambar: tetap disimpan, sebagai lampiran biasa.
        assert_eq!(n.files.iter().map(|f| (f.name.as_str(), f.cid.as_deref())).collect::<Vec<_>>(), [("a.png", Some("a")), ("c.pdf", None)]);
    }

    #[test]
    fn cid_aneh_dari_aplikasi_lain_diberi_nama_aman() {
        let raw = b"Subject: x\r\nX-Uniform-Type-Identifier: com.apple.mail-note\r\nX-Universally-Unique-Identifier: u\r\nContent-Type: multipart/related; boundary=b\r\n\r\n--b\r\nContent-Type: text/html\r\n\r\n<img src=\"cid:a%23b%25@x\"><img src=\"CID:ok@x\">\r\n--b\r\nContent-Type: image/png; name=a.png\r\nContent-ID: <a#b%@x>\r\n\r\nA\r\n--b\r\nContent-Type: image/png; name=b.png\r\nContent-ID: <ok@x>\r\n\r\nB\r\n--b--\r\n";
        let n = parse_message(raw, "m", true).unwrap();
        assert_eq!(n.html, r#"<img data-cid="gambar-1@lettra"><img data-cid="ok@x">"#);
        assert_eq!(n.files[0].cid.as_deref(), Some("gambar-1@lettra"));
        let again = round(&NoteInput { files: n.files.clone(), ..input(&n.html) });
        assert_eq!((again.html, again.files), (n.html, n.files));
    }

    #[test]
    fn gaya_apple_notes() {
        let raw = b"Received: from x by y; Sat, 19 Dec 2026 01:00:00 +0000\r\nFrom: Budi <budi@contoh.test>\r\nContent-Type: text/html;\r\n\tcharset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\nMime-Version: 1.0 (iOS/18.0 \\(22A\\))\r\nDate: Sat, 19 Dec 2026 08:00:00 +0700\r\nX-Uniform-Type-Identifier: com.apple.mail-note\r\nX-Mail-Created-Date: Fri, 18 Dec 2026 23:30:00 +0700\r\nSubject: Belanja\r\nMessage-Id: <AAA@contoh.test>\r\nX-Universally-Unique-Identifier: 0D1E2F30-AAAA-BBBB-CCCC-112233445566\r\nX-Apple-Lain: satu\r\n\tdua\r\n\r\n<html><head><title>Judul</title></head><body style=3D\"word-wrap: break-word;\">Belanja<div>kop=\r\ni caf=C3=A9</div><div><br></div><div>gula</div></body></html>\r\n";
        let n = parse_message(raw, "9", true).unwrap();
        assert_eq!(n.uid, "0D1E2F30-AAAA-BBBB-CCCC-112233445566");
        assert_eq!((n.title.as_str(), n.text.as_str()), ("Belanja", "Belanja\nkopi café\ngula"));
        assert_eq!(n.html.trim(), "Belanja<div>kopi café</div><div><br></div><div>gula</div>");
        assert_eq!((n.created.as_str(), n.updated.as_str()), ("2026-12-18T16:30:00Z", "2026-12-19T01:00:00Z"));
        assert!(!n.read_only && !n.pinned && n.labels.is_empty() && n.files.is_empty());

        let new = build_message(&input(&n.html), &n.uid, &n.created, NOW, FROM, Some(raw)).unwrap();
        let h = head(&new);
        assert!(h.contains("X-Apple-Lain: satu\r\n\tdua\r\n"), "{h}");
        assert!(!h.contains("Received") && !h.contains("iOS/18") && !h.contains("AAA@"), "{h}");
        let m = parse_message(&new, "10", true).unwrap();
        assert_eq!((m.uid, m.created, m.text), (n.uid, n.created, n.text));
    }

    #[test]
    fn catatan_teks_biasa() {
        let raw = b"Subject: Satu\r\nDate: Sat, 19 Dec 2026 08:00:00 +0700\r\nMessage-ID: <t1@x>\r\nX-Uniform-Type-Identifier: com.apple.mail-note\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nSatu <b>\r\n  dua & tiga\r\n\r\n";
        let n = parse_message(raw, "1", true).unwrap();
        assert_eq!(n.html, "Satu &lt;b&gt;<br>&nbsp; dua &amp; tiga");
        assert_eq!(n.title, "Satu <b>");
        assert_eq!(n.created, "2026-12-19T01:00:00Z");
        // Tanpa UID: hanya baca, tetapi identitasnya tetap sama dari Message-ID.
        assert!(n.read_only);
        let lain = String::from_utf8_lossy(raw).replace("Subject: Satu", "Subject: Dua");
        assert_eq!(parse_message(lain.as_bytes(), "2", false).unwrap().uid, n.uid);
        let beda = String::from_utf8_lossy(raw).replace("<t1@x>", "<t2@x>");
        assert_ne!(parse_message(beda.as_bytes(), "2", false).unwrap().uid, n.uid);
        assert!(valid_uid(&n.uid));
    }

    #[test]
    fn alternatif_teks_dan_html_memakai_html() {
        let raw = b"X-Uniform-Type-Identifier: com.apple.mail-note\r\nContent-Type: multipart/alternative; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nteks\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>html</p>\r\n--b--\r\n";
        let n = parse_message(raw, "1", true).unwrap();
        assert_eq!(n.html.trim(), "<p>html</p>");
        assert!(n.files.is_empty());
        assert_eq!((n.created.as_str(), n.updated.as_str()), ("1970-01-01T00:00:00Z", "1970-01-01T00:00:00Z"));
    }

    #[test]
    fn lampiran_email_utuh() {
        let raw = b"X-Uniform-Type-Identifier: com.apple.mail-note\r\nX-Universally-Unique-Identifier: u\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>a</p>\r\n--b\r\nContent-Type: message/rfc822\r\n\r\nSubject: dalam\r\n\r\nisi\r\n--b--\r\n";
        let n = parse_message(raw, "1", true).unwrap();
        assert_eq!(n.files.len(), 1);
        assert_eq!(n.files[0].name, "lampiran.eml");
        let data = STANDARD.decode(n.files[0].data.as_ref().unwrap()).unwrap();
        assert_eq!(String::from_utf8(data).unwrap(), "Subject: dalam\r\n\r\nisi");
        let m = round(&NoteInput { files: n.files.clone(), ..input(&n.html) });
        assert_eq!((m.files[0].name.as_str(), &m.files[0].data), ("lampiran.eml", &n.files[0].data));
    }

    #[test]
    fn bukan_catatan() {
        assert!(parse_message(b"Subject: x\r\n\r\nhai", "1", true).is_none());
        assert!(parse_message(b"X-Uniform-Type-Identifier: com.apple.lain\r\n\r\nhai", "1", true).is_none());
        assert!(parse_message(b"Subject: x\r\n\r\nX-Uniform-Type-Identifier: com.apple.mail-note\r\n", "1", true).is_none());
        assert!(parse_message(b"", "1", true).is_none());
    }

    #[test]
    fn header_tidak_bisa_disusupi() {
        let evil = "x\r\nBcc: korban@x.test\r\n\r\nisi";
        let i = NoteInput {
            files: vec![NoteFile { name: evil.into(), mime: format!("text/plain{evil}"), ..file("", "", None, b"x") }, file(evil, "image/png", Some("g"), b"x")],
            ..input(&format!("<pre>a{evil}</pre><img data-cid=\"g\">"))
        };
        let from = format!("\"Budi{evil}\" <budi@contoh.test{evil}>");
        let raw = build_message(&i, UID, CREATED, NOW, &from, None).unwrap();
        let s = String::from_utf8(raw.clone()).unwrap();
        assert!(!s.to_lowercase().contains("\nbcc"), "{s}");
        assert!(parse_message(&raw, "m", true).is_some());
        assert!(build_message(&i, "u\r\nBcc: x", CREATED, NOW, FROM, None).is_err());
        assert!(build_message(&i, "", CREATED, NOW, FROM, None).is_err());
        let l = NoteInput { labels: vec![evil.into()], ..input("a") };
        assert!(build_message(&l, UID, CREATED, NOW, FROM, None).is_err());
    }

    #[test]
    fn pengirim() {
        assert_eq!(sender("a@b.test"), ("a@b.test".into(), "b.test".into()));
        assert_eq!(sender("Budi S <a@b.test>").0, "Budi S <a@b.test>");
        assert_eq!(sender("").1, "localhost");
        let raw = build_message(&input("a"), UID, CREATED, NOW, "\"Bùdi, S\" <a@b.test>", None).unwrap();
        let m = MessageParser::default().parse(&raw).unwrap();
        let a = m.from().unwrap().first().unwrap();
        assert_eq!((a.name(), a.address()), (Some("Bùdi, S"), Some("a@b.test")));
    }

    #[test]
    fn header_lama_yang_dipertahankan() {
        let old = b"From x@y Sat\nReceived: a\n\tb\nDKIM-Signature: v=1;\n b=x\nARC-Seal: 1\nReturn-Path: <a@b>\nX-Satu: 1\n lipat\n \nX-LETTRA-PINNED: yes\nX-Lettra-Labels: lama\nsubject: lama\nContent-Foo: x\nMIME-Version: 9\nTo: a@b.test\nrusak tanpa titik dua\nX-Cr: a\rBcc: z\n\nX-Isi: bukan header\n";
        let raw = build_message(&input("<p>baru</p>"), UID, CREATED, NOW, FROM, Some(old)).unwrap();
        let h = head(&raw);
        for want in ["X-Satu: 1\r\n lipat\r\n", "To: a@b.test\r\n", "X-Cr: a Bcc: z\r\n"] {
            assert!(h.contains(want), "{h}");
        }
        for bad in ["Received", "DKIM", "ARC", "Return-Path", "lama", "Content-Foo", ": 9", "X-Isi", "rusak", "PINNED", "x@y"] {
            assert!(!h.contains(bad), "{bad}\n{h}");
        }
        // Menyimpan berulang tidak menumpuk header.
        let twice = build_message(&input("<p>baru</p>"), UID, CREATED, NOW, FROM, Some(&raw)).unwrap();
        assert_eq!(head(&twice).lines().count(), h.lines().count());
        // Header raksasa dibuang, yang lain tetap.
        let big = format!("X-Besar: {}\r\nX-Kecil: 1\r\n\r\n", "a".repeat(2000));
        let h = head(&build_message(&input("a"), UID, CREATED, NOW, FROM, Some(big.as_bytes())).unwrap());
        assert!(!h.contains("X-Besar") && h.contains("X-Kecil: 1"));
    }

    #[test]
    fn validasi() {
        let labels = |l: Vec<String>| validate(&NoteInput { labels: l, ..Default::default() });
        assert!(labels(vec!["é".repeat(50); 50]).is_ok());
        assert_eq!(labels(vec!["a".into(); 51]).unwrap_err(), "Satu catatan maksimal 50 label");
        assert_eq!(labels(vec!["a".repeat(51)]).unwrap_err(), "Nama label maksimal 50 karakter");
        for bad in ["a,b", "a\nb", "a\rb"] {
            assert_eq!(labels(vec![bad.into()]).unwrap_err(), "Nama label tidak boleh berisi koma atau baris baru");
        }
        let files = |f: Vec<NoteFile>| validate(&NoteInput { files: f, ..Default::default() });
        let half = vec![1u8; FILES_MAX / 2];
        assert!(files(vec![file("a", "a/b", None, &half), file("b", "a/b", None, &half)]).is_ok());
        let over = files(vec![file("a", "a/b", None, &half), file("b", "a/b", None, &half), file("c", "a/b", None, b"x")]);
        assert_eq!(over.unwrap_err(), "Lampiran dan gambar dalam satu catatan maksimal 25 MB");
        assert!(files(vec![file("a", "a/b", None, &vec![1u8; FILES_MAX + 100])]).is_err());
        assert_eq!(files(vec![NoteFile { data: Some("%%%".into()), ..Default::default() }]).unwrap_err(), "Isi lampiran catatan rusak");
        assert_eq!(files(vec![NoteFile::default()]).unwrap_err(), "Isi lampiran catatan belum dimuat");
    }

    #[test]
    fn tanggal_rusak() {
        assert_eq!(build_message(&input("a"), UID, CREATED, "kemarin", FROM, None).unwrap_err(), "Tanggal catatan tidak valid");
        let raw = build_message(&input("a"), UID, "", NOW, FROM, None).unwrap();
        assert_eq!(parse_message(&raw, "m", false).unwrap().created, NOW);
        let bad = b"Date: Foo, 99 Xyz 99999 77:88:99\r\nX-Mail-Created-Date: ???\r\nX-Uniform-Type-Identifier: com.apple.mail-note\r\n\r\na";
        assert_eq!(parse_message(bad, "m", false).unwrap().updated, "1970-01-01T00:00:00Z");
    }

    #[test]
    fn masukan_rusak_tidak_panik() {
        let i = NoteInput {
            labels: vec!["Idé".into()],
            files: vec![file("é.png", "image/png", Some("g"), &[1; 90]), file("b.eml", "message/rfc822", None, b"Subject: x\r\n\r\ny")],
            ..input(r#"<p>é</p><ul class="checklist"><li data-checked="true">x</li></ul><img data-cid="g">"#)
        };
        let raw = build(&i);
        for n in 0..raw.len() {
            let _ = parse_message(&raw[..n], "m", true);
            let _ = kept_headers(&raw[n..]);
        }
        let mut seed = 12345u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize
        };
        for _ in 0..3000 {
            let mut m = raw.clone();
            for _ in 0..1 + next() % 8 {
                let at = next() % m.len();
                match next() % 3 {
                    0 => m[at] = (next() % 256) as u8,
                    1 => { m.remove(at); }
                    _ => m.insert(at, b"\r\n<>\"=%;:-"[next() % 10]),
                }
            }
            let _ = parse_message(&m, "m", true);
            let _ = build_message(&input("a"), UID, CREATED, NOW, FROM, Some(&m)).unwrap();
        }
        for h in ["<", "<img", "<img src=\"cid:", "&", "<<>>\"", "<ul class=\"checklist\"><li data-checked=", "é<é"] {
            let _ = round(&input(h));
            let _ = parse_message(&foreign(h), "m", true);
        }
        assert_eq!(percent_decode("%é%4"), "%é%4");
    }
}
