//! Aturan yang memakai label yang dihapus: tindakan labelnya dibuang, sisanya dibiarkan.
use crate::account::Active;
use crate::label_clear::keyword;
use crate::sieve::{self, Action, Rule};
use crate::sieve_remote::{self, SIEVE_NAME};
use serde::Serialize;

/// Nama aturan yang memakai satu label, untuk diberitahukan sebelum dan sesudah label dihapus.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LabelUse {
    pub rules: Vec<String>,
    /// Dimatikan karena tidak punya tindakan lain.
    pub off: Vec<String>,
    /// Skrip yang tidak bisa disunting Lettra juga memasang label ini. Skrip itu tidak pernah diubah.
    pub foreign: bool,
}

/// Buang tindakan yang memasang label ini. Aturan yang jadi kosong dimatikan, bukan dihapus, supaya syarat
/// yang sudah ditulis pengguna tidak hilang. Tidak ada syarat yang menunjuk label, jadi syarat tidak disentuh.
pub fn without_label(rules: &[Rule], slug: &str) -> (Vec<Rule>, LabelUse) {
    let mut out = rules.to_vec();
    let mut found = LabelUse::default();
    for r in &mut out {
        let before = r.actions.len();
        r.actions.retain(|a| !matches!(a, Action::Label { slug: s } if s == slug));
        if r.actions.len() == before {
            continue;
        }
        found.rules.push(r.name.clone());
        if r.actions.is_empty() && r.enabled {
            r.enabled = false;
            found.off.push(r.name.clone());
        }
    }
    (out, found)
}

/// Skrip menyebut label ini, dan bukan label lain yang namanya lebih panjang.
fn mentions(script: &str, slug: &str) -> bool {
    let key = keyword(slug);
    script.match_indices(&key).any(|(at, _)| !script[at + key.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '-'))
}

/// Skrip pengganti dari isi skrip Lettra yang sekarang, dengan balasan cutinya. `None`: tidak ada yang perlu ditulis.
fn rewrite(script: &str, slug: &str, run: impl Fn(&[Rule]) -> Vec<Rule>) -> (Option<String>, LabelUse) {
    let Some(rules) = sieve::parse_header(script) else {
        return (None, LabelUse { foreign: mentions(script, slug), ..Default::default() });
    };
    let (next, found) = without_label(&rules, slug);
    let text = (!found.rules.is_empty()).then(|| sieve::generate_with(&next, &run(&next), sieve::parse_vacation(script).as_ref()));
    (text, found)
}

/// Aturan yang memakai label ini. Dengan `write` tindakannya sekaligus dibuang.
/// Yang ditulis hanya isi skrip Lettra sendiri: skrip yang sedang aktif di server tidak pernah diganti.
async fn strip(a: &Active, slug: &str, write: bool) -> Result<LabelUse, String> {
    use crate::rules::Place;
    match crate::rules::place(a).await? {
        Place::Jmap(s) => {
            let Some((id, old)) = sieve_remote::own(&s).await? else { return Ok(LabelUse::default()) };
            let (text, found) = rewrite(&old, slug, <[Rule]>::to_vec);
            if let Some(text) = text.filter(|_| write) {
                sieve_remote::update(&s, &id, text).await?;
            }
            Ok(found)
        }
        Place::Manage(mut m) => {
            if !m.list().await?.iter().any(|(n, _)| n == SIEVE_NAME) {
                m.quit().await;
                return Ok(LabelUse::default());
            }
            let boxes = crate::rules::db(a).mailboxes()?;
            let (text, found) = rewrite(&m.get(SIEVE_NAME).await?, slug, |r| crate::rules::paths(r, &boxes));
            if let Some(text) = text.filter(|_| write) {
                m.put(SIEVE_NAME, &text).await?;
            }
            m.quit().await;
            Ok(found)
        }
        Place::Local => {
            let mut st = crate::rules::db(a);
            let (next, found) = without_label(&crate::rules::local(&st)?, slug);
            if write && !found.rules.is_empty() {
                crate::rules::save_local(&mut st, &next, a.is_pop3())?;
            }
            Ok(found)
        }
    }
}

pub async fn uses(a: &Active, slug: &str) -> Result<LabelUse, String> {
    strip(a, slug, false).await
}

