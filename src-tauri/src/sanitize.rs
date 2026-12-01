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
    use super::{clean, links};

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
}
