//! Kontak dan kalender akun Exchange lewat EWS (Tahap D).
//! Kalender dibaca dengan CalendarView (pengulangan sudah dipecah per kejadian oleh server),
//! jendela 90 hari ke belakang sampai 365 hari ke depan.
use crate::calendar::{Alert, Calendar, Event, EventInput, Participant, RecurrenceChange};
use crate::contacts::{Contact, ContactInput, Labeled};
use crate::ews::{esc, Ews, Node};
use crate::jmap::Error;
use chrono::{Duration, NaiveDateTime, TimeZone, Utc};

fn db(d: &crate::sync::Db) -> std::sync::MutexGuard<'_, crate::store::Store> {
    d.lock().unwrap_or_else(|p| p.into_inner())
}

const PAST_DAYS: i64 = 90;
const FUTURE_DAYS: i64 = 365;

// ---------- kontak ----------

/// Kunci telepon EWS dari label Lettra, dan sebaliknya.
fn phone_key(label: Option<&str>, used: &[&str]) -> Option<&'static str> {
    let wanted: &[&'static str] = match label {
        Some("work") => &["BusinessPhone", "BusinessPhone2", "OtherTelephone"],
        Some("private") | Some("home") => &["HomePhone", "HomePhone2", "OtherTelephone"],
        _ => &["MobilePhone", "OtherTelephone", "BusinessPhone2", "HomePhone2"],
    };
    wanted.iter().copied().find(|k| !used.contains(k))
}

fn phone_label(key: &str) -> Option<String> {
    if key.starts_with("Business") {
        Some("work".into())
    } else if key.starts_with("Home") {
        Some("private".into())
    } else {
        None
    }
}

/// Isi `EmailAddresses` atau `PhoneNumbers`: kunci dan nilainya, tanpa yang kosong.
fn entries(n: &Node, field: &str) -> Vec<(String, String)> {
    let value = |e: &Node| e.text.trim().trim_start_matches("SMTP:").trim_start_matches("smtp:").to_string();
    n.child(field).map(|c| c.all("Entry").map(|e| (e.attr("Key").unwrap_or_default().to_string(), value(e))).filter(|(_, v)| !v.is_empty()).collect()).unwrap_or_default()
}

pub fn contact_of(n: &Node, book: &str) -> Option<Contact> {
    let id = n.child("ItemId")?.attr("Id")?.to_string();
    let mut emails: Vec<(String, String)> = entries(n, "EmailAddresses");
    emails.sort();
    let emails: Vec<Labeled> = emails.into_iter().map(|(_, v)| Labeled { value: v, label: None }).collect();
    // Anggota grup Exchange berupa alamat email, jadi uid kontak dibuat dari email pertamanya.
    let uid = emails.first().map(|e| member_uid(&e.value)).unwrap_or_else(|| id.clone());
    let phones = entries(n, "PhoneNumbers").into_iter().map(|(k, v)| Labeled { value: v, label: phone_label(&k) }).collect();
    let mut name = n.text_of("DisplayName");
    if name.is_empty() {
        name = n.text_of("FileAs");
    }
    Some(Contact { id, uid, name, emails, phones, organization: n.text_of("CompanyName"), address_book_id: book.to_string(), kind: "individual".into(), members: Vec::new(), read_only: false })
}

pub fn member_uid(email: &str) -> String {
    format!("mail:{}", email.trim().to_lowercase())
}

/// Grup (DistributionList) dari jawaban GetItem.
pub fn group_of(n: &Node, book: &str) -> Option<Contact> {
    let id = n.child("ItemId")?.attr("Id")?.to_string();
    let mut members: Vec<String> = Vec::new();
    if let Some(list) = n.child("Members") {
        for m in list.all("Member") {
            if let Some(mail) = m.find("EmailAddress").map(|e| e.text.trim().to_string()).filter(|e| e.contains('@')) {
                let uid = member_uid(&mail);
                if !members.contains(&uid) {
                    members.push(uid);
                }
            }
        }
    }
    Some(Contact { id: id.clone(), uid: id, name: n.text_of("DisplayName"), emails: Vec::new(), phones: Vec::new(), organization: String::new(), address_book_id: book.to_string(), kind: "group".into(), members, read_only: false })
}

pub fn group_xml(input: &ContactInput) -> String {
    let mut x = format!("<t:DistributionList><t:DisplayName>{}</t:DisplayName>", esc(input.name.trim()));
    let mails: Vec<&str> = input.members.iter().filter_map(|m| m.strip_prefix("mail:")).filter(|m| m.contains('@')).collect();
    if !mails.is_empty() {
        x.push_str("<t:Members>");
        for m in mails {
            x.push_str(&format!("<t:Member><t:Mailbox><t:EmailAddress>{}</t:EmailAddress><t:RoutingType>SMTP</t:RoutingType></t:Mailbox></t:Member>", esc(m)));
        }
        x.push_str("</t:Members>");
    }
    x.push_str("</t:DistributionList>");
    x
}