pub async fn remove(a: &Active, slug: &str) -> Result<LabelUse, String> {
    strip(a, slug, true).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sieve::Condition;
    use crate::vacation::Vacation;

    fn rule(id: &str, actions: Vec<Action>) -> Rule {
        Rule { id: id.into(), name: format!("Aturan {id}"), enabled: true, match_all: true, conditions: vec![Condition::Subject { op: "contains".into(), value: "proyek".into() }], actions, stop: false }
    }

    fn label(slug: &str) -> Action {
        Action::Label { slug: slug.into() }
    }

    #[test]
    fn hanya_tindakan_label_itu_yang_dibuang() {
        let mut idle = rule("4", vec![label("proyek")]);
        idle.enabled = false;
        let rules = [rule("1", vec![label("proyek"), Action::Flag]), rule("2", vec![label("proyek")]), rule("3", vec![label("proyek-2")]), idle.clone()];
        let (next, found) = without_label(&rules, "proyek");
        assert_eq!(found, LabelUse { rules: vec!["Aturan 1".into(), "Aturan 2".into(), "Aturan 4".into()], off: vec!["Aturan 2".into()], foreign: false });
        assert_eq!(next[0], rule("1", vec![Action::Flag]));
        assert_eq!(next[1], Rule { enabled: false, actions: vec![], ..rules[1].clone() });
        assert_eq!(next[2], rules[2]);
        assert_eq!(next[3], Rule { actions: vec![], ..idle });
        // Aturan yang dimatikan tidak menghalangi aturan lain disimpan, tapi tidak bisa dinyalakan tanpa tindakan.
        sieve::validate_rules(&next, &[]).unwrap();
        assert!(sieve::validate_rules(&[Rule { enabled: true, ..next[1].clone() }], &[]).is_err());
    }

    #[test]
    fn skrip_ditulis_ulang_dengan_balasan_cuti_dan_jalur_folder() {
        let v = Vacation { enabled: true, text_body: "Cuti".into(), ..Default::default() };
        let rules = [rule("1", vec![label("proyek"), Action::MoveTo { folder: "Kerja".into() }])];
        let old = sieve::generate_with(&rules, &rules, Some(&v));
        let path = |r: &[Rule]| r.iter().cloned().map(|mut r| { r.actions = vec![Action::MoveTo { folder: "INBOX/Kerja".into() }]; r }).collect();
        let (text, _) = rewrite(&old, "proyek", path);
        let text = text.unwrap();
        assert_eq!(sieve::parse_vacation(&text), Some(v));
        assert!(text.contains("vacation :days 1 \"Cuti\";") && text.contains("fileinto \"INBOX/Kerja\";") && !text.contains("$label-"), "{text}");
        assert_eq!(sieve::parse_header(&text).unwrap()[0].actions, [Action::MoveTo { folder: "Kerja".into() }]);
    }

    #[test]
    fn skrip_tanpa_label_atau_buatan_tempat_lain_tidak_ditulis() {
        let rules = [rule("1", vec![label("lain")])];
        assert_eq!(rewrite(&sieve::generate(&rules), "proyek", <[Rule]>::to_vec), (None, LabelUse::default()));
        let other = |tag: &str| format!("require [\"imap4flags\"];\naddflag \"{tag}\";\n");
        assert_eq!(rewrite(&other("$label-proyek"), "proyek", <[Rule]>::to_vec), (None, LabelUse { foreign: true, ..Default::default() }));
        assert!(!rewrite(&other("$label-proyek-2"), "proyek", <[Rule]>::to_vec).1.foreign);
    }

    #[test]
    fn ganti_nama_label_tidak_memutus_aturan() {
        let mut defs = vec![crate::labels::LabelDef { id: "proyek".into(), name: "Proyek".into(), color: "#4f6bed".into() }];
        let slug = crate::labels::rename(&mut defs, "proyek", "Klien A", None).unwrap().id;
        assert_eq!(without_label(&[rule("1", vec![label("proyek")])], &slug).1.rules.len(), 1);
        // Nama lama yang dipakai lagi mendapat slug lain, jadi aturan lama tidak pindah ke label baru.
        assert_ne!(crate::labels::unique_slug("Proyek", &defs).unwrap(), slug);
    }

    #[tokio::test]
    async fn aturan_lokal_diperbarui_sebelum_label_hilang() {
        let dir = tempfile::tempdir().unwrap();
        let a = crate::pim_live_tests::offline_pop3(dir.path());
        let keep = rule("1", vec![label("proyek"), Action::MarkRead]);
        crate::rules::save_local(&mut crate::rules::db(&a), &[keep, rule("2", vec![label("proyek")])], true).unwrap();
        crate::commands::write_labels(&a, &[crate::labels::LabelDef { id: "proyek".into(), name: "Proyek".into(), color: "#4f6bed".into() }]).unwrap();
        let before = uses(&a, "proyek").await.unwrap();
        assert_eq!(crate::rules::local(&crate::rules::db(&a)).unwrap()[0].actions.len(), 2, "memeriksa tidak mengubah apa pun");
        assert_eq!(crate::label_clear::delete(&a, "proyek").await.unwrap(), before);
        let rules = crate::rules::local(&crate::rules::db(&a)).unwrap();
        assert_eq!((rules[0].actions.as_slice(), rules[0].enabled, rules[1].enabled), (&[Action::MarkRead][..], true, false));
        assert!(crate::commands::labels_of(&a).is_empty());
    }
}
