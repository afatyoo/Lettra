use super::*;

const JKT: Option<Tz> = Some(chrono_tz::Asia::Jakarta);
const ZONE: &str = "BEGIN:VTIMEZONE\nTZID:Kantor\nBEGIN:STANDARD\nDTSTART:19700101T000000\nTZOFFSETFROM:+0700\nTZOFFSETTO:+0700\nEND:STANDARD\nEND:VTIMEZONE\n";

fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-22T03:00:00Z").unwrap().with_timezone(&Utc)
}

fn mine() -> Vec<String> {
    vec!["saya@contoh.test".into(), "alias@contoh.test".into()]
}

fn file(body: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Lain//ID\r\n{}\r\nEND:VCALENDAR\r\n", body.trim().replace('\n', "\r\n"))
}

fn event(extra: &str) -> String {
    format!("BEGIN:VEVENT\nUID:u1\nDTSTART;TZID=Asia/Jakarta:20270105T090000\nDTEND;TZID=Asia/Jakarta:20270105T100000\nSUMMARY:Rapat\nORGANIZER;CN=Budi:mailto:budi@lain.test\nATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE;CN=\"Saya: S\":MAILTO:Saya@Contoh.Test\nATTENDEE;PARTSTAT=ACCEPTED:mailto:ani@lain.test\n{extra}END:VEVENT\n")
}

fn invite(body: &str) -> Invite {
    Invite::read(&file(&format!("METHOD:REQUEST\n{body}")), JKT).unwrap()
}

fn flat(text: &str) -> String {
    text.replace("\r\n ", "")
}

/// (id, status saya)
fn mine_in(text: &str) -> Vec<(String, String)> {
    crate::ical::parse(text, "x", "", "", JKT).into_iter().map(|e| (e.id, e.participants.iter().find(|p| mine().contains(&p.email)).map(|p| p.status.clone()).unwrap_or_default())).collect()
}

#[test]
fn jawaban_hanya_mengubah_baris_sendiri() {
    let text = file(&event("SEQUENCE:0\nX-LAIN:tetap\nBEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT5M\nEND:VALARM\n"));
    let i = invite(&event("SEQUENCE:0\n"));
    let out = answer(&text, &i, &mine(), "accepted", JKT, now()).unwrap();
    let want = text
        .replace("ATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE;CN=\"Saya: S\":MAILTO:Saya@Contoh.Test", "ATTENDEE;PARTSTAT=ACCEPTED;CN=\"Saya: S\":MAILTO:Saya@Contoh.Test")
        .replace("BEGIN:VALARM", "LAST-MODIFIED:20261222T030000Z\r\nBEGIN:VALARM");
    assert_eq!(out, want);
    // Dikirim ulang setelah jawabannya hilang: tidak ada yang ditulis lagi.
    assert_eq!(answer(&out, &i, &mine(), "accepted", JKT, now()).unwrap(), out);
    assert!(answer(&out, &i, &mine(), "declined", JKT, now()).unwrap().contains("PARTSTAT=DECLINED"));
}

#[test]
fn undangan_lebih_baru_menggantikan_dan_yang_lama_ditolak() {
    let old = event("SEQUENCE:1\nBEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT5M\nEND:VALARM\n");
    let new = event("SEQUENCE:2\nLOCATION:Ruang 9\nBEGIN:VALARM\nACTION:DISPLAY\nTRIGGER:-PT99M\nEND:VALARM\n").replace("T090000", "T130000").replace("T100000", "T140000");
    let out = answer(&file(&old), &invite(&new), &mine(), "tentative", JKT, now()).unwrap();
    assert!(out.contains("20270105T130000") && out.contains("Ruang 9") && out.contains("PARTSTAT=TENTATIVE"));
    assert!(out.contains("-PT5M") && !out.contains("-PT99M"), "pengingat pengguna tetap, pengingat pengirim tidak ikut");
    // Undangan lama dengan jam lain tidak menimpa; dengan jam yang sama cukup jawabannya.
    assert_eq!(answer(&file(&new), &invite(&old), &mine(), "accepted", JKT, now()).unwrap_err(), STALE);
    let same = answer(&file(&event("SEQUENCE:5\nLOCATION:Baru\n")), &invite(&old), &mine(), "accepted", JKT, now()).unwrap();
    assert!(same.contains("SEQUENCE:5") && same.contains("LOCATION:Baru") && same.contains("ATTENDEE;PARTSTAT=ACCEPTED;CN="));
    assert_eq!(answer(&file(&event("SEQUENCE:2\nSTATUS:CANCELLED\n")), &invite(&old), &mine(), "accepted", JKT, now()).unwrap_err(), CANCELLED);
}