pub fn contact_xml(input: &ContactInput) -> String {
    let name = esc(input.name.trim());
    let mut x = format!("<t:FileAs>{name}</t:FileAs><t:DisplayName>{name}</t:DisplayName>");
    if !input.organization.trim().is_empty() {
        x.push_str(&format!("<t:CompanyName>{}</t:CompanyName>", esc(input.organization.trim())));
    }
    let mut emails: Vec<&Labeled> = input.emails.iter().filter(|e| !e.value.trim().is_empty()).collect();
    // Exchange hanya punya tiga tempat email dan satu tempat per jenis nomor. Sisanya masuk catatan kontak, bukan hilang.
    let mut rest: Vec<&str> = emails.split_off(emails.len().min(3)).iter().map(|e| e.value.trim()).collect();
    if !emails.is_empty() {
        x.push_str("<t:EmailAddresses>");
        for (i, e) in emails.iter().enumerate() {
            x.push_str(&format!(r#"<t:Entry Key="EmailAddress{}">{}</t:Entry>"#, i + 1, esc(e.value.trim())));
        }
        x.push_str("</t:EmailAddresses>");
    }
    let mut used: Vec<&str> = Vec::new();
    let mut phones = String::new();
    for p in input.phones.iter().filter(|p| !p.value.trim().is_empty()) {
        if let Some(k) = phone_key(p.label.as_deref(), &used) {
            used.push(k);
            phones.push_str(&format!(r#"<t:Entry Key="{k}">{}</t:Entry>"#, esc(p.value.trim())));
        } else {
            rest.push(p.value.trim());
        }
    }
    if !phones.is_empty() {
        x.push_str(&format!("<t:PhoneNumbers>{phones}</t:PhoneNumbers>"));
    }
    let notes = if rest.is_empty() { String::new() } else { format!(r#"<t:Body BodyType="Text">{}</t:Body>"#, esc(&rest.join("\n"))) };
    format!("<t:Contact>{notes}{x}</t:Contact>")
}

async fn contacts(ews: &Ews) -> Result<(String, Vec<Contact>), Error> {
    let mut out = Vec::new();
    let mut offset = 0;
    let mut book = String::new();
    let mut group_ids: Vec<String> = Vec::new();
    loop {
        let body = format!(
            r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>AllProperties</t:BaseShape></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="500" Offset="{offset}" BasePoint="Beginning"/><m:ParentFolderIds><t:DistinguishedFolderId Id="contacts"/></m:ParentFolderIds></m:FindItem>"#
        );
        let root = ews.tree(&body).await?;
        if book.is_empty() {
            let r = ews.tree(r#"<m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape></m:FolderShape><m:FolderIds><t:DistinguishedFolderId Id="contacts"/></m:FolderIds></m:GetFolder>"#).await?;
            book = r.find("FolderId").and_then(|f| f.attr("Id")).unwrap_or("contacts").to_string();
        }
        let mut nodes = Vec::new();
        root.find_all("Contact", &mut nodes);
        let mut lists = Vec::new();
        root.find_all("DistributionList", &mut lists);
        let n = nodes.len() + lists.len();
        out.extend(nodes.iter().filter_map(|c| contact_of(c, &book)));
        group_ids.extend(lists.iter().filter_map(|l| l.child("ItemId").and_then(|i| i.attr("Id")).map(str::to_string)));
        let last = root.find("RootFolder").and_then(|r| r.attr("IncludesLastItemInRange")).map(|v| v == "true").unwrap_or(true);
        offset += n;
        if last || n == 0 || offset > 20_000 {
            break;
        }
    }
    // Anggota grup hanya ada lewat GetItem.
    for chunk in group_ids.chunks(50) {
        let ids: String = chunk.iter().map(|i| format!(r#"<t:ItemId Id="{}"/>"#, esc(i))).collect();
        let body = format!(r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties><t:FieldURI FieldURI="contacts:DisplayName"/><t:FieldURI FieldURI="distributionlist:Members"/></t:AdditionalProperties></m:ItemShape><m:ItemIds>{ids}</m:ItemIds></m:GetItem>"#);
        let root = ews.tree(&body).await?;
        let mut lists = Vec::new();
        root.find_all("DistributionList", &mut lists);
        out.extend(lists.iter().filter_map(|l| group_of(l, &book)));
    }
    Ok((book, out))
}

// ---------- kalender ----------

fn to_local(utc: &str) -> Option<NaiveDateTime> {
    let t = chrono::DateTime::parse_from_rfc3339(utc).ok()?;
    Some(t.with_timezone(&chrono::Local).naive_local())
}

fn duration_text(minutes: i64, all_day: bool) -> String {
    if all_day && minutes % 1440 == 0 {
        return format!("P{}D", (minutes / 1440).max(1));
    }
    let m = minutes.max(1);
    match (m / 60, m % 60) {
        (0, mm) => format!("PT{mm}M"),
        (h, 0) => format!("PT{h}H"),
        (h, mm) => format!("PT{h}H{mm}M"),
    }
}

/// Waktu dinding dan zonanya untuk satu saat UTC. Zona selalu disertakan: tanpa zona, waktunya
/// ikut bergeser bila zona komputer berubah. Cadangannya UTC, juga untuk jam ganda saat DST berakhir.
fn wall_time(utc: chrono::DateTime<Utc>, zone: Option<chrono_tz::Tz>) -> (NaiveDateTime, String) {
    if let Some(tz) = zone {
        let local = utc.with_timezone(&tz).naive_local();
        if crate::recurrence::local_to_utc(Some(tz), local) == utc {
            return (local, tz.name().to_string());
        }
    }
    (utc.naive_utc(), "UTC".into())
}

pub fn event_of(n: &Node, calendar: &str, zone: Option<chrono_tz::Tz>) -> Option<Event> {
    let item = n.child("ItemId")?;
    let id = item.attr("Id")?.to_string();
    let utc = |name: &str| chrono::DateTime::parse_from_rfc3339(&n.text_of(name)).ok().map(|t| t.with_timezone(&Utc));
    let start_utc = utc("Start")?;
    let end_utc = utc("End").unwrap_or(start_utc + Duration::hours(1));
    let (start, time_zone) = wall_time(start_utc, zone);
    let all_day = n.text_of("IsAllDayEvent") == "true";
    // Acara seharian dihitung per tanggal: hari pergantian DST tidak tepat 24 jam.
    let minutes = if all_day { (wall_time(end_utc, zone).0 - start).num_minutes() } else { (end_utc - start_utc).num_minutes() };
    let organizer = n.child("Organizer").and_then(|o| o.find("EmailAddress")).map(|e| e.text.trim().to_string()).unwrap_or_default();
    let mut participants = Vec::new();
    if !organizer.is_empty() {
        let name = n.child("Organizer").and_then(|o| o.find("Name")).map(|e| e.text.trim().to_string()).unwrap_or_default();
        participants.push(Participant { id: "owner".into(), name, email: organizer.clone(), role: "owner".into(), ..Default::default() });
    }
    let mut alerts = Vec::new();
    if n.text_of("ReminderIsSet") == "true" {
        let m: i64 = n.text_of("ReminderMinutesBeforeStart").parse().unwrap_or(15);
        alerts.push(Alert { id: "r".into(), offset_seconds: -m * 60, absolute: None });
    }
    Some(Event {
        id,
        uid: n.text_of("UID"),
        calendar_id: calendar.to_string(),
        title: n.text_of("Subject"),
        description: String::new(),
        location: n.text_of("Location"),
        start: crate::recurrence::format_local(start),
        time_zone: Some(time_zone),
        duration: duration_text(minutes, all_day),
        all_day,
        description_loaded: Some(false),
        attendees_loaded: Some(false),
        change_key: item.attr("ChangeKey").unwrap_or_default().to_string(),
        series_part: matches!(n.text_of("CalendarItemType").as_str(), "Occurrence" | "Exception"),
        organizer_email: organizer,
        participants,
        alerts,
        ..Default::default()
    })
}

const BODY_CHUNK: usize = 100;

fn bodies_xml<'a>(ids: impl Iterator<Item = &'a str>) -> String {
    let ids: String = ids.map(|i| format!(r#"<t:ItemId Id="{}"/>"#, esc(i))).collect();
    format!(r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:BodyType>Text</t:BodyType><t:AdditionalProperties><t:FieldURI FieldURI="item:Body"/><t:FieldURI FieldURI="calendar:RequiredAttendees"/><t:FieldURI FieldURI="calendar:OptionalAttendees"/></t:AdditionalProperties></m:ItemShape><m:ItemIds>{ids}</m:ItemIds></m:GetItem>"#)
}

/// Peserta acara. Penyelenggara tidak ikut, karena sudah dicatat sebagai pemilik.
fn attendees_of(item: &Node) -> Vec<Participant> {
    let mut out = Vec::new();
    for (field, role) in [("RequiredAttendees", "attendee"), ("OptionalAttendees", "optional")] {
        for a in item.child(field).into_iter().flat_map(|f| f.all("Attendee")) {
            let text = |n: &str| a.find(n).map(|x| x.text.trim().to_string()).unwrap_or_default();
            let (email, answer) = (text("EmailAddress"), a.text_of("ResponseType"));
            if email.is_empty() || answer == "Organizer" {
                continue;
            }
            let status = match answer.as_str() {
                "Accept" => "accepted",
                "Tentative" => "tentative",
                "Decline" => "declined",
                _ => "needs-action",
            };
            out.push(Participant { id: format!("a{}", out.len() + 1), name: text("Name"), email, role: role.into(), status: status.into() });
        }
    }
    out
}

/// Isi dan peserta acara menurut urutan permintaan. None untuk item yang gagal dibaca.
fn bodies_of(root: &Node, wanted: usize) -> Vec<Option<(String, Vec<Participant>)>> {
    let mut messages = Vec::new();
    root.find_all("GetItemResponseMessage", &mut messages);
    if messages.len() != wanted {
        return vec![None; wanted];
    }
    messages
        .iter()
        .map(|m| {
            let item = m.find("CalendarItem").filter(|_| m.attr("ResponseClass") == Some("Success"))?;
            Some((item.text_of("Body").replace("\r\n", "\n").trim().to_string(), attendees_of(item)))
        })
        .collect()
}

/// Pasang peserta di belakang pemilik.
fn set_attendees(e: &mut Event, people: impl Iterator<Item = Participant>) {
    let owner = e.organizer_email.to_lowercase();
    e.participants.retain(|p| p.role == "owner");
    e.participants.extend(people.filter(|p| p.role != "owner" && p.email.to_lowercase() != owner));
    e.attendees_loaded = Some(true);
}

/// Pakai lagi deskripsi dan peserta dari cache bila versi itemnya sama.
fn reuse_descriptions(list: &mut [Event], cached: &[Event]) {
    let known: std::collections::HashMap<(&str, &str), &Event> = cached
        .iter()
        .filter(|e| e.description_loaded == Some(true) && e.attendees_loaded == Some(true) && !e.change_key.is_empty())
        .map(|e| ((e.id.as_str(), e.change_key.as_str()), e))
        .collect();
    for e in list {
        if let Some(old) = known.get(&(e.id.as_str(), e.change_key.as_str())) {
            e.description = old.description.clone();
            e.description_loaded = Some(true);
            set_attendees(e, old.participants.iter().cloned());
        }
    }
}

/// FindItem tidak bisa mengembalikan Body, jadi deskripsi diambil lewat GetItem.
/// Yang gagal tetap bertanda belum dimuat, dan tidak menggagalkan sinkron.
async fn load_descriptions(ews: &Ews, list: &mut [Event]) {
    let mut missing: Vec<&mut Event> = list.iter_mut().filter(|e| e.description_loaded != Some(true)).collect();
    for chunk in missing.chunks_mut(BODY_CHUNK) {
        // `call`, bukan `tree`: satu item yang baru dihapus tidak boleh membatalkan yang lain.
        let Ok(xml) = ews.call(&bodies_xml(chunk.iter().map(|e| e.id.as_str()))).await else { return };
        let bodies = bodies_of(&crate::ews::parse_tree(&xml), chunk.len());
        for (e, body) in chunk.iter_mut().zip(bodies) {
            if let Some((b, people)) = body {
                e.description = b;
                e.description_loaded = Some(true);
                set_attendees(e, people.into_iter());
            }
        }
    }
}

async fn events(ews: &Ews, cached: &[Event]) -> Result<(String, Vec<Event>), Error> {
    let r = ews.tree(r#"<m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape></m:FolderShape><m:FolderIds><t:DistinguishedFolderId Id="calendar"/></m:FolderIds></m:GetFolder>"#).await?;
    let cal = r.find("FolderId").and_then(|f| f.attr("Id")).unwrap_or("calendar").to_string();
    let now = Utc::now();
    let fmt = |t: chrono::DateTime<Utc>| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let body = format!(
        r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties><t:FieldURI FieldURI="item:Subject"/><t:FieldURI FieldURI="calendar:Start"/><t:FieldURI FieldURI="calendar:End"/><t:FieldURI FieldURI="calendar:IsAllDayEvent"/><t:FieldURI FieldURI="calendar:Location"/><t:FieldURI FieldURI="calendar:Organizer"/><t:FieldURI FieldURI="calendar:UID"/><t:FieldURI FieldURI="calendar:CalendarItemType"/><t:FieldURI FieldURI="item:ReminderIsSet"/><t:FieldURI FieldURI="item:ReminderMinutesBeforeStart"/></t:AdditionalProperties></m:ItemShape><m:CalendarView MaxEntriesReturned="2000" StartDate="{}" EndDate="{}"/><m:ParentFolderIds><t:FolderId Id="{}"/></m:ParentFolderIds></m:FindItem>"#,
        fmt(now - Duration::days(PAST_DAYS)),
        fmt(now + Duration::days(FUTURE_DAYS)),
        esc(&cal)
    );
    let root = ews.tree(&body).await?;
    let mut nodes = Vec::new();
    root.find_all("CalendarItem", &mut nodes);
    let zone = machine_zone().and_then(|z| z.parse().ok());
    let mut list: Vec<Event> = nodes.iter().filter_map(|n| event_of(n, &cal, zone)).collect();
    reuse_descriptions(&mut list, cached);
    load_descriptions(ews, &mut list).await;
    Ok((cal, list))
}

/// Judul, mulai, dan tanda seharian semua acara di kalender utama: acara tunggal dan induk seri, tanpa batas
/// waktu. Dipakai impor supaya tidak menggandakan; cache hanya memuat jendela tanggal tertentu.
pub async fn existing_events(ews: &Ews) -> Result<Vec<Event>, Error> {
    let zone = machine_zone().and_then(|z| z.parse().ok());
    let mut out = Vec::new();
    let mut offset = 0usize;
    loop {
        let root = ews.tree(&format!(r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties><t:FieldURI FieldURI="item:Subject"/><t:FieldURI FieldURI="calendar:Start"/><t:FieldURI FieldURI="calendar:End"/><t:FieldURI FieldURI="calendar:IsAllDayEvent"/></t:AdditionalProperties></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="500" Offset="{offset}" BasePoint="Beginning"/><m:ParentFolderIds><t:DistinguishedFolderId Id="calendar"/></m:ParentFolderIds></m:FindItem>"#)).await?;
        let mut nodes = Vec::new();
        root.find_all("CalendarItem", &mut nodes);
        out.extend(nodes.iter().filter_map(|n| event_of(n, "", zone)));
        let folder = root.find("RootFolder");
        let last = folder.and_then(|f| f.attr("IncludesLastItemInRange")) != Some("false");
        let next = folder.and_then(|f| f.attr("IndexedPagingOffset")).and_then(|v| v.parse().ok()).unwrap_or(offset + nodes.len());
        if last || next <= offset {
            return Ok(out);
        }
        offset = next;
    }
}

/// Ambil ulang kontak dan kalender. Dilewati bila masih ada perubahan lokal yang menunggu dikirim.
pub async fn sync(ews: &Ews, store: &crate::sync::Db) -> Result<(), Error> {
    let pending = db(store).ops()?.iter().any(|o| crate::ops::PIM_KINDS.contains(&o.kind.as_str()));
    if pending {
        return Ok(());
    }
    // Server tanpa kontak/kalender (atau ditolak): jangan gagalkan sinkron email.
    if let Ok((book, list)) = contacts(ews).await {
        let mut st = db(store);
        st.set_meta("defaultAddressBook", &book)?;
        st.replace_contacts(&list)?;
    }
    let cached = db(store).events()?;
    if let Ok((cal, list)) = events(ews, &cached).await {
        let mut st = db(store);
        st.replace_calendars(&[Calendar { id: cal, name: "Kalender".into(), color: None, is_default: true, is_visible: true, can_write: true }])?;
        st.replace_events(&list)?;
    }
    Ok(())
}

// ---------- tulis ----------

fn utc_of(local: NaiveDateTime, zone: Option<&str>) -> chrono::DateTime<Utc> {
    if let Some(tz) = zone.and_then(|z| z.parse::<chrono_tz::Tz>().ok()) {
        if let Some(t) = tz.from_local_datetime(&local).earliest() {
            return t.with_timezone(&Utc);
        }
    }
    chrono::Local.from_local_datetime(&local).earliest().map(|t| t.with_timezone(&Utc)).unwrap_or_else(|| Utc.from_utc_datetime(&local))
}

const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

fn recurrence(input: &EventInput, start: NaiveDateTime) -> String {
    use chrono::Datelike;
    if let Some(rule) = input.rules.as_ref().and_then(|r| r.first()) {
        return full_recurrence(rule, start);
    }
    let pattern = match input.repeat.as_str() {
        "daily" => "<t:DailyRecurrence><t:Interval>1</t:Interval></t:DailyRecurrence>".to_string(),
        "weekly" => format!("<t:WeeklyRecurrence><t:Interval>1</t:Interval><t:DaysOfWeek>{}</t:DaysOfWeek></t:WeeklyRecurrence>", DAYS[start.weekday().num_days_from_monday() as usize]),
        "monthly" => format!("<t:AbsoluteMonthlyRecurrence><t:Interval>1</t:Interval><t:DayOfMonth>{}</t:DayOfMonth></t:AbsoluteMonthlyRecurrence>", start.day()),
        "yearly" => format!("<t:AbsoluteYearlyRecurrence><t:DayOfMonth>{}</t:DayOfMonth><t:Month>{}</t:Month></t:AbsoluteYearlyRecurrence>", start.day(), MONTHS[start.month0() as usize]),
        _ => return String::new(),
    };
    let date = start.format("%Y-%m-%d");
    let range = match input.repeat_count {
        Some(n) => format!("<t:NumberedRecurrence><t:StartDate>{date}</t:StartDate><t:NumberOfOccurrences>{n}</t:NumberOfOccurrences></t:NumberedRecurrence>"),
        None => format!("<t:NoEndRecurrence><t:StartDate>{date}</t:StartDate></t:NoEndRecurrence>"),
    };
    format!("<t:Recurrence>{pattern}{range}</t:Recurrence>")
}

fn day_name(code: &str) -> Option<&'static str> {
    ["mo", "tu", "we", "th", "fr", "sa", "su"].iter().position(|c| *c == code).map(|i| DAYS[i])
}

/// DaysOfWeek untuk pola relatif (mis. "Jumat terakhir"). Bila `by_day` lebih dari satu,
/// nth berarti posisi dalam himpunan: EWS hanya punya Day, Weekday, WeekendDay.
/// `None` bila himpunannya tidak bisa dinyatakan EWS.
fn exact_relative_days(by_day: &[String]) -> Option<String> {
    if by_day.len() <= 1 {
        return by_day.first().and_then(|d| day_name(d)).map(str::to_string);
    }
    let mut set: Vec<&str> = by_day.iter().map(String::as_str).collect();
    set.sort_unstable();
    set.dedup();
    match set.as_slice() {
        [one] => day_name(one).map(str::to_string),
        ["fr", "mo", "th", "tu", "we"] => Some("Weekday".into()),
        ["sa", "su"] => Some("WeekendDay".into()),
        s if s.len() == 7 => Some("Day".into()),
        _ => None,
    }
}

/// Seperti di atas, tetapi himpunan lain jatuh ke hari pertama (lossy).
fn relative_days(by_day: &[String]) -> String {
    exact_relative_days(by_day).unwrap_or_else(|| by_day.iter().find_map(|d| day_name(d)).unwrap_or("Monday").to_string())
}

/// Apakah pola EWS hasil `full_recurrence` tidak persis sama dengan aturannya.
fn is_lossy(rule: &crate::calendar::Rule, start: NaiveDateTime) -> bool {
    use chrono::Datelike;
    if !matches!(rule.frequency.as_str(), "monthly" | "yearly") {
        return rule.frequency == "daily" && !rule.by_day.is_empty();
    }
    match rule.nth {
        Some(k) if !rule.by_day.is_empty() => !(matches!(k, 1..=4) || k == -1) || exact_relative_days(&rule.by_day).is_none(),
        _ => start.day() > 28 || (rule.frequency == "monthly" && !rule.by_day.is_empty()),
    }
}

fn full_recurrence(rule: &crate::calendar::Rule, start: NaiveDateTime) -> String {
    use chrono::Datelike;
    let n = rule.interval.max(1);
    let days = || rule.by_day.iter().filter_map(|d| day_name(d)).collect::<Vec<_>>().join(" ");
    // nth di luar 1..=4 dan -1 tidak punya padanan (lihat is_lossy).
    let index = |nth: i32| if (1..=4).contains(&nth) { ["First", "Second", "Third", "Fourth"][(nth - 1) as usize] } else { "Last" };
    let pattern = match (rule.frequency.as_str(), rule.nth) {
        ("daily", _) => format!("<t:DailyRecurrence><t:Interval>{n}</t:Interval></t:DailyRecurrence>"),
        ("weekly", _) => {
            let d = if rule.by_day.is_empty() { DAYS[start.weekday().num_days_from_monday() as usize].to_string() } else { days() };
            format!("<t:WeeklyRecurrence><t:Interval>{n}</t:Interval><t:DaysOfWeek>{d}</t:DaysOfWeek></t:WeeklyRecurrence>")
        }
        ("monthly", Some(k)) if !rule.by_day.is_empty() => format!("<t:RelativeMonthlyRecurrence><t:Interval>{n}</t:Interval><t:DaysOfWeek>{}</t:DaysOfWeek><t:DayOfWeekIndex>{}</t:DayOfWeekIndex></t:RelativeMonthlyRecurrence>", relative_days(&rule.by_day), index(k)),
        ("monthly", _) => format!("<t:AbsoluteMonthlyRecurrence><t:Interval>{n}</t:Interval><t:DayOfMonth>{}</t:DayOfMonth></t:AbsoluteMonthlyRecurrence>", start.day()),
        ("yearly", Some(k)) if !rule.by_day.is_empty() => format!("<t:RelativeYearlyRecurrence><t:DaysOfWeek>{}</t:DaysOfWeek><t:DayOfWeekIndex>{}</t:DayOfWeekIndex><t:Month>{}</t:Month></t:RelativeYearlyRecurrence>", relative_days(&rule.by_day), index(k), MONTHS[start.month0() as usize]),
        ("yearly", _) => format!("<t:AbsoluteYearlyRecurrence><t:DayOfMonth>{}</t:DayOfMonth><t:Month>{}</t:Month></t:AbsoluteYearlyRecurrence>", start.day(), MONTHS[start.month0() as usize]),
        _ => return String::new(),
    };
    let date = start.format("%Y-%m-%d");
    let range = match (rule.count, rule.until.as_deref()) {
        (Some(c), _) => format!("<t:NumberedRecurrence><t:StartDate>{date}</t:StartDate><t:NumberOfOccurrences>{c}</t:NumberOfOccurrences></t:NumberedRecurrence>"),
        (None, Some(u)) if crate::recurrence::parse_local(u).is_some() => {
            let end = crate::recurrence::parse_local(u).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
            format!("<t:EndDateRecurrence><t:StartDate>{date}</t:StartDate><t:EndDate>{end}</t:EndDate></t:EndDateRecurrence>")
        }
        _ => format!("<t:NoEndRecurrence><t:StartDate>{date}</t:StartDate></t:NoEndRecurrence>"),
    };
    format!("<t:Recurrence>{pattern}{range}</t:Recurrence>")
}

/// Urutan (mulai dari 1) tiap kejadian yang dikecualikan di dalam deret; yang tidak ketemu dilewati.
pub fn occurrence_indexes(input: &EventInput) -> Vec<usize> {
    if input.excluded.is_empty() {
        return Vec::new();
    }
    let Some(start) = crate::recurrence::parse_local(&input.start) else { return Vec::new() };
    // Tanpa jaminan pola EWS sama persis, lebih baik tidak menghapus apa pun.
    if input.rules.as_ref().is_some_and(|r| r.len() > 1 || r.first().is_some_and(|r| is_lossy(r, start))) {
        return Vec::new();
    }
    let mut ev = crate::calendar::local_event(input, "x", None);
    ev.excluded = Vec::new();
    ev.overrides = serde_json::Value::Null;
    ev.rules.truncate(1);
    let zone = input.time_zone.as_deref();
    let from = utc_of(start - Duration::days(1), zone);
    let to = utc_of(start + Duration::days(365 * 10), zone);
    let all = crate::recurrence::expand(&ev, from, to);
    input.excluded.iter().filter_map(|k| all.iter().position(|o| &o.local_start == k).map(|p| p + 1)).collect()
}

fn times(input: &EventInput) -> Result<(NaiveDateTime, String, String), Error> {
    let start = crate::recurrence::parse_local(&input.start).ok_or_else(|| Error::Rejected("Waktu mulai tidak valid".into()))?;
    let length = crate::recurrence::parse_duration(&input.duration).ok_or_else(|| Error::Rejected("Durasi tidak valid".into()))?;
    let zone = input.time_zone.as_deref();
    let fmt = |t: chrono::DateTime<Utc>| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let begin = utc_of(start, zone);
    // Acara berjam: durasi adalah selang waktu sungguhan (seperti di sinkron), jadi tidak bergeser saat DST.
    let end = if input.all_day { utc_of(start + length, zone) } else { begin + length };
    Ok((start, fmt(begin), fmt(end)))
}

/// Isi `CalendarItem` baru, urutan elemen mengikuti skema EWS.
/// Zona Windows untuk acara: zona acara itu sendiri, atau zona komputer bila acara tidak punya zona.
/// Tanpa ini Exchange menghitung pengulangan dalam UTC, sehingga harinya bisa bergeser.
fn windows_zone_for(input: &EventInput, machine: Option<&str>) -> Option<&'static str> {
    let own = input.time_zone.as_deref().map(str::trim).filter(|z| !z.is_empty());
    match own {
        Some(z) => crate::windows_zones::windows_zone(z),
        None => machine.and_then(crate::windows_zones::windows_zone),
    }
}

fn machine_zone() -> Option<String> {
    iana_time_zone::get_timezone().ok()
}

fn zone_xml(zone: &str) -> String {
    format!(r#"<t:StartTimeZone Id="{0}"/><t:EndTimeZone Id="{0}"/>"#, esc(zone))
}

fn zone_updates(zone: Option<&str>) -> String {
    let Some(z) = zone else { return String::new() };
    let z = esc(z);
    let mut u = set_field("calendar:StartTimeZone", &format!(r#"<t:StartTimeZone Id="{z}"/>"#));
    u.push_str(&set_field("calendar:EndTimeZone", &format!(r#"<t:EndTimeZone Id="{z}"/>"#)));
    u
}

pub fn event_xml(input: &EventInput) -> Result<String, Error> {
    let (start, s, e) = times(input)?;
    let mut x = format!("<t:CalendarItem><t:Subject>{}</t:Subject>", esc(input.title.trim()));
    if !input.description.trim().is_empty() {
        x.push_str(&format!(r#"<t:Body BodyType="Text">{}</t:Body>"#, esc(input.description.trim())));
    }
    match input.alert_minutes {
        Some(m) => x.push_str(&format!("<t:ReminderIsSet>true</t:ReminderIsSet><t:ReminderMinutesBeforeStart>{m}</t:ReminderMinutesBeforeStart>")),
        None => x.push_str("<t:ReminderIsSet>false</t:ReminderIsSet>"),
    }
    x.push_str(&format!("<t:Start>{s}</t:Start><t:End>{e}</t:End><t:IsAllDayEvent>{}</t:IsAllDayEvent>", input.all_day));
    if !input.location.trim().is_empty() {
        x.push_str(&format!("<t:Location>{}</t:Location>", esc(input.location.trim())));
    }
    let attendees: Vec<&str> = input.attendees.iter().map(|a| a.trim()).filter(|a| !a.is_empty()).collect();
    if !attendees.is_empty() {
        x.push_str("<t:RequiredAttendees>");
        for a in &attendees {
            x.push_str(&format!("<t:Attendee><t:Mailbox><t:EmailAddress>{}</t:EmailAddress></t:Mailbox></t:Attendee>", esc(a)));
        }
        x.push_str("</t:RequiredAttendees>");
    }
    x.push_str(&recurrence(input, start));
    if let Some(zone) = windows_zone_for(input, machine_zone().as_deref()) {
        x.push_str(&zone_xml(zone));
    }
    x.push_str("</t:CalendarItem>");
    Ok(x)
}

fn set_field(uri: &str, inner: &str) -> String {
    format!(r#"<t:SetItemField><t:FieldURI FieldURI="{uri}"/><t:CalendarItem>{inner}</t:CalendarItem></t:SetItemField>"#)
}

fn attendee_list<'a>(tag: &str, emails: impl Iterator<Item = &'a str>) -> String {
    let list: String = emails.map(|a| format!("<t:Attendee><t:Mailbox><t:EmailAddress>{}</t:EmailAddress></t:Mailbox></t:Attendee>", esc(a))).collect();
    format!("<t:{tag}>{list}</t:{tag}>")
}

/// Perubahan peserta. Exchange mengganti seluruh daftar sekaligus, jadi yang tetap harus ikut ditulis.
fn attendee_updates(input: &EventInput) -> Result<String, Error> {
    if !crate::calendar::attendees_changed(input) {
        return Ok(String::new());
    }
    let before = input.attendees_before.as_deref().ok_or_else(|| Error::Rejected("Peserta acara belum dimuat dari Exchange. Sinkronkan dulu, lalu ubah lagi".into()))?;
    let now: Vec<&str> = input.attendees.iter().map(|a| a.trim()).filter(|a| !a.is_empty()).collect();
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    let kept = |b: &crate::calendar::Attendee| now.iter().any(|a| same(a, &b.email));
    let mut u = String::new();
    for (tag, optional) in [("RequiredAttendees", false), ("OptionalAttendees", true)] {
        let uri = format!("calendar:{tag}");
        let old = || before.iter().filter(|b| b.optional == optional);
        // Peserta baru selalu wajib.
        let new: Vec<&str> = if optional { Vec::new() } else { now.iter().copied().filter(|a| !before.iter().any(|b| same(a, &b.email))).collect() };
        if new.is_empty() && old().all(kept) {
            continue;
        }
        let all: Vec<&str> = old().filter(|b| kept(b)).map(|b| b.email.trim()).chain(new).collect();
        if all.is_empty() {
            u.push_str(&format!(r#"<t:DeleteItemField><t:FieldURI FieldURI="{uri}"/></t:DeleteItemField>"#));
        } else {
            u.push_str(&set_field(&uri, &attendee_list(tag, all.into_iter())));
        }
    }
    Ok(u)
}

/// Pengulangan pada acara lama: hanya ditulis kalau pengguna mengubahnya.
fn recurrence_update(input: &EventInput, start: NaiveDateTime) -> String {
    if !matches!(input.recurrence, Some(RecurrenceChange::Adjust | RecurrenceChange::Replace)) {
        return String::new();
    }
    let rule = recurrence(input, start);
    if rule.is_empty() {
        return r#"<t:DeleteItemField><t:FieldURI FieldURI="calendar:Recurrence"/></t:DeleteItemField>"#.into();
    }
    set_field("calendar:Recurrence", &rule)
}

/// Isi `Updates` untuk `UpdateItem` acara lama.
fn event_updates(input: &EventInput) -> Result<String, Error> {
    if input.description_changed && !input.description_loaded {
        return Err(Error::Rejected("Deskripsi acara belum dimuat dari Exchange. Sinkronkan dulu, lalu ubah lagi".into()));
    }
    let (start, s, e) = times(input)?;
    let recurrence = recurrence_update(input, start);
    // Yang tidak diubah di form tidak ditulis: perangkat lain mungkin sudah mengubahnya.
    let mut u = String::new();
    if !crate::calendar::same_title(input) {
        u.push_str(&set_field("item:Subject", &format!("<t:Subject>{}</t:Subject>", esc(input.title.trim()))));
    }
    // Isi di server bisa berformat; hanya ditimpa kalau pengguna memang mengubahnya.
    if input.description_changed {
        u.push_str(&set_field("item:Body", &format!(r#"<t:Body BodyType="Text">{}</t:Body>"#, esc(input.description.trim()))));
    }
    if !crate::calendar::same_when(input) || !recurrence.is_empty() {
        u.push_str(&set_field("calendar:Start", &format!("<t:Start>{s}</t:Start>")));
        u.push_str(&set_field("calendar:End", &format!("<t:End>{e}</t:End>")));
        u.push_str(&set_field("calendar:IsAllDayEvent", &format!("<t:IsAllDayEvent>{}</t:IsAllDayEvent>", input.all_day)));
    }
    if input.location_changed || input.alert_changed.is_none() {
        u.push_str(&set_field("calendar:Location", &format!("<t:Location>{}</t:Location>", esc(input.location.trim()))));
    }
    // Zona asli tidak dibaca saat sinkron. Ditulis hanya bila diubah, atau bila pengulangan baru bergantung padanya.
    if input.time_zone_changed || !recurrence.is_empty() {
        u.push_str(&zone_updates(windows_zone_for(input, machine_zone().as_deref())));
    }
    u.push_str(&recurrence);
    u.push_str(&reminder_updates(input));
    u.push_str(&attendee_updates(input)?);
    Ok(u)
}

/// Siapa yang dikirimi undangan atau perubahan oleh Exchange.
fn send_mode(input: &EventInput) -> &'static str {
    match crate::calendar::notify(input) {
        crate::calendar::Notify::All => "SendToAllAndSaveCopy",
        crate::calendar::Notify::Changed => "SendToChangedAndSaveCopy",
        crate::calendar::Notify::None => "SendToNone",
    }
}

/// Induk seri, ditunjuk lewat salah satu kejadiannya.
fn master_id(occurrence: &str) -> String {
    format!(r#"<t:RecurringMasterItemId OccurrenceId="{}"/>"#, esc(occurrence))
}

/// Perubahan untuk induk seri. Hanya yang diubah yang ditulis: form dibuka dari satu kejadian, yang bisa punya
/// judul dan tempat sendiri. Jam dan tanggal tidak pernah ikut, karena itu membuang semua pengecualian.
fn series_updates(input: &EventInput) -> Result<String, Error> {
    if input.description_changed && !input.description_loaded {
        return Err(Error::Rejected("Deskripsi acara belum dimuat dari Exchange. Sinkronkan dulu, lalu ubah lagi".into()));
    }
    let mut u = String::new();
    if input.title_changed {
        u.push_str(&set_field("item:Subject", &format!("<t:Subject>{}</t:Subject>", esc(input.title.trim()))));
    }
    if input.description_changed {
        u.push_str(&set_field("item:Body", &format!(r#"<t:Body BodyType="Text">{}</t:Body>"#, esc(input.description.trim()))));
    }
    if input.location_changed {
        u.push_str(&set_field("calendar:Location", &format!("<t:Location>{}</t:Location>", esc(input.location.trim()))));
    }
    u.push_str(&reminder_updates(input));
    Ok(u)
}

/// Pengingat, hanya bila diubah. Antrean dari versi lama (None) tidak mencatatnya.
fn reminder_updates(input: &EventInput) -> String {
    if input.alert_changed != Some(true) {
        return String::new();
    }
    let mut u = set_field("item:ReminderIsSet", &format!("<t:ReminderIsSet>{}</t:ReminderIsSet>", input.alert_minutes.is_some()));
    if let Some(m) = input.alert_minutes {
        u.push_str(&set_field("item:ReminderMinutesBeforeStart", &format!("<t:ReminderMinutesBeforeStart>{m}</t:ReminderMinutesBeforeStart>")));
    }
    u
}

async fn save_series(ews: &Ews, id: &str, input: &EventInput) -> Result<(), Error> {
    let u = series_updates(input)?;
    if u.is_empty() {
        return Ok(());
    }
    let tell = if input.tell_people && input.location_changed { "SendToAllAndSaveCopy" } else { "SendToNone" };
    let body = format!(
        r#"<m:UpdateItem ConflictResolution="AlwaysOverwrite" SendMeetingInvitationsOrCancellations="{tell}"><m:ItemChanges><t:ItemChange>{}<t:Updates>{u}</t:Updates></t:ItemChange></m:ItemChanges></m:UpdateItem>"#,
        master_id(id)
    );
    ews.tree(&body).await.map(|_| ())
}

/// Kejadian lain dari seri yang sama di cache.
fn siblings(st: &crate::store::Store, id: &str) -> Result<Vec<Event>, String> {
    let Some(one) = st.event(id)? else { return Ok(Vec::new()) };
    if one.uid.is_empty() || !one.series_part {
        return Ok(vec![one]);
    }
    Ok(st.events()?.into_iter().filter(|e| e.series_part && e.uid == one.uid).collect())
}

/// Terapkan perubahan seluruh seri di cache.
pub fn apply_series(st: &mut crate::store::Store, id: &str, p: &serde_json::Value) -> Result<(), String> {
    let input: EventInput = serde_json::from_value(p.clone()).map_err(|e| e.to_string())?;
    let mut list = siblings(st, id)?;
    for e in &mut list {
        if input.title_changed {
            e.title = input.title.trim().to_string();
        }
        if input.location_changed {
            e.location = input.location.trim().to_string();
        }
        if input.description_changed {
            e.description = input.description.trim().to_string();
        }
        if input.alert_changed == Some(true) {
            e.alerts = input.alert_minutes.map(|m| Alert { id: "r".into(), offset_seconds: -i64::from(m) * 60, absolute: None }).into_iter().collect();
        }
    }
    st.upsert_events(&list)
}

pub fn hide_series(st: &mut crate::store::Store, id: &str) -> Result<(), String> {
    let ids: Vec<String> = siblings(st, id)?.into_iter().map(|e| e.id).collect();
    st.delete_events(&ids)
}

/// Tanda milik Lettra di item baru, untuk mengenalinya lagi bila jawaban pembuatannya hilang.
const MARK: &str = r#"<t:ExtendedFieldURI DistinguishedPropertySetId="PublicStrings" PropertyName="LettraId" PropertyType="String"/>"#;

/// Sisipkan tanda sebelum isian khusus jenis itemnya: urutan elemen di Exchange tetap.
fn marked(item: String, mark: &str) -> String {
    let Some(at) = ["<t:Start>", "<t:FileAs>", "<t:DisplayName>"].iter().find_map(|t| item.find(t)).filter(|_| !mark.is_empty()) else { return item };
    format!("{}<t:ExtendedProperty>{MARK}<t:Value>{}</t:Value></t:ExtendedProperty>{}", &item[..at], esc(mark), &item[at..])
}

/// Id item dari percobaan sebelumnya (`op`), bila ternyata sampai.
async fn find_made(ews: &Ews, store: &crate::sync::Db, op: &crate::store::Op, mark: &str) -> Result<Option<String>, Error> {
    let folder = if op.kind == "event_save" { "calendar" } else { "contacts" };
    let body = format!(
        r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties>{MARK}</t:AdditionalProperties></m:ItemShape><m:IndexedPageItemView MaxEntriesReturned="10" Offset="0" BasePoint="Beginning"/><m:Restriction><t:IsEqualTo>{MARK}<t:FieldURIOrConstant><t:Constant Value="{}"/></t:FieldURIOrConstant></t:IsEqualTo></m:Restriction><m:ParentFolderIds><t:DistinguishedFolderId Id="{folder}"/></m:ParentFolderIds></m:FindItem>"#,
        esc(mark)
    );
    let root = match ews.tree(&body).await {
        Ok(root) => root,
        // Server tanpa dukungan tanda sendiri, misalnya Stalwart.
        Err(Error::Rejected(_)) => return find_alike(ews, store, op, mark).await,
        Err(e) => return Err(e),
    };
    let mut items = Vec::new();
    for kind in ["CalendarItem", "Contact", "DistributionList"] {
        root.find_all(kind, &mut items);
    }
    // Server bisa mengabaikan pembatas pencarian, jadi tandanya diperiksa lagi.
    Ok(items.into_iter().find(|n| n.find("Value").is_some_and(|v| v.text.trim() == mark)).and_then(made_id))
}

/// Item yang isinya sama persis dan belum pernah dilihat Lettra. Cache tidak disinkronkan selama ada perubahan yang
/// menunggu, jadi item dari percobaan sebelumnya pasti belum ada di sana.
async fn find_alike(ews: &Ews, store: &crate::sync::Db, op: &crate::store::Op, temp: &str) -> Result<Option<String>, Error> {
    let bad = |e: serde_json::Error| Error::Rejected(e.to_string());
    if op.kind == "event_save" {
        let input: EventInput = serde_json::from_value(op.payload.clone()).map_err(bad)?;
        let at = |start: &str, zone: Option<&str>| crate::recurrence::parse_local(start).map(|s| utc_of(s, zone));
        let same = |e: &Event| e.title.trim() == input.title.trim() && e.all_day == input.all_day && at(&e.start, e.time_zone.as_deref()) == at(&input.start, input.time_zone.as_deref());
        if db(store).events()?.iter().any(|e| e.id != temp && same(e)) {
            return Ok(None);
        }
        return Ok(existing_events(ews).await?.into_iter().find(same).map(|e| e.id));
    }
    let input: ContactInput = serde_json::from_value(op.payload.clone()).map_err(bad)?;
    let mails = |l: &[Labeled]| l.iter().map(|e| e.value.trim().to_lowercase()).filter(|e| !e.is_empty()).take(3).collect::<std::collections::BTreeSet<_>>();
    let same = |c: &Contact| (c.kind == "group") == input.is_group() && c.name.trim() == input.name.trim() && mails(&c.emails) == mails(&input.emails);
    if db(store).contacts(None)?.iter().any(|c| c.id != temp && same(c)) {
        return Ok(None);
    }
    Ok(contacts(ews).await?.1.into_iter().find(same).map(|c| c.id))
}

/// Id yang diberikan Exchange untuk item yang baru dibuat.
fn made_id(root: &Node) -> Option<String> {
    root.find("ItemId").and_then(|n| n.attr("Id")).map(str::to_string)
}

/// Some: id acara yang baru dibuat.
async fn save_event(ews: &Ews, input: &EventInput, mark: &str) -> Result<Option<String>, Error> {
    let invites = send_mode(input);
    match input.id.as_deref().filter(|i| !i.is_empty() && !i.starts_with("local-")) {
        None => {
            let body = format!(
                r#"<m:CreateItem SendMeetingInvitations="{invites}"><m:SavedItemFolderId><t:DistinguishedFolderId Id="calendar"/></m:SavedItemFolderId><m:Items>{}</m:Items></m:CreateItem>"#,
                marked(event_xml(input)?, mark)
            );
            let root = ews.tree(&body).await?;
            // Hapus kejadian yang dikecualikan; gagal di sini tidak menggagalkan simpan.
            let indexes = occurrence_indexes(input);
            if let Some(master) = root.find("ItemId").and_then(|n| n.attr("Id")).filter(|_| !indexes.is_empty()) {
                for i in indexes {
                    let del = format!(
                        r#"<m:DeleteItem DeleteType="HardDelete" SendMeetingCancellations="SendToNone"><m:ItemIds><t:OccurrenceItemId RecurringMasterId="{}" InstanceIndex="{i}"/></m:ItemIds></m:DeleteItem>"#,
                        esc(master)
                    );
                    let _ = ews.tree(&del).await;
                }
            }
            Ok(made_id(&root))
        }
        Some(id) if input.whole_series => save_series(ews, id, input).await.map(|_| None),
        Some(id) => {
            let u = event_updates(input)?;
            if u.is_empty() {
                return Ok(None);
            }
            let changed = send_mode(input);
            let body = format!(
                r#"<m:UpdateItem ConflictResolution="AlwaysOverwrite" SendMeetingInvitationsOrCancellations="{changed}"><m:ItemChanges><t:ItemChange><t:ItemId Id="{}"/><t:Updates>{u}</t:Updates></t:ItemChange></m:ItemChanges></m:UpdateItem>"#,
                esc(id)
            );
            ews.tree(&body).await.map(|_| None)
        }
    }
}

/// Hapus ke Deleted Items (bisa dipulihkan dari Outlook/webmail).
/// `cancel` hanya untuk acara: siapa yang dikirimi pembatalan.
async fn delete(ews: &Ews, id: &str, cancel: Option<&str>) -> Result<(), Error> {
    erase(ews, &format!(r#"<t:ItemId Id="{}"/>"#, esc(id)), cancel).await
}

async fn erase(ews: &Ews, target: &str, cancel: Option<&str>) -> Result<(), Error> {
    let extra = cancel.map(|c| format!(r#" SendMeetingCancellations="{c}""#)).unwrap_or_default();
    let body = format!(r#"<m:DeleteItem DeleteType="MoveToDeletedItems"{extra}><m:ItemIds>{target}</m:ItemIds></m:DeleteItem>"#);
    match ews.tree(&body).await {
        Ok(_) => Ok(()),
        Err(Error::Rejected(m)) if m.contains("ErrorItemNotFound") || m.to_ascii_lowercase().contains("not found") => Ok(()),
        Err(e) => Err(e),
    }
}

fn contact_field(field: &str, change: Option<&str>) -> String {
    match change {
        Some(inner) => format!(r#"<t:SetItemField>{field}<t:Contact>{inner}</t:Contact></t:SetItemField>"#),
        None => format!("<t:DeleteItemField>{field}</t:DeleteItemField>"),
    }
}

fn plain_field(uri: &str, tag: &str, value: &str) -> String {
    let inner = format!("<t:{tag}>{}</t:{tag}>", esc(value));
    contact_field(&format!(r#"<t:FieldURI FieldURI="{uri}"/>"#), (!value.is_empty()).then_some(inner.as_str()))
}

/// Pasangkan perubahan baris dengan kunci entri di server. Nilai None berarti entrinya dihapus.
/// `fits`: kunci lama masih cocok untuk isi barunya. `free`: kunci kosong untuk satu baris.
fn entry_changes(
    server: Vec<(String, String)>,
    (gone, fresh): crate::contacts::RowChanges,
    fits: impl Fn(&str, &Labeled) -> bool,
    free: impl Fn(&Labeled, &[&str]) -> Option<&'static str>,
) -> Result<std::collections::BTreeMap<String, Option<String>>, Error> {
    let mut left = server;
    let mut out = std::collections::BTreeMap::new();
    let mut put: Vec<(Option<String>, Labeled)> = Vec::new();
    for (old, next) in gone {
        let key = left.iter().position(|(_, v)| v == old.value.trim()).map(|i| left.remove(i).0);
        let Some(new) = next else {
            if let Some(k) = key {
                out.insert(k, None);
            }
            continue;
        };
        match key {
            Some(k) if fits(&k, &new) => put.push((Some(k), new)),
            Some(k) => {
                out.insert(k, None);
                put.push((None, new));
            }
            None => put.push((None, new)),
        }
    }
    put.extend(fresh.into_iter().map(|row| (None, row)));
    let mut used: Vec<String> = left.iter().map(|(k, _)| k.clone()).chain(put.iter().filter_map(|(k, _)| k.clone())).collect();
    for (key, row) in put {
        let value = row.value.trim();
        // Sudah ada di server, misalnya dari percobaan sebelumnya.
        if left.iter().any(|(_, v)| v == value) {
            if let Some(k) = key {
                out.insert(k, None);
            }
            continue;
        }
        let key = match key {
            Some(k) => k,
            None => {
                let taken: Vec<&str> = used.iter().map(String::as_str).collect();
                free(&row, &taken).map(str::to_string).ok_or_else(|| Error::Rejected(format!("Exchange tidak punya tempat lagi di kontak ini untuk {value}")))?
            }
        };
        used.push(key.clone());
        out.insert(key, Some(value.to_string()));
    }
    Ok(out)
}

/// Isi `Updates` untuk kontak lama: hanya yang diubah pengguna. `server` adalah kontak di Exchange sekarang.
/// Tanpa `before` (antrean versi lama) yang tidak ada di isian dibiarkan.
fn contact_updates(server: &Node, before: Option<&Contact>, input: &ContactInput) -> Result<String, Error> {
    let guess = || {
        let mut c = contact_of(server, "").unwrap_or_default();
        c.emails.retain(|a| input.emails.iter().any(|b| crate::contacts::same_row(a, b)));
        c.phones.retain(|a| input.phones.iter().any(|b| crate::contacts::same_row(a, b)));
        if input.name.trim().is_empty() {
            c.name = String::new();
        }
        if input.organization.trim().is_empty() {
            c.organization = String::new();
        }
        c
    };
    let before = before.cloned().unwrap_or_else(guess);
    let mut u = String::new();
    let name = input.name.trim();
    if name != before.name.trim() {
        u.push_str(&plain_field("contacts:FileAs", "FileAs", name));
        u.push_str(&plain_field("contacts:DisplayName", "DisplayName", name));
    }
    let organization = input.organization.trim();
    if organization != before.organization.trim() {
        u.push_str(&plain_field("contacts:CompanyName", "CompanyName", organization));
    }
    let emails = entry_changes(
        entries(server, "EmailAddresses"),
        crate::contacts::row_changes(&before.emails, &input.emails),
        |_, _| true,
        |_, used| ["EmailAddress1", "EmailAddress2", "EmailAddress3"].into_iter().find(|k| !used.contains(k)),
    )?;
    let phones = entry_changes(
        entries(server, "PhoneNumbers"),
        crate::contacts::row_changes(&before.phones, &input.phones),
        |key, row| crate::contacts::same_row(row, &Labeled { value: row.value.clone(), label: phone_label(key) }),
        |row, used| phone_key(row.label.as_deref(), used),
    )?;
    for (uri, list, changes) in [("contacts:EmailAddress", "EmailAddresses", emails), ("contacts:PhoneNumber", "PhoneNumbers", phones)] {
        for (key, value) in changes {
            let inner = value.map(|v| format!(r#"<t:{list}><t:Entry Key="{key}">{}</t:Entry></t:{list}>"#, esc(&v)));
            u.push_str(&contact_field(&format!(r#"<t:IndexedFieldURI FieldURI="{uri}" FieldIndex="{key}"/>"#), inner.as_deref()));
        }
    }
    Ok(u)
}

/// Ubah kontak lama di tempatnya, supaya foto, alamat, ulang tahun, dan isi lain yang tidak ditampilkan Lettra tetap ada.
async fn update_contact(ews: &Ews, id: &str, before: Option<&Contact>, input: &ContactInput) -> Result<(), Error> {
    let target = format!(r#"<t:ItemId Id="{}"/>"#, esc(id));
    let root = ews.tree(&format!(r#"<m:GetItem><m:ItemShape><t:BaseShape>AllProperties</t:BaseShape></m:ItemShape><m:ItemIds>{target}</m:ItemIds></m:GetItem>"#)).await?;
    let server = root.find("Contact").ok_or_else(|| Error::Rejected("Kontak ini tidak bisa dibaca".into()))?;
    let u = contact_updates(server, before, input)?;
    if u.is_empty() {
        return Ok(());
    }
    let body = format!(r#"<m:UpdateItem ConflictResolution="AlwaysOverwrite"><m:ItemChanges><t:ItemChange>{target}<t:Updates>{u}</t:Updates></t:ItemChange></m:ItemChanges></m:UpdateItem>"#);
    ews.tree(&body).await.map(|_| ())
}

/// Some: id kontak yang baru dibuat.
async fn save_contact(ews: &Ews, input: &ContactInput, before: Option<&Contact>, mark: &str) -> Result<Option<String>, Error> {
    let old = input.id.as_deref().filter(|i| !i.is_empty() && !i.starts_with("local-"));
    if let (Some(id), false) = (old, input.is_group()) {
        return update_contact(ews, id, before, input).await.map(|_| None);
    }
    let item = marked(if input.kind == "group" { group_xml(input) } else { contact_xml(input) }, mark);
    let body = format!(r#"<m:CreateItem><m:SavedItemFolderId><t:DistinguishedFolderId Id="contacts"/></m:SavedItemFolderId><m:Items>{item}</m:Items></m:CreateItem>"#);
    let made = made_id(&ews.tree(&body).await?);
    // Grup: buat yang baru dulu, baru hapus yang lama (tidak ada data hilang bila gagal di tengah).
    if let Some(old) = old {
        delete(ews, old, None).await?;
    }
    Ok(made)
}

/// Jalankan satu aksi kontak/acara dari antrean. Item baru yang jawaban pembuatannya hilang dicari dulu, supaya tidak
/// dibuat dan diundang dua kali.
pub async fn execute(ews: &Ews, store: &crate::sync::Db, op: &crate::store::Op) -> Result<(), Error> {
    let db = || db(store);
    if op.payload["made"].is_object() {
        // Dihapus sebelum jelas apakah pembuatannya sampai.
        let save = if op.kind == "event_delete" { "event_save" } else { "contact_save" };
        let first = crate::store::Op { kind: save.into(), payload: op.payload["made"].clone(), ..op.clone() };
        let Some(id) = find_made(ews, store, &first, op.payload["id"].as_str().unwrap_or_default()).await? else { return Ok(()) };
        let real = crate::store::Op { payload: serde_json::json!({ "id": id, "notify": op.payload["notify"] }), ..op.clone() };
        return execute_marked(ews, store, &real, "").await;
    }
    let Some(mark) = crate::ops::creates(op) else { return execute_marked(ews, store, op, "").await };
    let key = crate::ops::making_key(mark);
    let before = db().meta(&key)?.and_then(|v| serde_json::from_str(&v).ok());
    if let Some(payload) = before {
        let first = crate::store::Op { payload, ..op.clone() };
        if let Some(id) = find_made(ews, store, &first, mark).await? {
            // Yang disunting sejak percobaan itu menyusul sebagai perubahan.
            crate::ops::after_create(store, &first, &id)?;
            return Ok(db().remove_meta(&key)?);
        }
    }
    crate::ops::making(store, op)?;
    let result = execute_marked(ews, store, op, mark).await;
    crate::ops::made(store, op, &result)?;
    result
}

async fn execute_marked(ews: &Ews, store: &crate::sync::Db, op: &crate::store::Op, mark: &str) -> Result<(), Error> {
    let id = op.payload["id"].as_str().unwrap_or_default();
    match op.kind.as_str() {
        "contact_save" => {
            let input: ContactInput = serde_json::from_value(op.payload.clone()).map_err(|e| Error::Rejected(e.to_string()))?;
            let before = serde_json::from_value::<Contact>(op.payload["before"].clone()).ok();
            match save_contact(ews, &input, before.as_ref(), mark).await? {
                Some(id) => crate::ops::after_create(store, op, &id),
                None => Ok(()),
            }
        }
        "contact_delete" => delete(ews, id, None).await,
        "event_save" => {
            let input: EventInput = serde_json::from_value(op.payload.clone()).map_err(|e| Error::Rejected(e.to_string()))?;
            match save_event(ews, &input, mark).await? {
                Some(id) => crate::ops::after_create(store, op, &id),
                None => Ok(()),
            }
        }
        "event_delete" => {
            let tell = op.payload["notify"].as_bool().unwrap_or(false);
            let cancel = Some(if tell { "SendToAllAndSaveCopy" } else { "SendToNone" });
            if op.payload["series"] == true {
                return erase(ews, &master_id(id), cancel).await;
            }
            delete(ews, id, cancel).await
        },
        other => Err(Error::Rejected(format!("Aksi tidak dikenal: {other}"))),
    }
}

// ---------- balasan otomatis (OOF) ----------

fn plain(html: &str) -> String {
    // Balasan OOF dari Outlook berupa HTML: ambil teksnya saja.
    let with_breaks = html.replace("<br>", "\n").replace("<br/>", "\n").replace("<br />", "\n").replace("</p>", "\n").replace("</div>", "\n");
    let mut out = String::new();
    let mut tag = false;
    for c in with_breaks.chars() {
        match c {
            '<' => tag = true,
            '>' => tag = false,
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&");
    out.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim().to_string()
}

/// Waktu Exchange dalam UTC, kadang tanpa "Z" atau dengan pecahan detik. Yang tidak dikenal dibiarkan.
fn utc_text(s: &str) -> String {
    let at = chrono::DateTime::parse_from_rfc3339(s).map(|t| t.naive_utc()).or_else(|_| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f"));
    at.map(|t| t.format("%Y-%m-%dT%H:%M:%SZ").to_string()).unwrap_or_else(|_| s.to_string())
}

/// Exchange hanya mengenal jadwal dengan dua batas. Dengan satu tanggal saja balasannya akan langsung aktif.
fn check_schedule(v: &crate::vacation::Vacation) -> Result<(), String> {
    let filled = |d: &Option<String>| d.as_deref().is_some_and(|d| !d.is_empty());
    if v.enabled && filled(&v.from_date) != filled(&v.to_date) {
        return Err("Exchange butuh tanggal mulai dan selesai. Isi keduanya, atau kosongkan keduanya".into());
    }
    Ok(())
}

pub fn vacation_of(root: &Node) -> crate::vacation::Vacation {
    let state = root.find("OofState").map(|n| n.text.trim().to_string()).unwrap_or_default();
    let scheduled = state == "Scheduled";
    let dur = root.find("Duration");
    let at = |name: &str| dur.and_then(|d| d.child(name)).map(|n| utc_text(n.text.trim())).filter(|s| !s.is_empty());
    let reply = root.find("InternalReply").or_else(|| root.find("ExternalReply")).map(|r| r.text_of("Message")).unwrap_or_default();
    crate::vacation::Vacation {
        enabled: state == "Enabled" || scheduled,
        from_date: if scheduled { at("StartTime") } else { None },
        to_date: if scheduled { at("EndTime") } else { None },
        subject: String::new(),
        text_body: plain(&reply),
    }
}

pub fn vacation_xml(email: &str, v: &crate::vacation::Vacation) -> String {
    let dated = v.from_date.as_deref().filter(|d| !d.is_empty()).zip(v.to_date.as_deref().filter(|d| !d.is_empty()));
    let state = match (v.enabled, dated) {
        (false, _) => "Disabled",
        (true, Some(_)) => "Scheduled",
        (true, None) => "Enabled",
    };
    let duration = dated.map(|(f, t)| format!("<t:Duration><t:StartTime>{}</t:StartTime><t:EndTime>{}</t:EndTime></t:Duration>", esc(f), esc(t))).unwrap_or_default();
    let html = v.text_body.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\n', "<br>");
    let msg = esc(&html);
    format!(
        r#"<m:SetUserOofSettingsRequest><t:Mailbox><t:Address>{}</t:Address></t:Mailbox><t:UserOofSettings><t:OofState>{state}</t:OofState><t:ExternalAudience>All</t:ExternalAudience>{duration}<t:InternalReply><t:Message>{msg}</t:Message></t:InternalReply><t:ExternalReply><t:Message>{msg}</t:Message></t:ExternalReply></t:UserOofSettings></m:SetUserOofSettingsRequest>"#,
        esc(email)
    )
}

/// Respons OOF memakai `ResponseMessage ResponseClass=...`, sama seperti yang lain.
pub async fn vacation_get(ews: &Ews, email: &str) -> Result<crate::vacation::Vacation, Error> {
    let body = format!(r#"<m:GetUserOofSettingsRequest><t:Mailbox><t:Address>{}</t:Address></t:Mailbox></m:GetUserOofSettingsRequest>"#, esc(email));
    Ok(vacation_of(&ews.tree(&body).await?))
}

pub async fn vacation_set(ews: &Ews, email: &str, v: &crate::vacation::Vacation) -> Result<(), Error> {
    check_schedule(v).map_err(Error::Rejected)?;
    ews.tree(&vacation_xml(email, v)).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ews::parse_tree;

    fn zoned(zone: Option<&str>, all_day: bool) -> EventInput {
        serde_json::from_value(serde_json::json!({
            "calendarId": "c", "title": "x", "start": "2026-01-05T06:00:00", "timeZone": zone,
            "duration": if all_day { "P1D" } else { "PT1H" }, "allDay": all_day, "repeat": "weekly"
        }))
        .unwrap()
    }

    fn existing(extra: serde_json::Value) -> EventInput {
        let mut v = serde_json::json!({ "id": "E1", "calendarId": "c", "title": "x", "start": "2026-01-05T06:00:00", "timeZone": "Asia/Jakarta", "duration": "PT1H", "allDay": false, "repeat": "none" });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn reminder_is_written_only_when_changed() {
        for v in [serde_json::json!({ "alertMinutes": 15 }), serde_json::json!({ "alertMinutes": null, "alertChanged": false })] {
            assert!(!event_updates(&existing(v)).unwrap().contains("Reminder"));
        }
        let u = event_updates(&existing(serde_json::json!({ "alertMinutes": 30, "alertChanged": true }))).unwrap();
        assert!(u.contains("<t:ReminderIsSet>true</t:ReminderIsSet>") && u.contains(r#"FieldURI="item:ReminderMinutesBeforeStart"/><t:CalendarItem><t:ReminderMinutesBeforeStart>30<"#), "{u}");
        let u = event_updates(&existing(serde_json::json!({ "alertMinutes": null, "alertChanged": true }))).unwrap();
        assert!(u.contains("<t:ReminderIsSet>false</t:ReminderIsSet>") && !u.contains("MinutesBeforeStart"), "{u}");
    }

    #[test]
    fn attendee_changes_keep_everyone_else() {
        let run = |now: &[&str]| attendee_updates(&existing(serde_json::json!({
            "attendees": now, "attendeesBefore": [{ "email": "a@x.test" }, { "email": "b@x.test" }, { "email": "o@x.test", "optional": true }]
        }))).unwrap();
        // Urutan dan huruf besar bukan perubahan.
        assert_eq!(run(&["O@x.test", "b@x.test", "a@x.test"]), "");
        let u = run(&["a@x.test", "b@x.test", "o@x.test", "new@x.test"]);
        assert!(["a@x.test", "b@x.test", "new@x.test"].iter().all(|a| u.contains(a)) && !u.contains("o@x.test") && !u.contains("Optional"), "{u}");
        let u = run(&["a@x.test", "o@x.test"]);
        assert!(u.contains("SetItemField") && u.contains("a@x.test") && !u.contains("b@x.test") && !u.contains("Optional"), "{u}");
        let u = run(&["a@x.test", "b@x.test"]);
        assert!(u == r#"<t:DeleteItemField><t:FieldURI FieldURI="calendar:OptionalAttendees"/></t:DeleteItemField>"#, "{u}");
        assert_eq!(run(&[]).matches("DeleteItemField><t:FieldURI").count(), 2);
        // Peserta belum dimuat dan formnya kosong: tidak ada yang dihapus.
        assert_eq!(attendee_updates(&existing(serde_json::json!({}))).unwrap(), "");
        // Tanpa daftar asal, menulis berarti menimpa peserta lain.
        assert!(attendee_updates(&existing(serde_json::json!({ "attendees": ["a@x.test"] }))).is_err());
    }

    #[test]
    fn attendees_are_read_with_their_answers() {
        let x = r#"<R><GetItemResponseMessage ResponseClass="Success"><CalendarItem><Body>isi</Body><RequiredAttendees><Attendee><Mailbox><Name>Aku</Name><EmailAddress>me@x.test</EmailAddress></Mailbox><ResponseType>Organizer</ResponseType></Attendee><Attendee><Mailbox><Name>Budi</Name><EmailAddress>b@x.test</EmailAddress></Mailbox><ResponseType>Accept</ResponseType></Attendee></RequiredAttendees><OptionalAttendees><Attendee><Mailbox><EmailAddress>o@x.test</EmailAddress></Mailbox></Attendee></OptionalAttendees></CalendarItem></GetItemResponseMessage></R>"#;
        let (_, people) = bodies_of(&parse_tree(x), 1).remove(0).unwrap();
        let short: Vec<_> = people.iter().map(|p| (p.email.as_str(), p.role.as_str(), p.status.as_str())).collect();
        assert_eq!(short, [("b@x.test", "attendee", "accepted"), ("o@x.test", "optional", "needs-action")]);
        // Disimpan di cache, lalu dipakai lagi selama versinya sama.
        let mut e = Event { id: "1".into(), change_key: "k".into(), organizer_email: "me@x.test".into(), description_loaded: Some(true), ..Default::default() };
        set_attendees(&mut e, people.into_iter());
        let mut fresh = vec![Event { id: "1".into(), change_key: "k".into(), organizer_email: "me@x.test".into(), ..Default::default() }];
        reuse_descriptions(&mut fresh, &[e.clone()]);
        assert_eq!(fresh[0].participants, e.participants);
    }

    #[test]
    fn event_sends_windows_time_zone_after_recurrence() {
        let x = event_xml(&zoned(Some("Asia/Jakarta"), false)).unwrap();
        let tz = r#"<t:StartTimeZone Id="SE Asia Standard Time"/><t:EndTimeZone Id="SE Asia Standard Time"/>"#;
        assert!(x.contains(tz), "{x}");
        assert!(x.find("</t:Recurrence>").unwrap() < x.find("<t:StartTimeZone").unwrap(), "schema order: Recurrence before StartTimeZone");
        // Senin 06.00 WIB tetap hari Senin di pola mingguan.
        assert!(x.contains("<t:DaysOfWeek>Monday</t:DaysOfWeek>"), "{x}");
    }

    #[test]
    fn unknown_zone_sends_no_time_zone() {
        assert!(!event_xml(&zoned(Some("Mars/Olympus"), false)).unwrap().contains("TimeZone"));
    }

    #[test]
    fn zone_for_event_falls_back_to_machine_zone() {
        assert_eq!(windows_zone_for(&zoned(None, true), Some("Europe/Amsterdam")), Some("W. Europe Standard Time"));
        assert_eq!(windows_zone_for(&zoned(Some("Asia/Jakarta"), false), Some("Europe/Amsterdam")), Some("SE Asia Standard Time"));
        assert_eq!(windows_zone_for(&zoned(None, false), None), None);
    }

    #[test]
    fn update_sets_time_zone_fields() {
        let u = zone_updates(Some("SE Asia Standard Time"));
        assert!(u.contains(r#"<t:FieldURI FieldURI="calendar:StartTimeZone"/><t:CalendarItem><t:StartTimeZone Id="SE Asia Standard Time"/></t:CalendarItem>"#), "{u}");
        assert!(u.contains("calendar:EndTimeZone"));
        assert_eq!(zone_updates(None), "");
    }

    fn rec_input(rule: crate::calendar::Rule) -> (EventInput, NaiveDateTime) {
        let start = crate::recurrence::parse_local("2026-01-30T09:00:00").unwrap();
        let mut input: EventInput = serde_json::from_value(serde_json::json!({
            "calendarId": "c", "title": "x", "start": "2026-01-30T09:00:00", "duration": "PT1H", "allDay": false, "repeat": "none"
        })).unwrap();
        input.rules = Some(vec![rule]);
        (input, start)
    }

    #[test]
    fn ews_recurrence_from_full_rules() {
        use crate::calendar::Rule;
        let (mut input, start) = rec_input(Rule { frequency: "monthly".into(), interval: 1, count: Some(4), until: None, by_day: vec!["fr".into()], nth: Some(-1) });
        let x = recurrence(&input, start);
        assert!(x.contains("<t:RelativeMonthlyRecurrence><t:Interval>1</t:Interval><t:DaysOfWeek>Friday</t:DaysOfWeek><t:DayOfWeekIndex>Last</t:DayOfWeekIndex></t:RelativeMonthlyRecurrence>"), "{x}");
        assert!(x.contains("<t:NumberOfOccurrences>4</t:NumberOfOccurrences>"));

        input.rules = Some(vec![Rule { frequency: "weekly".into(), interval: 2, count: None, until: Some("2026-06-30T23:59:59".into()), by_day: vec!["mo".into(), "we".into()], nth: None }]);
        let x = recurrence(&input, start);
        assert!(x.contains("<t:WeeklyRecurrence><t:Interval>2</t:Interval><t:DaysOfWeek>Monday Wednesday</t:DaysOfWeek></t:WeeklyRecurrence>"), "{x}");
        assert!(x.contains("<t:EndDateRecurrence><t:StartDate>2026-01-30</t:StartDate><t:EndDate>2026-06-30</t:EndDate></t:EndDateRecurrence>"));
    }

    #[test]
    fn ews_recurrence_set_position_days() {
        use crate::calendar::Rule;
        let by = |d: &[&str]| d.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let rule = |d: &[&str]| Rule { frequency: "monthly".into(), interval: 1, count: None, until: None, by_day: by(d), nth: Some(-1) };
        let (i, start) = rec_input(rule(&["mo", "tu", "we", "th", "fr"]));
        let x = recurrence(&i, start);
        assert!(x.contains("<t:DaysOfWeek>Weekday</t:DaysOfWeek><t:DayOfWeekIndex>Last</t:DayOfWeekIndex>"), "{x}");
        let (i, start) = rec_input(rule(&["mo", "tu", "we", "th", "fr", "sa", "su"]));
        let x = recurrence(&i, start);
        assert!(x.contains("<t:DaysOfWeek>Day</t:DaysOfWeek><t:DayOfWeekIndex>Last</t:DayOfWeekIndex>"), "{x}");
        let (i, start) = rec_input(rule(&["sa", "su"]));
        assert!(recurrence(&i, start).contains("<t:DaysOfWeek>WeekendDay</t:DaysOfWeek>"));
        // Himpunan lain: jatuh ke hari pertama.
        let (i, start) = rec_input(rule(&["tu", "th"]));
        assert!(recurrence(&i, start).contains("<t:DaysOfWeek>Tuesday</t:DaysOfWeek>"));
    }

    #[test]
    fn excluded_occurrences_become_indexes() {
        use crate::calendar::Rule;
        let (mut input, _) = rec_input(Rule { frequency: "weekly".into(), interval: 1, count: Some(5), until: None, by_day: vec!["fr".into()], nth: None });
        input.excluded = vec!["2026-02-06T09:00:00".into(), "2026-02-20T09:00:00".into(), "2026-03-01T09:00:00".into()];
        assert_eq!(occurrence_indexes(&input), vec![2, 4]);
    }

    #[test]
    fn lossy_rules_delete_nothing() {
        use crate::calendar::Rule;
        let mk = |freq: &str, d: &[&str], nth: Option<i32>, start: &str| {
            let (mut i, _) = rec_input(Rule { frequency: freq.into(), interval: 1, count: Some(8), until: None, by_day: d.iter().map(|s| s.to_string()).collect(), nth });
            i.start = start.into();
            i.excluded = vec![start.into()];
            i
        };
        // Dasar: sah, ada hasil.
        assert_eq!(occurrence_indexes(&mk("monthly", &["fr"], Some(-1), "2026-01-30T09:00:00")), vec![1]);
        // Himpunan hari yang tak bisa dinyatakan EWS.
        assert!(occurrence_indexes(&mk("monthly", &["tu", "th"], Some(-1), "2026-01-30T09:00:00")).is_empty());
        // nth di luar jangkauan.
        assert!(occurrence_indexes(&mk("monthly", &["fr"], Some(5), "2026-01-30T09:00:00")).is_empty());
        assert!(occurrence_indexes(&mk("yearly", &["fr"], Some(-2), "2026-01-30T09:00:00")).is_empty());
        // Tanggal 29 sampai 31 tanpa nth.
        assert!(occurrence_indexes(&mk("monthly", &[], None, "2026-01-31T09:00:00")).is_empty());
        assert!(occurrence_indexes(&mk("yearly", &[], None, "2026-01-29T09:00:00")).is_empty());
        // Lebih dari satu aturan.
        let mut two = mk("weekly", &["fr"], None, "2026-01-30T09:00:00");
        let first = two.rules.as_ref().unwrap()[0].clone();
        two.rules = Some(vec![first.clone(), first]);
        assert!(occurrence_indexes(&two).is_empty());
    }

    #[test]
    fn update_touches_recurrence_only_when_changed() {
        use crate::calendar::Rule;
        let (mut input, _) = rec_input(Rule { frequency: "monthly".into(), interval: 1, count: None, until: None, by_day: vec!["fr".into()], nth: Some(-1) });
        input.id = Some("E1".into());
        for same in [None, Some(RecurrenceChange::Keep)] {
            input.recurrence = same;
            let u = event_updates(&input).unwrap();
            assert!(u.contains("calendar:Start") && !u.contains("Recurrence"), "{u}");
        }
        input.recurrence = Some(RecurrenceChange::Adjust);
        assert!(event_updates(&input).unwrap().contains(r#"<t:SetItemField><t:FieldURI FieldURI="calendar:Recurrence"/><t:CalendarItem><t:Recurrence><t:RelativeMonthlyRecurrence>"#));

        input.recurrence = Some(RecurrenceChange::Replace);
        input.rules = None;
        input.repeat = "weekly".into();
        assert!(event_updates(&input).unwrap().contains("<t:WeeklyRecurrence>"));
        input.repeat = "none".into();
        let u = event_updates(&input).unwrap();
        assert!(u.ends_with(r#"<t:DeleteItemField><t:FieldURI FieldURI="calendar:Recurrence"/></t:DeleteItemField>"#), "{u}");
    }

    fn synced(start: &str, end: &str, all_day: bool, zone: Option<&str>) -> (Event, crate::calendar::Occurrence) {
        let xml = format!(r#"<R><t:CalendarItem xmlns:t="t"><t:ItemId Id="E1" ChangeKey="CK1"/><t:Start>{start}</t:Start><t:End>{end}</t:End><t:IsAllDayEvent>{all_day}</t:IsAllDayEvent></t:CalendarItem></R>"#);
        let e = event_of(parse_tree(&xml).find("CalendarItem").unwrap(), "K", zone.map(|z| z.parse().unwrap())).unwrap();
        let at = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        let o = crate::recurrence::expand_in(&e, at("2026-01-01T00:00:00Z"), at("2027-01-01T00:00:00Z"), zone.and_then(|z| z.parse().ok())).remove(0);
        (e, o)
    }

    #[test]
    fn synced_event_keeps_its_instant_on_the_grid() {
        for (zone, start) in [(Some("Asia/Jakarta"), "2026-12-10T09:00:00"), (Some("America/New_York"), "2026-12-09T21:00:00"), (None, "2026-12-10T02:00:00")] {
            let (e, o) = synced("2026-12-10T02:00:00Z", "2026-12-10T03:30:00Z", false, zone);
            assert_eq!((e.start.as_str(), e.time_zone.as_deref()), (start, Some(zone.unwrap_or("UTC"))));
            assert_eq!((o.start_utc.as_str(), o.end_utc.as_str()), ("2026-12-10T02:00:00Z", "2026-12-10T03:30:00Z"));
        }
        // Jam ganda saat DST berakhir: 05.30Z dan 06.30Z sama-sama 01.30 di New York.
        for t in ["2026-11-01T05:30:00Z", "2026-11-01T06:30:00Z"] {
            assert_eq!(synced(t, "2026-11-01T07:30:00Z", false, Some("America/New_York")).1.start_utc, t);
        }
    }

    #[test]
    fn synced_all_day_event_stays_on_its_local_date() {
        let (e, o) = synced("2026-12-23T17:00:00Z", "2026-12-24T17:00:00Z", true, Some("Asia/Jakarta"));
        assert_eq!((e.start.as_str(), e.duration.as_str(), o.start_utc.as_str()), ("2026-12-24T00:00:00", "P1D", "2026-12-23T17:00:00Z"));
        let (e, o) = synced("2026-12-24T05:00:00Z", "2026-12-25T05:00:00Z", true, Some("America/New_York"));
        assert_eq!((e.start.as_str(), e.duration.as_str(), o.start_utc.as_str()), ("2026-12-24T00:00:00", "P1D", "2026-12-24T05:00:00Z"));
        // Hari DST berakhir panjangnya 25 jam, tetap satu hari.
        assert_eq!(synced("2026-11-01T04:00:00Z", "2026-11-02T05:00:00Z", true, Some("America/New_York")).0.duration, "P1D");
    }

    #[test]
    fn attendees_are_told_about_time_and_place_only() {
        let who = serde_json::json!({ "attendees": ["a@x.test"], "attendeesBefore": [{ "email": "a@x.test" }] });
        let mode = |extra: serde_json::Value| {
            let mut v = who.clone();
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            send_mode(&existing(v))
        };
        assert_eq!(mode(serde_json::json!({})), "SendToNone");
        assert_eq!(mode(serde_json::json!({ "title": "Lain", "descriptionChanged": true, "alertChanged": true })), "SendToNone");
        for k in ["timeChanged", "locationChanged", "timeZoneChanged"] {
            assert_eq!(mode(serde_json::json!({ k: true })), "SendToAllAndSaveCopy", "{k}");
        }
        assert_eq!(mode(serde_json::json!({ "attendees": ["a@x.test", "b@x.test"] })), "SendToChangedAndSaveCopy");
        assert_eq!(mode(serde_json::json!({ "attendees": [] })), "SendToChangedAndSaveCopy");
        // Undangan dari orang lain: form tidak mengirim peserta sama sekali.
        assert_eq!(send_mode(&existing(serde_json::json!({ "timeChanged": true }))), "SendToNone");
    }

    #[test]
    fn update_writes_body_and_zone_only_when_changed() {
        let mut input = zoned(Some("Asia/Jakarta"), false);
        input.id = Some("E1".into());
        // Antrean lama tanpa penanda, deskripsi kosong: isi di server tidak boleh tersentuh.
        let u = event_updates(&input).unwrap();
        assert!(!u.contains("item:Body") && !u.contains("TimeZone"), "{u}");
        input.time_zone_changed = true;
        assert!(event_updates(&input).unwrap().contains("calendar:StartTimeZone"));
        input.description = "Baru".into();
        input.description_changed = true;
        assert!(event_updates(&input).is_err(), "deskripsi belum dimuat");
        input.description_loaded = true;
        assert!(event_updates(&input).unwrap().contains(r#"<t:Body BodyType="Text">Baru</t:Body>"#));
        // Dikosongkan dengan sengaja.
        input.description.clear();
        assert!(event_updates(&input).unwrap().contains(r#"<t:Body BodyType="Text"></t:Body>"#));
        input.time_zone_changed = false;
        input.recurrence = Some(RecurrenceChange::Replace);
        assert!(event_updates(&input).unwrap().contains("calendar:StartTimeZone"), "pola baru memerlukan zona");
    }

    #[test]
    fn end_across_dst_keeps_real_length() {
        let mut i = zoned(Some("America/New_York"), false);
        i.start = "2026-11-01T00:30:00".into();
        i.duration = "PT2H".into();
        let (_, s, e) = times(&i).unwrap();
        assert_eq!((s.as_str(), e.as_str()), ("2026-11-01T04:30:00Z", "2026-11-01T06:30:00Z"));
        let mut d = zoned(Some("America/New_York"), true);
        d.start = "2026-11-01T00:00:00".into();
        assert_eq!(times(&d).unwrap().2, "2026-11-02T05:00:00Z", "seharian tetap sampai tengah malam lokal");
    }

    #[test]
    fn descriptions_read_per_item() {
        let x = bodies_xml(["A&1", "B"].into_iter());
        assert!(x.contains(r#"<t:BodyType>Text</t:BodyType><t:AdditionalProperties><t:FieldURI FieldURI="item:Body"/>"#) && x.contains(r#"Id="A&amp;1""#));
        let xml = r#"<R xmlns:m="m" xmlns:t="t"><m:GetItemResponseMessage ResponseClass="Success"><m:Items><t:CalendarItem><t:ItemId Id="1"/><t:Body BodyType="Text">Bahas &amp; rilis</t:Body></t:CalendarItem></m:Items></m:GetItemResponseMessage><m:GetItemResponseMessage ResponseClass="Error"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode><m:Items/></m:GetItemResponseMessage><m:GetItemResponseMessage ResponseClass="Success"><m:Items><t:CalendarItem><t:ItemId Id="3"/><t:Body BodyType="Text"/></t:CalendarItem></m:Items></m:GetItemResponseMessage></R>"#;
        let root = parse_tree(xml);
        assert_eq!(bodies_of(&root, 3), [Some(("Bahas & rilis".to_string(), vec![])), None, Some((String::new(), vec![]))]);
        assert_eq!(bodies_of(&root, 2), [None, None], "jumlah jawaban tidak cocok");
    }

    #[test]
    fn cached_description_reused_only_for_same_version() {
        let cached = |loaded, key: &str| Event { id: "E1".into(), change_key: key.into(), description: "Isi".into(), description_loaded: loaded, attendees_loaded: Some(true), ..Default::default() };
        let after = |c: Event| {
            let mut list = vec![synced("2026-12-10T02:00:00Z", "2026-12-10T03:00:00Z", false, None).0];
            reuse_descriptions(&mut list, &[c]);
            (list[0].description.clone(), list[0].description_loaded)
        };
        assert_eq!(after(cached(Some(true), "CK1")), ("Isi".to_string(), Some(true)));
        for c in [cached(Some(true), "CK0"), cached(Some(true), ""), cached(None, "CK1"), cached(Some(false), "CK1")] {
            assert_eq!(after(c), (String::new(), Some(false)));
        }
        // Cache versi lama belum memuat peserta: ambil ulang.
        assert_eq!(after(Event { attendees_loaded: None, ..cached(Some(true), "CK1") }), (String::new(), Some(false)));
    }

    #[test]
    fn occurrence_of_series_is_marked() {
        let read = |kind: &str| {
            let xml = format!(r#"<R><t:CalendarItem xmlns:t="t"><t:ItemId Id="E1"/><t:Start>2026-12-10T02:00:00Z</t:Start><t:End>2026-12-10T03:00:00Z</t:End><t:CalendarItemType>{kind}</t:CalendarItemType></t:CalendarItem></R>"#);
            event_of(parse_tree(&xml).find("CalendarItem").unwrap(), "K", None).unwrap().series_part
        };
        assert!(read("Occurrence") && read("Exception"));
        assert!(!read("Single"));
    }

    #[test]
    fn unparseable_until_means_no_end() {
        use crate::calendar::Rule;
        let (i, start) = rec_input(Rule { frequency: "daily".into(), interval: 1, count: None, until: Some("bukan tanggal".into()), by_day: vec![], nth: None });
        assert!(recurrence(&i, start).contains("<t:NoEndRecurrence>"));
    }

    #[test]
    fn kontak_dibaca_dan_ditulis() {
        let xml = r#"<R><t:Contact xmlns:t="t"><t:ItemId Id="C1"/><t:DisplayName>Budi &amp; Co</t:DisplayName><t:CompanyName>Contoh</t:CompanyName><t:EmailAddresses><t:Entry Key="EmailAddress2">b2@contoh.test</t:Entry><t:Entry Key="EmailAddress1">SMTP:b@contoh.test</t:Entry></t:EmailAddresses><t:PhoneNumbers><t:Entry Key="BusinessPhone">021</t:Entry><t:Entry Key="MobilePhone"></t:Entry></t:PhoneNumbers></t:Contact></R>"#;
        let root = parse_tree(xml);
        let c = contact_of(root.find("Contact").unwrap(), "B").unwrap();
        assert_eq!(c.name, "Budi & Co");
        assert_eq!(c.emails.iter().map(|e| e.value.as_str()).collect::<Vec<_>>(), ["b@contoh.test", "b2@contoh.test"]);
        assert_eq!(c.phones.len(), 1);
        assert_eq!(c.phones[0].label.as_deref(), Some("work"));
        let input = ContactInput { name: "A<B".into(), emails: vec![Labeled { value: "a@x.test".into(), label: None }], phones: vec![Labeled { value: "1".into(), label: Some("work".into()) }, Labeled { value: "2".into(), label: Some("work".into()) }], kind: "individual".into(), ..Default::default() };
        let x = contact_xml(&input);
        assert!(x.contains("<t:DisplayName>A&lt;B</t:DisplayName>"));
        assert!(x.contains(r#"Key="EmailAddress1">a@x.test"#));
        assert!(x.contains(r#"Key="BusinessPhone">1"#) && x.contains(r#"Key="BusinessPhone2">2"#));
    }

    #[test]
    fn kontak_lama_hanya_diubah_di_bagian_yang_disunting() {
        let xml = r#"<R><t:Contact xmlns:t="t"><t:ItemId Id="C1"/><t:FileAs>Santoso, Budi</t:FileAs><t:DisplayName>Budi</t:DisplayName><t:CompanyName>Contoh</t:CompanyName><t:EmailAddresses><t:Entry Key="EmailAddress1">SMTP:a@x.test</t:Entry><t:Entry Key="EmailAddress3">c@x.test</t:Entry></t:EmailAddresses><t:PhoneNumbers><t:Entry Key="BusinessFax">021</t:Entry><t:Entry Key="MobilePhone">0812</t:Entry></t:PhoneNumbers></t:Contact></R>"#;
        let root = parse_tree(xml);
        let server = root.find("Contact").unwrap();
        let before = contact_of(server, "B").unwrap();
        let same = ContactInput { id: Some("C1".into()), name: before.name.clone(), emails: before.emails.clone(), phones: before.phones.clone(), organization: before.organization.clone(), kind: "individual".into(), members: vec![] };
        let row = |v: &str, l: Option<&str>| Labeled { value: v.into(), label: l.map(str::to_string) };
        let run = |i: &ContactInput| contact_updates(server, Some(&before), i).unwrap();
        assert_eq!(run(&same), "");

        // Nomor diganti: tetap di kunci faksnya, tidak menyentuh yang lain.
        let mut i = same.clone();
        i.phones[0].value = "022".into();
        assert_eq!(run(&i), r#"<t:SetItemField><t:IndexedFieldURI FieldURI="contacts:PhoneNumber" FieldIndex="BusinessFax"/><t:Contact><t:PhoneNumbers><t:Entry Key="BusinessFax">022</t:Entry></t:PhoneNumbers></t:Contact></t:SetItemField>"#);

        // Label diganti: pindah kunci.
        let mut i = same.clone();
        i.phones[1].label = Some("private".into());
        let u = run(&i);
        assert!(u.contains(r#"<t:DeleteItemField><t:IndexedFieldURI FieldURI="contacts:PhoneNumber" FieldIndex="MobilePhone"/></t:DeleteItemField>"#) && u.contains(r#"<t:Entry Key="HomePhone">0812<"#), "{u}");

        // Email ditambah mengisi kunci kosong, email dihapus mengosongkan kuncinya saja.
        let mut i = same.clone();
        i.emails.push(row("b@x.test", Some("work")));
        assert!(run(&i).contains(r#"<t:Entry Key="EmailAddress2">b@x.test<"#) && !run(&i).contains("EmailAddress1"));
        i.emails.push(row("d@x.test", None));
        assert!(contact_updates(server, Some(&before), &i).is_err(), "tidak ada tempat keempat");
        let mut i = same.clone();
        i.emails.remove(0);
        i.organization = String::new();
        assert_eq!(run(&i), r#"<t:DeleteItemField><t:FieldURI FieldURI="contacts:CompanyName"/></t:DeleteItemField><t:DeleteItemField><t:IndexedFieldURI FieldURI="contacts:EmailAddress" FieldIndex="EmailAddress1"/></t:DeleteItemField>"#);

        // Antrean versi lama tanpa keadaan semula: hanya menambah, tidak pernah menghapus.
        let i = ContactInput { id: Some("C1".into()), name: "Budi S".into(), emails: vec![row("b@x.test", None)], kind: "individual".into(), ..Default::default() };
        let u = contact_updates(server, None, &i).unwrap();
        assert!(u.contains("<t:DisplayName>Budi S<") && u.contains("EmailAddress2") && !u.contains("DeleteItemField"), "{u}");
    }

    #[test]
    fn acara_dibaca_dan_ditulis() {
        let xml = r#"<R><t:CalendarItem xmlns:t="t"><t:ItemId Id="E1"/><t:Subject>Rapat</t:Subject><t:Start>2026-12-10T02:00:00Z</t:Start><t:End>2026-12-10T03:30:00Z</t:End><t:IsAllDayEvent>false</t:IsAllDayEvent><t:ReminderIsSet>true</t:ReminderIsSet><t:ReminderMinutesBeforeStart>10</t:ReminderMinutesBeforeStart></t:CalendarItem></R>"#;
        let e = event_of(parse_tree(xml).find("CalendarItem").unwrap(), "K", None).unwrap();
        assert_eq!(e.title, "Rapat");
        assert_eq!(e.duration, "PT1H30M");
        assert_eq!(e.alerts[0].offset_seconds, -600);
        let input = EventInput { calendar_id: "K".into(), title: "Ulang".into(), start: "2026-12-14T09:00:00".into(), time_zone: Some("Asia/Jakarta".into()), duration: "PT1H".into(), repeat: "weekly".into(), repeat_count: Some(4), attendees: vec!["x@contoh.test".into()], ..Default::default() };
        let x = event_xml(&input).unwrap();
        assert!(x.contains("<t:Start>2026-12-14T02:00:00Z</t:Start><t:End>2026-12-14T03:00:00Z</t:End>"));
        assert!(x.contains("<t:DaysOfWeek>Monday</t:DaysOfWeek>") && x.contains("<t:NumberOfOccurrences>4</t:NumberOfOccurrences>"));
        assert!(x.find("<t:Start>").unwrap() < x.find("<t:RequiredAttendees>").unwrap() && x.find("<t:RequiredAttendees>").unwrap() < x.find("<t:Recurrence>").unwrap());
        assert_eq!(duration_text(2880, true), "P2D");
    }

    #[test]
    fn balasan_otomatis_dengan_satu_tanggal_ditolak() {
        let v = |from: Option<&str>, to: Option<&str>| crate::vacation::Vacation { enabled: true, from_date: from.map(str::to_string), to_date: to.map(str::to_string), text_body: "Cuti".into(), ..Default::default() };
        let (from, to) = (Some("2026-12-19T17:00:00Z"), Some("2026-12-31T16:59:59Z"));
        assert!(check_schedule(&v(from, None)).is_err());
        assert!(check_schedule(&v(None, to)).is_err());
        assert!(check_schedule(&v(from, to)).is_ok());
        assert!(check_schedule(&v(None, None)).is_ok());
        assert!(check_schedule(&crate::vacation::Vacation { enabled: false, ..v(from, None) }).is_ok());
        assert_eq!(utc_text("2026-12-19T17:00:00"), "2026-12-19T17:00:00Z");
        assert_eq!(utc_text("2026-12-19T17:00:00.000Z"), "2026-12-19T17:00:00Z");
        assert_eq!(utc_text("besok"), "besok");
    }

    #[test]
    fn balasan_otomatis() {
        let xml = r#"<R><OofSettings><OofState>Scheduled</OofState><Duration><StartTime>2026-12-20T00:00:00Z</StartTime><EndTime>2026-12-31T00:00:00Z</EndTime></Duration><InternalReply><Message>Sedang cuti</Message></InternalReply></OofSettings></R>"#;
        let v = vacation_of(&parse_tree(xml));
        assert!(v.enabled);
        assert_eq!(v.from_date.as_deref(), Some("2026-12-20T00:00:00Z"));
        assert_eq!(v.text_body, "Sedang cuti");
        let x = vacation_xml("a@contoh.test", &crate::vacation::Vacation { enabled: true, text_body: "a<b\nc".into(), ..Default::default() });
        assert!(x.contains("<t:OofState>Enabled</t:OofState>") && x.contains("a&amp;lt;b&lt;br&gt;c") && !x.contains("Duration"));
    }
}

// ---------- Undangan rapat ----------

/// Awalan blob_id kartu undangan yang berasal dari item MeetingRequest Exchange.
pub const MEETING_PREFIX: &str = "ews-meeting:";

fn response_status(t: &str) -> Option<String> {
    match t {
        "Accept" | "Organizer" => Some("accepted".into()),
        "Tentative" => Some("tentative".into()),
        "Decline" => Some("declined".into()),
        _ => None,
    }
}

/// Kartu undangan dari item rapat (permintaan atau pembatalan). None kalau item ini email biasa.
pub fn meeting_of(n: &Node, item_id: &str) -> Option<crate::invitation::InvitationInfo> {
    let class = n.text_of("ItemClass");
    let method = if class.starts_with("IPM.Schedule.Meeting.Request") {
        "request"
    } else if class.starts_with("IPM.Schedule.Meeting.Canceled") {
        "cancel"
    } else {
        return None;
    };
    let start = to_local(&n.text_of("Start"))?;
    let end = to_local(&n.text_of("End")).unwrap_or(start + Duration::hours(1));
    let all_day = n.text_of("IsAllDayEvent") == "true";
    let organizer = n.child("Organizer").map(|o| {
        let name = o.find("Name").map(|e| e.text.trim().to_string()).unwrap_or_default();
        let mail = o.find("EmailAddress").map(|e| e.text.trim().to_string()).unwrap_or_default();
        if name.is_empty() || name == mail { mail } else { format!("{name} <{mail}>") }
    });
    Some(crate::invitation::InvitationInfo {
        blob_id: format!("{MEETING_PREFIX}{item_id}"),
        uid: n.text_of("UID"),
        title: n.text_of("Subject"),
        start_local: crate::recurrence::format_local(start),
        time_zone: None,
        duration: duration_text((end - start).num_minutes(), all_day),
        all_day,
        location: n.text_of("Location"),
        organizer: organizer.unwrap_or_default(),
        method: method.into(),
        my_status: response_status(&n.text_of("MyResponseType")),
        ..Default::default()
    })
}

/// Baca item rapat untuk email ini, kalau memang undangan.
pub async fn meeting(ews: &Ews, item_id: &str) -> Result<Option<crate::invitation::InvitationInfo>, Error> {
    let body = format!(
        r#"<m:GetItem><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties><t:FieldURI FieldURI="item:ItemClass"/><t:FieldURI FieldURI="item:Subject"/><t:FieldURI FieldURI="calendar:Start"/><t:FieldURI FieldURI="calendar:End"/><t:FieldURI FieldURI="calendar:IsAllDayEvent"/><t:FieldURI FieldURI="calendar:Location"/><t:FieldURI FieldURI="calendar:Organizer"/><t:FieldURI FieldURI="calendar:UID"/><t:FieldURI FieldURI="calendar:MyResponseType"/></t:AdditionalProperties></m:ItemShape><m:ItemIds><t:ItemId Id="{}"/></m:ItemIds></m:GetItem>"#,
        esc(item_id)
    );
    let root = ews.tree(&body).await?;
    let Some(items) = root.find("Items") else { return Ok(None) };
    Ok(items.children.first().and_then(|n| meeting_of(n, item_id)))
}

/// Jawab undangan: Exchange mengirim balasan ke penyelenggara dan menaruh acara di kalender.
pub async fn meeting_respond(ews: &Ews, item_id: &str, status: &str) -> Result<(), Error> {
    let tag = match status {
        "accepted" => "AcceptItem",
        "tentative" => "TentativelyAcceptItem",
        "declined" => "DeclineItem",
        _ => return Err(Error::Rejected("Jawaban tidak dikenal".into())),
    };
    let body = format!(
        r#"<m:CreateItem MessageDisposition="SendAndSaveCopy"><m:Items><t:{tag}><t:ReferenceItemId Id="{}"/></t:{tag}></m:Items></m:CreateItem>"#,
        esc(item_id)
    );
    ews.tree(&body).await.map(|_| ())
}

#[cfg(test)]
mod group_tests {
    use super::*;

    #[test]
    fn distribution_list_roundtrip() {
        let xml = r#"<t:DistributionList xmlns:t="t"><t:ItemId Id="G1"/><t:DisplayName>Tim</t:DisplayName><t:Members><t:Member><t:Mailbox><t:Name>Ani</t:Name><t:EmailAddress>Ani@X.com</t:EmailAddress></t:Mailbox></t:Member><t:Member><t:Mailbox><t:EmailAddress>ani@x.com</t:EmailAddress></t:Mailbox></t:Member></t:Members></t:DistributionList>"#;
        let root = crate::ews::parse_tree(xml);
        let n = if root.name == "DistributionList" { &root } else { root.children.first().unwrap() };
        let g = group_of(n, "book").unwrap();
        assert_eq!((g.kind.as_str(), g.name.as_str()), ("group", "Tim"));
        assert_eq!(g.members, ["mail:ani@x.com"]);
        let input = ContactInput { name: "Tim & Co".into(), kind: "group".into(), members: vec!["mail:ani@x.com".into(), "other".into()], ..Default::default() };
        let x = group_xml(&input);
        assert!(x.contains("<t:DisplayName>Tim &amp; Co</t:DisplayName>"));
        assert_eq!(x.matches("<t:Member>").count(), 1);
    }
}

#[cfg(test)]
mod meeting_tests {
    use super::*;

    #[test]
    fn reads_meeting_request() {
        let xml = r#"<m:Items xmlns:m="m" xmlns:t="t"><t:MeetingRequest><t:ItemId Id="A1"/><t:ItemClass>IPM.Schedule.Meeting.Request</t:ItemClass><t:Subject>Rapat Q1</t:Subject><t:Start>2026-12-11T03:00:00Z</t:Start><t:End>2026-12-11T04:30:00Z</t:End><t:IsAllDayEvent>false</t:IsAllDayEvent><t:Location>Ruang 2</t:Location><t:Organizer><t:Mailbox><t:Name>Budi</t:Name><t:EmailAddress>budi@x.com</t:EmailAddress></t:Mailbox></t:Organizer><t:UID>uid-1</t:UID><t:MyResponseType>NoResponseReceived</t:MyResponseType></t:MeetingRequest></m:Items>"#;
        let root = crate::ews::parse_tree(xml);
        let items = root.find("Items").unwrap_or(&root);
        let n = items.children.first().unwrap();
        let info = meeting_of(n, "A1").unwrap();
        assert_eq!(info.blob_id, "ews-meeting:A1");
        assert_eq!((info.title.as_str(), info.location.as_str(), info.method.as_str()), ("Rapat Q1", "Ruang 2", "request"));
        assert_eq!(info.duration, "PT1H30M");
        assert_eq!(info.organizer, "Budi <budi@x.com>");
        assert_eq!(info.my_status, None);
        let plain = crate::ews::parse_tree(r#"<t:Message xmlns:t="t"><t:ItemClass>IPM.Note</t:ItemClass></t:Message>"#);
        assert!(meeting_of(plain.children.first().unwrap_or(&plain), "B").is_none());
    }
}
