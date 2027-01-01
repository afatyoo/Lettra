//! Alur kalender dan kontak dari antrean sampai server, memakai server JMAP dan Exchange tiruan di komputer ini.
use crate::account::{for_test, Account, Active};
use crate::calendar::{Alert, Event, EventInput, Rule};
use crate::commands::{queue_delete, queue_save};
use crate::contacts::Contact;
use crate::jmap::{Session, CALENDARS, CONTACTS, MAIL};
use crate::pim_folder::tests::http;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// Isi server tiruan: acara dan kontak menurut id.
#[derive(Default)]
struct World {
    items: Map<String, Value>,
    /// Kunci "CalendarEvent" atau "ContactCard" per id.
    kinds: Map<String, Value>,
    sent: Vec<Value>,
    /// Permintaan (nama method) yang jawabannya hilang sekali setelah dikerjakan.
    lose: Vec<String>,
    next: usize,
    ignore_filter: bool,
}

type Hook = Box<dyn Fn() + Send + Sync>;

struct Fake {
    world: Arc<Mutex<World>>,
    /// Dijalankan sekali saat server sedang membuat item.
    during: Arc<Mutex<Option<Hook>>>,
    a: Arc<Active>,
    s: Session,
    _dir: tempfile::TempDir,
}

fn answer(w: &mut World, name: &str, a: &Value) -> Value {
    let kind = name.split('/').next().unwrap();
    match name.rsplit('/').next().unwrap() {
        "get" => {
            let list: Vec<Value> = a["ids"].as_array().into_iter().flatten().filter_map(|i| w.items.get(i.as_str()?).cloned()).collect();
            json!({ "list": list, "state": "s" })
        }
        // Server yang tidak mengenal saringan uid.
        "query" if w.ignore_filter => json!({ "ids": w.items.keys().collect::<Vec<_>>() }),
        "query" => {
            let uid = &a["filter"]["uid"];
            let ids: Vec<&String> = w.items.iter().filter(|(id, v)| w.kinds[id.as_str()] == kind && (uid.is_null() || v["uid"] == *uid)).map(|(id, _)| id).collect();
            json!({ "ids": ids })
        }
        "set" => {
            w.sent.push(a.clone());
            let (mut created, mut updated, mut gone, mut missing) = (Map::new(), Map::new(), Vec::new(), Map::new());
            for (key, v) in a["create"].as_object().into_iter().flatten() {
                w.next += 1;
                let id = format!("srv{}", w.next);
                let mut v = v.clone();
                v["id"] = json!(id);
                if v["uid"].is_null() {
                    v["uid"] = json!(format!("uid-{id}"));
                }
                w.items.insert(id.clone(), v);
                w.kinds.insert(id.clone(), json!(kind));
                created.insert(key.clone(), json!({ "id": id }));
            }
            for (id, patch) in a["update"].as_object().into_iter().flatten() {
                let item = w.items.get_mut(id).expect("item ada");
                for (k, v) in patch.as_object().unwrap() {
                    let mut at = &mut *item;
                    let parts: Vec<&str> = k.split('/').collect();
                    for p in &parts[..parts.len() - 1] {
                        at = &mut at[*p];
                    }
                    if v.is_null() { at.as_object_mut().unwrap().remove(*parts.last().unwrap()); } else { at[*parts.last().unwrap()] = v.clone(); }
                }
                updated.insert(id.clone(), Value::Null);
            }
            for id in a["destroy"].as_array().into_iter().flatten().filter_map(|v| v.as_str()) {
                match w.items.remove(id) {
                    Some(_) => gone.push(json!(id)),
                    None => { missing.insert(id.into(), json!({ "type": "notFound" })); }
                }
            }
            json!({ "created": created, "updated": updated, "destroyed": gone, "notDestroyed": missing })
        }
        _ => json!({}),
    }
}

