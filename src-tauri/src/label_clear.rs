//! Menghapus label sampai tuntas: keyword-nya dilepas dari semua email, di server dan di cache.
use crate::account::Active;
use crate::jmap::Error;
use crate::label_rules::{self, LabelUse};
use crate::store::Store;
use serde_json::{json, Value};
use std::collections::HashSet;

/// Email per permintaan bila server mengizinkan lebih.
const PAGE: usize = 500;
/// Aksi antrean IMAP: lepas satu keyword di semua folder.
pub const CLEAR: &str = "label_clear";

fn db(a: &Active) -> std::sync::MutexGuard<'_, Store> {
    a.db.lock().unwrap_or_else(|p| p.into_inner())
}

pub fn keyword(slug: &str) -> String {
    format!("$label-{slug}")
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

/// Lepas `key` dari semua email di server JMAP. Email yang sudah pernah dicoba tidak dikirim lagi, jadi selalu selesai
/// walau server menolak sebagian atau terus mengembalikan id yang sama.
pub async fn on_server<F: Future<Output = Result<Value, Error>>>(call: impl Fn(&'static str, Value) -> F, key: &str, max: usize) -> Result<(), String> {
    let max = max.clamp(1, PAGE);
    let mut tried: HashSet<String> = HashSet::new();
    let mut reason = String::new();
    loop {
        let (mut left, mut progress): (Vec<String>, bool) = (Vec::new(), false);
        // Posisi hanya maju melewati email yang macet: yang berhasil keluar sendiri dari hasil pencarian.
        loop {
            let sort = json!([{ "property": "receivedAt", "isAscending": false }]);
            let page = ids(&call("Email/query", json!({ "filter": { "hasKeyword": key }, "sort": sort, "position": left.len(), "limit": max })).await?["ids"]);
            if page.is_empty() {
                break;
            }
            let fresh: Vec<&String> = page.iter().filter(|id| !tried.contains(*id)).take(max).collect();
            if fresh.is_empty() {
                left.extend(page);
                continue;
            }
            let patch = json!({ format!("keywords/{key}"): Value::Null });
            let update: serde_json::Map<String, Value> = fresh.iter().map(|id| (id.to_string(), patch.clone())).collect();
            let r = call("Email/set", json!({ "update": update })).await?;
            for e in r["notUpdated"].as_object().into_iter().flat_map(|m| m.values()).filter(|e| e["type"] != json!("notFound")) {
                let text = e["description"].as_str().filter(|d| !d.is_empty()).or_else(|| e["type"].as_str());
                reason = text.unwrap_or("error").to_string();
            }
            tried.extend(update.into_iter().map(|(id, _)| id));
            progress = true;
        }
        if left.is_empty() {
            return Ok(());
        }
        // Isi halaman bisa bergeser selama ada yang dilepas: ulangi sampai satu putaran penuh tanpa email baru.
        if progress {
            continue;
        }
        let stuck = still_labeled(&call, &left, key, max).await?;
        if stuck == 0 {
            return Ok(());
        }
        let reason = if reason.is_empty() { "error" } else { &reason };
        return Err(format!("Label belum dihapus: {stuck} email ditolak server ({reason}). Coba lagi."));
    }
}

/// Indeks pencarian server bisa tertinggal, jadi sisanya dipastikan dari emailnya sendiri.
async fn still_labeled<F: Future<Output = Result<Value, Error>>>(call: &impl Fn(&'static str, Value) -> F, list: &[String], key: &str, max: usize) -> Result<usize, String> {
    let mut n = 0;
    for chunk in list.chunks(max) {
        let r = call("Email/get", json!({ "ids": chunk, "properties": ["id", "keywords"] })).await?;
        n += r["list"].as_array().into_iter().flatten().filter(|m| m["keywords"][key] == json!(true)).count();
    }
    Ok(n)
}

/// Akun JMAP: setelah server bersih, cache dan aksi label yang masih antre ikut dibersihkan.
fn forget(st: &mut Store, slug: &str) -> Result<(), String> {
    for op in st.ops()?.iter().filter(|o| o.kind == "label" && o.payload["label"] == json!(slug)) {
        st.delete_op(op.id)?;
    }
    st.clear_keyword(&keyword(slug)).map(|_| ())
}

/// Akun lain: cache dibersihkan dan perubahannya diantrekan.
fn queue(st: &mut Store, slug: &str, imap: bool) -> Result<(), String> {
    // Server IMAP juga menyimpan label di email lama yang belum pernah dimuat ke komputer ini.
    // Diantrekan paling dulu, supaya label baru dengan nama yang sama tidak ikut terhapus.
    if imap {
        st.push_op(CLEAR, &json!({ "label": slug }))?;
    }
    crate::labels::remove_from_emails(st, slug)
}

/// Hapus satu label. Definisinya dibuang paling akhir: kalau ada yang gagal, labelnya masih ada dan bisa dicoba lagi.
/// Aturan lebih dulu dari email: kalau gagal belum ada yang berubah, dan email baru tidak lagi diberi label ini.
pub async fn delete(a: &Active, slug: &str) -> Result<LabelUse, String> {
    // Antrean yang sedang dikirim bisa memasang label ini lagi di belakang kita. Akun lain memakai antrean itu sendiri.
    let _busy = if a.mail().is_none() { Some(a.busy.lock().await) } else { None };
    let changed = label_rules::remove(a, slug).await?;
    emails(a, slug).await.map_err(|e| if changed.rules.is_empty() { e } else { format!("{e} Aturan yang memakai label ini sudah diperbarui.") })?;
    let mut list = crate::commands::labels_of(a);
    list.retain(|l| l.id != slug);
    crate::commands::write_labels(a, &list)?;
    Ok(changed)
}

async fn emails(a: &Active, slug: &str) -> Result<(), String> {
    if a.mail().is_some() {
        return queue(&mut db(a), slug, a.is_imap());
    }
    let s = a.session().await?;
    on_server(|m, args| s.call(m, args), &keyword(slug), s.max_set()).await?;
    forget(&mut db(a), slug)
}

#[cfg(test)]
#[path = "label_clear_tests.rs"]
mod tests;
