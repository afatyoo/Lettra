use super::*;

const ME: &str = "saya@contoh.test";

fn t(s: &str) -> DateTime<Utc> {
    time(s).unwrap()
}

fn now() -> DateTime<Utc> {
    t("2026-12-20T03:00:00Z")
}

fn st() -> Store {
    Store::memory().unwrap()
}

fn baru(st: &Store, judul: &str) -> Task {
    save_task(st, Task { title: judul.into(), ..Default::default() }, ME, now(), false).unwrap()
}

fn set(ids: &[&str]) -> HashSet<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

fn pesan(uid: &str, judul: &str, updated: &str) -> Vec<u8> {
    let t = Task { uid: uid.into(), title: judul.into(), priority: "normal".into(), status: "todo".into(), created: updated.into(), updated: updated.into(), ..Default::default() };
    tasks::build_message(&t, ME)
}

fn terima(st: &Store, uid: &str, judul: &str, updated: &str, id: &str, ids: &[&str]) {
    let raw = pesan(uid, judul, updated);
    let p = parse(Kind::Tasks, &raw, id).unwrap();
    absorb(st, Kind::Tasks, p, id, &raw, &set(ids), "F", ME).unwrap();
}

fn judul(st: &Store) -> Vec<String> {
    live_tasks(st).unwrap().into_iter().map(|t| t.title).collect()
}

#[test]
fn simpan_baru_lalu_ubah_tetap_satu_baris_dan_waktunya_selalu_naik() {
    let st = st();
    let a = baru(&st, " Bayar listrik ");
    assert_eq!((a.title.as_str(), a.status.as_str(), a.priority.as_str()), ("Bayar listrik", "todo", "normal"));
    let b = save_task(&st, Task { title: "Bayar air".into(), ..a.clone() }, ME, now(), false).unwrap();
    assert!(time(&b.updated) > time(&a.updated));
    assert_eq!(b.created, a.created);
    let rows = st.pim_rows("tasks").unwrap();
    assert_eq!((rows.len(), rows[0].dirty), (1, 2));
}

#[test]
fn perubahan_saat_sedang_dikirim_tetap_menunggu() {
    let st = st();
    let a = baru(&st, "satu");
    save_task(&st, Task { title: "dua".into(), ..a.clone() }, ME, now(), false).unwrap();
    uploaded(&st, Kind::Tasks, &a.uid, 1, "s1", "F").unwrap();
    let r = st.pim_row("tasks", &a.uid).unwrap().unwrap();
    assert_eq!((r.dirty, r.server_id.as_str()), (2, "s1"));
    uploaded(&st, Kind::Tasks, &a.uid, 2, "s2", "F").unwrap();
    let r = st.pim_row("tasks", &a.uid).unwrap().unwrap();
    assert_eq!((r.dirty, r.server_id.as_str(), r.stale), (0, "s2", vec!["s1".to_string()]));
    assert_eq!(judul(&st), ["dua"]);
}

#[test]
fn id_yang_sama_setelah_unggah_tidak_pernah_dihapus() {
    let st = st();
    let a = baru(&st, "satu");
    uploaded(&st, Kind::Tasks, &a.uid, 1, "s1", "F").unwrap();
    save_task(&st, a.clone(), ME, now(), false).unwrap();
    uploaded(&st, Kind::Tasks, &a.uid, 1, "s1", "F").unwrap();
    assert!(st.pim_row("tasks", &a.uid).unwrap().unwrap().stale.is_empty());
}

#[test]
fn dihapus_saat_sedang_dikirim_tetap_terhapus() {
    let st = st();
    let a = baru(&st, "satu");
    delete_local(&st, Kind::Tasks, &a.uid, now(), false).unwrap();
    uploaded(&st, Kind::Tasks, &a.uid, 1, "s1", "F").unwrap();
    let r = st.pim_row("tasks", &a.uid).unwrap().unwrap();
    assert!(r.deleted && r.dirty > 0 && r.server_id == "s1");
    assert!(judul(&st).is_empty());
    // Pesan yang sama datang lagi dari server: tidak muncul kembali.
    terima(&st, &a.uid, "satu", &a.updated, "s9", &["s1", "s9"]);
    assert!(judul(&st).is_empty());
    assert_eq!(st.pim_row("tasks", &a.uid).unwrap().unwrap().stale, ["s9"]);
}