async fn fake(email: &str) -> Fake {
    let world: Arc<Mutex<World>> = Default::default();
    let during: Arc<Mutex<Option<Hook>>> = Default::default();
    let (w2, d2) = (world.clone(), during.clone());
    let (base, _) = http(move |path, body| {
        if path == "/.well-known/jmap" {
            return (200, json!({
                "apiUrl": "https://x.test/api", "uploadUrl": "https://x.test/up", "downloadUrl": "https://x.test/down", "eventSourceUrl": "https://x.test/ev",
                "primaryAccounts": { MAIL: "acc" }, "capabilities": { CALENDARS: {}, CONTACTS: {} },
            }).to_string());
        }
        let v: Value = serde_json::from_str(body).unwrap();
        let (name, args) = (v["methodCalls"][0][0].as_str().unwrap(), &v["methodCalls"][0][1]);
        if name.ends_with("/set") && args["create"].is_object() {
            let hook = d2.lock().unwrap().take();
            if let Some(f) = hook {
                f();
            }
        }
        let mut w = w2.lock().unwrap();
        let out = answer(&mut w, name, args);
        if let Some(i) = w.lose.iter().position(|l| l == name) {
            w.lose.remove(i);
            return (503, String::new());
        }
        (200, json!({ "methodResponses": [[name, out, "0"]] }).to_string())
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let a = for_test(dir.path(), Account { email: email.into(), server: base.parse().unwrap(), mail: None }, "x");
    a.db.lock().unwrap().set_meta("defaultAddressBook", "b").unwrap();
    let s = Session::connect(&base.parse().unwrap(), "x".into()).await.unwrap();
    Fake { world, during, a, s, _dir: dir }
}

impl Fake {
    /// Acara yang sudah ada di server dan di cache.
    fn event(&self, v: Value) -> Event {
        let mut w = self.world.lock().unwrap();
        w.items.insert("E1".into(), v.clone());
        w.kinds.insert("E1".into(), json!("CalendarEvent"));
        let e = crate::calendar::parse_event(&v);
        self.a.db.lock().unwrap().upsert_events(&[e.clone()]).unwrap();
        e
    }

    fn all(&self, kind: &str) -> Vec<Value> {
        let w = self.world.lock().unwrap();
        w.items.iter().filter(|(id, _)| w.kinds[id.as_str()] == kind).map(|(_, v)| v.clone()).collect()
    }

    fn item(&self, id: &str) -> Value {
        self.world.lock().unwrap().items[id].clone()
    }

    fn lose(&self, name: &str) {
        self.world.lock().unwrap().lose.push(name.into());
    }

    async fn flush(&self) -> Result<Vec<String>, String> {
        crate::ops::flush(&self.s, &self.a.db).await.map_err(|e| e.to_string())
    }

    fn invited(&self) -> usize {
        self.world.lock().unwrap().sent.iter().filter(|a| a["sendSchedulingMessages"] == true).count()
    }
}

fn meeting() -> Value {
    json!({ "id": "E1", "uid": "u1", "calendarIds": { "b": true }, "title": "Rapat", "description": "Lama", "start": "2027-02-01T09:00:00", "timeZone": "Asia/Jakarta", "duration": "PT1H", "showWithoutTime": false })
}

/// Isian seperti yang dikirim form kalender untuk acara lama yang hanya diubah di `extra`.
fn edit(e: &Event, extra: Value) -> Value {
    let mut v = json!({
        "id": e.id, "calendarId": e.calendar_id, "title": e.title, "description": e.description, "location": e.location, "start": e.start,
        "timeZone": e.time_zone.clone().unwrap_or("Asia/Jakarta".into()), "duration": e.duration, "allDay": e.all_day, "repeat": "none",
        "organizerEmail": "saya@uji.test", "attendees": [], "attendeesBefore": [], "titleChanged": false, "calendarChanged": false, "descriptionChanged": false, "locationChanged": false,
        "timeChanged": false, "timeZoneChanged": false, "alertChanged": false, "descriptionLoaded": true, "alertMinutes": null
    });
    v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    v
}

fn new_event() -> Value {
    json!({ "calendarId": "b", "title": "Baru", "start": "2027-02-01T09:00:00", "timeZone": "Asia/Jakarta", "duration": "PT1H", "allDay": false, "repeat": "none", "organizerEmail": "saya@uji.test", "attendees": ["budi@uji.test"] })
}

#[tokio::test]
async fn acara_baru_tidak_ganda_saat_jawaban_server_hilang() {
    for lost in ["CalendarEvent/set", "CalendarEvent/get"] {
        let f = fake("ganda@uji.test").await;
        queue_save(&f.a, "event_save", new_event()).unwrap();
        f.lose(lost);
        let _ = f.flush().await;
        f.flush().await.unwrap();
        assert_eq!(f.all("CalendarEvent").len(), 1, "{lost}");
        assert_eq!(f.invited(), 1, "undangan sekali saja: {lost}");
        assert!(f.a.db.lock().unwrap().ops().unwrap().is_empty());
        assert_eq!(f.a.db.lock().unwrap().events().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn kontak_baru_tidak_ganda_saat_jawaban_server_hilang() {
    for lost in ["ContactCard/set", "ContactCard/get"] {
        let f = fake("gandak@uji.test").await;
        queue_save(&f.a, "contact_save", json!({ "name": "Budi", "emails": [{ "value": "budi@uji.test" }] })).unwrap();
        f.lose(lost);
        let _ = f.flush().await;
        f.flush().await.unwrap();
        assert_eq!(f.all("ContactCard").len(), 1, "{lost}");
    }
}

#[tokio::test]
async fn suntingan_sesudah_jawaban_hilang_tetap_sampai() {
    let f = fake("hilang@uji.test").await;
    let id = queue_save(&f.a, "event_save", new_event()).unwrap();
    f.lose("CalendarEvent/set");
    assert!(f.flush().await.is_err());
    let e = f.a.db.lock().unwrap().event(&id).unwrap().unwrap();
    queue_save(&f.a, "event_save", edit(&e, json!({ "title": "Diganti", "titleChanged": true, "attendees": ["budi@uji.test"], "attendeesBefore": [{ "email": "budi@uji.test" }] }))).unwrap();
    f.flush().await.unwrap();
    let all = f.all("CalendarEvent");
    assert_eq!((all.len(), all[0]["title"].as_str()), (1, Some("Diganti")));
    assert_eq!(f.invited(), 1, "judul saja tidak mengirim undangan lagi");
}

#[tokio::test]
async fn suntingan_selama_acara_baru_dikirim_tidak_hilang() {
    let f = fake("sela@uji.test").await;
    let id = queue_save(&f.a, "event_save", new_event()).unwrap();
    let a = f.a.clone();
    *f.during.lock().unwrap() = Some(Box::new(move || {
        let mut v = new_event();
        v["id"] = json!(id);
        v["title"] = json!("Diganti");
        queue_save(&a, "event_save", v).unwrap();
    }));
    f.flush().await.unwrap();
    assert_eq!(f.a.db.lock().unwrap().events().unwrap().iter().map(|e| e.title.clone()).collect::<Vec<_>>(), ["Diganti"]);
    f.flush().await.unwrap();
    let all = f.all("CalendarEvent");
    assert_eq!((all.len(), all[0]["title"].as_str()), (1, Some("Diganti")));
    assert_eq!(f.invited(), 1);
}

#[tokio::test]
async fn hapus_selama_item_baru_dikirim_tidak_hidup_lagi() {
    for (save, delete, kind) in [("event_save", "event_delete", "CalendarEvent"), ("contact_save", "contact_delete", "ContactCard")] {
        let f = fake("selahapus@uji.test").await;
        let v = if save == "event_save" { new_event() } else { json!({ "name": "Budi", "emails": [{ "value": "budi@uji.test" }] }) };
        let id = queue_save(&f.a, save, v).unwrap();
        let a = f.a.clone();
        *f.during.lock().unwrap() = Some(Box::new(move || queue_delete(&a, save, delete, json!({ "id": id, "notify": true })).unwrap()));
        f.flush().await.unwrap();
        f.flush().await.unwrap();
        assert!(f.all(kind).is_empty(), "{kind}");
        assert!(f.a.db.lock().unwrap().events().unwrap().is_empty() && f.a.db.lock().unwrap().contacts(None).unwrap().is_empty());
    }
}

/// Dihapus setelah jawaban pembuatannya hilang, sebelum sempat dicoba lagi.
#[tokio::test]
async fn hapus_setelah_jawaban_hilang_tidak_hidup_lagi() {
    for (save, delete, kind) in [("event_save", "event_delete", "CalendarEvent"), ("contact_save", "contact_delete", "ContactCard")] {
        for during in [false, true] {
            let f = fake("hilanghapus@uji.test").await;
            let v = if save == "event_save" { new_event() } else { json!({ "name": "Budi", "emails": [{ "value": "budi@uji.test" }] }) };
            let id = queue_save(&f.a, save, v).unwrap();
            f.lose(&format!("{kind}/set"));
            let a = f.a.clone();
            let remove = move || queue_delete(&a, save, delete, json!({ "id": id, "notify": false })).unwrap();
            if during {
                *f.during.lock().unwrap() = Some(Box::new(remove));
                assert!(f.flush().await.is_err());
            } else {
                assert!(f.flush().await.is_err());
                remove();
            }
            assert_eq!(f.all(kind).len(), 1);
            f.flush().await.unwrap();
            assert!(f.all(kind).is_empty(), "{kind}, selama dikirim: {during}");
            let st = f.a.db.lock().unwrap();
            assert!(st.ops().unwrap().is_empty() && st.events().unwrap().is_empty() && st.contacts(None).unwrap().is_empty());
            // Undangan sudah terkirim, jadi pembatalannya juga.
            assert_eq!(f.world.lock().unwrap().sent.last().unwrap()["sendSchedulingMessages"] == true, save == "event_save");
        }
    }
}

#[tokio::test]
async fn hapus_item_yang_belum_pernah_dikirim_tidak_menghubungi_server() {
    let f = fake("belum@uji.test").await;
    let id = queue_save(&f.a, "event_save", new_event()).unwrap();
    queue_delete(&f.a, "event_save", "event_delete", json!({ "id": id, "notify": true })).unwrap();
    assert!(f.a.db.lock().unwrap().ops().unwrap().is_empty());
}

#[tokio::test]
async fn suntingan_selama_kontak_baru_dikirim_tidak_hilang() {
    let f = fake("selakontak@uji.test").await;
    let id = queue_save(&f.a, "contact_save", json!({ "name": "Budi", "emails": [{ "value": "budi@uji.test" }] })).unwrap();
    let a = f.a.clone();
    *f.during.lock().unwrap() = Some(Box::new(move || {
        queue_save(&a, "contact_save", json!({ "id": id, "name": "Budi Santoso", "emails": [{ "value": "budi@uji.test" }] })).unwrap();
    }));
    f.flush().await.unwrap();
    f.flush().await.unwrap();
    let all = f.all("ContactCard");
    assert_eq!((all.len(), all[0]["name"]["full"].as_str()), (1, Some("Budi Santoso")));
}

#[tokio::test]
async fn mengubah_deskripsi_tidak_mengembalikan_jam_dan_judul_dari_perangkat_lain() {
    let f = fake("dua@uji.test").await;
    let e = f.event(meeting());
    {
        let mut w = f.world.lock().unwrap();
        w.items["E1"]["start"] = json!("2027-02-02T14:00:00");
        w.items["E1"]["title"] = json!("Rapat pindah");
    }
    queue_save(&f.a, "event_save", edit(&e, json!({ "description": "Baru", "descriptionChanged": true }))).unwrap();
    f.flush().await.unwrap();
    let now = f.item("E1");
    assert_eq!((now["description"].as_str(), now["start"].as_str(), now["title"].as_str()), (Some("Baru"), Some("2027-02-02T14:00:00"), Some("Rapat pindah")));
}

#[tokio::test]
async fn antrean_v013_tanpa_penanda_judul_tetap_mengirim_judul() {
    let f = fake("lama@uji.test").await;
    let e = f.event(meeting());
    let mut v = edit(&e, json!({ "title": "Judul baru" }));
    // v0.1.3 selalu menulis titleChanged false untuk acara yang bukan seluruh seri.
    v.as_object_mut().unwrap().remove("calendarChanged");
    queue_save(&f.a, "event_save", v).unwrap();
    f.flush().await.unwrap();
    assert_eq!(f.item("E1")["title"], "Judul baru");
}

#[tokio::test]
async fn acara_tanpa_zona_tidak_dikunci_ke_zona_komputer() {
    let f = fake("apung@uji.test").await;
    let mut v = meeting();
    v.as_object_mut().unwrap().remove("timeZone");
    let e = f.event(v);
    queue_save(&f.a, "event_save", edit(&e, json!({ "title": "Minum obat", "titleChanged": true }))).unwrap();
    f.flush().await.unwrap();
    queue_save(&f.a, "event_save", edit(&e, json!({ "start": "2027-02-01T10:00:00", "timeChanged": true }))).unwrap();
    f.flush().await.unwrap();
    let now = f.item("E1");
    assert_eq!((now["title"].as_str(), now["start"].as_str(), &now["timeZone"]), (Some("Minum obat"), Some("2027-02-01T10:00:00"), &Value::Null), "{now}");
}

#[tokio::test]
async fn menghapus_yang_sudah_terhapus_di_server_bukan_galat() {
    let f = fake("hapus@uji.test").await;
    let e = f.event(meeting());
    f.a.db.lock().unwrap().upsert_contacts(&[Contact { id: "K1".into(), name: "Budi".into(), ..Default::default() }]).unwrap();
    f.world.lock().unwrap().items.remove("E1");
    queue_delete(&f.a, "event_save", "event_delete", json!({ "id": e.id })).unwrap();
    queue_delete(&f.a, "contact_save", "contact_delete", json!({ "id": "K1" })).unwrap();
    assert_eq!(f.flush().await.unwrap(), Vec::<String>::new());
}

#[tokio::test]
async fn gabung_kontak_membawa_alamat_catatan_dan_ulang_tahun() {
    let f = fake("gabung@uji.test").await;
    for (id, extra) in [
        ("K1", json!({ "notes": { "n1": { "note": "Satu" } } })),
        ("K2", json!({ "notes": { "n1": { "note": "Dua" } }, "addresses": { "a1": { "full": "Jalan Mawar 1" } }, "anniversaries": { "b": { "kind": "birth" } } })),
    ] {
        let mut v = json!({ "id": id, "uid": format!("u{id}"), "name": { "full": "Budi" }, "emails": { "e1": { "address": format!("{id}@uji.test") } } });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let mut w = f.world.lock().unwrap();
        w.items.insert(id.into(), v.clone());
        w.kinds.insert(id.into(), json!("ContactCard"));
        drop(w);
        f.a.db.lock().unwrap().upsert_contacts(&[crate::contacts::parse_contact(&v)]).unwrap();
    }
    crate::contact_tools::merge_remote(&f.s, &f.a.db, "acc", "K1", &["K2".into()]).await.unwrap();
    let all = f.all("ContactCard");
    assert_eq!(all.len(), 1);
    let notes: HashSet<&str> = all[0]["notes"].as_object().unwrap().values().filter_map(|n| n["note"].as_str()).collect();
    assert_eq!(notes, HashSet::from(["Satu", "Dua"]));
    assert!(all[0]["addresses"].to_string().contains("Jalan Mawar 1") && all[0]["anniversaries"].is_object(), "{}", all[0]);
}

#[test]
fn aturan_tahunan_hari_ke_n_menyebut_bulannya() {
    // Kamis keempat November (Thanksgiving). Tanpa byMonth, artinya Kamis keempat dalam setahun (RFC 8984 4.3.3).
    let rule = Rule { frequency: "yearly".into(), interval: 1, by_day: vec!["th".into()], nth: Some(4), ..Default::default() };
    let input: EventInput = serde_json::from_value(json!({ "calendarId": "b", "title": "x", "start": "2026-11-26T09:00:00", "timeZone": "UTC", "duration": "PT1H", "allDay": false, "repeat": "none", "rules": [rule] })).unwrap();
    let v = crate::calendar::build_create(&input, "u");
    assert_eq!(v["recurrenceRules"][0]["byMonth"], json!(["11"]), "{v}");
    let back = crate::calendar::parse_event(&v);
    assert!(!back.rules_partial && back.rules == vec![rule]);
    // Dari aplikasi lain tanpa bulan: aturan itu tidak boleh ditulis ulang dari pemahaman Lettra.
    let mut other = v.clone();
    other["recurrenceRules"][0].as_object_mut().unwrap().remove("byMonth");
    assert!(crate::calendar::parse_event(&other).rules_partial);
    // Dua minggu sekali dengan minggu yang dimulai hari Minggu: kelompok harinya berbeda.
    let week = json!({ "id": "x", "start": "2026-12-05T09:00:00", "recurrenceRules": [{ "frequency": "weekly", "interval": 2, "firstDayOfWeek": "su", "byDay": [{ "day": "sa" }, { "day": "su" }] }] });
    assert!(crate::calendar::parse_event(&week).rules_partial);
}

#[test]
fn isian_panjang_dari_aplikasi_lain_tidak_menghalangi_perubahan_lain() {
    let e = crate::calendar::parse_event(&meeting());
    let many: Vec<String> = (0..60).map(|i| format!("p{i}@uji.test")).collect();
    let before: Vec<Value> = many.iter().map(|m| json!({ "email": m })).collect();
    let check = |extra: Value| crate::calendar::validate(&serde_json::from_value(edit(&e, extra)).unwrap());
    assert_eq!(check(json!({ "location": "x".repeat(300), "alertMinutes": 10, "alertChanged": true })), Ok(()));
    assert_eq!(check(json!({ "title": "x".repeat(300) })), Ok(()));
    assert_eq!(check(json!({ "attendees": many, "attendeesBefore": before })), Ok(()));
    assert!(check(json!({ "location": "x".repeat(300), "locationChanged": true })).is_err());
    assert!(check(json!({ "attendees": many })).is_err());
    assert!(check(json!({ "title": "x".repeat(300), "titleChanged": true })).is_err());
}

#[test]
fn acara_pst_berdeskripsi_panjang_tetap_masuk() {
    let at = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&chrono::Utc);
    let e = crate::pst::PstEvent {
        title: "Rapat".into(), location: String::new(), description: "x".repeat(6000),
        start: Some(at("2026-12-01T02:00:00Z")), end: Some(at("2026-12-01T03:00:00Z")), all_day: false, recur: None, recur_unreadable: false,
    };
    assert_eq!(crate::commands::pst_event_inputs(&e, "b", "saya@uji.test").len(), 1);
}

fn due(e: &Event, last: &str, now: &str) -> Vec<String> {
    let at = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&chrono::Utc);
    crate::reminders::due_events(&[e.clone()], at(last), at(now), &HashSet::new()).into_iter().map(|d| d.key).collect()
}

#[test]
fn pengingat_dua_minggu_sebelumnya_muncul() {
    let mut e = crate::calendar::parse_event(&meeting());
    e.alerts = vec![Alert { id: "a".into(), offset_seconds: -14 * 86_400, absolute: None }];
    assert_eq!(due(&e, "2027-01-18T01:59:00Z", "2027-01-18T02:00:10Z").len(), 1);
    e.alerts = vec![Alert { id: "a".into(), offset_seconds: 0, absolute: Some("2027-01-10T02:00:00Z".into()) }];
    assert_eq!(due(&e, "2027-01-10T01:59:00Z", "2027-01-10T02:00:10Z").len(), 1);
}

#[test]
fn pengingat_pada_waktu_tertentu_hanya_sekali_untuk_satu_seri() {
    let mut e = crate::calendar::parse_event(&meeting());
    e.rules = vec![Rule { frequency: "daily".into(), interval: 1, ..Default::default() }];
    e.alerts = vec![Alert { id: "a".into(), offset_seconds: 0, absolute: Some("2027-01-31T02:00:00Z".into()) }];
    assert_eq!(due(&e, "2027-01-31T01:59:00Z", "2027-01-31T02:00:10Z").len(), 1);
}

#[test]
fn kejadian_yang_dipindah_diingatkan_lagi() {
    let mut e = crate::calendar::parse_event(&meeting());
    e.rules = vec![Rule { frequency: "daily".into(), interval: 1, ..Default::default() }];
    e.alerts = vec![Alert { id: "a".into(), offset_seconds: -600, absolute: None }];
    let before = due(&e, "2027-02-01T01:49:00Z", "2027-02-01T01:50:10Z");
    e.overrides = json!({ "2027-02-01T09:00:00": { "start": "2027-02-01T15:00:00" } });
    let after = due(&e, "2027-02-01T07:49:00Z", "2027-02-01T07:50:10Z");
    assert_eq!((before.len(), after.len()), (1, 1));
    assert_ne!(before, after, "kunci yang sama berarti pengingat kedua ditelan");
}

#[test]
fn banyak_seri_panjang_tetap_cepat() {
    let mut e = crate::calendar::parse_event(&meeting());
    e.start = "1995-01-01T09:00:00".into();
    e.rules = vec![Rule { frequency: "daily".into(), interval: 1, ..Default::default() }];
    let at = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&chrono::Utc);
    let t = std::time::Instant::now();
    let n: usize = (0..300).map(|_| crate::recurrence::expand(&e, at("2027-01-01T00:00:00Z"), at("2027-02-15T00:00:00Z")).len()).sum();
    println!("expand 300 seri harian sejak 1995: {n} kejadian, {:?}", t.elapsed());
    assert_eq!(n, 300 * 45);
}

#[tokio::test]
async fn saringan_uid_yang_diabaikan_server_tidak_mengubah_acara_lain() {
    let f = fake("abai@uji.test").await;
    f.event(meeting());
    f.world.lock().unwrap().ignore_filter = true;
    queue_save(&f.a, "event_save", new_event()).unwrap();
    f.flush().await.unwrap();
    assert_eq!((f.all("CalendarEvent").len(), f.item("E1")["title"].as_str()), (2, Some("Rapat")));
}

fn mail_conf(base: &str, ews: bool) -> crate::mailconf::MailConf {
    let server = json!({ "host": "127.0.0.1", "port": 1, "security": "tls", "username": "u" });
    let mut v = json!({ "protocol": if ews { "ews" } else { "imap" }, "incoming": server, "smtp": server });
    if ews {
        v["ewsUrl"] = json!(format!("{base}/ews"));
    }
    serde_json::from_value(v).unwrap()
}

#[tokio::test]
async fn exchange_suntingan_dan_hapusan_selama_acara_baru_dikirim_tidak_hilang() {
    for remove in [false, true] {
        let during: Arc<Mutex<Option<Hook>>> = Default::default();
        let d2 = during.clone();
        let (base, log) = http(move |_, body| {
            let name = ["CreateItem", "UpdateItem", "DeleteItem", "GetItem"].into_iter().find(|n| body.contains(&format!("<m:{n}"))).unwrap_or("Lain");
            if name == "CreateItem" {
                let hook = d2.lock().unwrap().take();
                if let Some(f) = hook {
                    f();
                }
            }
            (200, format!(r#"<s:Envelope xmlns:s="s" xmlns:m="m" xmlns:t="t"><s:Body><m:{name}Response><m:ResponseMessages><m:{name}ResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:CalendarItem><t:ItemId Id="X1" ChangeKey="k"/></t:CalendarItem></m:Items></m:{name}ResponseMessage></m:ResponseMessages></m:{name}Response></s:Body></s:Envelope>"#))
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let conf = mail_conf(&base, true);
        let a = for_test(dir.path(), Account { email: "ews@uji.test".into(), server: base.parse().unwrap(), mail: Some(conf.clone()) }, "x");
        let ews = crate::ews::Ews::new(&conf, "x").unwrap();
        let id = queue_save(&a, "event_save", new_event()).unwrap();
        let a2 = a.clone();
        *during.lock().unwrap() = Some(Box::new(move || {
            if remove {
                return queue_delete(&a2, "event_save", "event_delete", json!({ "id": id, "notify": true })).unwrap();
            }
            let mut v = new_event();
            v["id"] = json!(id);
            v["title"] = json!("Diganti");
            queue_save(&a2, "event_save", v).unwrap();
        }));
        crate::ews::flush(&ews, &a.db).await.unwrap();
        assert_eq!(crate::ews::flush(&ews, &a.db).await.unwrap(), Vec::<String>::new());
        let log = log.lock().unwrap();
        let has = |x: &str, y: &str| log.iter().any(|l| l.contains(x) && l.contains(y));
        assert_eq!(log.iter().filter(|l| l.contains("<m:CreateItem")).count(), 1);
        if remove {
            assert!(has("<m:DeleteItem", "X1"), "{log:?}");
        } else {
            assert!(has("<m:UpdateItem", "Diganti") && !has("<m:UpdateItem", "calendar:Start"), "{log:?}");
        }
    }
}

/// Exchange membuat itemnya, tetapi jawabannya tidak sampai. Percobaan berikutnya mengenalinya, termasuk bila sudah disunting.
#[tokio::test]
async fn exchange_item_baru_tidak_ganda_bila_jawaban_hilang() {
    for (kind, edit, remove) in [("event_save", false, false), ("event_save", true, false), ("contact_save", false, false), ("event_save", false, true), ("contact_save", false, true)] {
        let mark: Arc<Mutex<Option<String>>> = Default::default();
        let m2 = mark.clone();
        let (base, log) = http(move |_, body| {
            let name = ["CreateItem", "UpdateItem", "DeleteItem", "FindItem", "GetItem"].into_iter().find(|n| body.contains(&format!("<m:{n}"))).unwrap_or("Lain");
            let value = |x: &str| x.split("<t:Value>").nth(1).and_then(|x| x.split('<').next()).map(str::to_string);
            if name == "CreateItem" {
                *m2.lock().unwrap() = value(body);
                return (503, String::new());
            }
            let found = m2.lock().unwrap().clone().unwrap_or_default();
            let tag = if kind == "event_save" { "CalendarItem" } else { "Contact" };
            (200, format!(r#"<s:Envelope xmlns:s="s" xmlns:m="m" xmlns:t="t"><s:Body><m:{name}Response><m:ResponseMessages><m:{name}ResponseMessage ResponseClass="Success"><m:ResponseCode>NoError</m:ResponseCode><m:Items><t:{tag}><t:ItemId Id="X1"/><t:ExtendedProperty><t:Value>{found}</t:Value></t:ExtendedProperty></t:{tag}></m:Items></m:{name}ResponseMessage></m:ResponseMessages></m:{name}Response></s:Body></s:Envelope>"#))
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let conf = mail_conf(&base, true);
        let a = for_test(dir.path(), Account { email: "ews@uji.test".into(), server: base.parse().unwrap(), mail: Some(conf.clone()) }, "x");
        let ews = crate::ews::Ews::new(&conf, "x").unwrap();
        let input = if kind == "event_save" { new_event() } else { json!({ "name": "Sari", "emails": [{ "value": "sari@uji.test" }], "phones": [], "organization": "" }) };
        let id = queue_save(&a, kind, input).unwrap();
        assert!(matches!(crate::ews::flush(&ews, &a.db).await, Err(crate::jmap::Error::Offline(_))));
        if edit {
            let mut v = new_event();
            v["id"] = json!(id);
            v["title"] = json!("Diganti");
            queue_save(&a, kind, v).unwrap();
        }
        if remove {
            let delete = if kind == "event_save" { "event_delete" } else { "contact_delete" };
            queue_delete(&a, kind, delete, json!({ "id": id, "notify": false })).unwrap();
        }
        for _ in 0..2 {
            assert_eq!(crate::ews::flush(&ews, &a.db).await.unwrap(), Vec::<String>::new());
        }
        let log = log.lock().unwrap();
        assert_eq!(log.iter().filter(|l| l.contains("<m:CreateItem")).count(), 1, "{kind} dibuat dua kali");
        assert_eq!(log.iter().any(|l| l.contains("<m:UpdateItem") && l.contains("Diganti")), edit);
        assert_eq!(log.iter().any(|l| l.contains("<m:DeleteItem") && l.contains("X1")), remove, "{kind}");
        assert!(a.db.lock().unwrap().ops().unwrap().is_empty());
    }
}

/// CalDAV dan CardDAV: berkasnya sampai, jawabannya hilang, lalu itemnya dihapus.
#[tokio::test]
async fn dav_hapus_setelah_jawaban_hilang_tidak_hidup_lagi() {
    for (save, delete) in [("event_save", "event_delete"), ("contact_save", "contact_delete")] {
        for during in [false, true] {
            let files: Arc<Mutex<std::collections::HashMap<String, String>>> = Default::default();
            let hook: Arc<Mutex<Option<Hook>>> = Default::default();
            let (f2, h2, lost) = (files.clone(), hook.clone(), Mutex::new(!during));
            let (base, _) = http(move |path, body| {
                if let Some(p) = path.strip_prefix("DELETE ") {
                    return (if f2.lock().unwrap().remove(p).is_some() { 204 } else { 404 }, String::new());
                }
                if body.is_empty() {
                    return f2.lock().unwrap().get(path).map_or((404, String::new()), |t| (200, t.clone()));
                }
                f2.lock().unwrap().insert(path.into(), body.into());
                if let Some(h) = h2.lock().unwrap().take() {
                    h();
                }
                (if std::mem::take(&mut *lost.lock().unwrap()) { 503 } else { 201 }, String::new())
            })
            .await;
            let dir = tempfile::tempdir().unwrap();
            let a = for_test(dir.path(), Account { email: "davhapus@uji.test".into(), server: base.parse().unwrap(), mail: Some(mail_conf(&base, false)) }, "x");
            {
                let mut st = a.db.lock().unwrap();
                st.set_meta(crate::dav::WRITE_BOOK, "/b/").unwrap();
                st.replace_calendars(&[crate::calendar::Calendar { id: "/c/".into(), name: "K".into(), color: None, is_default: true, is_visible: true, can_write: true }]).unwrap();
            }
            let st: crate::dav::DavState = serde_json::from_value(json!({ "calendar": format!("{base}/"), "contacts": format!("{base}/"), "url": null, "username": null, "hosts": [] })).unwrap();
            let mut v = if save == "event_save" { new_event() } else { json!({ "name": "Budi", "emails": [{ "value": "budi@uji.test" }] }) };
            if save == "event_save" {
                v["calendarId"] = json!("/c/");
                v["attendees"] = json!([]);
            }
            let id = queue_save(&a, save, v).unwrap();
            let a2 = a.clone();
            let remove = move || queue_delete(&a2, save, delete, json!({ "id": id, "notify": false })).unwrap();
            let flush = async || if save == "event_save" { crate::dav_events::flush(&a, &st).await } else { crate::dav::flush(&a, &st).await };
            if during {
                *hook.lock().unwrap() = Some(Box::new(remove));
                flush().await.unwrap();
            } else {
                assert!(flush().await.is_err());
                remove();
            }
            assert_eq!(files.lock().unwrap().len(), 1);
            assert!(flush().await.unwrap().0.is_empty());
            assert!(files.lock().unwrap().is_empty(), "{save}, selama dikirim: {during}");
            let db = a.db.lock().unwrap();
            assert!(db.ops().unwrap().is_empty() && db.events().unwrap().is_empty() && db.contacts(None).unwrap().is_empty(), "{save}, {during}");
        }
    }
}

#[tokio::test]
async fn gabung_kontak_carddav_membawa_isi_yang_tidak_ditampilkan() {
    let store: Arc<Mutex<std::collections::HashMap<String, String>>> = Default::default();
    let card = |x: &str| format!("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Budi\r\n{x}\r\nEND:VCARD\r\n");
    store.lock().unwrap().extend([("/1.vcf".to_string(), card("NOTE:Satu")), ("/2.vcf".to_string(), card("ADR:;;Jalan Mawar 1;;;;"))]);
    let s2 = store.clone();
    let (base, _) = http(move |path, body| {
        let mut s = s2.lock().unwrap();
        if path == "/rusak.vcf" {
            return (403, String::new());
        }
        if !body.is_empty() {
            s.insert(path.into(), body.into());
        }
        s.get(path).map_or((404, String::new()), |t| (200, t.clone()))
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let a = for_test(dir.path(), Account { email: "dav@uji.test".into(), server: base.parse().unwrap(), mail: Some(mail_conf(&base, false)) }, "x");
    let dav = crate::dav::Dav::new(&a, &Default::default()).unwrap();
    let at = |p: &str| reqwest::Url::parse(&format!("{base}{p}")).unwrap();
    crate::dav::gather(&dav, &at("/1.vcf"), &[at("/2.vcf"), at("/hilang.vcf")]).await.unwrap();
    let now = store.lock().unwrap()["/1.vcf"].clone();
    assert!(now.contains("NOTE:Satu") && now.contains("Jalan Mawar 1"), "{now}");
    // Yang tidak bisa dibaca tidak boleh dianggap sudah terhapus, karena sesudah ini kartunya dihapus.
    assert!(crate::dav::gather(&dav, &at("/1.vcf"), &[at("/rusak.vcf")]).await.is_err());
}

/// Berkas rusak dari luar tidak boleh membuat Lettra berhenti (rilis memakai panic = abort) atau macet.
#[test]
fn berkas_rusak_tidak_membuat_panik() {
    let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTIMEZONE\r\nTZID:X\r\nBEGIN:STANDARD\r\nDTSTART:19700101T000000\r\nTZOFFSETFROM:+0700\r\nTZOFFSETTO:+0700\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART;TZID=X:20260105T090000\r\nDTEND;TZID=X:20260105T100000\r\nRRULE:FREQ=YEARLY;INTERVAL=2;BYMONTH=1;BYDAY=-1MO;UNTIL=20300101T000000Z\r\nEXDATE;TZID=X:20270105T090000\r\nATTENDEE;CN=\"Budi é\";PARTSTAT=ACCEPTED:mailto:b@x.test\r\nORGANIZER:mailto:a@x.test\r\nSUMMARY:Rapat é\\, satu\r\nBEGIN:VALARM\r\nTRIGGER:-P1DT2H\r\nACTION:DISPLAY\r\nEND:VALARM\r\nEND:VEVENT\r\nBEGIN:VTODO\r\nUID:t\r\nDUE:20260105T090000Z\r\nDURATION:P1W\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
    let vcf = "BEGIN:VCARD\r\nVERSION:3.0\r\nitem1.EMAIL;TYPE=WORK,PREF:é@x.test\r\nitem1.X-ABLabel:x\r\nN:Sé;Budi;;;\r\nFN:Budi é\r\nTEL;VALUE=uri:tel:+62\r\nORG:A;B\\;C\r\nUID:urn:uuid:1\r\nEND:VCARD\r\n";
    let bits: [&str; 14] = ["99999999999999999999", ":", ";", "\"", "\\", "=", "\r\n", "\r\n ", "é", "-", "BEGIN:VEVENT\r\n", "END:VEVENT\r\n", "00000000T000000", "🎉"];
    let mut seed = 7u64;
    let mut rnd = |n: usize| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) as usize % n };
    let at = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&chrono::Utc);
    let now = at("2026-12-01T00:00:00Z");
    for _ in 0..6000 {
        for source in [ics, vcf] {
            let mut c: Vec<char> = source.chars().collect();
            for _ in 0..1 + rnd(4) {
                let p = rnd(c.len());
                match rnd(3) {
                    0 => { let e = (p + 1 + rnd(12)).min(c.len()); c.drain(p..e); }
                    1 => { let b = bits[rnd(bits.len())]; c.splice(p..p, b.chars()); }
                    _ => c[p] = char::from(33 + rnd(90) as u8),
                }
                if c.is_empty() { c.push('x'); }
            }
            let text: String = c.into_iter().collect();
            for e in crate::ical::parse(&text, "x", "c", "", Some(chrono_tz::Asia::Jakarta)) {
                let _ = crate::recurrence::expand(&e, now, at("2027-12-31T00:00:00Z"));
                let _ = crate::ical_edit::remove(&text, &e.id, None, now);
                let input = serde_json::from_value(edit(&e, json!({ "title": "b", "start": "2026-03-01T01:00:00" }))).unwrap();
                let _ = crate::ical_edit::edit(&text, &e.id, &e, &input, None, now);
            }
            if let Some(i) = crate::ical_edit::reply::Invite::read(&text, None) {
                let _ = i.reply(&["b@x.test".into()], "accepted", now);
                let _ = crate::ical_edit::reply::answer(&text, &i, &["b@x.test".into()], "accepted", None, now);
            }
            for card in crate::vcard::split(&text) {
                if let Some(k) = crate::vcard::parse(&card, "", "") {
                    let input = serde_json::from_value(json!({ "name": "z", "emails": [{ "value": "a@b.test" }] })).unwrap();
                    let _ = crate::vcard::edit(&card, &k, &input);
                }
                let _ = crate::vcard::absorb(vcf, &card);
                let _ = crate::vcard::imported(&card);
            }
        }
    }
    for len in 0..120usize {
        for _ in 0..200 {
            let mut b: Vec<u8> = (0..len).map(|_| if rnd(3) == 0 { 255 } else { rnd(256) as u8 }).collect();
            for (i, v) in [0x04, 0x30, 0x04, 0x30, 0x0A + rnd(4) as u8, 0x20, rnd(5) as u8, 0].into_iter().enumerate() {
                if let Some(x) = b.get_mut(i) { *x = v; }
            }
            let _ = crate::pst_recur::parse(&b);
            let _ = crate::pst_recur::parse_task(&b);
        }
    }
}
