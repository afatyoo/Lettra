//! vCard 3.0 dan 4.0 dari CardDAV: dibaca menjadi `Contact`, dan diubah tanpa menyentuh baris yang tidak dikenal.
use crate::contact_tools::{contact_to_vcard, escape, fold};
use crate::contacts::{Contact, ContactInput, Labeled};
use crate::tasks::{split_prop, unescape, unfold};

/// "item1.EMAIL" (Apple) menjadi "EMAIL".
fn ungrouped(line: &str) -> &str {
    let head = line.find([':', ';']).unwrap_or(line.len());
    line[..head].find('.').map_or(line, |i| &line[i + 1..])
}

/// Pisah nilai terstruktur pada titik koma yang tidak di-escape.
fn fields(value: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut escaped = false;
    for c in value.chars() {
        if c == ';' && !escaped {
            out.push(String::new());
        } else if let Some(last) = out.last_mut() {
            last.push(c);
        }
        escaped = c == '\\' && !escaped;
    }
    out.iter().map(|f| unescape(f).trim().to_string()).collect()
}

fn bare_uid(v: &str) -> String {
    let v = v.trim();
    v.get(..9).filter(|p| p.eq_ignore_ascii_case("urn:uuid:")).map_or(v, |_| &v[9..]).to_string()
}

pub fn parse(text: &str, href: &str, book: &str) -> Option<Contact> {
    let mut c = Contact { id: href.into(), address_book_id: book.into(), kind: "individual".into(), ..Default::default() };
    let (mut parts, mut open) = (String::new(), false);
    for line in unfold(text) {
        let Some(p) = split_prop(ungrouped(&line)) else { continue };
        let types: Vec<String> = p.params.iter().filter(|(n, _)| n == "TYPE").flat_map(|(_, v)| v.split(',')).map(|t| t.trim().to_ascii_lowercase()).collect();
        let labeled = |value: String| {
            let label = types.iter().find_map(|t| match t.as_str() {
                "work" => Some("work"),
                "home" => Some("private"),
                _ => None,
            });
            Labeled { value, label: label.map(str::to_string) }
        };
        let value = unescape(p.value).trim().to_string();
        match p.name.as_str() {
            "BEGIN" => open = true,
            "END" => break,
            _ if !open || value.is_empty() => {}
            "FN" if c.name.is_empty() => c.name = value,
            "N" => {
                let f = fields(p.value);
                let part = |i: usize| f.get(i).cloned().unwrap_or_default();
                parts = [part(3), part(1), part(2), part(0), part(4)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
            }
            "EMAIL" => c.emails.push(labeled(value)),
            "TEL" => c.phones.push(labeled(value.strip_prefix("tel:").map(str::to_string).unwrap_or(value))),
            "ORG" => c.organization = fields(p.value).into_iter().find(|s| !s.is_empty()).unwrap_or_default(),
            "UID" => c.uid = bare_uid(&value),
            "KIND" | "X-ADDRESSBOOKSERVER-KIND" if value.eq_ignore_ascii_case("group") => c.kind = "group".into(),
            // Carbonio menulis anggota yang sama berulang kali.
            "MEMBER" | "X-ADDRESSBOOKSERVER-MEMBER" => {
                let uid = bare_uid(&value);
                if !c.members.contains(&uid) {
                    c.members.push(uid);
                }
            }
            _ => {}
        }
    }
    if c.name.is_empty() {
        c.name = [parts, c.organization.clone(), c.emails.first().map(|e| e.value.clone()).unwrap_or_default(), c.phones.first().map(|e| e.value.clone()).unwrap_or_default()].into_iter().find(|s| !s.is_empty())?;
    }
    Some(c)
}

/// Satu baris logis beserta tulisan aslinya, supaya yang tidak diubah kembali persis sama.
pub(crate) struct Line {
    pub text: String,
    pub raw: String,
}

impl Line {
    pub fn new(text: String) -> Self {
        Line { raw: fold(&text), text }
    }

    pub fn name(&self) -> String {
        split_prop(ungrouped(&self.text)).map(|p| p.name).unwrap_or_default()
    }

    /// "item1." untuk baris yang berkelompok.
    fn group(&self) -> &str {
        &self.text[..self.text.len() - ungrouped(&self.text).len()]
    }

    fn value(&self) -> &str {
        split_prop(ungrouped(&self.text)).map(|p| p.value).unwrap_or_default()
    }

    fn set_value(&mut self, value: &str) {
        let head = self.text.len() - self.value().len();
        *self = Line::new(format!("{}{value}", &self.text[..head]));
    }

    /// Nilai seperti yang ditampilkan aplikasi.
    fn shown(&self) -> String {
        let v = unescape(self.value()).trim().to_string();
        match self.name().as_str() {
            "TEL" => v.strip_prefix("tel:").map(str::to_string).unwrap_or(v),
            "MEMBER" | "X-ADDRESSBOOKSERVER-MEMBER" => bare_uid(&v),
            _ => v,
        }
    }
}

pub(crate) fn lines(text: &str) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for raw in text.split_inclusive('\n') {
        let body = raw.trim_end_matches(['\r', '\n']);
        match (body.strip_prefix([' ', '\t']), out.last_mut()) {
            (Some(rest), Some(last)) => {
                last.text.push_str(rest);
                last.raw.push_str(raw);
            }
            _ if body.trim().is_empty() => {}
            _ => out.push(Line { text: body.to_string(), raw: raw.to_string() }),
        }
    }
    out
}

