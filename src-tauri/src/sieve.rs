//! Aturan email masuk yang disimpan di server sebagai skrip Sieve.
//!
//! Bentuk JSON tiap aturan (dipakai UI dan disimpan di header skrip):
//! `{"id":"r1","name":"Dari bos","enabled":true,"matchAll":true,
//!   "conditions":[{"field":"from","op":"contains","value":"bos@x"}],
//!   "actions":[{"kind":"moveTo","folder":"Kerja"}],"stop":false}`
//! Kondisi lain: `{"field":"hasAttachment"}` dan `{"field":"sizeOver","value":"500"}`.
//! Aksi lain: `{"kind":"markRead"}`, `{"kind":"flag"}`, `{"kind":"label","slug":"penting"}`,
//! `{"kind":"discard"}`.

use base64::{Engine, engine::general_purpose::STANDARD};
use crate::vacation::Vacation;
use serde::{Deserialize, Serialize};

const HEADER_MARK: &str = "# lettra:rules:v1";
const VACATION_MARK: &str = "# lettra:vacation:v1";
const MAX_RULES: usize = 50;
const MAX_NAME: usize = 60;
const MAX_VALUE: usize = 200;
const MAX_SIZE_KB: u64 = 1_000_000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "field", rename_all = "camelCase")]
pub enum Condition {
    From { op: String, value: String },
    To { op: String, value: String },
    Subject { op: String, value: String },
    HasAttachment,
    SizeOver { value: String },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Action {
    MoveTo { folder: String },
    MarkRead,
    Flag,
    Label { slug: String },
    Discard,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub match_all: bool,
    pub conditions: Vec<Condition>,
    pub actions: Vec<Action>,
    #[serde(default)]
    pub stop: bool,
}

fn ada_kontrol(value: &str) -> bool {
    value.chars().any(char::is_control)
}

fn slug_ok(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 40
        && slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Periksa seluruh daftar aturan sebelum disimpan.
pub fn validate_rules(rules: &[Rule], folder_names: &[String]) -> Result<(), String> {
    if rules.len() > MAX_RULES {
        return Err(format!("Paling banyak {MAX_RULES} aturan"));
    }
    let mut ids: Vec<&str> = Vec::new();
    for rule in rules {
        let nama = rule.name.trim();
        if nama.is_empty() {
            return Err("Nama aturan harus diisi".into());
        }
        if nama.chars().count() > MAX_NAME {
            return Err(format!("Nama aturan paling banyak {MAX_NAME} karakter"));
        }
        if rule.conditions.is_empty() {
            return Err(format!("Aturan {nama} belum punya syarat"));
        }
        // Aturan mati boleh kosong: tindakannya ikut hilang bersama label yang dihapus.
        if rule.actions.is_empty() && rule.enabled {
            return Err(format!("Aturan {nama} belum punya tindakan"));
        }
        if ids.contains(&rule.id.as_str()) {
            return Err("Ada id aturan yang sama".into());
        }
        ids.push(&rule.id);
        for kondisi in &rule.conditions {
            let nilai = match kondisi {
                Condition::From { value, .. } | Condition::To { value, .. } | Condition::Subject { value, .. } => Some(value),
                Condition::SizeOver { value } => Some(value),
                Condition::HasAttachment => None,
            };
            if let Some(value) = nilai {
                if value.trim().is_empty() {
                    return Err(format!("Syarat pada aturan {nama} belum diisi"));
                }
                if value.chars().count() > MAX_VALUE {
                    return Err(format!("Syarat paling banyak {MAX_VALUE} karakter"));
                }
                if ada_kontrol(value) {
                    return Err("Syarat tidak boleh memuat baris baru".into());
                }
            }
            if let Condition::SizeOver { value } = kondisi {
                let kb: u64 = value.trim().parse().map_err(|_| "Ukuran harus angka")?;
                if kb == 0 || kb > MAX_SIZE_KB {
                    return Err(format!("Ukuran antara 1 dan {MAX_SIZE_KB} KB"));
                }
            }
        }
        for aksi in &rule.actions {
            match aksi {
                Action::MoveTo { folder } => {
                    if !folder_names.iter().any(|f| f == folder) {
                        return Err(format!("Folder tidak ditemukan: {folder}"));
                    }
                }
                Action::Label { slug } => {
                    if !slug_ok(slug) {
                        return Err(format!("Label tidak valid: {slug}"));
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn kutip(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn cocok(value: &str) -> String {
    let mut out = String::new();
    for c in value.chars() {
        match c {
            '*' | '?' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '"' => out.push_str("\\\""),
            _ => out.push(c),
        }
    }
    out
}

fn tes(kondisi: &Condition) -> String {
    match kondisi {
        Condition::From { op, value } => header_tes("from", op, value, false),
        Condition::To { op, value } => header_tes("to", op, value, true),
        Condition::Subject { op, value } => header_tes("subject", op, value, false),
        Condition::HasAttachment => "header :contains \"content-type\" \"multipart/mixed\"".to_string(),
        Condition::SizeOver { value } => format!("size :over {}K", value.trim()),
    }
}

fn header_tes(field: &str, op: &str, value: &str, ke_cc: bool) -> String {
    let nama = if ke_cc { "[\"to\",\"cc\"]".to_string() } else { format!("\"{field}\"") };
    // Alamat dibandingkan tanpa nama tampilannya: header lengkapnya "Budi <budi@x>" tidak pernah sama dengan "budi@x".
    let bagian = if field == "subject" { "header" } else { "address" };
    match op {
        "is" => format!("{bagian} :is {nama} {}", kutip(value.trim())),
        "startsWith" => format!("{bagian} :matches {nama} {}", kutip(&format!("{}*", cocok(value)))),
        "endsWith" => format!("{bagian} :matches {nama} {}", kutip(&format!("*{}", cocok(value)))),
        _ => format!("header :contains {nama} {}", kutip(value)),
    }
}

fn aksi(aksi: &Action) -> String {
    match aksi {
        Action::MoveTo { folder } => format!("fileinto {};", kutip(folder)),
        Action::MarkRead => "addflag \"\\\\Seen\";".to_string(),
        Action::Flag => "addflag \"\\\\Flagged\";".to_string(),
        Action::Label { slug } => format!("addflag {};", kutip(&format!("$label-{slug}"))),
        Action::Discard => "discard;".to_string(),
    }
}

fn uji(rule: &Rule) -> Option<String> {
    let syarat: Vec<String> = rule.conditions.iter().map(tes).collect();
    match syarat.len() {
        0 => None,
        1 => syarat.into_iter().next(),
        _ => Some(format!("{}({})", if rule.match_all { "allof" } else { "anyof" }, syarat.join(", "))),
    }
}

/// Zona dan tanggal untuk `currentdate` dari satu batas waktu UTC. Batasnya awal atau akhir hari di komputer pengguna,
/// jadi dipilih offset yang membuat saat itu tepat tengah malam. Dihitung dari isinya saja, bukan dari zona komputer ini,
/// supaya skripnya sama di komputer mana pun.
fn local_day(at: &str, end: bool) -> Option<(String, String)> {
    use chrono::{Duration, Timelike};
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(at) else { return at.get(..10).map(|d| ("+0000".into(), d.into())) };
    // Akhir hari ditulis 23:59:59; satu detik kemudian sudah hari berikutnya.
    let start = t.to_utc() + Duration::seconds(if end { 1 } else { 0 });
    let minutes = i64::from(start.hour() * 60 + start.minute());
    // Offset terbesar di dunia +14:00.
    let offset = if minutes >= 600 { 1440 - minutes } else { -minutes };
    let day = (start + Duration::minutes(offset)).date_naive() - Duration::days(if end { 1 } else { 0 });
    let sign = if offset < 0 { '-' } else { '+' };
    Some((format!("{sign}{:02}{:02}", offset.abs() / 60, offset.abs() % 60), day.format("%Y-%m-%d").to_string()))
}

/// Batas tanggal balasan cuti.
fn dates(v: &Vacation) -> Vec<String> {
    [("ge", &v.from_date), ("le", &v.to_date)]
        .into_iter()
        .filter_map(|(op, d)| local_day(d.as_deref()?, op == "le").map(|(zone, day)| format!("currentdate :zone \"{zone}\" :value \"{op}\" \"date\" {}", kutip(&day))))
        .collect()
}

/// Balasan cuti ditulis sebelum aturan supaya `stop` tidak melewatinya, tetapi pengirim yang diblokir
/// atau emailnya dibuang tidak dibalas.
fn vacation_part(v: &Vacation, rules: &[Rule]) -> String {
    let dibuang: Vec<String> = rules.iter().filter(|r| r.enabled && (r.id.starts_with("blokir-") || r.actions.contains(&Action::Discard))).filter_map(uji).collect();
    let mut syarat = dates(v);
    syarat.extend(dibuang.into_iter().map(|u| format!("not {u}")));
    let subjek = if v.subject.trim().is_empty() { String::new() } else { format!(" :subject {}", kutip(v.subject.trim())) };
    let balas = format!("vacation :days 1{subjek} {};", kutip(&v.text_body));
    if syarat.is_empty() { format!("{balas}\n") } else { format!("if allof({}) {{\n  {balas}\n}}\n", syarat.join(", ")) }
}

/// Skrip Sieve yang deterministik dari daftar aturan.
#[cfg(test)]
pub fn generate(rules: &[Rule]) -> String {
    generate_with(rules, rules, None)
}

/// Sama, dengan balasan cuti. `rules` disimpan di header, `run` yang dijalankan (nama folder bisa berupa jalur server).
pub fn generate_with(rules: &[Rule], run: &[Rule], vacation: Option<&Vacation>) -> String {
    let json = serde_json::to_vec(rules).unwrap_or_default();
    let rules = run;
    let mut out = String::new();
    out.push_str("# Dibuat oleh Lettra. Jangan ubah manual, aturan disimpan di bawah.\n");
    out.push_str(&format!("{HEADER_MARK} {}\n", STANDARD.encode(json)));
    if let Some(v) = vacation {
        out.push_str(&format!("{VACATION_MARK} {}\n", STANDARD.encode(serde_json::to_vec(v).unwrap_or_default())));
    }
    let vacation = vacation.filter(|v| v.enabled);

    let mut perlu_fileinto = false;
    let mut perlu_flags = false;
    for rule in rules.iter().filter(|r| r.enabled) {
        for aksi in &rule.actions {
            match aksi {
                Action::MoveTo { .. } => perlu_fileinto = true,
                Action::MarkRead | Action::Flag | Action::Label { .. } => perlu_flags = true,
                Action::Discard => {}
            }
        }
    }
    let mut butuh: Vec<&str> = Vec::new();
    if perlu_fileinto {
        butuh.push("fileinto");
    }
    if perlu_flags {
        butuh.push("imap4flags");
    }
    if let Some(v) = vacation {
        butuh.push("vacation");
        if !dates(v).is_empty() {
            butuh.extend(["date", "relational"]);
        }
    }
    if !butuh.is_empty() {
        out.push_str(&format!("require [{}];\n", butuh.iter().map(|b| format!("\"{b}\"")).collect::<Vec<_>>().join(", ")));
    }

    if let Some(v) = vacation {
        out.push_str(&vacation_part(v, rules));
    }

    for rule in rules.iter().filter(|r| r.enabled) {
        let Some(uji) = uji(rule) else { continue };
        // Tanda hanya ikut ke folder tujuan kalau dipasang sebelum fileinto.
        let (pindah, tanda): (Vec<_>, Vec<_>) = rule.actions.iter().partition(|a| matches!(a, Action::MoveTo { .. } | Action::Discard));
        let tindakan: Vec<String> = tanda.into_iter().chain(pindah).map(aksi).collect();
        out.push_str(&format!("if {uji} {{\n"));
        for baris in tindakan {
            out.push_str(&format!("  {baris}\n"));
        }
        if rule.stop {
            out.push_str("  stop;\n");
        }
        out.push_str("}\n");
    }
    out
}

/// Balasan cuti yang disimpan di header skrip.
pub fn parse_vacation(script: &str) -> Option<Vacation> {
    let data = script.lines().take(4).find_map(|l| l.strip_prefix(VACATION_MARK))?;
    serde_json::from_slice(&STANDARD.decode(data.trim()).ok()?).ok()
}

/// Baca aturan dari header skrip. `None` kalau skrip dibuat di tempat lain.
pub fn parse_header(script: &str) -> Option<Vec<Rule>> {
    for baris in script.lines().take(4) {
        if let Some(sisa) = baris.strip_prefix(HEADER_MARK) {
            let data = sisa.trim();
            let bytes = STANDARD.decode(data).ok()?;
            return serde_json::from_slice(&bytes).ok();
        }
    }
    None
}

/// Aturan blokir pengirim; `junk` adalah nama folder Junk bila ada.
pub fn block_rule(email: &str, junk: Option<&str>) -> Rule {
    let aksi = match junk {
        Some(folder) => vec![Action::MoveTo { folder: folder.to_string() }],
        None => vec![Action::Discard],
    };
    Rule {
        id: format!("blokir-{}", email.to_lowercase().replace(['@', '.'], "-")),
        name: format!("Blokir {email}"),
        enabled: true,
        match_all: true,
        conditions: vec![Condition::From { op: "is".into(), value: email.to_string() }],
        actions: aksi,
        stop: false,
    }
}

/// Aturan ini, bila menyala, membuang semua email dari alamat itu ke Junk atau menghapusnya.
fn memblokir(r: &Rule, email: &str, junk: Option<&str>) -> bool {
    let target = email.trim().to_lowercase();
    let dari = |c: &Condition| matches!(c, Condition::From { op, value } if op == "is" && value.trim().to_lowercase() == target);
    // Dengan syarat tambahan, aturannya hanya mengenai sebagian emailnya.
    let kena = !r.conditions.is_empty() && if r.match_all { r.conditions.iter().all(dari) } else { r.conditions.iter().any(dari) };
    kena && r.actions.iter().any(|a| match a {
        Action::Discard => true,
        Action::MoveTo { folder } => junk == Some(folder.as_str()),
        _ => false,
    })
}

/// Sudah ada aturan blokir yang menyala untuk alamat ini?
pub fn sudah_diblokir(rules: &[Rule], email: &str, junk: Option<&str>) -> bool {
    rules.iter().any(|r| r.enabled && memblokir(r, email, junk))
}

/// Pastikan alamat ini diblokir. `false`: sudah diblokir, tidak ada yang berubah.
pub fn add_block(rules: &mut Vec<Rule>, email: &str, junk: Option<&str>) -> bool {
    if sudah_diblokir(rules, email, junk) {
        return false;
    }
    if let Some(r) = rules.iter_mut().find(|r| memblokir(r, email, junk)) {
        r.enabled = true;
        return true;
    }
    let mut baru = block_rule(email, junk);
    // Id-nya bisa sudah dipakai aturan blokir yang diubah pengguna, atau alamat yang mirip.
    let dasar = baru.id.clone();
    let mut n = 2;
    while rules.iter().any(|r| r.id == baru.id) {
        baru.id = format!("{dasar}-{n}");
        n += 1;
    }
    // Di depan dan berhenti di situ, supaya aturan lain untuk pengirim yang sama tidak tetap memindahkan emailnya.
    baru.stop = true;
    rules.insert(0, baru);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kondisi_from(op: &str, value: &str) -> Condition {
        Condition::From { op: op.into(), value: value.into() }
    }

    fn rule(kondisi: Vec<Condition>, aksi: Vec<Action>) -> Rule {
        Rule { id: "r1".into(), name: "Aturan".into(), enabled: true, match_all: true, conditions: kondisi, actions: aksi, stop: false }
    }

    fn isi(skrip: &str) -> String {
        skrip.lines().skip(2).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn satu_syarat_dengan_fileinto() {
        let skrip = generate(&[rule(vec![kondisi_from("contains", "bos@x.test")], vec![Action::MoveTo { folder: "Kerja".into() }])]);
        assert!(skrip.starts_with("# Dibuat oleh Lettra."));
        assert!(skrip.contains("# lettra:rules:v1 "));
        assert_eq!(
            isi(&skrip),
            "require [\"fileinto\"];\nif header :contains \"from\" \"bos@x.test\" {\n  fileinto \"Kerja\";\n}"
        );
    }

    #[test]
    fn dua_syarat_allof_dan_anyof() {
        let kondisi = vec![kondisi_from("contains", "a"), Condition::Subject { op: "contains".into(), value: "b".into() }];
        let allof = generate(&[rule(kondisi.clone(), vec![Action::MarkRead])]);
        assert!(allof.contains("if allof(header :contains \"from\" \"a\", header :contains \"subject\" \"b\") {"));
        let mut r = rule(kondisi, vec![Action::MarkRead]);
        r.match_all = false;
        let anyof = generate(&[r]);
        assert!(anyof.contains("if anyof("));
    }

    #[test]
    fn awalan_akhiran_dan_escape() {
        let skrip = generate(&[rule(
            vec![kondisi_from("startsWith", "a*b?c\\d\"e"), kondisi_from("endsWith", "z")],
            vec![Action::Flag],
        )]);
        // Teks skrip yang benar: "a\\*b\\?c\\\\d\\\"e*". Di dalam string Sieve `\\\\` adalah satu backslash dan `\\"` adalah
        // satu kutip; kutip harus ikut ter-escape supaya string tidak berakhir lebih awal. Sudah divalidasi
        // oleh Stalwart (SieveScript/validate), sedangkan bentuk tanpa escape kutip ditolak.
        assert!(skrip.contains("\"a\\\\*b\\\\?c\\\\\\\\d\\\\\\\"e*\""), "{skrip}");
        assert!(skrip.contains("\"*z\""));
    }

    #[test]
    fn alamat_dibandingkan_tanpa_nama() {
        let skrip = generate(&[block_rule("budi@x.test", None)]);
        assert!(skrip.contains("if address :is \"from\" \"budi@x.test\" {"), "{skrip}");
        let subjek = generate(&[rule(vec![Condition::Subject { op: "is".into(), value: "x".into() }], vec![Action::Flag])]);
        assert!(subjek.contains("header :is \"subject\" \"x\""));
    }

    #[test]
    fn balasan_cuti_ikut_di_skrip() {
        let v = Vacation { enabled: true, from_date: Some("2026-12-24T00:00:00Z".into()), to_date: None, subject: "Cuti".into(), text_body: "Halo \"kamu\"".into() };
        let rules = [block_rule("a@b.test", Some("Junk"))];
        let skrip = generate_with(&rules, &rules, Some(&v));
        assert_eq!(parse_vacation(&skrip), Some(v.clone()));
        assert_eq!(parse_header(&skrip).as_deref(), Some(&rules[..]));
        assert!(skrip.contains("require [\"fileinto\", \"vacation\", \"date\", \"relational\"];"));
        assert!(skrip.contains("if allof(currentdate :zone \"+0000\" :value \"ge\" \"date\" \"2026-12-24\", not address :is \"from\" \"a@b.test\") {\n  vacation :days 1 :subject \"Cuti\" \"Halo \\\"kamu\\\"\";"), "{skrip}");
        let mati = generate_with(&rules, &rules, Some(&Vacation { enabled: false, ..v }));
        assert!(!mati.contains("vacation :days") && parse_vacation(&mati).is_some());
    }

    #[test]
    fn tanda_ditulis_sebelum_pindah() {
        let skrip = generate(&[rule(vec![kondisi_from("is", "x")], vec![Action::MoveTo { folder: "Kerja".into() }, Action::Flag])]);
        assert!(skrip.contains("addflag \"\\\\Flagged\";\n  fileinto \"Kerja\";"), "{skrip}");
    }

    #[test]
    fn hari_cuti_mengikuti_waktu_setempat() {
        let day = |at: &str, end: bool| local_day(at, end).unwrap();
        let is = |zone: &str, date: &str| (zone.to_string(), date.to_string());
        // Jakarta, 20 sampai 31 Desember.
        assert_eq!(day("2026-12-19T17:00:00Z", false), is("+0700", "2026-12-20"));
        assert_eq!(day("2026-12-31T16:59:59Z", true), is("+0700", "2026-12-31"));
        // New York dan India.
        assert_eq!(day("2026-12-20T05:00:00Z", false), is("-0500", "2026-12-20"));
        assert_eq!(day("2027-01-01T04:59:59Z", true), is("-0500", "2026-12-31"));
        assert_eq!(day("2026-12-19T18:30:00Z", false), is("+0530", "2026-12-20"));
        // Skrip dari versi lama tetap sama, jadi tidak ditulis ulang.
        assert_eq!(day("2026-12-20T00:00:00Z", false), is("+0000", "2026-12-20"));
        assert_eq!(day("2026-12-31T23:59:59Z", true), is("+0000", "2026-12-31"));
        assert_eq!(local_day("", false), None);
        let v = Vacation { enabled: true, from_date: Some("2026-12-19T17:00:00Z".into()), to_date: Some("2026-12-31T16:59:59Z".into()), subject: String::new(), text_body: "Cuti".into() };
        let script = generate_with(&[], &[], Some(&v));
        assert!(script.contains("currentdate :zone \"+0700\" :value \"ge\" \"date\" \"2026-12-20\""), "{script}");
        assert!(script.contains("currentdate :zone \"+0700\" :value \"le\" \"date\" \"2026-12-31\""), "{script}");
        assert_eq!(parse_vacation(&script), Some(v));
    }

    #[test]
    fn lampiran_dan_ukuran() {
        let skrip = generate(&[rule(vec![Condition::HasAttachment], vec![Action::MarkRead])]);
        assert!(skrip.contains("header :contains \"content-type\" \"multipart/mixed\""));
        let ukuran = generate(&[rule(vec![Condition::SizeOver { value: "500".into() }], vec![Action::Discard])]);
        assert!(ukuran.contains("if size :over 500K {"));
    }

    #[test]
    fn label_dan_flag_meminta_imap4flags() {
        let skrip = generate(&[rule(
            vec![kondisi_from("is", "x")],
            vec![Action::MarkRead, Action::Flag, Action::Label { slug: "penting".into() }],
        )]);
        assert!(skrip.contains("require [\"imap4flags\"];"));
        assert!(skrip.contains("addflag \"\\\\Seen\";"));
        assert!(skrip.contains("addflag \"\\\\Flagged\";"));
        assert!(skrip.contains("addflag \"$label-penting\";"));
    }

    #[test]
    fn aturan_mati_dilewati_dan_stop_ditambahkan() {
        let mut mati = rule(vec![kondisi_from("is", "x")], vec![Action::Discard]);
        mati.enabled = false;
        assert!(!generate(&[mati]).contains("if header"));
        let mut berhenti = rule(vec![kondisi_from("is", "x")], vec![Action::Discard]);
        berhenti.stop = true;
        assert!(generate(&[berhenti]).contains("discard;\n  stop;\n"));
    }

    #[test]
    fn daftar_kosong_tetap_punya_header() {
        let skrip = generate(&[]);
        assert!(skrip.starts_with("# Dibuat oleh Lettra."));
        assert!(!skrip.contains("require"));
    }

    #[test]
    fn bolak_balik_header() {
        let rules = vec![rule(vec![kondisi_from("contains", "x")], vec![Action::MoveTo { folder: "Kerja".into() }])];
        let skrip = generate(&rules);
        assert_eq!(parse_header(&skrip), Some(rules));
        assert_eq!(parse_header("# skrip lain\n"), None);
        assert_eq!(parse_header("# lettra:rules:v1 bukan-base64!"), None);
    }

    #[test]
    fn validasi_batas() {
        let folder = vec!["Kerja".to_string()];
        assert!(validate_rules(&[rule(vec![kondisi_from("is", "x")], vec![Action::MarkRead])], &folder).is_ok());

        let tanpa_syarat = rule(vec![], vec![Action::MarkRead]);
        assert!(validate_rules(&[tanpa_syarat], &folder).is_err());
        let tanpa_aksi = rule(vec![kondisi_from("is", "x")], vec![]);
        assert!(validate_rules(&[tanpa_aksi], &folder).is_err());

        let mut nama_panjang = rule(vec![kondisi_from("is", "x")], vec![Action::MarkRead]);
        nama_panjang.name = "x".repeat(61);
        assert!(validate_rules(&[nama_panjang], &folder).is_err());

        let folder_salah = rule(vec![kondisi_from("is", "x")], vec![Action::MoveTo { folder: "Hilang".into() }]);
        assert!(validate_rules(&[folder_salah], &folder).is_err());

        let label_salah = rule(vec![kondisi_from("is", "x")], vec![Action::Label { slug: "Penting!".into() }]);
        assert!(validate_rules(&[label_salah], &folder).is_err());

        let ukuran_salah = rule(vec![Condition::SizeOver { value: "0".into() }], vec![Action::MarkRead]);
        assert!(validate_rules(&[ukuran_salah], &folder).is_err());

        let baris_baru = rule(vec![kondisi_from("is", "a\nb")], vec![Action::MarkRead]);
        assert!(validate_rules(&[baris_baru], &folder).is_err());

        let kembar = rule(vec![kondisi_from("is", "x")], vec![Action::MarkRead]);
        assert!(validate_rules(&[kembar.clone(), kembar], &folder).is_err());
    }

    #[test]
    fn aturan_blokir_pengirim() {
        let r = block_rule("Budi@Contoh.test", Some("Junk"));
        assert_eq!(r.name, "Blokir Budi@Contoh.test");
        assert_eq!(r.conditions, vec![Condition::From { op: "is".into(), value: "Budi@Contoh.test".into() }]);
        assert_eq!(r.actions, vec![Action::MoveTo { folder: "Junk".into() }]);
        assert_eq!(block_rule("a@b.test", None).actions, vec![Action::Discard]);
        assert!(sudah_diblokir(&[r], "budi@contoh.test", Some("Junk")));
        assert!(!sudah_diblokir(&[], "budi@contoh.test", Some("Junk")));
    }

    #[test]
    fn aturan_lain_dari_pengirim_yang_sama_bukan_blokir() {
        let blokir = block_rule("budi@contoh.test", Some("Junk"));
        let cek = |r: Rule| sudah_diblokir(&[r], "budi@contoh.test", Some("Junk"));
        assert!(cek(Rule { actions: vec![Action::MarkRead, Action::Discard], ..blokir.clone() }));
        assert!(!cek(Rule { enabled: false, ..blokir.clone() }));
        assert!(!cek(Rule { actions: vec![Action::MoveTo { folder: "Kerja".into() }], ..blokir.clone() }));
        assert!(!cek(Rule { actions: vec![Action::Flag], ..blokir.clone() }));
        let sebagian = vec![blokir.conditions[0].clone(), Condition::HasAttachment];
        assert!(!cek(Rule { conditions: sebagian.clone(), ..blokir.clone() }));
        assert!(cek(Rule { conditions: sebagian, match_all: false, ..blokir }));
    }

    #[test]
    fn blokir_menyalakan_yang_mati_dan_tidak_membentur_id_lain() {
        let mut rules = vec![Rule { enabled: false, ..block_rule("budi@contoh.test", Some("Junk")) }];
        assert!(add_block(&mut rules, "Budi@contoh.test", Some("Junk")));
        assert_eq!((rules.len(), rules[0].enabled), (1, true));
        assert!(!add_block(&mut rules, "budi@contoh.test", Some("Junk")));

        rules[0].actions = vec![Action::MoveTo { folder: "Kerja".into() }];
        assert!(add_block(&mut rules, "budi@contoh.test", Some("Junk")));
        assert_eq!((rules.len(), rules[0].id.as_str(), rules[0].stop), (2, "blokir-budi-contoh-test-2", true));
        validate_rules(&rules, &["Kerja".into(), "Junk".into()]).unwrap();
    }
}