#[test]
fn salinan_kembar_yang_terbaru_menang_apa_pun_urutannya() {
    for balik in [false, true] {
        let st = st();
        let mut p = [("lama", "2026-12-01T00:00:00Z", "a"), ("baru", "2026-12-02T00:00:00Z", "b")];
        if balik {
            p.reverse();
        }
        for (j, u, id) in p {
            terima(&st, "U", j, u, id, &["a", "b"]);
        }
        let r = st.pim_row("tasks", "U").unwrap().unwrap();
        assert_eq!((judul(&st), r.server_id.as_str(), r.stale), (vec!["baru".to_string()], "b", vec!["a".to_string()]));
    }
}

#[test]
fn waktu_sama_hasilnya_sama_di_semua_perangkat() {
    for urut in [["a", "b"], ["b", "a"]] {
        let st = st();
        for id in urut {
            terima(&st, "U", id, "2026-12-01T00:00:00Z", id, &["a", "b"]);
        }
        assert_eq!(st.pim_row("tasks", "U").unwrap().unwrap().server_id, "b");
    }
}

#[test]
fn perubahan_lokal_kalah_hanya_oleh_yang_lebih_baru() {
    let st = st();
    let a = baru(&st, "lokal");
    terima(&st, &a.uid, "lama", "2026-12-01T00:00:00Z", "x", &["x"]);
    // Versi lama dari perangkat lain yang belum pernah terlihat juga ketikan sungguhan: disimpan sebagai salinan.
    let mut j = judul(&st);
    j.sort();
    assert_eq!(j, ["lama (konflik)", "lokal"]);
    terima(&st, &a.uid, "lebih baru", "2026-12-21T00:00:00Z", "y", &["x", "y"]);
    let mut j = judul(&st);
    j.sort();
    // Ketikan lokal yang kalah disimpan sebagai salinan.
    assert_eq!(j, ["lama (konflik)", "lebih baru", "lokal (konflik)"]);
    assert_eq!(st.pim_row("tasks", &a.uid).unwrap().unwrap().dirty, 0);
}

#[test]
fn id_server_berganti_semua_tanpa_menghapus_apa_pun() {
    let st = st();
    terima(&st, "U", "satu", "2026-12-01T00:00:00Z", "9:1", &["9:1"]);
    terima(&st, "U", "satu", "2026-12-01T00:00:00Z", "10:1", &["10:1"]);
    prune(&st, Kind::Tasks, "F", &set(&["10:1"])).unwrap();
    let r = st.pim_row("tasks", "U").unwrap().unwrap();
    assert_eq!((r.server_id.as_str(), r.stale.len()), ("10:1", 0));
}

#[test]
fn dihapus_di_perangkat_lain_ikut_hilang_kecuali_ada_perubahan_lokal() {
    let st = st();
    terima(&st, "A", "a", "2026-12-01T00:00:00Z", "1", &["1", "2"]);
    terima(&st, "B", "b", "2026-12-01T00:00:00Z", "2", &["1", "2"]);
    let b = live_tasks(&st).unwrap().into_iter().find(|t| t.uid == "B").unwrap();
    save_task(&st, Task { title: "b2".into(), ..b }, ME, now(), false).unwrap();
    let c = baru(&st, "belum terkirim");
    prune(&st, Kind::Tasks, "F", &set(&[])).unwrap();
    let mut sisa = judul(&st);
    sisa.sort();
    assert_eq!(sisa, ["b2".to_string(), c.title]);
}