#[test]
fn satu_kejadian_dari_seri() {
    let series = event("SEQUENCE:0\nRRULE:FREQ=DAILY;COUNT=5\n");
    let one = |rid: &str, seq: u8| format!("{ZONE}{}", event(&format!("SEQUENCE:{seq}\nRECURRENCE-ID{rid}\n"))).replace("Asia/Jakarta:20270105T090000", "Kantor:20270106T150000").replace("Asia/Jakarta:20270105T100000", "Kantor:20270106T160000");
    let i = invite(&one(":20270106T020000Z", 1));
    assert_eq!(i.event.start, "2027-01-06T15:00:00");
    let out = answer(&file(&series), &i, &mine(), "accepted", JKT, now()).unwrap();
    assert_eq!(mine_in(&out), [("x".to_string(), "needs-action".to_string()), ("x#2027-01-06T09:00:00".into(), "accepted".into())]);
    assert!(out.contains("TZID:Kantor"), "zona yang dipakai ikut dibawa");
    // Kejadiannya sudah ada di kalender, ditulis dengan zona lain.
    let again = answer(&out, &invite(&one(";TZID=Asia/Jakarta:20270106T090000", 1)), &mine(), "declined", JKT, now()).unwrap();
    assert_eq!(mine_in(&again)[1].1, "declined");
    assert_eq!(again.matches("BEGIN:VEVENT").count(), 2);
    // Kejadian yang sudah dibatalkan, dan seri yang lebih baru dari undangannya.
    let cut = series.replace("RRULE", "EXDATE:20270106T020000Z\nRRULE");
    assert_eq!(answer(&file(&cut), &i, &mine(), "accepted", JKT, now()).unwrap_err(), CANCELLED);
    assert_eq!(answer(&file(&series.replace("SEQUENCE:0", "SEQUENCE:3")), &i, &mine(), "accepted", JKT, now()).unwrap_err(), STALE);
    // Diundang ke satu kejadian saja, lalu ke seluruh seri.
    let alone = i.answered(&mine(), "accepted").unwrap();
    let both = answer(&alone, &invite(&series), &mine(), "tentative", JKT, now()).unwrap();
    assert_eq!(mine_in(&both).iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>(), ["tentative", "accepted"]);
    // Pencocokan dengan cache.
    let list = crate::ical::parse(&out, "/c/a.ics", "/c/", "", JKT);
    assert_eq!(list.iter().map(|e| i.matches(e, list.first())).collect::<Vec<_>>(), [false, true]);
    assert_eq!(list.iter().map(|e| invite(&series).matches(e, None)).collect::<Vec<_>>(), [true, false]);
}

#[test]
fn seri_baru_membuang_perubahan_dari_jadwal_lama() {
    let part = |seq: u8, day: u8| event(&format!("SEQUENCE:{seq}\nRECURRENCE-ID:202701{day:02}T020000Z\n"));
    let text = file(&format!("{}{}{}", event("SEQUENCE:0\nRRULE:FREQ=DAILY;COUNT=5\n"), part(0, 6), part(4, 7)));
    let out = answer(&text, &invite(&event("SEQUENCE:2\nRRULE:FREQ=DAILY;COUNT=5\n")), &mine(), "accepted", JKT, now()).unwrap();
    assert!(!out.contains("20270106T020000Z") && out.contains("20270107T020000Z"));
}

#[test]
fn alamat_alias_dan_bukan_peserta() {
    let i = invite(&event("").replace("Saya@Contoh.Test", "ALIAS@contoh.test"));
    assert!(flat(&i.answered(&mine(), "accepted").unwrap()).contains("ATTENDEE;PARTSTAT=ACCEPTED;CN=\"Saya: S\":MAILTO:ALIAS@contoh.test"));
    let other = invite(&event("").replace("Saya@Contoh.Test", "orang@lain.test"));
    assert_eq!(other.answered(&mine(), "accepted").unwrap_err(), NOT_LISTED);
    assert_eq!(other.reply(&mine(), "accepted", now()).unwrap_err(), NOT_LISTED);
    assert_eq!(answer(&file(&event("").replace("Saya@Contoh.Test", "orang@lain.test")), &other, &mine(), "accepted", JKT, now()).unwrap_err(), NOT_LISTED);
    // Salinan di kalender mencatat pengguna walaupun undangannya lewat alamat grup.
    assert!(answer(&file(&event("")), &other, &mine(), "accepted", JKT, now()).unwrap().contains("ATTENDEE;PARTSTAT=ACCEPTED;CN="));
}

