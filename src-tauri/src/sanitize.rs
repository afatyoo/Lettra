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

#[cfg(test)]
mod tests {
    use super::clean;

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