#[test]
fn tugas_berulang_membuat_berikutnya_sekali_dan_bisa_dibatalkan() {
    let st = st();
    let rule = crate::calendar::Rule { frequency: "weekly".into(), interval: 1, ..Default::default() };
    let a = save_task(&st, Task { title: "Laporan".into(), due: Some("2026-12-21".into()), rule: Some(rule), ..Default::default() }, ME, now(), false).unwrap();
    save_task(&st, Task { title: "Kumpulkan angka".into(), parent: Some(a.uid.clone()), ..Default::default() }, ME, now(), false).unwrap();
    for _ in 0..2 {
        toggle(&st, &a.uid, true, ME, now(), false).unwrap();
        let all = live_tasks(&st).unwrap();
        let next: Vec<&Task> = all.iter().filter(|t| t.status != "done" && t.parent.is_none()).collect();
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].due.as_deref(), Some("2026-12-28"));
        assert_eq!(all.iter().filter(|t| t.parent.as_deref() == Some(next[0].uid.as_str())).count(), 1);
        toggle(&st, &a.uid, false, ME, now(), false).unwrap();
        assert_eq!(live_tasks(&st).unwrap().len(), 2);
    }
}

#[test]
fn batal_centang_tidak_membuang_subtugas_berikutnya_yang_sudah_disentuh() {
    let rule = crate::calendar::Rule { frequency: "weekly".into(), interval: 1, ..Default::default() };
    for ubah in [false, true] {
        let st = st();
        let a = save_task(&st, Task { title: "Laporan".into(), due: Some("2026-12-21".into()), rule: Some(rule.clone()), ..Default::default() }, ME, now(), false).unwrap();
        save_task(&st, Task { title: "Kumpulkan angka".into(), parent: Some(a.uid.clone()), ..Default::default() }, ME, now(), false).unwrap();
        toggle(&st, &a.uid, true, ME, now(), false).unwrap();
        let all = live_tasks(&st).unwrap();
        let next = all.iter().find(|t| t.status != "done" && t.parent.is_none()).unwrap().clone();
        let baru = if ubah {
            let c = all.iter().find(|t| t.parent.as_deref() == Some(next.uid.as_str())).unwrap().clone();
            save_task(&st, Task { title: "Angka Januari".into(), ..c }, ME, now(), false).unwrap()
        } else {
            save_task(&st, Task { title: "Subtugas baru".into(), parent: Some(next.uid.clone()), ..Default::default() }, ME, now(), false).unwrap()
        };
        toggle(&st, &a.uid, false, ME, now(), false).unwrap();
        let sisa = live_tasks(&st).unwrap();
        assert!(sisa.iter().any(|t| t.uid == next.uid) && sisa.iter().any(|t| t.uid == baru.uid));
    }
}

#[test]
fn tugas_yang_berubah_di_tempat_lain_tidak_ditimpa_isi_lama() {
    let st = st();
    let a = baru(&st, "satu");
    let b = save_task(&st, Task { notes: "dari tempat lain".into(), ..a.clone() }, ME, now(), false).unwrap();
    // Versi lama ditolak dan tidak mengubah apa pun.
    assert_eq!(save_task(&st, Task { title: "dua".into(), ..a.clone() }, ME, now(), false).unwrap_err(), CHANGED);
    assert_eq!(live_tasks(&st).unwrap()[0].notes, "dari tempat lain");
    // Simpanan beruntun yang memakai jawaban sebelumnya selalu diterima, begitu juga tanpa `updated`.
    let c = save_task(&st, Task { title: "dua".into(), ..b }, ME, now(), false).unwrap();
    let d = save_task(&st, Task { title: "tiga".into(), ..c }, ME, now(), false).unwrap();
    save_task(&st, Task { title: "empat".into(), updated: String::new(), ..d }, ME, now(), false).unwrap();
    assert_eq!(judul(&st), ["empat"]);
}