fn label_type(label: Option<&str>) -> Option<&'static str> {
    match label.map(str::to_ascii_lowercase).as_deref() {
        Some("work") => Some("WORK"),
        Some("private" | "home") => Some("HOME"),
        _ => None,
    }
}

/// Baris email atau telepon dengan nilai dan label baru; parameter lain (misalnya CELL atau PREF) tetap.
fn relabeled(old: &Line, item: &Labeled) -> Line {
    let Some(p) = split_prop(ungrouped(&old.text)) else { return Line::new(old.text.clone()) };
    let same = old.shown() == item.value.trim();
    let mut types: Vec<String> = label_type(item.label.as_deref()).map(str::to_string).into_iter().collect();
    let mut head = format!("{}{}", old.group(), p.name);
    for (n, v) in &p.params {
        if n == "TYPE" {
            types.extend(v.split(',').map(str::trim).filter(|t| !t.is_empty() && !["work", "home", "other"].contains(&t.to_ascii_lowercase().as_str())).map(str::to_string));
        } else if n != "VALUE" || same {
            head.push_str(&if v.contains([',', ':', ';']) { format!(";{n}=\"{v}\"") } else { format!(";{n}={v}") });
        }
    }
    if !types.is_empty() {
        head.push_str(&format!(";TYPE={}", types.join(",")));
    }
    Line::new(format!("{head}:{}", if same { p.value.to_string() } else { escape(item.value.trim()) }))
}

fn end(list: &[Line]) -> usize {
    list.iter().position(|l| l.name() == "END").unwrap_or(list.len())
}

fn remove(list: &mut Vec<Line>, at: usize) {
    let group = list.remove(at).group().to_string();
    // Label Apple (item1.X-ABLabel) tidak berarti lagi tanpa barisnya.
    if !group.is_empty() {
        list.retain(|l| l.group() != group || !l.name().starts_with("X-AB"));
    }
}

/// Terapkan selisih `before` ke `after` saja. Yang ditambah atau dihapus aplikasi lain sementara itu tetap berlaku.
fn merge(list: &mut Vec<Line>, name: &str, before: &[Labeled], after: &[Labeled]) {
    let clean = |l: &[Labeled]| l.iter().filter(|x| !x.value.trim().is_empty()).cloned().collect::<Vec<_>>();
    let (before, after) = (clean(before), clean(after));
    let has = |l: &[Labeled], v: &str| l.iter().any(|x| x.value.trim() == v.trim());
    let find = |list: &[Line], v: &str| list.iter().position(|l| l.name() == name && l.shown() == v.trim());
    let mut replaced = Vec::new();
    for (i, a) in after.iter().enumerate() {
        match before.iter().find(|b| b.value.trim() == a.value.trim()) {
            Some(b) => {
                if label_type(a.label.as_deref()) != label_type(b.label.as_deref()) {
                    if let Some(at) = find(list, &a.value) {
                        list[at] = relabeled(&list[at], a);
                    }
                }
            }
            None if find(list, &a.value).is_some() => {}
            None => {
                // Nilai yang dibetulkan di tempat yang sama mempertahankan urutan dan parameternya.
                let old = before.get(i).filter(|b| !has(&after, &b.value)).and_then(|b| find(list, &b.value).map(|at| (at, b)));
                match old {
                    Some((at, b)) => {
                        list[at] = relabeled(&list[at], a);
                        replaced.push(b.value.trim().to_string());
                    }
                    None => {
                        let kind = label_type(a.label.as_deref()).map(|t| format!(";TYPE={t}")).unwrap_or_default();
                        let at = list.iter().rposition(|l| l.name() == name).map_or_else(|| end(list), |p| p + 1);
                        list.insert(at, Line::new(format!("{name}{kind}:{}", escape(a.value.trim()))));
                    }
                }
            }
        }
    }
    for b in before.iter().filter(|b| !has(&after, &b.value) && !replaced.contains(&b.value.trim().to_string())) {
        while let Some(at) = find(list, &b.value) {
            remove(list, at);
        }
    }
}

