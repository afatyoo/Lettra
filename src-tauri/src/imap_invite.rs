//! Undangan rapat di email akun IMAP: kartu undangan dan jawabannya.
//! Server yang mengirim undangan sendiri (RFC 6638) cukup diberi tahu lewat kalender; selain itu balasan dikirim lewat email.
use crate::account::Active;
use crate::calendar::{Event, Participant};
use crate::dav::db;
use crate::dav_events::{base_of, invites};
use crate::ical;
use crate::ical_edit::reply::{as_request, Invite};
use crate::invitation::{is_calendar, InvitationInfo, MAX_ICS_BYTES, STATUSES};
use crate::jmap::Error;
use crate::lang::tr;
use crate::ops::{self, Outgoing};
use crate::recurrence::{format_local, local_to_utc, parse_local};
use crate::store::{Attachment, Op, Store};
use chrono::Utc;
use serde_json::{json, Value};

/// Semua alamat pengguna menurut server kalender, termasuk alias.
pub const MINE: &str = "dav.mine";
const UNREADABLE: &str = "Undangan tidak bisa dibaca";

/// Alamat email yang aman ditulis di header dan .ics.
fn valid(mail: &str) -> bool {
    !mail.contains(|c: char| c.is_control() || c.is_whitespace() || ",;:<>\"".contains(c)) && mail.parse::<lettre::Address>().is_ok()
}

/// Alamat pengguna dalam huruf kecil. Alamat akun selalu yang pertama.
fn addresses(a: &Active) -> Vec<String> {
    let server: Vec<String> = db(a).meta(MINE).ok().flatten().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    let login = a.mail().map(|m| m.incoming.username.clone());
    let mut out = vec![a.account.email.trim().to_lowercase()];
    for m in server.into_iter().chain(login).map(|m| m.trim().to_lowercase()) {
        if valid(&m) && !out.contains(&m) {
            out.push(m);
        }
    }
    out
}

fn email_of(blob: &str) -> Option<&str> {
    blob.strip_prefix("imap:")?.rsplit_once(':').map(|(id, _)| id)
}

fn keep(a: &Active, blob: &str, text: &str) -> Result<(), String> {
    let Some(id) = email_of(blob) else { return Ok(()) };
    let st = db(a);
    let Some(mut body) = st.body(id)? else { return Ok(()) };
    body.calendars.insert(blob.to_string(), text.to_string());
    st.set_body(id, &body)
}

/// Isi .ics satu lampiran, dari cache atau server email.
async fn ics(a: &Active, blob: &str) -> Result<String, Error> {
    let id = email_of(blob).ok_or_else(|| Error::Rejected("Undangan tidak ditemukan".into()))?;
    if let Some(text) = db(a).body(id)?.and_then(|mut b| b.calendars.remove(blob)) {
        return Ok(text);
    }
    let data = {
        let mut s = a.imap().await?;
        crate::imap::attachment(&mut s, blob).await?.2
    };
    if data.len() > MAX_ICS_BYTES {
        return Err(Error::Rejected("Berkas paling besar 2 MB".into()));
    }
    let text = crate::vcard::decode_file(&data);
    keep(a, blob, &text)?;
    Ok(text)
}

fn me_in(e: &Event, mine: &[String]) -> Option<Participant> {
    mine.iter().find_map(|m| e.participants.iter().find(|p| p.email.eq_ignore_ascii_case(m))).cloned()
}

/// "request" hanya bila memang ada yang perlu dijawab; "publish" = sekadar informasi, tanpa tombol.
fn method(i: &Invite, mine: &[String]) -> String {
    let own = mine.contains(&i.event.organizer_email);
    match i.method.as_str() {
        "request" | "" if own => "publish".into(),
        "" => if me_in(&i.event, mine).is_some() { "request" } else { "publish" }.into(),
        m => m.into(),
    }
}

/// Acara yang dimaksud undangan di kalender yang bisa ditulis, dan berkasnya. Berkas tanpa acara: serinya ada,
/// tapi kejadian ini belum pernah diubah.
fn on_calendar(st: &Store, i: &Invite) -> Result<(Option<Event>, Option<String>), String> {
    let calendars = st.calendars()?;
    let rank = |e: &Event| calendars.iter().find(|c| c.id == e.calendar_id && c.can_write).map(|c| !c.is_default);
    let mut list: Vec<Event> = st.events()?.into_iter().filter(|e| e.uid == i.event.uid && rank(e).is_some()).collect();
    list.sort_by_key(|e| (rank(e), e.id.clone()));
    let path = list.first().map(|e| base_of(&e.id).to_string());
    list.retain(|e| path.as_deref() == Some(base_of(&e.id)));
    let series = list.iter().find(|e| !e.series_part);
    Ok((list.iter().find(|e| i.matches(e, series)).cloned(), path))
}

