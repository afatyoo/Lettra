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

/// Tipe MIME gambar yang aman dipakai di data URL. Nilainya berasal dari pengirim email,
/// jadi hanya karakter token yang diizinkan (tanpa tanda kutip, spasi, titik koma, atau kurung sudut).
pub fn image_mime_ok(mime: &str) -> bool {
    let Some(sub) = mime.to_ascii_lowercase().strip_prefix("image/").map(str::to_string) else { return false };
    !sub.is_empty() && sub.len() <= 64 && sub.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'))
}

/// Memeriksa bentuk `data:image/<tipe>;base64,<isi>` sebelum dipasang ke atribut `src`.
/// Cache lama mungkin sudah berisi nilai yang dibuat sebelum tipe divalidasi.
pub fn safe_image_data_url(data: &str) -> bool {
    let Some(rest) = data.strip_prefix("data:") else { return false };
    let Some((mime, payload)) = rest.split_once(";base64,") else { return false };
    image_mime_ok(mime) && payload.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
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
            Some(data) if safe_image_data_url(data) => out.push_str(&format!("src=\"{data}\"")),
            _ => {
                out.push_str(&rest[pos..pos + NEEDLE.len()]);
                out.push_str(raw);
            }
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// Lampiran ber-Content-ID yang tidak benar-benar tampil sebagai gambar di isi email ditampilkan sebagai lampiran biasa.
/// Gmail dan Outlook memberi Content-ID juga pada PDF. Dipanggil saat email dibuka, jadi berlaku untuk isi yang sudah tersimpan.
pub fn reveal_attachments(body: &mut crate::store::Body) {
    if body.attachments.iter().all(|a| a.cid.is_none()) {
        return;
    }
    let html = clean(&body.html, false);
    let used: std::collections::HashSet<String> = html.split("src=\"cid:").skip(1).filter_map(|p| p.split('"').next()).map(cid_key).collect();
    let inline = &body.inline;
    for a in &mut body.attachments {
        let shown = a.cid.as_ref().is_some_and(|c| image_mime_ok(&a.mime) && used.contains(c) && inline.get(c).is_some_and(|d| safe_image_data_url(d)));
        if !shown {
            a.cid = None;
        }
    }
}

/// Alamat tautan di HTML yang sudah disanitasi, supaya bisa ditampilkan apa adanya.
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
pub struct LinkPair {
    pub text: String,
    pub href: String,
}

fn decode_entities(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn strip_tags(value: &str) -> String {
    let mut out = String::new();
    let mut dalam = false;
    for c in value.chars() {
        match c {
            '<' => dalam = true,
            '>' => dalam = false,
            _ if !dalam => out.push(c),
            _ => {}
        }
    }
    out
}

/// Pasangan teks dan alamat tautan, untuk menilai tautan mencurigakan.
pub fn link_pairs(clean_html: &str) -> Vec<LinkPair> {
    let mut out: Vec<LinkPair> = Vec::new();
    for tag in clean_html.split("<a ").skip(1) {
        let attrs = tag.split('>').next().unwrap_or("");
        let Some(rest) = attrs.split("href=\"").nth(1) else { continue };
        let href = decode_entities(rest.split('"').next().unwrap_or(""));
        if href.is_empty() {
            continue;
        }
        let body = tag.split_once('>').map(|(_, b)| b).unwrap_or("");
        let text: String = decode_entities(&strip_tags(body.split("</a>").next().unwrap_or("")))
            .trim()
            .chars()
            .take(200)
            .collect();
        if !out.iter().any(|p| p.text == text && p.href == href) {
            out.push(LinkPair { text, href });
        }
    }
    out.truncate(30);
    out
}

/// Jenis gambar yang boleh dipratinjau langsung (daftar tertutup, tanpa SVG).
pub fn previewable_image_mime(mime: &str) -> bool {
    matches!(mime.to_ascii_lowercase().as_str(), "image/png" | "image/jpeg" | "image/gif" | "image/webp")
}

#[cfg(test)]
mod tests {
    use super::{cid_key, clean, image_mime_ok, link_pairs, resolve_cid, safe_image_data_url};

    #[test]
    fn mengambil_alamat_tautan_unik() {
        let out = clean(r#"<a href="https://a.test/?x=1&y=2">satu</a><a href="https://a.test/?x=1&y=2">satu</a><a>kosong</a>"#, false);
        assert_eq!(link_pairs(&out).iter().map(|p| p.href.as_str()).collect::<Vec<_>>(), ["https://a.test/?x=1&y=2"]);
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
    fn lampiran_ber_content_id_terlihat_kecuali_gambar_yang_tampil() {
        let file = |name: &str, mime: &str, cid: Option<&str>| crate::store::Attachment { blob_id: name.into(), name: name.into(), mime: mime.into(), size: 1, cid: cid.map(str::to_string) };
        let mut b = crate::store::Body {
            html: r#"<p>hai</p><img src="cid:logo@x"><img src="cid:besar@x">"#.into(),
            attachments: vec![file("logo.png", "image/png", Some("logo@x")), file("a.pdf", "application/pdf", Some("f_abc")), file("besar.png", "image/png", Some("besar@x")), file("foto.png", "image/png", Some("foto@x")), file("b.txt", "text/plain", None)],
            inline: ["logo@x", "foto@x"].into_iter().map(|c| (c.to_string(), "data:image/png;base64,AA==".to_string())).collect(),
            ..Default::default()
        };
        super::reveal_attachments(&mut b);
        assert_eq!(b.attachments.iter().filter(|a| a.cid.is_some()).map(|a| a.name.as_str()).collect::<Vec<_>>(), ["logo.png"]);
        assert_eq!(b.attachments.len(), 5);
    }

    #[test]
    fn tanpa_peta_tidak_mengubah_apa_pun() {
        let html = r#"<img src="cid:a@x">"#.to_string();
        assert_eq!(resolve_cid(&html, &std::collections::BTreeMap::new()), html);
    }

    #[test]
    fn tipe_gambar_hanya_image_biasa() {
        for ok in ["image/png", "image/jpeg", "image/svg+xml", "IMAGE/GIF", "image/x-icon"] {
            assert!(image_mime_ok(ok), "{ok}");
        }
        for bad in ["image/png\"onerror=\"x", "image/png;base64,AAAA", "text/html", "image/", "image/p ng", "image/p'ng", "image/<b>", ""] {
            assert!(!image_mime_ok(bad), "{bad}");
        }
    }

    #[test]
    fn data_url_gambar_yang_aneh_tidak_dipasang_ke_atribut() {
        assert!(safe_image_data_url("data:image/png;base64,AAAA"));
        assert!(!safe_image_data_url("data:image/png\"onerror=\"x;base64,AAAA"));
        assert!(!safe_image_data_url("data:image/png;base64,AA\"AA"));
        assert!(!safe_image_data_url("data:text/html;base64,AAAA"));
    }

    #[test]
    fn mime_jahat_tidak_bisa_menyelipkan_atribut() {
        let mut inline = std::collections::BTreeMap::new();
        inline.insert("a@x".to_string(), "data:image/png\" onerror=\"alert(1);base64,AAAA".to_string());
        let out = resolve_cid(&clean(r#"<img src="cid:a@x">"#, false), &inline);
        assert!(!out.contains("onerror"), "{out}");
    }

    #[test]
    fn pasangan_tautan_membersihkan_tag_dan_entitas() {
        let html = clean(r#"<a href="https://a.test/?x=1&amp;y=2"><b>Hal</b> aman &amp; nyaman</a>"#, false);
        let pairs = super::link_pairs(&html);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].text, "Hal aman & nyaman");
        assert_eq!(pairs[0].href, "https://a.test/?x=1&y=2");
    }

    #[test]
    fn pasangan_tautan_unik_dan_maksimal_tiga_puluh() {
        let html = clean(r#"<a href="https://a.test">satu</a><a href="https://a.test">satu</a>"#, false);
        assert_eq!(super::link_pairs(&html).len(), 1);
        let banyak: String = (0..40).map(|i| format!(r#"<a href="https://a.test/{i}">tautan</a>"#)).collect();
        assert_eq!(super::link_pairs(&clean(&banyak, false)).len(), 30);
    }

    #[test]
    fn pasangan_tautan_teks_kosong_tetap_dicatat() {
        let html = clean(r#"<a href="https://a.test"></a>"#, false);
        let pairs = super::link_pairs(&html);
        assert_eq!(pairs[0].text, "");
    }

    #[test]
    fn jenis_gambar_yang_diizinkan() {
        assert!(super::previewable_image_mime("image/png"));
        assert!(super::previewable_image_mime("IMAGE/JPEG"));
        assert!(!super::previewable_image_mime("image/svg+xml"));
        assert!(!super::previewable_image_mime("text/html"));
    }
}