fn split_name(name: &str) -> String {
    let (given, family) = name.trim().rsplit_once(' ').unwrap_or((name.trim(), ""));
    format!("{};{};;;", escape(family.trim()), escape(given.trim()))
}

fn set_name(list: &mut Vec<Line>, name: &str) {
    for (prop, value) in [("N", split_name(name)), ("FN", escape(name.trim()))] {
        match list.iter_mut().find(|l| l.name() == prop) {
            Some(l) => l.set_value(&value),
            None => {
                let at = list.iter().position(|l| l.name() == "VERSION").map_or(1, |p| p + 1).min(list.len());
                list.insert(at, Line::new(format!("{prop}:{value}")));
            }
        }
    }
}

/// Nama perusahaan saja yang diganti; bagian di belakangnya (divisi) tetap.
fn set_org(list: &mut Vec<Line>, org: &str) {
    let at = list.iter().position(|l| l.name() == "ORG");
    match (at, org.trim()) {
        (Some(at), "") => remove(list, at),
        (Some(at), org) => {
            let mut parts = fields(list[at].value());
            let i = parts.iter().position(|p| !p.is_empty()).unwrap_or(0);
            parts[i] = org.to_string();
            let value = parts.iter().map(|p| escape(p)).collect::<Vec<_>>().join(";");
            list[at].set_value(&value);
        }
        (None, "") => {}
        (None, org) => {
            let at = end(list);
            list.insert(at, Line::new(format!("ORG:{}", escape(org))));
        }
    }
}

/// Nama yang wajib ada di vCard.
fn full_name(input: &ContactInput) -> String {
    [&input.name].into_iter().chain(input.emails.iter().map(|e| &e.value)).map(|s| s.trim()).find(|s| !s.is_empty()).unwrap_or_default().to_string()
}

/// Ubah isi vCard dari server sesuai suntingan pengguna. `before` = kontak yang dilihat pengguna saat menyunting.
/// None: nama atau organisasi juga diganti di tempat lain dengan isi yang berbeda.
pub fn edit(text: &str, before: &Contact, input: &ContactInput) -> Option<String> {
    let now = parse(text, "", "")?;
    let mut list = lines(text);
    let name = full_name(input);
    if name != before.name.trim() && name != now.name.trim() {
        if now.name.trim() != before.name.trim() {
            return None;
        }
        set_name(&mut list, &name);
    }
    if input.is_group() {
        let wrap = |l: &[String]| l.iter().map(|m| Labeled { value: m.clone(), label: None }).collect::<Vec<_>>();
        // Versi 3 memakai nama milik Apple.
        let prop = if list.iter().any(|l| l.name() == "KIND") { "MEMBER" } else { "X-ADDRESSBOOKSERVER-MEMBER" };
        let (old, new) = (wrap(&before.members), wrap(&input.members));
        for m in old.iter().filter(|m| !new.contains(m)) {
            list.retain(|l| !matches!(l.name().as_str(), "MEMBER" | "X-ADDRESSBOOKSERVER-MEMBER") || l.shown() != m.value);
        }
        for m in new.iter().filter(|m| !old.contains(m) && !now.members.contains(&m.value)) {
            let at = end(&list);
            list.insert(at, Line::new(member(prop, &m.value)));
        }
    } else {
        let org = input.organization.trim();
        if org != before.organization.trim() && org != now.organization.trim() {
            if now.organization.trim() != before.organization.trim() {
                return None;
            }
            set_org(&mut list, org);
        }
        merge(&mut list, "EMAIL", &before.emails, &input.emails);
        merge(&mut list, "TEL", &before.phones, &input.phones);
    }
    Some(list.into_iter().map(|l| l.raw).collect())
}