#[test]
fn pop3_hanya_lokal() {
    let st = st();
    let a = save_task(&st, Task { title: "x".into(), ..Default::default() }, ME, now(), true).unwrap();
    assert_eq!(st.pim_rows("tasks").unwrap()[0].dirty, 0);
    delete_local(&st, Kind::Tasks, &a.uid, now(), true).unwrap();
    assert!(st.pim_rows("tasks").unwrap().is_empty());
}

#[test]
fn catatan_disimpan_dibaca_lagi_dan_label_diganti_tanpa_kehilangan_lampiran() {
    let st = st();
    let file = notes::NoteFile { name: "a.txt".into(), mime: "text/plain".into(), size: 3, cid: None, data: Some("YWJj".into()) };
    let input = NoteInput { uid: None, html: "<p>Ide</p>".into(), labels: vec!["Kerja".into(), "Lain".into()], pinned: true, files: vec![file], base: None };
    let n = save_note(&st, input, ME, now(), false).unwrap();
    assert_eq!(n.title, "Ide");
    assert!(n.files[0].data.is_none());
    rename_label(&st, "Kerja", "Lain", ME, now(), false).unwrap();
    let full = full_note(&st, &n.uid).unwrap();
    assert_eq!((full.labels, full.pinned, full.created), (vec!["Lain".to_string()], true, n.created));
    assert_eq!(full.files[0].data.as_deref(), Some("YWJj"));
    rename_label(&st, "Lain", "", ME, now(), false).unwrap();
    assert!(full_note(&st, &n.uid).unwrap().labels.is_empty());
}

#[test]
fn item_yang_tidak_ada_tidak_dibuat_diam_diam() {
    let st = st();
    assert!(save_task(&st, Task { uid: "hilang".into(), title: "x".into(), ..Default::default() }, ME, now(), false).is_err());
    assert!(save_note(&st, NoteInput { uid: Some("hilang".into()), html: "x".into(), labels: vec![], pinned: false, files: vec![], base: None }, ME, now(), false).is_err());
}

#[test]
fn catatan_yang_sudah_berubah_di_tempat_lain_tidak_ditimpa() {
    let st = st();
    let n = save_note(&st, NoteInput { html: "<p>a</p>".into(), ..Default::default() }, ME, now(), false).unwrap();
    let lama = n.updated.clone();
    save_note(&st, NoteInput { uid: Some(n.uid.clone()), html: "<p>b</p>".into(), base: Some(lama.clone()), ..Default::default() }, ME, now(), false).unwrap();
    let e = save_note(&st, NoteInput { uid: Some(n.uid.clone()), html: "<p>c</p>".into(), base: Some(lama), ..Default::default() }, ME, now(), false).unwrap_err();
    assert!(e.contains("perangkat lain"));
}

#[test]
fn folder_berganti_item_dikirim_ulang_bukan_dibuang() {
    let st = st();
    terima(&st, "A", "a", "2026-12-01T00:00:00Z", "1", &["1"]);
    terima(&st, "B", "b", "2026-12-01T00:00:00Z", "2", &["1", "2"]);
    delete_local(&st, Kind::Tasks, "B", now(), false).unwrap();
    // Folder baru berisi satu item lain saja.
    let resend = prune(&st, Kind::Tasks, "BARU", &set(&["9"])).unwrap();
    assert!(resend);
    let a = st.pim_row("tasks", "A").unwrap().unwrap();
    assert!(a.dirty > 0 && a.server_id.is_empty() && a.stale.is_empty());
    // Tanda hapus tetap ada, jadi salinan lama yang muncul lagi tidak menghidupkannya.
    assert!(st.pim_row("tasks", "B").unwrap().unwrap().deleted);
    assert_eq!(judul(&st), ["a"]);
    // Unggah ke folder baru tidak menandai id lama di folder lama untuk dihapus.
    uploaded(&st, Kind::Tasks, "A", a.dirty, "n1", "BARU").unwrap();
    assert!(st.pim_row("tasks", "A").unwrap().unwrap().stale.is_empty());
}

