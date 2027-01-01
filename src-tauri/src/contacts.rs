//! Buku alamat (JSContact) dari server, disimpan di cache lokal.

use crate::jmap::{Error, Session, CONTACTS};
use crate::store::Store;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Mutex;

type Db = Mutex<Store>;

const STATE: &str = "contactState";
const BOOK: &str = "defaultAddressBook";
const PAGE: usize = 100;
const MAX_TEXT: usize = 200;
const MAX_ROWS: usize = 20;

fn db(store: &Db) -> std::sync::MutexGuard<'_, Store> {
    store.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Labeled {
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Contact {
    pub id: String,
    #[serde(default)]
    pub uid: String,
    pub name: String,
    pub emails: Vec<Labeled>,
    pub phones: Vec<Labeled>,
    pub organization: String,
    pub address_book_id: String,
    /// "individual" (bawaan) atau "group".
    #[serde(default = "individual")]
    pub kind: String,
    /// Uid anggota, hanya untuk grup.
    #[serde(default)]
    pub members: Vec<String>,
    /// Dari buku alamat yang tidak boleh diubah (CardDAV).
    #[serde(default)]
    pub read_only: bool,
}

fn individual() -> String {
    "individual".into()
}

pub const MAX_MEMBERS: usize = 500;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContactInput {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub emails: Vec<Labeled>,
    #[serde(default)]
    pub phones: Vec<Labeled>,
    #[serde(default)]
    pub organization: String,
    #[serde(default = "individual")]
    pub kind: String,
    #[serde(default)]
    pub members: Vec<String>,
}

impl ContactInput {
    pub fn is_group(&self) -> bool {
        self.kind == "group"
    }
}

/// Kunci urutan: nama huruf kecil. Nama kosong diletakkan paling akhir.
pub fn sort_key(name: &str) -> String {
    let key = name.trim().to_lowercase();
    if key.is_empty() {
        "\u{10FFFF}".to_string()
    } else {
        key
    }
}

/// Ubah satu `ContactCard` dari server menjadi kontak yang dipakai aplikasi.
pub fn parse_contact(v: &Value) -> Contact {
    Contact {
        id: v["id"].as_str().unwrap_or_default().to_string(),
        uid: v["uid"].as_str().unwrap_or_default().to_string(),
        name: display_name(v),
        emails: labeled_map(&v["emails"], "address"),
        phones: labeled_map(&v["phones"], "number"),
        organization: v["organizations"]
            .as_object()
            .and_then(|m| m.values().next())
            .and_then(|o| o["name"].as_str())
            .unwrap_or_default()
            .to_string(),
        address_book_id: v["addressBookIds"]
            .as_object()
            .and_then(|m| m.keys().next().cloned())
            .unwrap_or_default(),
        kind: if v["kind"].as_str() == Some("group") { "group".into() } else { individual() },
        members: {
            let mut m: Vec<String> = v["members"].as_object().into_iter().flatten().filter(|(_, on)| on.as_bool() != Some(false)).map(|(k, _)| k.clone()).collect();
            m.sort();
            m
        },
        read_only: false,
    }
}

/// Nama tampilan: `name.full`, lalu `name.components`, lalu email pertama.
fn display_name(v: &Value) -> String {
    let full = v["name"]["full"].as_str().unwrap_or_default().trim();
    if !full.is_empty() {
        return full.to_string();
    }
    let parts: Vec<&str> = v["name"]["components"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["value"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if !parts.is_empty() {
        return parts.join(" ");
    }
    v["emails"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, e)| e["address"].as_str())
        .next()
        .unwrap_or_default()
        .to_string()
}

/// Map JSContact (`e1`, `e2`, ...) menjadi daftar nilai berlabel.
fn labeled_map(v: &Value, field: &str) -> Vec<Labeled> {
    v.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, item)| {
            let value = item[field].as_str().unwrap_or_default().trim();
            if value.is_empty() {
                return None;
            }
            let label = item["contexts"].as_object().and_then(|c| c.keys().next().cloned());
            Some(Labeled { value: value.to_string(), label })
        })
        .collect()
}