/// Tambahkan isi `other` yang tidak ditampilkan Lettra (alamat, catatan, foto, dan lainnya) ke `text`, untuk kontak yang digabung.
/// Yang hanya boleh satu, misalnya ulang tahun, mengikuti `text`.
pub fn absorb(text: &str, other: &str) -> String {
    const HANDLED: [&str; 14] = ["", "BEGIN", "END", "VERSION", "UID", "FN", "N", "EMAIL", "TEL", "ORG", "PRODID", "REV", "KIND", "X-ADDRESSBOOKSERVER-KIND"];
    const ONE: [&str; 7] = ["BDAY", "ANNIVERSARY", "PHOTO", "GENDER", "TITLE", "ROLE", "NICKNAME"];
    let mut list = lines(text);
    let extra = lines(other);
    let version = |l: &[Line]| l.iter().find(|l| l.name() == "VERSION").map(|l| l.value().trim().to_string());
    // Isi biner ditulis berbeda di versi 3 dan 4.
    let same_version = version(&list) == version(&extra);
    // Nama kelompok (item1) bisa sudah dipakai untuk baris lain.
    let mut prefix = "m".to_string();
    while list.iter().any(|l| l.group().starts_with(&prefix)) {
        prefix.push('m');
    }
    let wanted = |l: &Line| {
        let name = l.name();
        !HANDLED.contains(&name.as_str()) && !name.starts_with("X-AB") && !(!same_version && matches!(name.as_str(), "PHOTO" | "LOGO" | "SOUND" | "KEY"))
            && !list.iter().any(|x| x.name() == name && (ONE.contains(&name.as_str()) || x.value() == l.value()))
    };
    let take: Vec<&Line> = extra.iter().filter(|l| wanted(l)).collect();
    let label = |l: &Line| l.name().starts_with("X-AB") && !l.group().is_empty() && take.iter().any(|t| t.group() == l.group());
    let new: Vec<Line> = extra.iter().filter(|l| wanted(l) || label(l)).map(|l| if l.group().is_empty() { Line::new(l.text.clone()) } else { Line::new(format!("{prefix}{}", l.text)) }).collect();
    let at = end(&list);
    list.splice(at..at, new);
    list.into_iter().map(|l| l.raw).collect()
}

fn member(prop: &str, uid: &str) -> String {
    format!("{prop}:urn:uuid:{}", escape(uid))
}

/// vCard untuk kontak atau grup baru.
pub fn create(input: &ContactInput, uid: &str) -> String {
    let c = Contact { uid: uid.into(), name: full_name(input), emails: input.emails.iter().filter(|e| !e.value.trim().is_empty()).cloned().collect(), phones: input.phones.iter().filter(|p| !p.value.trim().is_empty()).cloned().collect(), organization: input.organization.clone(), ..Default::default() };
    let text = contact_to_vcard(&c);
    if !input.is_group() {
        return text;
    }
    let extra: String = std::iter::once("X-ADDRESSBOOKSERVER-KIND:group".to_string()).chain(input.members.iter().map(|m| member("X-ADDRESSBOOKSERVER-MEMBER", m))).map(|l| fold(&l)).collect();
    text.replacen("END:VCARD", &format!("{extra}END:VCARD"), 1)
}

/// Pisah berkas .vcf menjadi satu teks per kontak.
pub fn split(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut open: Option<String> = None;
    for l in lines(text.trim_start_matches('\u{feff}')) {
        match (l.name().as_str(), l.value().trim().eq_ignore_ascii_case("vcard")) {
            ("BEGIN", true) => open = Some(l.raw),
            (n, done) => {
                if let Some(card) = open.as_mut() {
                    card.push_str(&l.raw);
                }
                if n == "END" && done {
                    out.extend(open.take());
                }
            }
        }
    }
    out
}

