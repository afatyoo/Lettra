use ammonia::{Builder, UrlRelative};
use std::borrow::Cow;

/// Membersihkan HTML email. Gambar dari luar hanya lolos kalau `allow_remote`.
pub fn clean(html: &str, allow_remote: bool) -> String {
    Builder::default()
        .add_generic_attributes(["style"])
        .add_url_schemes(["data", "cid"])
        .url_relative(UrlRelative::Deny)
        .attribute_filter(move |element, attribute, value| {
            let lower = value.trim().to_ascii_lowercase();
            let keep = match (element, attribute) {
                ("img", "src") => {
                    lower.starts_with("data:image/")
                        || lower.starts_with("cid:")
                        || (allow_remote && lower.starts_with("https://"))
                }
                (_, "href") | (_, "cite") => {
                    !lower.starts_with("data:") && !lower.starts_with("cid:")
                }
                _ => true,
            };
            keep.then(|| Cow::Owned(value.to_string()))
        })
        .clean(html)
        .to_string()
}

/// Kunci CID tanpa awalan `cid:` dan tanpa kurung sudut.
pub fn cid_key(raw: &str) -> String {
    raw.trim().trim_start_matches("cid:").trim_matches(|c| c == '<' || c == '>').trim().to_string()
}

/// Ganti `src="cid:…"` dengan data URL hasil unduhan gambar tertanam.
/// CID yang tidak ada di peta dibiarkan apa adanya.
pub fn resolve_cid(html: &str, inline: &std::collections::BTreeMap<String, String>) -> String {
    const NEEDLE: &str = "src=\"cid:";
    if inline.is_empty() || !html.contains(NEEDLE) {
        return html.to_string();
    }
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find(NEEDLE) {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + NEEDLE.len()..];
        let end = after.find('"').unwrap_or(after.len());
        let raw = &after[..end];
        match inline.get(&cid_key(raw)) {
            Some(data) => out.push_str(&format!("src=\"{data}\"")),
            None => {
                out.push_str(&rest[pos..pos + NEEDLE.len()]);
                out.push_str(raw);
            }
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// Alamat tautan di HTML yang sudah disanitasi, supaya bisa ditampilkan apa adanya.
pub fn links(clean_html: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in clean_html.split("<a ").skip(1) {
        let attrs = tag.split('>').next().unwrap_or("");
        let Some(rest) = attrs.split("href=\"").nth(1) else { continue };
        let url = rest.split('"').next().unwrap_or("").replace("&quot;", "\"").replace("&amp;", "&");
        if !url.is_empty() && !out.contains(&url) {
            out.push(url);
        }
    }
    out.truncate(30);
    out
}

#[cfg(test)]
mod tests {
    use super::{cid_key, clean, links, resolve_cid};

    #[test]
    fn mengambil_alamat_tautan_unik() {
        let out = clean(r#"<a href="https://a.test/?x=1&y=2">satu</a><a href="https://a.test/?x=1&y=2">dua</a><a>kosong</a>"#, false);
        assert_eq!(links(&out), ["https://a.test/?x=1&y=2"]);
    }

    #[test]
    fn membuang_script_dan_event_handler() {
        let out = clean(r#"<p onclick="x()">hai</p><script>alert(1)</script><iframe src="https://a.test"></iframe>"#, false);
        assert!(out.contains("hai"));
        for bad in ["script", "onclick", "iframe", "alert"] {
            assert!(!out.contains(bad), "{bad} masih ada: {out}");
        }
    }

    #[test]
    fn memblokir_gambar_luar_secara_bawaan() {
        let html = r#"<img src="https://pelacak.test/p.gif"><img src="//pelacak.test/q.gif">"#;
        assert!(!clean(html, false).contains("pelacak.test"));
        assert!(clean(html, true).contains("https://pelacak.test/p.gif"));
    }

    #[test]
    fn membuang_url_javascript_dan_tautan_data() {
        let out = clean(r#"<a href="javascript:alert(1)">a</a><a href="data:text/html,x">b</a>"#, true);
        assert!(!out.contains("javascript:"));
        assert!(!out.contains("data:"));
    }

    #[test]
    fn mempertahankan_gaya_dan_gambar_tertanam() {
        let out = clean(r#"<p style="color:red">x</p><img src="data:image/png;base64,AAAA">"#, false);
        assert!(out.contains("color:red"));
        assert!(out.contains("data:image/png"));
    }

    #[test]
    fn membuang_awalan_cid() {
        assert_eq!(cid_key("cid:abc@x"), "abc@x");
        assert_eq!(cid_key(" <abc@x> "), "abc@x");
        assert_eq!(cid_key("abc@x"), "abc@x");
    }

    #[test]
    fn mengganti_gambar_tertanam() {
        let mut inline = std::collections::BTreeMap::new();
        inline.insert("logo@x".to_string(), "data:image/png;base64,AAAA".to_string());
        let html = clean(r#"<p>hai</p><img src="cid:logo@x"><img src="cid:hilang@x">"#, false);
        let out = resolve_cid(&html, &inline);
        assert!(out.contains(r#"src="data:image/png;base64,AAAA""#), "{out}");
        assert!(out.contains("cid:hilang@x"), "{out}");
        assert!(out.contains("<p>hai</p>"), "{out}");
    }

    #[test]
    fn tanpa_peta_tidak_mengubah_apa_pun() {
        let html = r#"<img src="cid:a@x">"#.to_string();
        assert_eq!(resolve_cid(&html, &std::collections::BTreeMap::new()), html);
    }
}