fn labeled_object(list: &[Labeled], prefix: &str, field: &str) -> Value {
    let mut map = serde_json::Map::new();
    let mut n = 0;
    for item in list {
        let value = item.value.trim();
        if value.is_empty() {
            continue;
        }
        n += 1;
        let mut obj = serde_json::Map::new();
        obj.insert(field.to_string(), json!(value));
        if let Some(label) = item.label.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
            obj.insert("contexts".to_string(), json!({ label: true }));
        }
        map.insert(format!("{prefix}{n}"), Value::Object(obj));
    }
    Value::Object(map)
}

/// Objek `ContactCard` baru untuk `ContactCard/set create`.
pub fn build_create(input: &ContactInput, address_book_id: &str) -> Value {
    if input.is_group() {
        return json!({
            "@type": "Card",
            "version": "1.0",
            "kind": "group",
            "addressBookIds": { address_book_id: true },
            "name": { "full": input.name.trim() },
            "members": members_object(&input.members),
        });
    }
    let mut card = json!({
        "@type": "Card",
        "version": "1.0",
        "addressBookIds": { address_book_id: true },
        "name": { "full": input.name.trim() },
        "emails": labeled_object(&input.emails, "e", "address"),
        "phones": labeled_object(&input.phones, "p", "number"),
    });
    let organization = input.organization.trim();
    if !organization.is_empty() {
        card["organizations"] = json!({ "o1": { "name": organization } });
    }
    card
}

/// Label "Lainnya" di form sama dengan tanpa label.
fn label_of(row: &Labeled) -> Option<&str> {
    row.label.as_deref().map(str::trim).filter(|l| !l.is_empty() && *l != "other")
}

pub(crate) fn same_row(a: &Labeled, b: &Labeled) -> bool {
    a.value.trim() == b.value.trim() && label_of(a) == label_of(b)
}

/// Baris email atau telepon yang diubah pengguna: baris lama yang hilang beserta penggantinya (label diganti,
/// atau isian di baris yang sama), dan baris yang benar-benar baru.
pub(crate) type RowChanges = (Vec<(Labeled, Option<Labeled>)>, Vec<Labeled>);

pub(crate) fn row_changes(before: &[Labeled], now: &[Labeled]) -> RowChanges {
    let mut fresh: Vec<(usize, Labeled)> = Vec::new();
    for (i, row) in now.iter().enumerate() {
        if !row.value.trim().is_empty() && !before.iter().any(|b| same_row(b, row)) {
            fresh.push((i, row.clone()));
        }
    }
    let mut gone: Vec<(usize, Labeled, Option<Labeled>)> = Vec::new();
    for (i, old) in before.iter().enumerate().filter(|(_, old)| !now.iter().any(|row| same_row(old, row))) {
        let at = fresh.iter().position(|(_, r)| r.value.trim() == old.value.trim());
        gone.push((i, old.clone(), at.map(|at| fresh.remove(at).1)));
    }
    // Baru sesudah semua isi yang sama berpasangan, supaya baris lain tidak merebut pasangannya.
    for (i, _, next) in gone.iter_mut().filter(|(_, _, next)| next.is_none()) {
        *next = fresh.iter().position(|(n, _)| *n == *i).map(|at| fresh.remove(at).1);
    }
    let gone = gone.into_iter().map(|(_, old, next)| (old, next)).collect();
    (gone, fresh.into_iter().map(|(_, r)| r).collect())
}