/// Teks berkas .vcf: UTF-8, atau Windows-1252 untuk berkas lama.
pub fn decode_file(data: &[u8]) -> String {
    match std::str::from_utf8(data) {
        Ok(t) => t.to_string(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(data).0.into_owned(),
    }
}

fn quoted_printable(value: &str, charset: &str) -> String {
    let b = value.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'=').then(|| value.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    encoding_rs::Encoding::for_label(charset.as_bytes()).unwrap_or(encoding_rs::UTF_8).decode(&out).0.replace("\r\n", "\n")
}

/// vCard 2.1 (ponsel dan Outlook lama) ditulis ulang sebagai 3.0. Versi lain dikembalikan apa adanya.
fn modern(card: &str) -> String {
    if !lines(card).iter().any(|l| l.name() == "VERSION" && l.value().trim() == "2.1") {
        return card.to_string();
    }
    let mut out = String::new();
    let mut rows = card.lines().peekable();
    while let Some(row) = rows.next() {
        let Some((head, value)) = row.split_once(':') else { continue };
        let mut value = value.to_string();
        let mut parts = head.split(';').map(str::trim);
        let mut head = parts.next().unwrap_or_default().to_string();
        let (mut types, mut encoding, mut charset) = (Vec::new(), String::new(), String::from("utf-8"));
        for part in parts.filter(|p| !p.is_empty()) {
            let (n, v) = part.split_once('=').map_or(("", part), |(n, v)| (n.trim(), v.trim()));
            match (n.to_ascii_uppercase().as_str(), v.to_ascii_uppercase().as_str()) {
                ("ENCODING", e) | ("", e @ ("QUOTED-PRINTABLE" | "BASE64" | "7BIT" | "8BIT")) => encoding = e.to_string(),
                ("CHARSET", _) => charset = v.to_string(),
                ("" | "TYPE", _) => types.push(v.to_string()),
                _ => head.push_str(&format!(";{part}")),
            }
        }
        if !types.is_empty() {
            head.push_str(&format!(";TYPE={}", types.join(",")));
        }
        let quoted = encoding == "QUOTED-PRINTABLE";
        while quoted && value.ends_with('=') {
            value.pop();
            value.push_str(rows.next().unwrap_or_default());
        }
        let binary = matches!(encoding.as_str(), "BASE64" | "B");
        while let Some(more) = rows.next_if(|r| !quoted && r.starts_with([' ', '\t'])) {
            value.push_str(if binary { more.trim() } else { more });
        }
        let name = ungrouped(&head).split(';').next().unwrap_or_default().to_ascii_uppercase();
        if quoted {
            value = quoted_printable(&value, &charset);
        }
        let value = match name.as_str() {
            "VERSION" => "3.0".to_string(),
            _ if binary => {
                head.push_str(";ENCODING=b");
                value.split_whitespace().collect()
            }
            "N" | "ORG" | "ADR" => fields(&value).iter().map(|f| escape(f)).collect::<Vec<_>>().join(";"),
            _ => escape(&value.replace("\\;", ";")),
        };
        out.push_str(&fold(&format!("{head}:{value}")));
    }
    out
}

/// Kontak dari berkas, siap disimpan dengan UID baru. None: grup atau tidak terbaca.
pub fn imported(card: &str) -> Option<(ContactInput, String)> {
    let card = &modern(card);
    let mut list = lines(card);
    if !list.iter().any(|l| l.name() == "VERSION" && matches!(l.value().trim(), "3.0" | "4.0")) {
        return None;
    }
    let c = parse(card, "", "")?;
    if c.kind == "group" {
        return None;
    }
    let input = ContactInput { id: None, name: c.name.clone(), emails: c.emails, phones: c.phones, organization: c.organization, ..Default::default() };
    list.retain(|l| l.name() != "UID");
    if !list.iter().any(|l| l.name() == "FN" && !l.value().trim().is_empty()) {
        list.retain(|l| l.name() != "FN");
        list.insert(1, Line::new(format!("FN:{}", escape(&c.name))));
    }
    Some((input, list.into_iter().map(|l| l.raw).collect()))
}

/// Pasang UID pada kontak dari berkas.
pub fn with_uid(card: &str, uid: &str) -> String {
    let mut list = lines(card);
    let at = list.iter().position(|l| l.name() == "VERSION").map_or(1, |p| p + 1);
    list.insert(at.min(list.len()), Line::new(format!("UID:{uid}")));
    list.into_iter().map(|l| if l.raw.ends_with('\n') { l.raw } else { l.raw + "\r\n" }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gabungan_membawa_isi_yang_tidak_ditampilkan() {
        let main = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Budi\r\nBDAY:1990-01-01\r\nNOTE:Satu\r\nitem1.EMAIL:a@x.test\r\nitem1.X-ABLabel:Kantor\r\nUID:1\r\nEND:VCARD\r\n";
        let other = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Budi S\r\nBDAY:1991-01-01\r\nNOTE:Dua\r\nitem1.ADR:;;Jalan Mawar 1;;;;\r\nitem1.X-ABLabel:Rumah\r\nitem2.TEL:1\r\nitem2.X-ABLabel:Lama\r\nPHOTO;ENCODING=b:AAAA\r\nUID:2\r\nEND:VCARD\r\n";
        let out = absorb(main, other);
        assert_eq!(out, main.replace("END:", "NOTE:Dua\r\nmitem1.ADR:;;Jalan Mawar 1;;;;\r\nmitem1.X-ABLabel:Rumah\r\nPHOTO;ENCODING=b:AAAA\r\nEND:"));
        assert_eq!(absorb(&out, other), out, "diulang tidak menggandakan");
        assert!(!absorb(main, &other.replace("VERSION:3.0", "VERSION:4.0")).contains("PHOTO"));
    }

    #[test]
    fn kontak_apple_dan_versi_empat() {
        let c = parse("BEGIN:VCARD\r\nVERSION:3.0\r\nN:Santoso;Budi;;Pak;\r\nFN:Budi Santoso\r\nitem1.EMAIL;type=INTERNET;type=WORK:budi@contoh.test\r\nitem1.X-ABLabel:_$!<Work>!$_\r\nEMAIL;TYPE=\"home,pref\":b@rumah.test\r\nTEL;VALUE=uri;TYPE=cell:tel:+62-811\r\nORG:PT Contoh\\, Tbk;Divisi\r\nUID:urn:uuid:k-1\r\nNOTE:a\r\nEND:VCARD\r\n", "/b/1.vcf", "/b/").unwrap();
        assert_eq!((c.id.as_str(), c.address_book_id.as_str(), c.uid.as_str(), c.name.as_str(), c.organization.as_str()), ("/b/1.vcf", "/b/", "k-1", "Budi Santoso", "PT Contoh, Tbk"));
        let e: Vec<_> = c.emails.iter().map(|e| (e.value.as_str(), e.label.as_deref())).collect();
        assert_eq!(e, [("budi@contoh.test", Some("work")), ("b@rumah.test", Some("private"))]);
        assert_eq!((c.phones[0].value.as_str(), c.phones[0].label.as_deref()), ("+62-811", None));
    }

    #[test]
    fn grup_dan_nama_pengganti() {
        let g = parse("BEGIN:VCARD\r\nFN:Tim\r\nX-ADDRESSBOOKSERVER-KIND:group\r\nX-ADDRESSBOOKSERVER-MEMBER:urn:uuid:k-1\r\n \r\nX-ADDRESSBOOKSERVER-MEMBER:urn:uuid:k-1\r\nEND:VCARD", "h", "b").unwrap();
        assert_eq!((g.kind.as_str(), g.members), ("group", vec!["k-1".to_string()]));
        assert_eq!(parse("BEGIN:VCARD\nN:Santoso;Budi;;;\nEND:VCARD", "h", "b").unwrap().name, "Budi Santoso");
        assert_eq!(parse("BEGIN:VCARD\nEMAIL:a@b.test\nEND:VCARD", "h", "b").unwrap().name, "a@b.test");
        assert!(parse("BEGIN:VCARD\nEND:VCARD", "h", "b").is_none());
        assert!(parse("bukan vcard: é", "h", "b").is_none());
    }

    fn isi(name: &str, org: &str, emails: &[(&str, &str)], phones: &[(&str, &str)]) -> ContactInput {
        let l = |v: &[(&str, &str)]| v.iter().map(|(v, l)| Labeled { value: v.to_string(), label: Some(l.to_string()) }).collect();
        ContactInput { name: name.into(), organization: org.into(), emails: l(emails), phones: l(phones), kind: "individual".into(), ..Default::default() }
    }

    const LENGKAP: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nN:Santoso;Budi;;Pak;\r\nFN:Budi Santoso\r\nitem1.EMAIL;type=INTERNET;type=WORK:budi@contoh.test\r\nitem1.X-ABLabel:Kantor lama\r\nEMAIL;TYPE=HOME:b@rumah.test\r\nTEL;VALUE=uri;TYPE=\"cell,home\":tel:+62-811\r\nORG:PT Contoh;Divisi\r\nPHOTO;ENCODING=b:AAAA\r\n BBBB\r\nX-LAIN;P=\"a:b\":tetap\\, ya\r\nEND:VCARD\r\n";

    #[test]
    fn yang_tidak_diubah_tidak_disentuh() {
        let c = parse(LENGKAP, "", "").unwrap();
        let sama = isi("Budi Santoso", "PT Contoh", &[("budi@contoh.test", "work"), ("b@rumah.test", "private")], &[("+62-811", "private")]);
        assert_eq!(edit(LENGKAP, &c, &sama).unwrap(), LENGKAP);
        let out = edit(LENGKAP, &c, &isi("Budi S. Baru", "PT Baru; Jaya", &[("budi@baru.test", "work"), ("b@rumah.test", "work"), ("c@x.test", "other")], &[("+62-812", "work")])).unwrap();
        for want in [
            "N:Baru;Budi S.;;;\r\n",
            "FN:Budi S. Baru\r\n",
            "item1.EMAIL;TYPE=WORK,INTERNET:budi@baru.test\r\n",
            "item1.X-ABLabel:Kantor lama\r\n",
            "EMAIL;TYPE=WORK:b@rumah.test\r\nEMAIL:c@x.test\r\n",
            "TEL;TYPE=WORK,cell:+62-812\r\n",
            "ORG:PT Baru\\; Jaya;Divisi\r\n",
            "PHOTO;ENCODING=b:AAAA\r\n BBBB\r\nX-LAIN;P=\"a:b\":tetap\\, ya\r\nEND:VCARD\r\n",
        ] {
            assert!(out.contains(want), "{want}\n---\n{out}");
        }
        // Menghapus semua ikut membuang label Apple miliknya.
        let out = edit(LENGKAP, &c, &isi("Budi Santoso", "", &[], &[])).unwrap();
        assert!(!["EMAIL", "TEL", "ORG", "X-ABLabel"].iter().any(|w| out.contains(w)) && out.contains("X-LAIN"), "{out}");
    }

    #[test]
    fn perubahan_dari_dua_tempat() {
        let before = parse(LENGKAP, "", "").unwrap();
        let server = LENGKAP.replace("EMAIL;TYPE=HOME:b@rumah.test\r\n", "EMAIL:d@lain.test\r\n").replace("FN:Budi Santoso", "FN:Budi Lain");
        let mine = |name: &str| isi(name, "PT Contoh", &[("budi@contoh.test", "work"), ("b@rumah.test", "private"), ("e@saya.test", "work")], &[("+62-811", "private")]);
        let c = parse(&edit(&server, &before, &mine("Budi Santoso")).unwrap(), "", "").unwrap();
        // Yang dihapus di sana tetap terhapus, yang ditambah di sana dan di sini sama-sama ada.
        assert_eq!(c.emails.iter().map(|e| e.value.as_str()).collect::<Vec<_>>(), ["budi@contoh.test", "d@lain.test", "e@saya.test"]);
        assert_eq!(c.name, "Budi Lain");
        assert!(edit(&server, &before, &mine("Budi Ketiga")).is_none());
        assert!(edit(&server, &before, &mine("Budi Lain")).is_some());
    }

    #[test]
    fn grup_baru_dan_anggotanya() {
        let g = |m: &[&str]| ContactInput { name: "Tim, A".into(), kind: "group".into(), members: m.iter().map(|s| s.to_string()).collect(), ..Default::default() };
        let text = create(&g(&["u1", "u2"]), "g1");
        let c = parse(&text, "", "").unwrap();
        assert_eq!((c.name.as_str(), c.kind.as_str(), c.uid.as_str(), c.members.clone()), ("Tim, A", "group", "g1", vec!["u1".to_string(), "u2".into()]));
        let mut c2 = parse(&edit(&text, &c, &g(&["u2", "u3"])).unwrap(), "", "").unwrap();
        c2.members.sort();
        assert_eq!(c2.members, ["u2", "u3"]);
        // Versi 4 memakai MEMBER.
        let v4 = "BEGIN:VCARD\nVERSION:4.0\nKIND:group\nFN:Tim\\, A\nMEMBER:urn:uuid:u1\nEND:VCARD\n";
        let out = edit(v4, &parse(v4, "", "").unwrap(), &g(&["u3"])).unwrap();
        assert!(out.contains("\nMEMBER:urn:uuid:u3") && !out.contains("u1"), "{out}");
    }

    #[test]
    fn berkas_impor() {
        let file = format!("\u{feff}{LENGKAP}\r\nBEGIN:VCARD\nVERSION:3.0\nN:Wijaya;Sari;;;\nEND:VCARD\nBEGIN:VCARD\nVERSION:2.1\nFN:Lama\nEND:VCARD\nBEGIN:VCARD\nVERSION:3.0\nFN:Terpotong");
        let cards = split(&file);
        assert_eq!(cards.len(), 3);
        let (input, raw) = imported(&cards[0]).unwrap();
        assert_eq!((input.name.as_str(), input.emails.len(), raw.contains("UID")), ("Budi Santoso", 2, false));
        assert!(raw.contains("X-LAIN") && with_uid(&raw, "baru").contains("VERSION:3.0\r\nUID:baru\r\n"));
        assert!(imported(&cards[1]).unwrap().1.contains("FN:Sari Wijaya"));
        assert_eq!(imported(&cards[2]).unwrap().0.name, "Lama");
        assert!(imported("BEGIN:VCARD\nFN:Tanpa versi\nEND:VCARD").is_none());
        // Tanpa nama: email dipakai sebagai nama wajib.
        assert!(create(&isi("", "", &[("a@b.test", "work")], &[]), "x").contains("FN:a@b.test\r\n"));
    }

    #[test]
    fn berkas_versi_lama() {
        let file = b"BEGIN:VCARD\r\nVERSION:2.1\r\nN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Garc=C3=ADa;Jos=C3=A9=\r\n Mar=C3=ADa;;;\r\nFN;CHARSET=ISO-8859-1;QUOTED-PRINTABLE:Jos=E9 Garc=EDa\r\nTEL;CELL;PREF:0811;ext\r\nTEL;WORK;VOICE:021, 5\r\nEMAIL;INTERNET;HOME:jose@contoh.test\r\nORG:PT Satu, Dua;Divisi\r\nNOTE;ENCODING=QUOTED-PRINTABLE:baris 1=0D=0Abaris 2: ya\r\nPHOTO;JPEG;ENCODING=BASE64:\r\n AAAA\r\n BBBB\r\n\r\nEND:VCARD\r\n";
        let cards = split(&decode_file(file));
        assert_eq!(cards.len(), 1);
        let (c, raw) = imported(&cards[0]).unwrap();
        assert_eq!((c.name.as_str(), c.organization.as_str()), ("Jos\u{e9} Garc\u{ed}a", "PT Satu, Dua"));
        let l = |v: &[Labeled]| v.iter().map(|x| format!("{} {}", x.value, x.label.as_deref().unwrap_or("-"))).collect::<Vec<_>>();
        assert_eq!((l(&c.phones), l(&c.emails)), (vec!["0811;ext -".to_string(), "021, 5 work".into()], vec!["jose@contoh.test private".to_string()]));
        for want in ["VERSION:3.0\r\n", "N:Garc\u{ed}a;Jos\u{e9} Mar\u{ed}a;;;\r\n", "TEL;TYPE=CELL,PREF:", "ORG:PT Satu\\, Dua;Divisi\r\n", "NOTE:baris 1\\nbaris 2: ya\r\n", "PHOTO;TYPE=JPEG;ENCODING=b:AAAABBBB\r\n"] {
            assert!(raw.contains(want), "{want}\n---\n{raw}");
        }
        assert_eq!(decode_file(b"FN:Jos\xe9"), "FN:Jos\u{e9}");
    }
}