/// Berkas acara dengan UID ini di cache, selain `not`.
pub fn path_of(st: &Store, i: &Invite, not: Option<&str>) -> Result<Option<String>, String> {
    Ok(on_calendar(st, i)?.1.filter(|p| !p.starts_with("local-") && Some(p.as_str()) != not))
}

/// Dua undangan untuk acara yang sama, atau kejadian yang sama dari satu seri.
fn key(i: &Invite) -> String {
    format!("{} {}", i.event.uid, i.event.id)
}

fn waiting(st: &Store, i: &Invite) -> Option<Op> {
    st.ops().ok()?.into_iter().find(|o| o.kind == "event_answer" && o.payload["key"].as_str() == Some(&key(i)))
}

fn card(st: &Store, blob: &str, i: &Invite, mine: &[String]) -> InvitationInfo {
    let e = &i.event;
    let method = method(i, mine);
    let (found, _) = on_calendar(st, i).unwrap_or_default();
    // Jadwalnya lain: undangan ini lebih baru atau lebih lama, jadi jawaban di kalender bukan untuk undangan ini.
    let same = found.as_ref().filter(|f| f.sequence == e.sequence || i.same_time(f));
    let me = same.and_then(|f| me_in(f, mine)).or_else(|| me_in(e, mine));
    let answer = waiting(st, i).and_then(|o| o.payload["status"].as_str().map(str::to_string));
    let (mut start, mut zone) = (e.start.clone(), e.time_zone.clone());
    // Banyak pengirim menulis jam dalam UTC; tampilkan jam di komputer ini.
    if let (false, Some("UTC"), Some(tz), Some(at)) = (e.all_day, zone.as_deref(), ical::machine_zone(), parse_local(&start)) {
        start = format_local(local_to_utc(Some(chrono_tz::Tz::UTC), at).with_timezone(&tz).naive_local());
        zone = Some(tz.name().to_string());
    }
    InvitationInfo {
        blob_id: blob.to_string(),
        uid: e.uid.clone(),
        title: e.title.clone(),
        start_local: start,
        time_zone: zone,
        duration: e.duration.clone(),
        all_day: e.all_day,
        location: e.location.clone(),
        organizer: e.organizer_email.clone(),
        my_status: answer.or(me.as_ref().map(|p| p.status.clone())).filter(|_| method == "request"),
        my_participant_id: me.map(|p| p.id),
        already_in_calendar: found.is_some(),
        event_id: found.map(|f| f.id),
        method,
        error: None,
    }
}

/// Kartu undangan untuk lampiran .ics. Gagal per lampiran, tidak menggagalkan email.
pub async fn cards(a: &Active, attachments: &[&Attachment]) -> Vec<InvitationInfo> {
    let mine = addresses(a);
    let mut out: Vec<InvitationInfo> = Vec::new();
    for att in attachments.iter().filter(|x| is_calendar(&x.mime, &x.name)) {
        let broken = |e: String| InvitationInfo { blob_id: att.blob_id.clone(), title: att.name.clone(), error: Some(e), ..Default::default() };
        if att.size > MAX_ICS_BYTES as u64 {
            out.push(broken("Berkas paling besar 2 MB".into()));
            continue;
        }
        match ics(a, &att.blob_id).await {
            Ok(text) => match Invite::read(&text, ical::machine_zone()) {
                Some(i) => {
                    let c = card(&db(a), &att.blob_id, &i, &mine);
                    // Banyak pengirim menaruh undangan yang sama dua kali: sebagai isi dan sebagai lampiran.
                    if !out.iter().any(|o| (&o.uid, &o.start_local, &o.method) == (&c.uid, &c.start_local, &c.method)) {
                        out.push(c);
                    }
                }
                None => out.push(broken(UNREADABLE.into())),
            },
            Err(e) => {
                let offline = matches!(e, Error::Offline(_));
                out.push(broken(e.to_string()));
                if offline {
                    break;
                }
            }
        }
    }
    out
}