#[test]
fn balasan_untuk_penyelenggara() {
    let i = invite(&format!("{ZONE}{}", event("SEQUENCE:3\nRECURRENCE-ID;TZID=Kantor:20270105T090000\nDESCRIPTION:rahasia\nATTACH:https://jahat.test/a\nSTATUS:CONFIRMED\n")));
    let got = i.reply(&mine(), "declined", now()).unwrap();
    let want = "BEGIN:VCALENDAR\nVERSION:2.0\nPRODID:-//Lettra//Calendar//EN\nMETHOD:REPLY\nBEGIN:VTIMEZONE\nTZID:Kantor\nBEGIN:STANDARD\nDTSTART:19700101T000000\nTZOFFSETFROM:+0700\nTZOFFSETTO:+0700\nEND:STANDARD\nEND:VTIMEZONE\nBEGIN:VEVENT\nUID:u1\nDTSTART;TZID=Asia/Jakarta:20270105T090000\nDTEND;TZID=Asia/Jakarta:20270105T100000\nSUMMARY:Rapat\nORGANIZER;CN=Budi:mailto:budi@lain.test\nATTENDEE;PARTSTAT=DECLINED:mailto:saya@contoh.test\nSEQUENCE:3\nRECURRENCE-ID;TZID=Kantor:20270105T090000\nDTSTAMP:20261222T030000Z\nEND:VEVENT\nEND:VCALENDAR\n";
    assert_eq!(got.replace("\r\n", "\n"), want);
}

#[test]
fn isi_dari_luar_tidak_bisa_menyelundupkan_baris() {
    let bad = event("SEQUENCE:0\nitem.ATTENDEE:mailto:x@jahat.test\nX JAHAT:1\n").replace("SUMMARY:Rapat", "SUMMARY:Rapat\rATTENDEE:mailto:y@jahat.test\u{85}METHOD:CANCEL\\nBCC: z@jahat.test")
        .replace("ORGANIZER;", "ORGANIZER;SCHEDULE-AGENT=NONE;").replace("PARTSTAT=NEEDS-ACTION;", "SCHEDULE-AGENT=CLIENT;PARTSTAT=NEEDS-ACTION;");
    let i = invite(&bad);
    for text in [i.text.clone(), i.answered(&mine(), "accepted").unwrap(), i.reply(&mine(), "accepted", now()).unwrap()] {
        assert!(!text.replace("\r\n", "").contains(['\r', '\n', '\u{85}']));
        assert!(!text.contains("SCHEDULE-AGENT") && !text.contains("item.") && !text.contains("X JAHAT"), "{text}");
        assert_eq!(flat(&text).lines().filter(|l| l.contains("jahat.test")).count(), 1, "hanya bagian dari judul: {text}");
        assert!(!text.contains("METHOD:CANCEL\r\n"));
    }
    assert!(!i.text.contains("METHOD:REQUEST"));
}

#[test]
fn isi_rusak_ditolak_tanpa_panik() {
    for t in ["", "bukan ics", "BEGIN:VCALENDAR\r\nEND:VCALENDAR", &file("METHOD:REQUEST\nBEGIN:VEVENT\nDTSTART:20270105T020000Z\nEND:VEVENT"), &file("BEGIN:VTODO\nUID:t\nEND:VTODO")] {
        assert!(Invite::read(t, JKT).is_none(), "{t}");
    }
    let whole = file(&format!("METHOD:REQUEST\n{ZONE}{}", event("SEQUENCE:99999999999999999999999\nEXDATE:,é\nRECURRENCE-ID:x\naaaaaaaé.ATTENDEE:x\n")));
    for n in (0..=whole.len()).filter(|n| whole.is_char_boundary(*n)) {
        let _ = Invite::read(&whole[..n], JKT);
    }
    let batal = Invite::read(&file(&format!("METHOD:CANCEL\n{}", event("STATUS:CANCELLED\n"))), JKT).unwrap();
    assert_eq!((batal.method.as_str(), batal.event.title.as_str()), ("cancel", "Rapat"));
}