/// Terapkan perubahan baris ke daftar mentah dari server. Entri yang tidak diubah tetap utuh, termasuk id dan
/// bagian yang tidak dikenal Lettra. None bila tidak ada yang berubah.
fn merged_rows(raw: &Value, prefix: &str, field: &str, before: &[Labeled], now: &[Labeled]) -> Option<Value> {
    let (gone, fresh) = row_changes(before, now);
    let mut map = raw.as_object().cloned().unwrap_or_default();
    let find = |map: &serde_json::Map<String, Value>, value: &str| map.iter().find(|(_, e)| e[field].as_str().map(str::trim) == Some(value.trim())).map(|(k, _)| k.clone());
    let mut add = fresh;
    for (old, next) in gone {
        match (find(&map, &old.value), next) {
            // Isi barunya sudah ada di entri lain.
            (Some(key), Some(new)) if find(&map, &new.value).is_some_and(|k| k != key) => {
                map.remove(&key);
            }
            (Some(key), Some(new)) => {
                let entry = &mut map[&key];
                entry[field] = json!(new.value.trim());
                if label_of(&old) != label_of(&new) {
                    let mut contexts = entry["contexts"].as_object().cloned().unwrap_or_default();
                    if let Some(l) = old.label.as_deref() {
                        contexts.remove(l);
                    }
                    if let Some(l) = label_of(&new) {
                        contexts.insert(l.to_string(), json!(true));
                    }
                    entry["contexts"] = Value::Object(contexts);
                }
            }
            (Some(key), None) => {
                map.remove(&key);
            }
            (None, Some(new)) => add.push(new),
            (None, None) => {}
        }
    }
    for row in add {
        // Sudah ditambahkan dari perangkat lain, atau oleh percobaan sebelumnya.
        if find(&map, &row.value).is_some() {
            continue;
        }
        let key = free_key(&map, prefix);
        map.insert(key, labeled_object(std::slice::from_ref(&row), "x", field)["x1"].clone());
    }
    let out = Value::Object(map);
    (out != *raw && !(raw.is_null() && out == json!({}))).then_some(out)
}

fn free_key(map: &serde_json::Map<String, Value>, prefix: &str) -> String {
    (1..).map(|n| format!("{prefix}{n}")).find(|k| !map.contains_key(k)).unwrap_or_default()
}

/// Patch untuk `ContactCard/set update`: hanya yang diubah pengguna. `raw` adalah kartu di server sekarang,
/// `before` kontak saat disunting.
pub fn build_patch(raw: &Value, before: &Contact, input: &ContactInput) -> Value {
    let mut patch = serde_json::Map::new();
    if input.name.trim() != before.name.trim() {
        patch.insert("name".into(), json!({ "full": input.name.trim() }));
    }
    if input.is_group() {
        let mut members = raw["members"].as_object().cloned().unwrap_or_default();
        for uid in before.members.iter().filter(|m| !input.members.contains(m)) {
            members.remove(uid);
        }
        for (uid, on) in members_object(&input.members).as_object().into_iter().flatten().filter(|(k, _)| !before.members.contains(k)) {
            members.insert(uid.clone(), on.clone());
        }
        let members = Value::Object(members);
        if members != raw["members"] && !(raw["members"].is_null() && members == json!({})) {
            patch.insert("members".into(), members);
        }
        return Value::Object(patch);
    }
    if let Some(v) = merged_rows(&raw["emails"], "e", "address", &before.emails, &input.emails) {
        patch.insert("emails".into(), v);
    }
    if let Some(v) = merged_rows(&raw["phones"], "p", "number", &before.phones, &input.phones) {
        patch.insert("phones".into(), v);
    }
    let organization = input.organization.trim();
    if organization != before.organization.trim() {
        let mut map = raw["organizations"].as_object().cloned().unwrap_or_default();
        let shown = map.iter().find(|(_, o)| o["name"].as_str().unwrap_or_default().trim() == before.organization.trim()).map(|(k, _)| k.clone());
        match shown {
            Some(key) if organization.is_empty() => {
                map.remove(&key);
            }
            Some(key) => map[&key]["name"] = json!(organization),
            None if organization.is_empty() => {}
            None => {
                let key = free_key(&map, "o");
                map.insert(key, json!({ "name": organization }));
            }
        }
        patch.insert("organizations".into(), Value::Object(map));
    }
    Value::Object(patch)
}

fn members_object(list: &[String]) -> Value {
    let mut map = serde_json::Map::new();
    for uid in list.iter().map(|u| u.trim()).filter(|u| !u.is_empty()) {
        map.insert(uid.to_string(), json!(true));
    }
    Value::Object(map)
}

fn valid_email(value: &str) -> bool {
    if value.chars().any(char::is_whitespace) {
        return false;
    }
    match value.split_once('@') {
        Some((user, domain)) => !user.is_empty() && !domain.is_empty() && !domain.contains('@'),
        None => false,
    }
}

