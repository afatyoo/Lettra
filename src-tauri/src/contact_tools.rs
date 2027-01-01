//! Alat buku alamat: ekspor vCard, cari dan gabung duplikat, saring impor vCard.

use crate::contacts::{self, Contact, ContactInput, Labeled};
use crate::jmap::{Error, Session};
use crate::store::Store;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

type Db = Mutex<Store>;

pub const MAX_VCF_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_IMPORT: usize = 500;
const BATCH: usize = 50;

// ---------- Ekspor vCard ----------

/// Escape teks vCard (RFC 6350 3.4): `\`, `,`, `;`, dan baris baru.
pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ',' => out.push_str("\\,"),
            ';' => out.push_str("\\;"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}

/// Lipat baris lebih dari 75 oktet: CRLF lalu satu spasi. Tidak memotong di tengah karakter UTF-8.
pub(crate) fn fold(line: &str) -> String {
    let mut out = String::new();
    let mut used = 0;
    let mut first = true;
    for c in line.chars() {
        let len = c.len_utf8();
        let limit = if first { 75 } else { 74 };
        if used + len > limit {
            out.push_str("\r\n ");
            used = 0;
            first = false;
        }
        out.push(c);
        used += len;
    }
    out.push_str("\r\n");
    out
}

fn vtype(label: Option<&str>) -> &'static str {
    match label.map(str::to_lowercase).as_deref() {
        Some("work") => "WORK",
        Some("private") | Some("home") => "HOME",
        _ => "OTHER",
    }
}

/// Satu kontak sebagai vCard 3.0.
pub fn contact_to_vcard(c: &Contact) -> String {
    let name = c.name.trim();
    let (family, given) = match name.rsplit_once(' ') {
        Some((given, family)) => (family.trim(), given.trim()),
        None => ("", name),
    };
    let mut out = String::new();
    out.push_str(&fold("BEGIN:VCARD"));
    out.push_str(&fold("VERSION:3.0"));
    out.push_str(&fold(&format!("FN:{}", escape(name))));
    out.push_str(&fold(&format!("N:{};{};;;", escape(family), escape(given))));
    for e in &c.emails {
        out.push_str(&fold(&format!("EMAIL;TYPE={}:{}", vtype(e.label.as_deref()), escape(&e.value))));
    }
    for p in &c.phones {
        out.push_str(&fold(&format!("TEL;TYPE={}:{}", vtype(p.label.as_deref()), escape(&p.value))));
    }
    if !c.organization.trim().is_empty() {
        out.push_str(&fold(&format!("ORG:{}", escape(c.organization.trim()))));
    }
    if !c.uid.is_empty() {
        out.push_str(&fold(&format!("UID:{}", escape(&c.uid))));
    }
    out.push_str(&fold("END:VCARD"));
    out
}

/// Semua orang (grup dilewati), atau hanya id tertentu.
pub fn export(list: &[Contact], ids: Option<&[String]>) -> String {
    list.iter()
        .filter(|c| c.kind != "group")
        .filter(|c| ids.map(|ids| ids.contains(&c.id)).unwrap_or(true))
        .map(contact_to_vcard)
        .collect()
}

// ---------- Duplikat ----------

