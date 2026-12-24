//! Memotong email mentah tanpa mengubah satu byte pun: tanda tangan dihitung dari byte aslinya.
use mail_parser::{MessageParser, MimeHeaders};

/// Samakan akhir baris menjadi CRLF. Tanda tangan email selalu dihitung dari bentuk ini.
pub fn crlf(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() + raw.len() / 40);
    let mut last = 0u8;
    for &b in raw {
        if b == b'\n' && last != b'\r' {
            out.push(b'\r');
        }
        out.push(b);
        last = b;
    }
    out
}

/// Pisahkan header (tanpa baris kosong) dan isi. Masukan harus sudah CRLF.
pub fn split(raw: &[u8]) -> (&[u8], &[u8]) {
    if raw.starts_with(b"\r\n") {
        return (&raw[..0], &raw[2..]);
    }
    match raw.windows(4).position(|w| w == b"\r\n\r\n") {
        Some(i) => (&raw[..i + 2], &raw[i + 4..]),
        None => (raw, &[]),
    }
}

/// Baris header utuh (termasuk lipatannya), masing-masing diakhiri CRLF.
pub fn header_lines(headers: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < headers.len() {
        if headers[i] == b'\n' {
            let next = headers.get(i + 1);
            if !matches!(next, Some(b' ' | b'\t')) {
                out.push(&headers[start..=i]);
                start = i + 1;
            }
        }
        i += 1;
    }
    if start < headers.len() {
        out.push(&headers[start..]);
    }
    out
}

pub fn header_name(line: &[u8]) -> String {
    String::from_utf8_lossy(line.split(|b| *b == b':').next().unwrap_or_default()).trim().to_ascii_lowercase()
}

/// Jenis isi dari header satu bagian.
#[derive(Debug, Default, Clone)]
pub struct Kind {
    /// Huruf kecil, mis. `multipart/signed`.
    pub mime: String,
    pub boundary: String,
    pub protocol: String,
    pub smime_type: String,
}

pub fn kind(part: &[u8]) -> Kind {
    let (head, _) = split(part);
    let mut buf = head.to_vec();
    buf.extend_from_slice(b"\r\n");
    let Some(m) = MessageParser::default().parse_headers(&buf[..]) else { return Kind::default() };
    let Some(c) = m.content_type() else { return Kind { mime: "text/plain".into(), ..Default::default() } };
    let attr = |n: &str| c.attribute(n).unwrap_or_default().to_string();
    Kind {
        mime: format!("{}/{}", c.ctype(), c.subtype().unwrap_or_default()).to_ascii_lowercase(),
        boundary: attr("boundary"),
        protocol: attr("protocol").to_ascii_lowercase(),
        smime_type: attr("smime-type").to_ascii_lowercase(),
    }
}

/// Bagian-bagian multipart, byte aslinya. CRLF sebelum pembatas milik pembatas, bukan milik bagian.
pub fn children<'a>(body: &'a [u8], boundary: &str) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    if boundary.is_empty() {
        return out;
    }
    let mark = format!("--{boundary}").into_bytes();
    let mut open: Option<usize> = None;
    let mut at = 0;
    while at < body.len() {
        let end = body[at..].iter().position(|b| *b == b'\n').map(|i| at + i + 1).unwrap_or(body.len());
        let line = &body[at..end];
        if let Some(rest) = line.strip_prefix(&mark[..]) {
            let tail: &[u8] = rest.trim_ascii_end();
            if tail.is_empty() || tail == b"--" {
                if let Some(s) = open {
                    out.push(&body[s..at.saturating_sub(2).max(s)]);
                }
                if tail == b"--" {
                    return out;
                }
                open = Some(end);
            }
        }
        at = end;
    }
    out
}

/// Isi satu bagian setelah base64 atau quoted-printable dibuka.
pub fn decoded(part: &[u8]) -> Vec<u8> {
    MessageParser::default().parse(part).and_then(|m| m.parts.first().map(|p| p.contents().to_vec())).unwrap_or_default()
}

/// Pembatas acak yang tidak mungkin muncul di isi.
pub fn boundary() -> String {
    format!("lettra-{}", crate::auth::pkce::random_token().chars().filter(char::is_ascii_alphanumeric).take(32).collect::<String>())
}

/// Base64 dalam baris 76 huruf.
pub fn base64_lines(data: &[u8]) -> String {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let text = STANDARD.encode(data);
    let mut out = String::with_capacity(text.len() + text.len() / 38 + 2);
    for chunk in text.as_bytes().chunks(76) {
        out.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        out.push_str("\r\n");
    }
    out
}

/// Pisahkan email jadi header luar (Dari, Kepada, Subjek) dan isi MIME yang akan dilindungi.
pub fn detach(raw: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let raw = crlf(raw);
    let (head, body) = split(&raw);
    let (mut outer, mut inner) = (Vec::new(), Vec::new());
    for line in header_lines(head) {
        let name = header_name(line);
        if name.starts_with("content-") {
            inner.extend_from_slice(line);
        } else if name != "mime-version" {
            outer.extend_from_slice(line);
        }
    }
    if inner.is_empty() {
        inner.extend_from_slice(b"Content-Type: text/plain; charset=utf-8\r\n");
    }
    inner.extend_from_slice(b"\r\n");
    inner.extend_from_slice(body);
    outer.extend_from_slice(b"MIME-Version: 1.0\r\n");
    (outer, inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bagian_dipotong_persis() {
        let raw = b"From: a@x.test\nContent-Type: multipart/signed; protocol=\"application/pgp-signature\";\n boundary=\"b\"\n\npembuka\n--b\nContent-Type: text/plain\n\nhalo \n\n--b\nContent-Type: application/pgp-signature\n\nsig\n--b--\nekor";
        let raw = crlf(raw);
        let k = kind(&raw);
        assert_eq!((k.mime.as_str(), k.boundary.as_str(), k.protocol.as_str()), ("multipart/signed", "b", "application/pgp-signature"));
        let list = children(split(&raw).1, "b");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0], b"Content-Type: text/plain\r\n\r\nhalo \r\n");
        assert_eq!(list[1], b"Content-Type: application/pgp-signature\r\n\r\nsig");
        assert_eq!(crlf(&raw), raw);
    }

    #[test]
    fn header_isi_dipindah_ke_dalam() {
        let (outer, inner) = detach(b"From: a@x.test\r\nSubject: Hai\r\n lanjut\r\nMIME-Version: 1.0\r\nContent-Type: text/plain;\r\n charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\nSGFp\r\n");
        assert_eq!(outer, b"From: a@x.test\r\nSubject: Hai\r\n lanjut\r\nMIME-Version: 1.0\r\n");
        assert_eq!(inner, b"Content-Type: text/plain;\r\n charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\nSGFp\r\n");
        assert_eq!(decoded(&inner), b"Hai");
    }

    #[test]
    fn masukan_rusak_tidak_membuat_panik() {
        for raw in [&b""[..], b"\r\n", b"--b", b"Content-Type: multipart/signed; boundary=b\r\n\r\n--b\r\n--b\r\n--b--", b"\n\n\n"] {
            let raw = crlf(raw);
            let k = kind(&raw);
            for c in children(split(&raw).1, &k.boundary) {
                let _ = decoded(c);
            }
        }
    }
}