/// Periksa isian sebelum dikirim ke server. Baris yang kosong dilewati.
pub fn validate(input: &ContactInput) -> Result<(), String> {
    let name = input.name.trim();
    if !matches!(input.kind.as_str(), "" | "group" | "individual") {
        return Err("Jenis kontak tidak dikenal".into());
    }
    if input.is_group() {
        if name.is_empty() {
            return Err("Nama grup harus diisi".into());
        }
        if name.chars().count() > MAX_TEXT {
            return Err(format!("Nama paling banyak {MAX_TEXT} karakter"));
        }
        if input.members.len() > MAX_MEMBERS {
            return Err(format!("Anggota grup paling banyak {MAX_MEMBERS}"));
        }
        return Ok(());
    }
    let emails: Vec<&str> = input.emails.iter().map(|e| e.value.trim()).filter(|v| !v.is_empty()).collect();
    if name.is_empty() && emails.is_empty() {
        return Err("Isi nama atau alamat email".into());
    }
    if name.chars().count() > MAX_TEXT {
        return Err(format!("Nama paling banyak {MAX_TEXT} karakter"));
    }
    if input.organization.trim().chars().count() > MAX_TEXT {
        return Err(format!("Organisasi paling banyak {MAX_TEXT} karakter"));
    }
    if emails.len() > MAX_ROWS {
        return Err(format!("Email paling banyak {MAX_ROWS}"));
    }
    let phones = input.phones.iter().filter(|p| !p.value.trim().is_empty()).count();
    if phones > MAX_ROWS {
        return Err(format!("Telepon paling banyak {MAX_ROWS}"));
    }
    for value in emails {
        if value.chars().count() > MAX_TEXT {
            return Err(format!("Email paling banyak {MAX_TEXT} karakter"));
        }
        if !valid_email(value) {
            return Err(format!("Alamat email tidak valid: {value}"));
        }
    }
    for phone in input.phones.iter().map(|p| p.value.trim()).filter(|v| !v.is_empty()) {
        if phone.chars().count() > MAX_TEXT {
            return Err(format!("Telepon paling banyak {MAX_TEXT} karakter"));
        }
    }
    Ok(())
}