fn norm_name(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn find(parent: &mut [usize], i: usize) -> usize {
    let mut r = i;
    while parent[r] != r {
        r = parent[r];
    }
    let mut x = i;
    while parent[x] != r {
        let next = parent[x];
        parent[x] = r;
        x = next;
    }
    r
}

/// Kelompok id kontak yang sama: berbagi email (tanpa beda huruf) atau nama yang sama.
pub fn find_duplicates(list: &[Contact]) -> Vec<Vec<String>> {
    let people: Vec<&Contact> = list.iter().filter(|c| c.kind != "group").collect();
    let mut parent: Vec<usize> = (0..people.len()).collect();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (i, c) in people.iter().enumerate() {
        let mut keys: Vec<String> = c.emails.iter().map(|e| format!("e:{}", e.value.trim().to_lowercase())).filter(|k| k.len() > 2).collect();
        let n = norm_name(&c.name);
        if !n.is_empty() && !n.contains('@') {
            keys.push(format!("n:{n}"));
        }
        for k in keys {
            match seen.get(&k) {
                Some(&j) => {
                    let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                    if a != b {
                        parent[a] = b;
                    }
                }
                None => {
                    seen.insert(k, i);
                }
            }
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..people.len() {
        let r = find(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    let mut out: Vec<Vec<usize>> = groups.into_values().filter(|g| g.len() >= 2).collect();
    for g in &mut out {
        g.sort_by(|&a, &b| contacts::sort_key(&people[a].name).cmp(&contacts::sort_key(&people[b].name)).then(people[a].id.cmp(&people[b].id)));
    }
    out.sort_by(|a, b| contacts::sort_key(&people[a[0]].name).cmp(&contacts::sort_key(&people[b[0]].name)).then(people[a[0]].id.cmp(&people[b[0]].id)));
    out.into_iter().map(|g| g.into_iter().map(|i| people[i].id.clone()).collect()).collect()
}

fn digits(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_digit()).collect()
}

/// Gabungkan: nama utama dipakai, email dan telepon disatukan tanpa ganda, organisasi pertama yang terisi.
pub fn merge_contacts(primary: &Contact, others: &[Contact]) -> ContactInput {
    let mut emails: Vec<Labeled> = Vec::new();
    let mut phones: Vec<Labeled> = Vec::new();
    let mut seen_e = HashSet::new();
    let mut seen_p = HashSet::new();
    let all = std::iter::once(primary).chain(others.iter());
    let mut organization = String::new();
    for c in all {
        for e in &c.emails {
            if seen_e.insert(e.value.trim().to_lowercase()) {
                emails.push(e.clone());
            }
        }
        for p in &c.phones {
            let key = digits(&p.value);
            let key = if key.is_empty() { p.value.trim().to_string() } else { key };
            if seen_p.insert(key) {
                phones.push(p.clone());
            }
        }
        if organization.is_empty() && !c.organization.trim().is_empty() {
            organization = c.organization.trim().to_string();
        }
    }
    ContactInput {
        id: Some(primary.id.clone()),
        name: primary.name.clone(),
        emails,
        phones,
        organization,
        kind: "individual".into(),
        members: Vec::new(),
    }
}

// ---------- Impor vCard ----------

fn first_email(card: &Value) -> Option<String> {
    card["emails"].as_object()?.values().filter_map(|e| e["address"].as_str()).map(|a| a.trim().to_lowercase()).find(|a| !a.is_empty())
}

fn has_name(card: &Value) -> bool {
    let full = card["name"]["full"].as_str().map(|s| !s.trim().is_empty()).unwrap_or(false);
    full || card["name"]["components"].as_array().map(|a| a.iter().any(|c| c["value"].as_str().map(|v| !v.trim().is_empty()).unwrap_or(false))).unwrap_or(false)
}

/// Kartu yang akan dibuat (tanpa `vCard`) dan jumlah yang dilewati.
/// Dilewati: tanpa nama dan email, atau email pertamanya sudah ada (termasuk ganda di berkas yang sama).
pub fn plan_import(parsed: Vec<Value>, existing_emails: &HashSet<String>) -> (Vec<Value>, usize) {
    let mut seen = existing_emails.clone();
    let mut keep = Vec::new();
    let mut skipped = 0;
    for mut card in parsed {
        let email = first_email(&card);
        if email.is_none() && !has_name(&card) {
            skipped += 1;
            continue;
        }
        if let Some(e) = &email {
            if !seen.insert(e.clone()) {
                skipped += 1;
                continue;
            }
        }
        if let Some(m) = card.as_object_mut() {
            m.remove("vCard");
            m.remove("id");
            m.remove("addressBookIds");
        }
        keep.push(card);
    }
    (keep, skipped)
}

#[derive(Serialize, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub created: usize,
    pub skipped: usize,
}

/// Unggah, baca dengan `ContactCard/parse`, lalu buat kartu baru per 50.
pub async fn import_vcf(s: &Session, store: &Db, account: &str, data: Vec<u8>) -> Result<ImportResult, Error> {
    if data.is_empty() {
        return Err(Error::Rejected("Berkas kosong".into()));
    }
    if data.len() > MAX_VCF_BYTES {
        return Err(Error::Rejected("Berkas paling besar 2 MB".into()));
    }
    let book = contacts::default_book(store).ok_or_else(|| Error::Rejected("Akun tidak punya buku alamat".into()))?;
    let blob = s.upload(data, "text/vcard").await?;
    let r = s.call("ContactCard/parse", json!({ "accountId": account, "blobIds": [blob] })).await?;
    let parsed = r["parsed"][&blob].as_array().cloned().unwrap_or_default();
    if parsed.is_empty() {
        return Err(Error::Rejected("Tidak ada kontak yang terbaca di berkas ini".into()));
    }
    if parsed.len() > MAX_IMPORT {
        return Err(Error::Rejected(format!("Paling banyak {MAX_IMPORT} kontak sekali impor")));
    }
    let existing: HashSet<String> = store
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contacts(None)
        .map_err(Error::Rejected)?
        .iter()
        .flat_map(|c| c.emails.iter().map(|e| e.value.trim().to_lowercase()))
        .collect();
    let (cards, mut skipped) = plan_import(parsed, &existing);
    let mut created = 0;
    for chunk in cards.chunks(BATCH) {
        let mut create = serde_json::Map::new();
        for (i, card) in chunk.iter().enumerate() {
            let mut c = card.clone();
            c["addressBookIds"] = json!({ book.clone(): true });
            create.insert(format!("k{i}"), c);
        }
        let r = s.call("ContactCard/set", json!({ "accountId": account, "create": create })).await?;
        let ok = (0..chunk.len()).filter(|i| crate::jmap::created_id(&r, &format!("k{i}")).is_some()).count();
        created += ok;
        skipped += chunk.len() - ok;
    }
    contacts::sync(s, store).await?;
    Ok(ImportResult { created, skipped })
}

/// Grup yang memuat kontak yang akan hilang karena digabung: anggotanya diganti dengan kontak utama.
/// Mengembalikan grup sebelum diubah dan isian barunya.
pub fn regroup(all: &[Contact], primary: &Contact, others: &[Contact]) -> Vec<(Contact, ContactInput)> {
    if primary.uid.is_empty() {
        return Vec::new();
    }
    let lost = |uid: &String| others.iter().any(|o| !o.uid.is_empty() && o.uid == *uid);
    let groups = all.iter().filter(|g| g.kind == "group" && !g.read_only && g.members.iter().any(&lost));
    groups
        .map(|g| {
            let mut members: Vec<String> = Vec::new();
            for uid in &g.members {
                let uid = if lost(uid) { &primary.uid } else { uid };
                if !members.contains(uid) {
                    members.push(uid.clone());
                }
            }
            let input = ContactInput { id: Some(g.id.clone()), name: g.name.clone(), emails: g.emails.clone(), phones: g.phones.clone(), organization: g.organization.clone(), kind: "group".into(), members };
            (g.clone(), input)
        })
        .collect()
}

/// Isi kartu lain yang belum ada di kartu utama. Ulang tahun dan foto kartu utama tidak didampingi yang kedua.
fn carry(main: &Value, others: &[&Value]) -> Value {
    const KEYS: [&str; 15] = ["addresses", "anniversaries", "calendars", "cryptoKeys", "directories", "keywords", "links", "media", "nicknames", "notes", "onlineServices", "personalInfo", "preferredLanguages", "schedulingAddresses", "titles"];
    let mut patch = serde_json::Map::new();
    for key in KEYS {
        let mut all = main[key].as_object().cloned().unwrap_or_default();
        let before = all.len();
        for (id, v) in others.iter().filter_map(|o| o[key].as_object()).flatten() {
            let mut v = v.clone();
            if let Some(m) = v.as_object_mut() {
                // Menunjuk organisasi di kartu yang akan dihapus.
                m.remove("organizationId");
            }
            let single = matches!(key, "anniversaries" | "media");
            if key != "keywords" && all.values().any(|x| *x == v || (single && x["kind"] == v["kind"])) {
                continue;
            }
            let mut name = id.clone();
            while key != "keywords" && all.contains_key(&name) {
                name.push('m');
            }
            all.insert(name, v);
        }
        if all.len() > before {
            patch.insert(key.into(), Value::Object(all));
        }
    }
    Value::Object(patch)
}

/// Gabungkan di server: perbarui kontak utama dan grupnya, hapus yang lain, lalu sinkronkan.
pub async fn merge_remote(s: &Session, store: &Db, account: &str, primary_id: &str, other_ids: &[String]) -> Result<Contact, Error> {
    if other_ids.is_empty() || other_ids.iter().any(|o| o == primary_id) {
        return Err(Error::Rejected("Pilih kontak lain untuk digabung".into()));
    }
    let all = store.lock().unwrap_or_else(|p| p.into_inner()).contacts(None).map_err(Error::Rejected)?;
    let primary = all.iter().find(|c| c.id == primary_id).cloned().ok_or_else(|| Error::Rejected("Kontak utama tidak ditemukan".into()))?;
    let others: Vec<Contact> = all.iter().filter(|c| other_ids.contains(&c.id)).cloned().collect();
    if others.len() != other_ids.len() {
        return Err(Error::Rejected("Ada kontak yang tidak ditemukan".into()));
    }
    let input = merge_contacts(&primary, &others);
    let saved = contacts::save(s, store, account, &input, Some(&primary), "").await?;
    for (group, input) in regroup(&all, &primary, &others) {
        contacts::save(s, store, account, &input, Some(&group), "").await?;
    }
    // Alamat, catatan, foto, dan isi lain yang tidak ditampilkan Lettra pindah ke kontak utama sebelum sisanya dihapus.
    let ids: Vec<&str> = std::iter::once(primary_id).chain(other_ids.iter().map(String::as_str)).collect();
    let r = s.call("ContactCard/get", json!({ "accountId": account, "ids": ids })).await?;
    let raw = |id: &str| r["list"].as_array().into_iter().flatten().find(|c| c["id"] == id);
    let rest: Vec<&Value> = other_ids.iter().filter_map(|id| raw(id)).collect();
    let patch = carry(raw(primary_id).ok_or_else(|| Error::Rejected("Kontak utama tidak ditemukan".into()))?, &rest);
    if patch != json!({}) {
        let done = s.call("ContactCard/set", json!({ "accountId": account, "update": { primary_id: patch } })).await?;
        if done["notUpdated"].as_object().is_some_and(|m| !m.is_empty()) {
            return Err(Error::Rejected(contacts::server_error(&done["notUpdated"], primary_id)));
        }
    }
    for o in &others {
        contacts::delete(s, store, account, &o.id).await?;
    }
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn orang(id: &str, name: &str, emails: &[&str]) -> Contact {
        Contact {
            id: id.into(),
            uid: format!("uid-{id}"),
            name: name.into(),
            emails: emails.iter().map(|e| Labeled { value: e.to_string(), label: None }).collect(),
            kind: "individual".into(),
            ..Default::default()
        }
    }

    #[test]
    fn gabungan_menggantikan_anggota_grup_tanpa_ganda() {
        let grup = |id: &str, members: &[&str]| Contact { kind: "group".into(), members: members.iter().map(|m| m.to_string()).collect(), ..orang(id, id, &[]) };
        let all = vec![
            orang("1", "Budi", &[]), orang("2", "Budi", &[]), orang("3", "Budi", &[]),
            grup("g1", &["uid-9", "uid-2", "uid-1", "uid-3"]), grup("g2", &["uid-3"]), grup("g3", &["uid-1", "uid-9"]),
            Contact { read_only: true, ..grup("g4", &["uid-2"]) },
        ];
        let out = regroup(&all, &all[0], &all[1..3]);
        let short: Vec<_> = out.iter().map(|(g, i)| (g.id.as_str(), i.id.as_deref().unwrap(), i.members.join(","))).collect();
        assert_eq!(short, [("g1", "g1", "uid-9,uid-1".to_string()), ("g2", "g2", "uid-1".to_string())]);
    }

    #[test]
    fn vcard_sederhana() {
        let c = orang("1", "Budi Santoso", &["budi@contoh.test"]);
        assert_eq!(
            contact_to_vcard(&c),
            "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Budi Santoso\r\nN:Santoso;Budi;;;\r\nEMAIL;TYPE=OTHER:budi@contoh.test\r\nUID:uid-1\r\nEND:VCARD\r\n"
        );
    }

    #[test]
    fn vcard_banyak_email_bertipe_telepon_dan_organisasi() {
        let mut c = orang("2", "Sari Dewi Wijaya", &[]);
        c.emails = vec![Labeled { value: "sari@kantor.test".into(), label: Some("work".into()) }, Labeled { value: "sari@rumah.test".into(), label: Some("private".into()) }];
        c.phones = vec![Labeled { value: "+62 811".into(), label: Some("work".into()) }];
        c.organization = "PT Contoh".into();
        c.uid = String::new();
        let v = contact_to_vcard(&c);
        assert!(v.contains("N:Wijaya;Sari Dewi;;;\r\n"));
        assert!(v.contains("EMAIL;TYPE=WORK:sari@kantor.test\r\nEMAIL;TYPE=HOME:sari@rumah.test\r\n"));
        assert!(v.contains("TEL;TYPE=WORK:+62 811\r\n"));
        assert!(v.contains("ORG:PT Contoh\r\n"));
        assert!(!v.contains("UID"));
    }

    #[test]
    fn vcard_karakter_khusus_dan_nama_satu_kata() {
        let mut c = orang("3", "Andi", &[]);
        c.organization = "A, B; C\\D\nE".into();
        let v = contact_to_vcard(&c);
        assert!(v.contains("FN:Andi\r\nN:;Andi;;;\r\n"));
        assert!(v.contains("ORG:A\\, B\\; C\\\\D\\nE\r\n"));
    }

    #[test]
    fn vcard_baris_panjang_dilipat() {
        let mut c = orang("4", "Rina", &[]);
        c.organization = "x".repeat(100);
        let v = contact_to_vcard(&c);
        let org: Vec<&str> = v.split("\r\n").skip_while(|l| !l.starts_with("ORG:")).take(2).collect();
        assert_eq!(org[0].len(), 75);
        assert_eq!(org[1], format!(" {}", "x".repeat(29)));
        for line in v.split("\r\n") {
            assert!(line.len() <= 75, "{line}");
        }
    }

    #[test]
    fn ekspor_melewati_grup_dan_menyaring_id() {
        let mut g = orang("g", "Tim", &[]);
        g.kind = "group".into();
        let list = vec![orang("1", "A", &[]), orang("2", "B", &[]), g];
        assert_eq!(export(&list, None).matches("BEGIN:VCARD").count(), 2);
        assert_eq!(export(&list, Some(&["2".to_string(), "g".to_string()])).matches("BEGIN:VCARD").count(), 1);
    }

    #[test]
    fn duplikat_email_beda_huruf_dan_nama_sama() {
        let list = vec![
            orang("1", "Budi", &["Budi@Contoh.test"]),
            orang("2", "B. Santoso", &["budi@contoh.test"]),
            orang("3", "sari  wijaya", &[]),
            orang("4", "Sari Wijaya", &["sari@x.test"]),
            orang("5", "Unik", &["unik@x.test"]),
        ];
        let d = find_duplicates(&list);
        assert_eq!(d, vec![vec!["2".to_string(), "1".to_string()], vec!["3".to_string(), "4".to_string()]]);
    }

    #[test]
    fn duplikat_berantai_tiga_dan_nama_kosong_diabaikan() {
        let list = vec![
            orang("1", "A", &["a@x.test"]),
            orang("2", "B", &["a@x.test", "b@x.test"]),
            orang("3", "C", &["b@x.test"]),
            orang("4", "", &[]),
            orang("5", "", &[]),
        ];
        let d = find_duplicates(&list);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0], ["1", "2", "3"]);
        assert!(find_duplicates(&[orang("1", "A", &["a@x.test"])]).is_empty());
    }

    #[test]
    fn gabung_menyatukan_tanpa_ganda() {
        let mut a = orang("1", "Budi", &["budi@x.test"]);
        a.phones = vec![Labeled { value: "+62 812-1".into(), label: None }];
        let mut b = orang("2", "Budi S", &["BUDI@x.test", "b2@x.test"]);
        b.phones = vec![Labeled { value: "628121".into(), label: None }, Labeled { value: "0811".into(), label: None }];
        b.organization = "PT B".into();
        let m = merge_contacts(&a, &[b]);
        assert_eq!(m.id.as_deref(), Some("1"));
        assert_eq!(m.name, "Budi");
        assert_eq!(m.emails.iter().map(|e| e.value.as_str()).collect::<Vec<_>>(), ["budi@x.test", "b2@x.test"]);
        assert_eq!(m.phones.iter().map(|p| p.value.as_str()).collect::<Vec<_>>(), ["+62 812-1", "0811"]);
        assert_eq!(m.organization, "PT B");
    }

    #[test]
    fn rencana_impor_menyaring() {
        let parsed = vec![
            json!({ "@type": "Card", "name": { "full": "Baru" }, "emails": { "k1": { "address": "baru@x.test" } }, "vCard": { "x": 1 } }),
            json!({ "@type": "Card", "name": { "full": "Ada" }, "emails": { "k1": { "address": "ADA@x.test" } } }),
            json!({ "@type": "Card" }),
            json!({ "@type": "Card", "name": { "components": [{ "kind": "given", "value": "Tanpa" }] } }),
            json!({ "@type": "Card", "name": { "full": "Ganda" }, "emails": { "k1": { "address": "baru@x.test" } } }),
        ];
        let existing = HashSet::from(["ada@x.test".to_string()]);
        let (keep, skipped) = plan_import(parsed, &existing);
        assert_eq!(keep.len(), 2);
        assert_eq!(skipped, 3);
        assert!(keep[0].get("vCard").is_none());
        assert_eq!(keep[1]["name"]["components"][0]["value"], "Tanpa");
    }
}
