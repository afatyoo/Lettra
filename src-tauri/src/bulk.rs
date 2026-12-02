//! Aksi massal untuk banyak email sekaligus.

use crate::ops;
use crate::store::Store;
use serde_json::json;

/// Jumlah id yang diproses per permintaan ke server.
pub const CHUNK: usize = 100;
/// Batas jumlah email dalam satu aksi massal.
pub const MAX_IDS: usize = 500;

/// Pecah daftar id menjadi potongan berukuran tetap.
pub fn chunk_ids(ids: &[String], size: usize) -> Vec<Vec<String>> {
    if size == 0 {
        return Vec::new();
    }
    ids.chunks(size).map(|c| c.to_vec()).collect()
}

/// Periksa permintaan aksi massal sebelum dijalankan.
pub fn validate_bulk(kind: &str, ids: &[String], mailbox: Option<&str>) -> Result<(), String> {
    if !["flag", "seen", "move", "destroy"].contains(&kind) {
        return Err("Aksi tidak valid".into());
    }
    if ids.is_empty() {
        return Err("Tidak ada email yang dipilih".into());
    }
    if ids.len() > MAX_IDS {
        return Err(format!("Paling banyak {MAX_IDS} email sekali aksi"));
    }
    if ids.iter().any(|id| id.trim().is_empty()) {
        return Err("Ada email tanpa id".into());
    }
    if kind == "move" && mailbox.map(str::trim).filter(|m| !m.is_empty()).is_none() {
        return Err("Pilih folder tujuan".into());
    }
    Ok(())
}

/// Terapkan aksi ke cache lalu ke antrean, untuk semua id.
pub fn apply_bulk_local(store: &mut Store, kind: &str, ids: &[String], value: Option<bool>, mailbox: Option<&str>) -> Result<(), String> {
    for id in ids {
        let payload = json!({ "id": id, "value": value, "mailbox": mailbox });
        ops::apply_local(store, kind, &payload)?;
        store.push_op(kind, &payload)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Email, Store};

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn potongan_kosong_dan_tepat_dan_bersisa() {
        assert!(chunk_ids(&[], 2).is_empty());
        assert_eq!(chunk_ids(&ids(&["a", "b", "c", "d"]), 2), vec![ids(&["a", "b"]), ids(&["c", "d"])]);
        assert_eq!(chunk_ids(&ids(&["a", "b", "c"]), 2), vec![ids(&["a", "b"]), ids(&["c"])]);
    }

    #[test]
    fn validasi_aksi_massal() {
        assert!(validate_bulk("flag", &ids(&["a"]), None).is_ok());
        assert!(validate_bulk("seen", &ids(&["a"]), None).is_ok());
        assert!(validate_bulk("destroy", &ids(&["a"]), None).is_ok());
        assert!(validate_bulk("move", &ids(&["a"]), Some("arsip")).is_ok());

        assert!(validate_bulk("flag", &[], None).is_err());
        assert!(validate_bulk("flag", &ids(&[""]), None).is_err());
        assert!(validate_bulk("hapus", &ids(&["a"]), None).is_err());
        assert!(validate_bulk("move", &ids(&["a"]), None).is_err());
        assert!(validate_bulk("move", &ids(&["a"]), Some("  ")).is_err());
        let banyak: Vec<String> = (0..501).map(|i| format!("e{i}")).collect();
        assert!(validate_bulk("flag", &banyak, None).is_err());
    }

    fn email(id: &str) -> Email {
        Email { id: id.into(), received_at: "2026-12-01T00:00:00Z".into(), mailbox_ids: vec!["inbox".into()], unread: true, ..Default::default() }
    }

    #[test]
    fn aksi_massal_mengubah_cache_dan_antrean() {
        let mut store = Store::memory().unwrap();
        store.upsert_emails(&[email("a"), email("b"), email("c")]).unwrap();

        apply_bulk_local(&mut store, "seen", &ids(&["a", "b"]), Some(true), None).unwrap();
        let semua = store.emails_in("inbox", 10).unwrap();
        let belum: Vec<_> = semua.iter().filter(|m| m.unread).map(|m| m.id.clone()).collect();
        assert_eq!(belum, ["c"]);
        assert_eq!(store.ops().unwrap().len(), 2);

        apply_bulk_local(&mut store, "move", &ids(&["a", "b", "c"]), None, Some("arsip")).unwrap();
        assert_eq!(store.emails_in("arsip", 10).unwrap().len(), 3);
        assert!(store.emails_in("inbox", 10).unwrap().is_empty());
        assert_eq!(store.ops().unwrap().len(), 5);
    }
}
