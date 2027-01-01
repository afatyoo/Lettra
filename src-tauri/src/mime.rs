//! Mengurai email mentah (RFC 5322/MIME) dari IMAP dan POP3 menjadi bentuk cache yang sama
//! dengan JMAP: `Email` untuk daftar dan `Body` untuk isi.
use crate::store::{Attachment, Body, Email};
use std::borrow::Cow;
use mail_parser::{Address, Encoding, HeaderValue, Message, MessageParser, MessagePart, MimeHeaders, PartType};

/// Email yang sudah diurai. `Message` dibuang secara rekursif, jadi email di dalam email yang bertumpuk ribuan
/// lapis menghabiskan stack dan menjatuhkan aplikasi. Di sini isinya dibongkar satu per satu.
pub struct Parsed<'x>(Message<'x>);

impl<'x> std::ops::Deref for Parsed<'x> {
    type Target = Message<'x>;
    fn deref(&self) -> &Message<'x> {
        &self.0
    }
}

impl Drop for Parsed<'_> {
    fn drop(&mut self) {
        let mut todo = std::mem::take(&mut self.0.parts);
        while let Some(p) = todo.pop() {
            if let PartType::Message(mut m) = p.body {
                todo.append(&mut m.parts);
            }
        }
    }
}

/// Urai email utuh dari luar. Pakai ini, bukan `MessageParser::parse` langsung.
pub fn parse(raw: &[u8]) -> Option<Parsed<'_>> {
    MessageParser::default().parse(raw).map(Parsed)
}

fn addr_list(a: Option<&Address>) -> Vec<(String, String)> {
    let Some(a) = a else { return Vec::new() };
    a.iter()
        .filter_map(|x| {
            let email = x.address().unwrap_or_default().trim().to_string();
            (!email.is_empty()).then(|| (x.name().unwrap_or_default().trim().to_string(), email))
        })
        .collect()
}

/// Sama dengan format JMAP di `sync::addresses`: `Nama <alamat>`, dipisah koma.
fn join(list: &[(String, String)]) -> String {
    list.iter()
        .map(|(n, e)| if n.is_empty() { e.clone() } else { format!("{} <{e}>", n.replace([',', ';', '<', '>'], " ")) })
        .collect::<Vec<_>>()
        .join(", ")
}

fn ids(v: &HeaderValue) -> Vec<String> {
    match v {
        HeaderValue::Text(t) => vec![t.to_string()],
        HeaderValue::TextList(l) => l.iter().map(|t| t.to_string()).collect(),
        _ => Vec::new(),
    }
}

