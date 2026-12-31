//! Ubah isi RTF dari Outlook (PR_RTF_COMPRESSED) jadi HTML atau teks biasa.
//! RTF hasil "encapsulation" HTML (\fromhtml1) dikembalikan ke HTML aslinya; RTF lain
//! dijadikan teks. Cukup untuk membaca isi email, bukan konverter RTF lengkap.

/// Hasil konversi: HTML (dari \fromhtml1) atau teks.
#[derive(Debug, PartialEq)]
pub enum Body {
    Html(String),
    Text(String),
}

/// Grup yang isinya tidak ditampilkan.
const SKIP: [&str; 9] = ["fonttbl", "colortbl", "stylesheet", "info", "pict", "object", "header", "footer", "listtable"];

fn cp1252(b: u8) -> char {
    const HIGH: [u16; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x8D, 0x017D, 0x8F,
        0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
    ];
    if (0x80..0xA0).contains(&b) { char::from_u32(HIGH[(b - 0x80) as usize] as u32).unwrap_or('?') } else { b as char }
}

pub fn decompress(data: &[u8]) -> Option<String> {
    if data.len() < 16 {
        return None;
    }
    compressed_rtf::decompress_rtf(data).ok()
}

pub fn convert(rtf: &str) -> Body {
    let html_mode = rtf.contains("\\fromhtml");
    let b = rtf.as_bytes();
    let mut out = String::new();
    // Per grup: (lewati isi, di dalam \htmltag, \htmlrtf aktif, sisa karakter yang dilewati setelah \u)
    let mut stack: Vec<(bool, bool, bool, i32)> = vec![(false, false, false, 1)];
    let mut skip_chars = 0;
    // Paruh pertama emoji: RTF menulisnya sebagai dua \u (pasangan surrogate UTF-16).
    let mut high: Option<u32> = None;
    let mut i = 0;
    while i < b.len() {
        let (skip, in_tag, htmlrtf, uc) = *stack.last().unwrap_or(&(false, false, false, 1));
        // Teks hasil HTML: ambil isi \htmltag dan teks di luar \htmlrtf. Teks biasa: semua yang tidak dilewati.
        let visible = !skip && if html_mode { in_tag || !htmlrtf } else { true };
        match b[i] {
            b'{' => {
                stack.push((skip, in_tag, htmlrtf, uc));
                // {\* ...} adalah tujuan opsional: lewati kecuali \htmltag.
                if b.get(i + 1) == Some(&b'\\') && b.get(i + 2) == Some(&b'*') {
                    let rest = &rtf[i + 3..];
                    let tag = rest.trim_start().starts_with("\\htmltag");
                    if let Some(top) = stack.last_mut() {
                        if tag { top.1 = true } else { top.0 = true }
                    }
                    i += 3;
                    continue;
                }
                i += 1;
            }
            b'}' => {
                stack.pop();
                if stack.is_empty() {
                    break;
                }
                i += 1;
            }
            b'\\' => {
                i += 1;
                let Some(&c) = b.get(i) else { break };
                if !c.is_ascii_alphabetic() {
                    i += 1;
                    match c {
                        b'\'' => {
                            if let Some(h) = rtf.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                                if skip_chars > 0 { skip_chars -= 1 } else if visible { out.push(cp1252(h)) }
                            }
                            i += 2;
                        }
                        b'\\' | b'{' | b'}' => if visible { out.push(c as char) },
                        b'~' => if visible { out.push('\u{a0}') },
                        b'\n' | b'\r' => if visible && !html_mode { out.push('\n') },
                        _ => {}
                    }
                    continue;
                }
                let start = i;
                while i < b.len() && b[i].is_ascii_alphabetic() { i += 1 }
                let word = &rtf[start..i];
                let nstart = i;
                if i < b.len() && (b[i] == b'-' || b[i].is_ascii_digit()) {
                    i += 1;
                    while i < b.len() && b[i].is_ascii_digit() { i += 1 }
                }
                let num: Option<i32> = rtf[nstart..i].parse().ok();
                if i < b.len() && b[i] == b' ' { i += 1 }
                let top = stack.last_mut();
                match word {
                    w if SKIP.contains(&w) => if let Some(t) = top { t.0 = true },
                    "htmlrtf" => if let Some(t) = top { t.2 = num != Some(0) },
                    "htmltag" => if let Some(t) = top { t.1 = true },
                    "uc" => if let Some(t) = top { t.3 = num.unwrap_or(1) },
                    "u" => {
                        if let Some(n) = num {
                            let n = if n < 0 { n + 65536 } else { n } as u32;
                            let code = match high.take() {
                                Some(h) if (0xDC00..0xE000).contains(&n) => 0x10000 + ((h - 0xD800) << 10) + (n - 0xDC00),
                                _ => n,
                            };
                            high = (0xD800..0xDC00).contains(&n).then_some(n);
                            if let (true, Some(ch)) = (visible, char::from_u32(code)) { out.push(ch) }
                            skip_chars = uc.max(0);
                        }
                    }
                    "par" | "line" => if visible { out.push_str(if html_mode { "\r\n" } else { "\n" }) },
                    "tab" => if visible { out.push('\t') },
                    _ => {}
                }
            }
            b'\r' | b'\n' => i += 1,
            _ => {
                // Ambil karakter UTF-8 utuh.
                let ch = rtf[i..].chars().next().unwrap_or(' ');
                if skip_chars > 0 { skip_chars -= 1 } else if visible { out.push(ch) }
                i += ch.len_utf8();
            }
        }
    }
    if html_mode { Body::Html(out) } else { Body::Text(out.trim().to_string()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_rtf_to_text() {
        let r = r"{\rtf1\ansi\deff0{\fonttbl{\f0 Calibri;}}{\colortbl;\red0\green0\blue0;}\f0 Halo\par Caf\'e9 \u8364?5\par}";
        assert_eq!(convert(r), Body::Text("Halo\nCafé €5".into()));
    }

    #[test]
    fn emoji_surrogate_pair_is_one_character() {
        assert_eq!(convert(r"{\rtf1 a \u-10179?\u-8704? b\u-10179?c}"), Body::Text("a \u{1F600} bc".into()));
    }

    #[test]
    fn encapsulated_html_is_restored() {
        let r = r"{\rtf1\ansi\fromhtml1 {\*\htmltag19 <html>}{\*\htmltag50 <body>}\htmlrtf {\htmlrtf0 Halo {\*\htmltag84 <b>}tebal{\*\htmltag92 </b>}}{\*\htmltag58 </body>}}";
        match convert(r) {
            Body::Html(h) => {
                assert!(h.contains("<html>"));
                assert!(h.contains("Halo <b>tebal</b>"), "{h}");
            }
            other => panic!("{other:?}"),
        }
    }
}