#[test]
fn penanda_dikenali_di_kepala_pesan_saja() {
    assert!(pim_folder::marked(Kind::Tasks, b"Subject: x\r\nX-Lettra-Type: task\r\n\r\nisi"));
    assert!(!pim_folder::marked(Kind::Tasks, b"Subject: x\r\n\r\nX-Lettra-Type: task"));
    assert!(pim_folder::marked(Kind::Notes, b"x-uniform-type-identifier:  com.apple.mail-note\n\nx"));
}

fn impor(judul: &str, due: Option<&str>) -> Task {
    Task { title: judul.into(), due: due.map(str::to_string), created: "2020-01-01T00:00:00Z".into(), updated: "2021-02-03T04:05:06Z".into(), ..Default::default() }
}

#[test]
fn impor_tugas_massal_menjaga_waktu_asli_dan_melewati_duplikat() {
    let st = st();
    baru(&st, "Bayar listrik");
    let list = vec![
        impor("bayar  LISTRIK", None),
        impor("Laporan", Some("2026-01-15")),
        impor("laporan", Some("2026-01-15")),
        impor("Laporan", Some("2026-02-15")),
        impor("", None),
    ];
    let r = import_tasks_in(&st, list, ME, now(), false).unwrap();
    assert_eq!((r.saved, r.duplicates, r.failed), (2, 2, 1));
    assert_eq!(r.error.as_deref(), Some("Judul tugas harus diisi"));
    let all = live_tasks(&st).unwrap();
    let lap = all.iter().find(|t| t.title == "Laporan" && t.due.as_deref() == Some("2026-01-15")).unwrap();
    assert_eq!((lap.created.as_str(), lap.updated.as_str()), ("2020-01-01T00:00:00Z", "2021-02-03T04:05:06Z"));
    let row = st.pim_row("tasks", &lap.uid).unwrap().unwrap();
    assert_eq!(row.dirty, 1);
    // Pesan yang tersimpan terbaca ulang dengan isi yang sama.
    let back = tasks::parse_message(&st.pim_raw("tasks", &lap.uid).unwrap().unwrap(), "x").unwrap();
    assert_eq!((back.title.as_str(), back.due.as_deref(), back.created.as_str()), ("Laporan", Some("2026-01-15"), "2020-01-01T00:00:00Z"));
    // Impor ulang: semuanya duplikat.
    let again = import_tasks_in(&st, vec![impor("Laporan", Some("2026-01-15"))], ME, now(), false).unwrap();
    assert_eq!((again.saved, again.duplicates), (0, 1));
}

#[test]
fn impor_massal_pop3_langsung_bersih() {
    let st = st();
    import_tasks_in(&st, vec![impor("Lokal", None)], ME, now(), true).unwrap();
    assert_eq!(st.pim_rows("tasks").unwrap()[0].dirty, 0);
}

#[test]
fn impor_catatan_massal_melewati_teks_yang_sama() {
    use crate::pst_items::NoteImport;
    let st = st();
    let n = |html: &str| NoteImport {
        input: NoteInput { html: html.into(), labels: vec!["Rumah".into()], ..Default::default() },
        created: "2024-05-01T00:00:00Z".into(),
        updated: "2024-06-01T00:00:00Z".into(),
    };
    let r = import_notes_in(&st, vec![n("<div>Belanja</div><div>kopi</div>"), n("<div>belanja</div><div><br></div><div>KOPI</div>"), n("<div>Lain</div>")], ME, now(), false).unwrap();
    assert_eq!((r.saved, r.duplicates, r.failed), (2, 1, 0));
    let notes = live_notes(&st).unwrap();
    let b = notes.iter().find(|x| x.title == "Belanja").unwrap();
    assert_eq!((b.created.as_str(), b.updated.as_str(), b.labels.clone()), ("2024-05-01T00:00:00Z", "2024-06-01T00:00:00Z", vec!["Rumah".to_string()]));
    let again = import_notes_in(&st, vec![n("<div>Lain</div>")], ME, now(), false).unwrap();
    assert_eq!(again.duplicates, 1);
}