/// Percakapan: akar dari References, lalu In-Reply-To, lalu Message-ID sendiri.
pub fn thread_key(msg: &Message, fallback: &str) -> String {
    let refs = ids(msg.references());
    let root = refs.first().cloned()
        .or_else(|| ids(msg.in_reply_to()).first().cloned())
        .or_else(|| msg.message_id().map(str::to_string));
    format!("t:{}", root.unwrap_or_else(|| fallback.to_string()).trim_matches(|c| c == '<' || c == '>'))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Wrap {
    None,
    Signed,
    /// S/MIME yang isi dan tanda tangannya jadi satu berkas: lampirannya tidak terlihat dari luar.
    SignedInside,
    Encrypted,
}

/// Perlindungan email dilihat dari header Content-Type saja.
pub fn wrap_of(content_type: &str) -> Wrap {
    let c = content_type.trim().to_ascii_lowercase();
    match c.split(';').next().unwrap_or_default().trim() {
        "multipart/encrypted" => Wrap::Encrypted,
        "multipart/signed" => Wrap::Signed,
        "application/pkcs7-mime" | "application/x-pkcs7-mime" if c.contains("signed-data") || c.contains("certs-only") => Wrap::SignedInside,
        "application/pkcs7-mime" | "application/x-pkcs7-mime" => Wrap::Encrypted,
        _ => Wrap::None,
    }
}

/// Bagian dengan jenis ini milik enkripsi atau tanda tangan, bukan lampiran yang dikirim orang.
pub fn is_seal_part(mime: &str) -> bool {
    let mime = mime.to_ascii_lowercase();
    ["pgp-signature", "pgp-encrypted", "pkcs7-signature", "x-pkcs7-signature", "pkcs7-mime", "x-pkcs7-mime"].iter().any(|k| mime.strip_prefix("application/") == Some(k))
}

/// PGP yang ditulis langsung di badan email.
pub fn is_inline_pgp(text: &str) -> bool {
    text.trim_start().starts_with("-----BEGIN PGP MESSAGE-----")
}

/// Bungkus enkripsi dan tanda tangan bukan lampiran yang dikirim orang. Begitu juga bagian multipart,
/// yang terhitung lampiran saat hanya kepala emailnya yang ada.
fn is_wrapper(p: &MessagePart) -> bool {
    p.content_type().is_some_and(|c| c.ctype().eq_ignore_ascii_case("multipart") || is_seal_part(&format!("{}/{}", c.ctype(), c.subtype().unwrap_or_default())))
}

fn wrap(msg: &Message) -> Wrap {
    wrap_of(msg.header_raw("Content-Type").unwrap_or_default())
}

/// Kepala email milik `multipart/signed`.
pub fn is_signed(head: &[u8]) -> bool {
    MessageParser::default().parse_headers(head).is_some_and(|m| wrap(&m) == Wrap::Signed)
}

/// Lampiran menurut kepala satu bagian saja.
pub fn head_has_attachment(head: &[u8]) -> bool {
    MessageParser::default().parse_headers(head).is_some_and(|m| has_attachment(&m))
}

/// Lampiran sungguhan di email utuh, tanpa menghitung bagian tanda tangannya.
pub fn raw_has_attachment(raw: &[u8]) -> bool {
    parse(raw).is_none_or(|m| has_attachment(&m))
}

fn has_attachment(msg: &Message) -> bool {
    // Isi email terenkripsi: ada tidaknya lampiran baru diketahui setelah dibuka.
    if wrap(msg) == Wrap::Encrypted {
        return false;
    }
    if msg.attachments().any(|p| !is_wrapper(p)) {
        return true;
    }
    // Hanya header: multipart/mixed hampir selalu berarti ada lampiran.
    msg.content_type().map(|c| c.ctype().eq_ignore_ascii_case("multipart") && c.subtype().map(|s| s.eq_ignore_ascii_case("mixed")).unwrap_or(false)).unwrap_or(false)
}

/// Email untuk daftar, dari header saja atau email lengkap. `received_at` dalam RFC 3339 UTC.
pub fn email_from(raw: &[u8], id: &str, mailbox: &str, received_at: &str, size: u64, keywords: Vec<String>) -> Email {
    let msg = parse(raw).or_else(|| MessageParser::default().parse_headers(raw).map(Parsed));
    let Some(msg) = msg else {
        return Email { id: id.into(), thread_id: format!("t:{id}"), mailbox_ids: vec![mailbox.into()], received_at: received_at.into(), size, unread: !keywords.iter().any(|k| k == "$seen"), keywords, ..Default::default() };
    };
    let from = addr_list(msg.from());
    let (from_name, from_email) = from.first().cloned().unwrap_or_default();
    let preview = msg.body_text(0).map(|t| preview_of(&t)).unwrap_or_default();
    let encrypted = wrap(&msg) == Wrap::Encrypted || is_inline_pgp(&preview);
    Email {
        id: id.into(),
        thread_id: thread_key(&msg, id),
        from_name: if from_name.is_empty() { from_email.clone() } else { from_name },
        from_email,
        to: join(&addr_list(msg.to())),
        cc: join(&addr_list(msg.cc())),
        reply_to: join(&addr_list(msg.reply_to())),
        subject: msg.subject().unwrap_or_default().to_string(),
        preview: if encrypted { String::new() } else { preview },
        encrypted,
        received_at: received_at.into(),
        unread: !keywords.iter().any(|k| k == "$seen"),
        flagged: keywords.iter().any(|k| k == "$flagged"),
        has_attachment: has_attachment(&msg),
        size,
        mailbox_ids: vec![mailbox.into()],
        keywords,
    }
}

pub fn preview_of(text: &str) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(200).collect()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Batas gambar tertanam yang ikut disimpan sebagai data URL (sama dengan JMAP).
const INLINE_MAX: usize = 1_000_000;

/// Berkas asli dari isi satu bagian: hanya base64 atau quoted-printable yang dibuka.
pub fn decode_part(encoding: &str, data: &[u8]) -> Vec<u8> {
    if !["base64", "quoted-printable"].iter().any(|e| encoding.trim().eq_ignore_ascii_case(e)) {
        return data.to_vec();
    }
    let mut one = format!("Content-Type: application/octet-stream\r\nContent-Transfer-Encoding: {}\r\n\r\n", encoding.trim()).into_bytes();
    one.extend_from_slice(data);
    let Some(m) = parse(&one) else { return data.to_vec() };
    m.parts.first().map(|p| p.contents().to_vec()).unwrap_or_default()
}

/// mail-parser mengubah lampiran teks menjadi UTF-8 dan mengembalikan email terlampir beserta email luarnya.
/// Yang disimpan pengguna harus byte aslinya.
fn part_data<'a>(msg: &'a Message, part: &'a MessagePart) -> Cow<'a, [u8]> {
    if matches!(part.body, PartType::Text(_) | PartType::Html(_) | PartType::Message(_)) {
        if let Some(raw) = msg.raw_message.get(part.offset_body as usize..part.offset_end as usize) {
            return Cow::Owned(match part.encoding {
                Encoding::Base64 => decode_part("base64", raw),
                Encoding::QuotedPrintable => decode_part("quoted-printable", raw),
                Encoding::None => raw.to_vec(),
            });
        }
    }
    Cow::Borrowed(part.contents())
}

/// Berkas teks untuk ditampilkan: UTF-16 dan UTF-8 bertanda, UTF-8, atau Windows-1252.
pub fn readable(data: &[u8]) -> String {
    match encoding_rs::Encoding::for_bom(data) {
        Some((e, _)) => e.decode(data).0.into_owned(),
        None => crate::vcard::decode_file(data),
    }
}

/// Isi email lengkap. `blob_prefix` + nomor lampiran menjadi `blob_id`, dipakai untuk mengunduh lagi.
pub fn body_from(raw: &[u8], blob_prefix: &str) -> Option<Body> {
    let msg = parse(raw)?;
    // Isi bisa terpotong beberapa bagian, misalnya teks, lampiran, lalu teks lagi (Apple Mail) atau kaki milis.
    let texts: Vec<String> = (0..msg.text_body.len()).filter_map(|i| msg.body_text(i)).filter(|t| !t.trim().is_empty()).map(|t| t.into_owned()).collect();
    let text = texts.join("\n");
    // body_html juga mengubah teks biasa menjadi HTML; kita pakai versi sendiri untuk teks biasa.
    let plain = |t: &str| format!("<div style=\"white-space:pre-wrap;font-family:system-ui\">{}</div>", escape(t));
    let shown: Vec<String> = msg
        .html_body
        .iter()
        .filter_map(|i| match &msg.parts.get(*i as usize)?.body {
            PartType::Html(h) => Some(h.to_string()),
            PartType::Text(t) if !t.trim().is_empty() => Some(plain(t)),
            _ => None,
        })
        .collect();
    let html = if shown.is_empty() { plain(&text) } else { shown.join("\n") };
    let mut attachments = Vec::new();
    let mut inline = std::collections::BTreeMap::new();
    for (i, part) in msg.attachments().enumerate() {
        let mime = part
            .content_type()
            .map(|c| match c.subtype() {
                Some(s) => format!("{}/{}", c.ctype(), s),
                None => c.ctype().to_string(),
            })
            .unwrap_or_else(|| "application/octet-stream".into())
            .to_ascii_lowercase();
        let cid = part.content_id().map(crate::sanitize::cid_key).filter(|c| !c.is_empty());
        let bytes = part_data(&msg, part);
        if let Some(c) = &cid {
            if crate::sanitize::image_mime_ok(&mime) && bytes.len() <= INLINE_MAX {
                use base64::{Engine, engine::general_purpose::STANDARD};
                inline.insert(c.clone(), format!("data:{mime};base64,{}", STANDARD.encode(&bytes)));
            }
        }
        attachments.push(Attachment {
            blob_id: format!("{blob_prefix}{i}"),
            name: part.attachment_name().map(str::to_string).unwrap_or_else(|| "lampiran".into()),
            mime,
            size: bytes.len() as u64,
            cid,
        });
    }
    let header_text = |name: &str| msg.header_raw(name).map(|s| s.trim().to_string()).unwrap_or_default();
    let urls: Vec<String> = header_text("List-Unsubscribe")
        .split(',')
        .filter_map(|u| u.trim().strip_prefix('<').and_then(|u| u.strip_suffix('>')).map(str::to_string))
        .collect();
    Some(Body {
        html,
        text,
        attachments,
        message_id: msg.message_id().unwrap_or_default().to_string(),
        inline,
        receipt_requested: !header_text("Disposition-Notification-To").is_empty(),
        unsubscribe: crate::labels::pick_unsubscribe(&urls, &header_text("List-Unsubscribe-Post")),
        ..Default::default()
    })
}

/// Isi satu lampiran (nomor urut dari `body_from`) beserta nama dan jenisnya.
pub fn attachment(raw: &[u8], index: usize) -> Option<(String, String, Vec<u8>)> {
    let msg = parse(raw)?;
    let part = msg.attachments().nth(index)?;
    let mime = part.content_type().map(|c| match c.subtype() {
        Some(s) => format!("{}/{}", c.ctype(), s),
        None => c.ctype().to_string(),
    }).unwrap_or_else(|| "application/octet-stream".into());
    Some((part.attachment_name().unwrap_or("lampiran").to_string(), mime, part_data(&msg, part).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAW: &[u8] = b"From: \"Budi, S\" <budi@contoh.test>\r\nTo: Sari <sari@contoh.test>, ani@contoh.test\r\nSubject: =?UTF-8?B?UmFwYXQgw6c=?=\r\nMessage-ID: <m2@contoh.test>\r\nIn-Reply-To: <m1@contoh.test>\r\nReferences: <m0@contoh.test> <m1@contoh.test>\r\nDisposition-Notification-To: budi@contoh.test\r\nList-Unsubscribe: <https://contoh.test/u>, <mailto:u@contoh.test>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nHalo   semua,\r\nrapat besok.\r\n--b\r\nContent-Type: application/pdf; name=\"a.pdf\"\r\nContent-Disposition: attachment; filename=\"a.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nSGFp\r\n--b--\r\n";

    /// Email jahat tidak boleh menjatuhkan aplikasi: stack habis tidak bisa ditangkap.
    #[test]
    fn susunan_yang_sangat_dalam_tidak_menjatuhkan_aplikasi() {
        let nested = "Content-Type: message/rfc822\r\n\r\n".repeat(20_000) + "Content-Type: text/plain\r\n\r\nhalo";
        let multi: String = (0..2_000).map(|i| format!("Content-Type: multipart/mixed; boundary=b{i}\r\n\r\n--b{i}\r\n")).collect();
        let html = format!("Content-Type: text/html\r\n\r\n{}halo", "<div>".repeat(2_000));
        for raw in [nested, multi, html] {
            // Sama dengan stack thread tokio.
            std::thread::Builder::new().stack_size(2 << 20).spawn(move || {
                let b = body_from(raw.as_bytes(), "x:").unwrap();
                crate::sanitize::clean(&b.html, false);
                email_from(raw.as_bytes(), "x", "INBOX", "", 1, vec![]);
                attachment(raw.as_bytes(), 0);
            }).unwrap().join().unwrap();
        }
    }

    #[test]
    fn email_dari_header_dan_isi() {
        let m = email_from(RAW, "i1.5.INBOX", "INBOX", "2026-12-01T00:00:00Z", 900, vec!["$flagged".into()]);
        assert_eq!(m.from_name, "Budi, S");
        assert_eq!(m.from_email, "budi@contoh.test");
        assert_eq!(m.to, "Sari <sari@contoh.test>, ani@contoh.test");
        assert_eq!(m.subject, "Rapat ç");
        assert_eq!(m.thread_id, "t:m0@contoh.test");
        assert!(m.unread && m.flagged && m.has_attachment);
        assert_eq!(m.preview, "Halo semua, rapat besok.");
        assert_eq!(m.mailbox_ids, ["INBOX"]);
    }

    #[test]
    fn email_terenkripsi_dikenali_dari_headernya() {
        let one = |c: &str| email_from(format!("From: a@contoh.test\r\nMIME-Version: 1.0\r\n{c}").as_bytes(), "x", "INBOX", "", 0, vec![]);
        assert!(one("Content-Type: multipart/encrypted;\r\n protocol=\"application/pgp-encrypted\"; boundary=b\r\n\r\n").encrypted);
        assert!(one("Content-Type: application/x-pkcs7-mime; smime-type=enveloped-data; name=smime.p7m\r\n\r\nx").encrypted);
        assert!(!one("Content-Type: application/pkcs7-mime; smime-type=signed-data; name=smime.p7m\r\n\r\nx").encrypted);
        let inline = one("Content-Type: text/plain\r\n\r\n-----BEGIN PGP MESSAGE-----\r\n\r\nabc");
        assert!(inline.encrypted && inline.preview.is_empty());
        assert!(!one("Content-Type: text/plain\r\n\r\nHalo").encrypted);
    }

    #[test]
    fn lampiran_email_bertanda_tangan_terlihat_dari_bagian_pertamanya() {
        assert!(is_signed(b"From: a@contoh.test\r\nContent-Type: multipart/signed; micalg=pgp-sha256; boundary=b\r\n\r\n"));
        assert!(!is_signed(b"Content-Type: multipart/mixed; boundary=b\r\n\r\n"));
        assert!(head_has_attachment(b"Content-Type: multipart/mixed; boundary=c\r\n\r\n"));
        for c in ["multipart/alternative; boundary=c", "text/plain; charset=utf-8"] {
            assert!(!head_has_attachment(format!("Content-Type: {c}\r\n\r\n").as_bytes()), "{c}");
        }
    }

    #[test]
    fn tanda_tangan_dan_enkripsi_bukan_lampiran() {
        let has = |body: &str| {
            let raw = format!("From: a@contoh.test\r\nMIME-Version: 1.0\r\n{}", body.replace('\n', "\r\n"));
            let head = format!("{}\r\n\r\n", raw.split("\r\n\r\n").next().unwrap());
            (email_from(raw.as_bytes(), "x", "INBOX", "", 0, vec![]).has_attachment, email_from(head.as_bytes(), "x", "INBOX", "", 0, vec![]).has_attachment)
        };
        let signed = |inner: &str| format!("Content-Type: multipart/signed; protocol=\"application/pgp-signature\"; boundary=b\n\n--b\n{inner}\n--b\nContent-Type: application/pgp-signature; name=\"signature.asc\"\nContent-Disposition: attachment; filename=\"signature.asc\"\n\nx\n--b--\n");
        assert_eq!(has(&signed("Content-Type: text/plain\n\nHalo")), (false, false));
        assert!(has(&signed("Content-Type: multipart/mixed; boundary=c\n\n--c\nContent-Type: text/plain\n\nHalo\n--c\nContent-Type: application/pdf; name=a.pdf\nContent-Disposition: attachment; filename=a.pdf\n\nx\n--c--")).0);
        assert_eq!(has("Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=b\n\n--b\nContent-Type: application/pgp-encrypted\n\nVersion: 1\n--b\nContent-Type: application/octet-stream; name=encrypted.asc\n\nx\n--b--\n"), (false, false));
        assert_eq!(has("Content-Type: application/pkcs7-mime; smime-type=enveloped-data; name=smime.p7m\nContent-Disposition: attachment; filename=smime.p7m\n\nx"), (false, false));
    }

    #[test]
    fn isi_teks_biasa_aman_dan_lampiran_bisa_diambil_lagi() {
        let b = body_from(RAW, "imap:x:").unwrap();
        assert!(b.html.contains("Halo"));
        assert!(!b.html.contains("<script"));
        assert_eq!(b.attachments.len(), 1);
        assert_eq!(b.attachments[0].name, "a.pdf");
        assert_eq!(b.attachments[0].mime, "application/pdf");
        assert_eq!(b.attachments[0].blob_id, "imap:x:0");
        assert!(b.receipt_requested);
        assert_eq!(b.message_id, "m2@contoh.test");
        assert_eq!(b.unsubscribe.unwrap().url, "https://contoh.test/u");
        let (name, mime, data) = attachment(RAW, 0).unwrap();
        assert_eq!((name.as_str(), mime.as_str(), data.as_slice()), ("a.pdf", "application/pdf", b"Hai".as_slice()));
    }

    fn mail(body: &str) -> Vec<u8> {
        format!("From: a@contoh.test\r\nMIME-Version: 1.0\r\n{}", body.replace('\n', "\r\n")).into_bytes()
    }

    #[test]
    fn semua_potongan_isi_tampil_sekali() {
        let raw = mail("Content-Type: multipart/mixed; boundary=b\n\n--b\nContent-Type: multipart/alternative; boundary=c\n\n--c\nContent-Type: text/plain\n\nPembuka\n--c\nContent-Type: text/html\n\n<p>Pembuka</p>\n--c--\n--b\nContent-Type: application/pdf; name=a.pdf\nContent-Disposition: attachment; filename=a.pdf\n\nx\n--b\nContent-Type: text/plain\n\nPenutup <kaki>\n--b\nContent-Type: text/plain; name=log.txt\nContent-Disposition: attachment; filename=log.txt\n\nisi log\n--b--\n");
        let b = body_from(&raw, "x:").unwrap();
        for part in [&b.text, &b.html] {
            assert_eq!((part.matches("Pembuka").count(), part.matches("Penutup").count(), part.matches("isi log").count()), (1, 1, 0), "{part}");
        }
        assert!(b.html.contains("<p>Pembuka</p>") && b.html.contains("Penutup &lt;kaki&gt;"));
        assert_eq!(b.attachments.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["a.pdf", "log.txt"]);
    }

    #[test]
    fn tanda_tangan_tidak_ikut_jadi_isi() {
        let b = body_from(&mail("Content-Type: multipart/signed; protocol=\"application/pgp-signature\"; boundary=b\n\n--b\nContent-Type: text/plain\n\nHalo\n--b\nContent-Type: application/pgp-signature; name=signature.asc\n\nSANDI\n--b--\n"), "x:").unwrap();
        assert_eq!(b.text.trim(), "Halo");
        assert!(!b.html.contains("SANDI"));
    }

    #[test]
    fn lampiran_teks_dan_email_disimpan_persis() {
        let one = |head: &str, data: &[u8]| {
            let mut raw = mail(&format!("Content-Type: multipart/mixed; boundary=b\n\n--b\nContent-Type: text/plain\n\nHalo\n--b\n{head}\n\n"));
            raw.extend_from_slice(data);
            raw.extend_from_slice(b"\r\n--b--\r\n");
            let size = body_from(&raw, "x:").unwrap().attachments[0].size;
            let data = attachment(&raw, 0).unwrap().2;
            assert_eq!(size, data.len() as u64);
            data
        };
        let csv = "Content-Type: text/csv; name=a.csv\nContent-Disposition: attachment; filename=a.csv";
        assert_eq!(one(csv, b"caf\xe9;1\r\nb;2"), b"caf\xe9;1\r\nb;2");
        assert_eq!(one(&format!("{csv}\nContent-Transfer-Encoding: base64"), b"Y2Fm\r\n6Q=="), b"caf\xe9");
        assert_eq!(one(&format!("{csv}\nContent-Transfer-Encoding: quoted-printable"), b"caf=E9=\r\n;1"), b"caf\xe9;1");
        let latin = "Content-Type: text/plain; charset=iso-8859-1; name=a.txt\nContent-Disposition: attachment\nContent-Transfer-Encoding: 8bit";
        assert_eq!(one(latin, b"caf\xe9"), b"caf\xe9");
        assert_eq!(one("Content-Type: message/rfc822\nContent-Disposition: attachment", b"Subject: Dalam\r\n\r\nisi dalam"), b"Subject: Dalam\r\n\r\nisi dalam");
        assert_eq!((readable(b"caf\xe9"), readable(b"\xff\xfeh\0i\0"), readable("é".as_bytes())), ("café".into(), "hi".into(), "é".into()));
    }

    #[test]
    fn nama_dengan_titik_koma_tidak_memecah_daftar_alamat() {
        let m = email_from(b"From: a@contoh.test\r\nTo: \"Budi; Sari\" <budi@contoh.test>\r\n\r\nx", "x", "INBOX", "", 0, vec![]);
        assert_eq!(m.to, "Budi  Sari <budi@contoh.test>");
    }

    #[test]
    fn hanya_header_tetap_terbaca() {
        let head = b"From: a@b.test\r\nSubject: Hai\r\nContent-Type: multipart/mixed; boundary=x\r\n\r\n";
        let m = email_from(head, "id", "INBOX", "2026-12-01T00:00:00Z", 10, vec!["$seen".into()]);
        assert_eq!(m.subject, "Hai");
        assert!(!m.unread && m.has_attachment);
        assert_eq!(m.thread_id, "t:id");
    }
}