/// Email balasan untuk penyelenggara, siap masuk antrean.
fn reply_mail(a: &Active, i: &Invite, mine: &[String], status: &str) -> Result<Value, String> {
    let to = i.event.organizer_email.clone();
    if !valid(&to) {
        return Err("Alamat penyelenggara tidak valid".into());
    }
    let calendar = i.reply(mine, status, Utc::now())?;
    let word = match status {
        "accepted" => tr("Diterima", "Accepted"),
        "declined" => tr("Ditolak", "Declined"),
        _ => tr("Mungkin", "Tentative"),
    };
    let title: String = i.event.title.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
    let subject = format!("{word}: {title}");
    let domain = a.account.email.split('@').nth(1).unwrap_or("lettra.local");
    let mail = Outgoing { to, text: subject.clone(), subject, message_id: format!("{}@{domain}", crate::auth::pkce::random_token()), calendar, ..Default::default() };
    let mut p = serde_json::to_value(mail).map_err(|e| e.to_string())?;
    p["account"] = json!(a.account.email);
    p["answerTo"] = json!(key(i));
    Ok(p)
}

/// Catat jawaban di antrean dan tampilkan langsung. Tersimpan juga saat offline.
pub async fn respond(a: &Active, blob: &str, status: &str) -> Result<Event, String> {
    if !STATUSES.contains(&status) {
        return Err("Jawaban tidak dikenal".into());
    }
    let text = ics(a, blob).await?;
    let i = Invite::read(&text, ical::machine_zone()).ok_or(UNREADABLE)?;
    let mine = addresses(a);
    match method(&i, &mine).as_str() {
        "request" => {}
        "cancel" => return Err("Acara ini sudah dibatalkan".into()),
        _ => return Err("Undangan ini tidak perlu dijawab".into()),
    }
    let server_replies = invites(a);
    let mut st = db(a);
    let calendars = st.calendars()?;
    let calendar = calendars.iter().find(|c| c.is_default && c.can_write).or_else(|| calendars.iter().find(|c| c.can_write)).map(|c| c.id.clone());
    let (found, path) = on_calendar(&st, &i)?;
    if let Some(f) = &found {
        i.check_stale(f)?;
    }
    let by_mail = calendar.is_none() || !server_replies;
    let answered = match i.answered(&mine, status) {
        // Diundang lewat alamat lain, tapi server sudah mencatat pengguna sebagai peserta.
        Err(_) if !by_mail && found.as_ref().is_some_and(|f| me_in(f, &mine).is_some()) => i.text.clone(),
        other => other?,
    };
    let mail = if by_mail { Some(reply_mail(a, &i, &mine, status)?) } else { None };

    if let Some(calendar) = calendar {
        let old = waiting(&st, &i);
        let (id, temp) = match (&old, path.filter(|p| !p.starts_with("local-"))) {
            (Some(o), _) => (o.payload["id"].clone(), o.payload["tempId"].clone()),
            // Kejadian yang belum punya isi sendiri: jangan ubah jawaban untuk serinya.
            (None, Some(path)) => (json!(found.as_ref().map_or(format!("{path}#baru"), |f| f.id.clone())), Value::Null),
            (None, None) => {
                let temp = format!("local-{}", Utc::now().timestamp_nanos_opt().unwrap_or_default());
                st.upsert_events(&ical::parse(&answered, &temp, &calendar, "", ical::machine_zone()))?;
                (Value::Null, json!(temp))
            }
        };
        let p = json!({ "id": id, "tempId": temp, "calendarId": calendar, "title": i.event.title, "key": key(&i), "status": status, "mine": mine, "invite": answered });
        ops::apply_local(&mut st, "event_answer", &p)?;
        match old {
            Some(o) => st.set_op_payload(o.id, &p)?,
            None => {
                st.push_op("event_answer", &p)?;
            }
        }
    }
    if let Some(mail) = mail {
        // Jawaban sebelumnya yang belum terkirim tidak perlu lagi dikirim.
        for o in st.ops()?.into_iter().filter(|o| o.kind == "send" && o.payload["answerTo"] == mail["answerTo"]) {
            st.delete_op(o.id)?;
        }
        st.push_op("send", &mail)?;
    }
    let now = on_calendar(&st, &i)?.0;
    drop(st);
    if by_mail {
        if let Some(t) = as_request(&answered) {
            keep(a, blob, &t)?;
        }
    }
    Ok(now.unwrap_or(i.event))
}

#[cfg(test)]
#[path = "imap_invite_tests.rs"]
mod tests;