fn string_list(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

/// Sinkronkan buku alamat. Server tanpa kontak dilewati tanpa galat.
pub async fn sync(s: &Session, store: &Db) -> Result<(), Error> {
    if !s.supports(CONTACTS) {
        return Ok(());
    }
    let account = s.account_for(CONTACTS).unwrap_or(&s.account_id).to_string();
    ensure_book(s, store, &account).await?;
    let state = db(store).meta(STATE).map_err(Error::Rejected)?;
    let result = match state {
        Some(_) => changes(s, store, &account).await,
        None => full(s, store, &account).await,
    };
    match result {
        Err(Error::Resync) => {
            db(store).clear_contacts().map_err(Error::Rejected)?;
            db(store).remove_meta(STATE).map_err(Error::Rejected)?;
            full(s, store, &account).await
        }
        other => other,
    }
}

/// Simpan id buku alamat default supaya kontak baru punya tempat.
async fn ensure_book(s: &Session, store: &Db, account: &str) -> Result<(), Error> {
    if db(store).meta(BOOK).map_err(Error::Rejected)?.is_some() {
        return Ok(());
    }
    let r = s.call("AddressBook/get", json!({ "accountId": account })).await?;
    let list = r["list"].as_array().cloned().unwrap_or_default();
    let book = list
        .iter()
        .find(|b| b["isDefault"].as_bool() == Some(true))
        .or_else(|| list.first())
        .and_then(|b| b["id"].as_str())
        .ok_or_else(|| Error::Rejected("Akun tidak punya buku alamat".into()))?
        .to_string();
    db(store).set_meta(BOOK, &book).map_err(Error::Rejected)?;
    Ok(())
}

async fn fetch(s: &Session, account: &str, ids: &[String]) -> Result<Vec<Contact>, Error> {
    let mut out = Vec::new();
    for chunk in ids.chunks(PAGE) {
        let r = s.call("ContactCard/get", json!({ "accountId": account, "ids": chunk })).await?;
        out.extend(r["list"].as_array().into_iter().flatten().map(parse_contact));
    }
    Ok(out)
}

/// Ambil seluruh kontak dari awal. State diambil lebih dulu supaya perubahan
/// yang terjadi saat pengambilan tidak terlewat.
async fn full(s: &Session, store: &Db, account: &str) -> Result<(), Error> {
    let head = s.call("ContactCard/get", json!({ "accountId": account, "ids": [] })).await?;
    let state = head["state"].as_str().unwrap_or_default().to_string();

    let mut ids: Vec<String> = Vec::new();
    let mut position = 0;
    loop {
        let r = s.call("ContactCard/query", json!({ "accountId": account, "position": position, "limit": PAGE })).await?;
        let page = string_list(&r["ids"]);
        let got = page.len();
        ids.extend(page);
        if got < PAGE {
            break;
        }
        position += got;
    }

    let list = fetch(s, account, &ids).await?;
    db(store).replace_contacts(&list).map_err(Error::Rejected)?;
    db(store).set_meta(STATE, &state).map_err(Error::Rejected)?;
    Ok(())
}

/// Ambil perubahan sejak state terakhir, berulang selama `hasMoreChanges`.
async fn changes(s: &Session, store: &Db, account: &str) -> Result<(), Error> {
    let mut since = db(store).meta(STATE).map_err(Error::Rejected)?.unwrap_or_default();
    loop {
        let r = s
            .call("ContactCard/changes", json!({ "accountId": account, "sinceState": since, "maxChanges": 100 }))
            .await?;
        let created = string_list(&r["created"]);
        let updated = string_list(&r["updated"]);
        let destroyed = string_list(&r["destroyed"]);

        let mut want = created.clone();
        want.extend(updated);
        if !want.is_empty() {
            let list = fetch(s, account, &want).await?;
            db(store).upsert_contacts(&list).map_err(Error::Rejected)?;
        }
        if !destroyed.is_empty() {
            db(store).delete_contacts(&destroyed).map_err(Error::Rejected)?;
        }

        since = r["newState"].as_str().unwrap_or_default().to_string();
        db(store).set_meta(STATE, &since).map_err(Error::Rejected)?;
        if r["hasMoreChanges"].as_bool() != Some(true) {
            break;
        }
    }
    Ok(())
}

/// Id buku alamat default, kalau sudah pernah disimpan.
pub fn default_book(store: &Db) -> Option<String> {
    db(store).meta(BOOK).ok().flatten()
}

/// Kirim perubahan kontak lama. Kartu dibaca ulang tiap percobaan dan hanya ditulis bila belum berubah sejak
/// dibaca, supaya perubahan dari perangkat lain tidak tertimpa. Antrean versi lama tidak menyimpan `before`.
async fn update(s: &Session, account: &str, id: &str, before: Option<&Contact>, input: &ContactInput) -> Result<(), Error> {
    for _ in 0..4 {
        let r = s.call("ContactCard/get", json!({ "accountId": account, "ids": [id] })).await?;
        let raw = r["list"].get(0).ok_or_else(|| Error::Rejected("Kontak ini sudah dihapus di server".into()))?;
        let patch = match before {
            Some(b) => build_patch(raw, b, input),
            None => build_patch(raw, &parse_contact(raw), input),
        };
        if patch == json!({}) {
            return Ok(());
        }
        let done = match s.call("ContactCard/set", json!({ "accountId": account, "ifInState": r["state"], "update": { id: patch } })).await {
            Err(Error::Rejected(m)) if m.starts_with("stateMismatch") => continue,
            other => other?,
        };
        if done["notUpdated"].as_object().is_some_and(|m| !m.is_empty()) {
            return Err(Error::Rejected(server_error(&done["notUpdated"], id)));
        }
        return Ok(());
    }
    Err(Error::Offline("Kontak ini sedang diubah di tempat lain".into()))
}

/// Simpan kontak ke server, lalu perbarui cache. Mengembalikan kontak tersimpan.
/// `before`: kontak sebelum disunting, untuk mengirim selisihnya saja.
/// `uid`: selalu sama untuk kontak baru yang sama, supaya percobaan yang diulang tidak membuatnya dua kali.
pub async fn save(s: &Session, store: &Db, account: &str, input: &ContactInput, before: Option<&Contact>, uid: &str) -> Result<Contact, Error> {
    validate(input).map_err(Error::Rejected)?;
    let old = input.id.as_deref().map(str::trim).filter(|i| !i.is_empty());
    let made = if old.is_none() { crate::jmap::id_by_uid(s, "ContactCard", account, uid).await? } else { None };
    let id = match old.or(made.as_deref()) {
        Some(id) => {
            update(s, account, id, before, input).await?;
            id.to_string()
        }
        None => {
            let book = match default_book(store) {
                Some(book) => book,
                None => {
                    ensure_book(s, store, account).await?;
                    default_book(store).ok_or_else(|| Error::Rejected("Akun tidak punya buku alamat".into()))?
                }
            };
            let mut card = build_create(input, &book);
            card["uid"] = json!(uid);
            let r = s.call("ContactCard/set", json!({ "accountId": account, "create": { "c": card } })).await?;
            crate::jmap::created_id(&r, "c").ok_or_else(|| Error::Rejected(server_error(&r["notCreated"], "c")))?
        }
    };
    let mut list = fetch(s, account, &[id]).await?;
    let contact = list.pop().ok_or_else(|| Error::Rejected("Kontak tidak ditemukan setelah disimpan".into()))?;
    db(store).upsert_contacts(&[contact.clone()]).map_err(Error::Rejected)?;
    Ok(contact)
}

/// Hapus kontak di server lalu di cache.
pub async fn delete(s: &Session, store: &Db, account: &str, id: &str) -> Result<(), Error> {
    let r = s.call("ContactCard/set", json!({ "accountId": account, "destroy": [id] })).await?;
    // Sudah dihapus dari perangkat lain atau pada percobaan sebelumnya.
    if !r["notDestroyed"].as_object().is_none_or(|m| m.values().all(|e| e["type"] == "notFound")) {
        return Err(Error::Rejected(server_error(&r["notDestroyed"], id)));
    }
    db(store).delete_contacts(&[id.to_string()]).map_err(Error::Rejected)?;
    Ok(())
}

/// Ambil `type` dan `description` dari jawaban `notCreated`/`notUpdated`/`notDestroyed`.
pub(crate) fn server_error(v: &Value, key: &str) -> String {
    let entry = v.get(key).cloned().unwrap_or(Value::Null);
    let kind = entry["type"].as_str().unwrap_or("error");
    let detail = entry["description"].as_str().unwrap_or("");
    if detail.is_empty() {
        format!("Server menolak ({kind})")
    } else {
        format!("Server menolak ({kind}): {detail}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str, emails: &[(&str, Option<&str>)]) -> ContactInput {
        ContactInput {
            id: None,
            name: name.to_string(),
            emails: emails
                .iter()
                .map(|(v, l)| Labeled { value: v.to_string(), label: l.map(str::to_string) })
                .collect(),
            phones: vec![],
            organization: String::new(),
            ..Default::default()
        }
    }

    #[test]
    fn nama_dari_full() {
        let v = json!({ "id": "1", "name": { "full": "Budi Santoso" } });
        assert_eq!(parse_contact(&v).name, "Budi Santoso");
    }

    #[test]
    fn nama_dari_components() {
        let v = json!({ "id": "1", "name": { "components": [
            { "kind": "given", "value": "Budi" },
            { "kind": "surname", "value": "Santoso" }
        ] } });
        assert_eq!(parse_contact(&v).name, "Budi Santoso");
    }

    #[test]
    fn nama_kosong_memakai_email_pertama() {
        let v = json!({ "id": "1", "emails": { "e1": { "address": "budi@contoh.test" } } });
        assert_eq!(parse_contact(&v).name, "budi@contoh.test");
    }

    #[test]
    fn tanpa_nama_dan_email_menghasilkan_nama_kosong() {
        assert_eq!(parse_contact(&json!({ "id": "1" })).name, "");
    }

    #[test]
    fn label_email_telepon_organisasi_dan_buku() {
        let v = json!({
            "id": "b1",
            "addressBookIds": { "b": true },
            "emails": { "e1": { "address": "budi@contoh.test", "contexts": { "work": true } } },
            "phones": { "p1": { "number": "+62 812 0000 0000" } },
            "organizations": { "o1": { "name": "PT Contoh" } }
        });
        let c = parse_contact(&v);
        assert_eq!(c.emails, vec![Labeled { value: "budi@contoh.test".into(), label: Some("work".into()) }]);
        assert_eq!(c.phones, vec![Labeled { value: "+62 812 0000 0000".into(), label: None }]);
        assert_eq!(c.organization, "PT Contoh");
        assert_eq!(c.address_book_id, "b");
    }

    #[test]
    fn build_create_memuat_bentuk_yang_benar() {
        let card = build_create(&input("Budi", &[("budi@contoh.test", Some("work")), ("b2@contoh.test", None)]), "b");
        assert_eq!(card["@type"], "Card");
        assert_eq!(card["version"], "1.0");
        assert_eq!(card["addressBookIds"]["b"], true);
        assert_eq!(card["name"]["full"], "Budi");
        assert_eq!(card["emails"]["e1"]["address"], "budi@contoh.test");
        assert_eq!(card["emails"]["e1"]["contexts"]["work"], true);
        assert_eq!(card["emails"]["e2"]["address"], "b2@contoh.test");
        assert!(!card.to_string().contains("\"p1\""), "tanpa telepon");
    }

    #[test]
    fn build_patch_tanpa_identitas_dan_buku() {
        let mut i = input("Budi", &[("budi@contoh.test", None)]);
        i.id = Some("x".into());
        let patch = build_patch(&json!({ "id": "x", "uid": "u" }), &Contact::default(), &i);
        assert!(patch.get("uid").is_none());
        assert!(patch.get("id").is_none());
        assert!(patch.get("addressBookIds").is_none());
        assert_eq!(patch["name"]["full"], "Budi");
        assert_eq!(patch["emails"]["e1"]["address"], "budi@contoh.test");
    }

    #[test]
    fn hanya_yang_diubah_yang_dikirim() {
        let raw = json!({
            "id": "x", "name": { "full": "Budi", "components": [{ "kind": "given", "value": "Budi" }] },
            "emails": { "a": { "address": "a@x.test", "contexts": { "work": true }, "pref": 1 }, "b": { "address": "b@x.test", "label": "Lama" } },
            "phones": { "t": { "number": "021", "features": { "fax": true } } },
            "organizations": { "o1": { "name": "PT Contoh", "units": [{ "name": "IT" }] }, "o2": { "name": "PT Lain" } }
        });
        let before = parse_contact(&raw);
        let same = ContactInput { id: Some("x".into()), name: before.name.clone(), emails: before.emails.clone(), phones: before.phones.clone(), organization: before.organization.clone(), kind: "individual".into(), members: vec![] };
        assert_eq!(build_patch(&raw, &before, &same), json!({}));

        // Telepon ditambah: yang lama tetap utuh, email dan nama tidak ikut.
        let mut i = same.clone();
        i.phones.push(Labeled { value: "0812".into(), label: Some("private".into()) });
        assert_eq!(build_patch(&raw, &before, &i), json!({ "phones": { "t": { "number": "021", "features": { "fax": true } }, "p1": { "number": "0812", "contexts": { "private": true } } } }));

        // Isi diganti di baris yang sama, dan satu dihapus.
        let mut i = same.clone();
        i.emails = vec![Labeled { value: "baru@x.test".into(), label: Some("private".into()) }];
        assert_eq!(build_patch(&raw, &before, &i), json!({ "emails": { "a": { "address": "baru@x.test", "contexts": { "private": true }, "pref": 1 } } }));

        // Organisasi lain dan bagian dalamnya tetap.
        let mut i = same.clone();
        i.organization = "PT Baru".into();
        assert_eq!(build_patch(&raw, &before, &i), json!({ "organizations": { "o1": { "name": "PT Baru", "units": [{ "name": "IT" }] }, "o2": { "name": "PT Lain" } } }));

        // Email yang ditambah dari perangkat lain sesudah kontak dibuka tidak terhapus.
        let mut now = raw.clone();
        now["emails"]["c"] = json!({ "address": "c@x.test" });
        let mut i = same;
        i.emails.remove(1);
        let p = build_patch(&now, &before, &i);
        assert_eq!(p["emails"].as_object().unwrap().keys().collect::<Vec<_>>(), ["a", "c"]);
        // Percobaan ulang sesudah tersimpan tidak menggandakan.
        let mut i = i.clone();
        i.emails.push(Labeled { value: "c@x.test".into(), label: None });
        assert_eq!(build_patch(&now, &before, &i)["emails"].as_object().unwrap().len(), 2);
        // Baris bergeser sekaligus ganti label: isi yang sama tetap berpasangan.
        i.emails = vec![Labeled { value: "b@x.test".into(), label: Some("work".into()) }, Labeled { value: "d@x.test".into(), label: None }];
        let p = build_patch(&raw, &before, &i);
        assert_eq!(p["emails"]["b"], json!({ "address": "b@x.test", "label": "Lama", "contexts": { "work": true } }));
        assert!(p["emails"].get("a").is_none() && p["emails"].to_string().contains("d@x.test"), "{p}");
    }

    #[test]
    fn validasi_isian() {
        assert!(validate(&input("", &[])).is_err());
        assert!(validate(&input("Budi", &[])).is_ok());
        assert!(validate(&input("", &[("budi@contoh.test", None)])).is_ok());
        for buruk in ["a@@b", "a b@c.d", "@x.test", "x@", "tanpa-at"] {
            assert!(validate(&input("Budi", &[(buruk, None)])).is_err(), "{buruk}");
        }
        let banyak: Vec<(&str, Option<&str>)> = (0..21).map(|_| ("a@b.test", None)).collect();
        assert!(validate(&input("Budi", &banyak)).is_err());
        assert!(validate(&input(&"x".repeat(201), &[])).is_err());
    }

    #[test]
    fn urutan_nama_kosong_paling_akhir() {
        let mut names = vec!["sari", "", "Budi", "  "];
        names.sort_by_key(|n| sort_key(n));
        assert_eq!(names[0], "Budi");
        assert_eq!(names[1], "sari");
        assert_eq!(names[2], "");
    }

    #[test]
    fn baris_kosong_dilewati_saat_membangun_kartu() {
        let card = build_create(&input("Budi", &[("", None), ("budi@contoh.test", None)]), "b");
        assert!(card["emails"].get("e2").is_none(), "hanya satu baris dipakai");
        assert_eq!(card["emails"]["e1"]["address"], "budi@contoh.test");
    }

    #[test]
    fn grup_dibaca_dan_dibangun() {
        let v = json!({ "id": "g1", "kind": "group", "name": { "full": "Tim Proyek" }, "members": { "u2": true, "u1": true } });
        let c = parse_contact(&v);
        assert_eq!(c.kind, "group");
        assert_eq!(c.members, ["u1", "u2"]);
        assert_eq!(parse_contact(&json!({ "id": "x" })).kind, "individual");

        let g = ContactInput { name: "Tim".into(), kind: "group".into(), members: vec!["u1".into(), " ".into()], ..Default::default() };
        let card = build_create(&g, "b");
        assert_eq!(card["kind"], "group");
        assert_eq!(card["members"], json!({ "u1": true }));
        assert!(card.get("emails").is_none());
        // Anggota yang ditambah dari perangkat lain tidak ikut terbuang.
        let raw = json!({ "id": "g1", "name": { "full": "Tim" }, "members": { "u2": true, "u9": true } });
        let before = Contact { name: "Tim".into(), kind: "group".into(), members: vec!["u2".into()], ..Default::default() };
        assert_eq!(build_patch(&raw, &before, &g), json!({ "members": { "u1": true, "u9": true } }));
    }

    #[test]
    fn validasi_grup() {
        let mut g = ContactInput { name: "".into(), kind: "group".into(), ..Default::default() };
        assert!(validate(&g).is_err());
        g.name = "Tim".into();
        assert!(validate(&g).is_ok());
        g.members = (0..501).map(|n| n.to_string()).collect();
        assert!(validate(&g).is_err());
        let aneh = ContactInput { name: "X".into(), kind: "robot".into(), ..Default::default() };
        assert!(validate(&aneh).is_err());
    }
}
