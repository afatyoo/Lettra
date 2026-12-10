//! Kontak dan kalender akun Exchange lewat EWS (Tahap D).
//! Kalender dibaca dengan CalendarView (pengulangan sudah dipecah per kejadian oleh server),
//! jendela 90 hari ke belakang sampai 365 hari ke depan.
use crate::calendar::{Alert, Calendar, Event, EventInput, Participant};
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

pub fn contact_of(n: &Node, book: &str) -> Option<Contact> {
    let id = n.child("ItemId")?.attr("Id")?.to_string();
    let entries = |field: &str| -> Vec<(String, String)> {
        n.child(field).map(|c| c.all("Entry").map(|e| (e.attr("Key").unwrap_or_default().to_string(), e.text.trim().to_string())).filter(|(_, v)| !v.is_empty()).collect()).unwrap_or_default()
    };
    let mut emails: Vec<(String, String)> = entries("EmailAddresses");
    emails.sort();
    let emails: Vec<Labeled> = emails.into_iter().map(|(_, v)| Labeled { value: v.trim_start_matches("SMTP:").trim_start_matches("smtp:").to_string(), label: None }).collect();
    // Anggota grup Exchange berupa alamat email, jadi uid kontak dibuat dari email pertamanya.
    let uid = emails.first().map(|e| member_uid(&e.value)).unwrap_or_else(|| id.clone());
    let phones = entries("PhoneNumbers").into_iter().map(|(k, v)| Labeled { value: v, label: phone_label(&k) }).collect();
    let mut name = n.text_of("DisplayName");
    if name.is_empty() {
        name = n.text_of("FileAs");
    }
    Some(Contact { id, uid, name, emails, phones, organization: n.text_of("CompanyName"), address_book_id: book.to_string(), kind: "individual".into(), members: Vec::new() })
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
    Some(Contact { id: id.clone(), uid: id, name: n.text_of("DisplayName"), emails: Vec::new(), phones: Vec::new(), organization: String::new(), address_book_id: book.to_string(), kind: "group".into(), members })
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
    let mut x = format!("<t:Contact><t:FileAs>{name}</t:FileAs><t:DisplayName>{name}</t:DisplayName>");
    if !input.organization.trim().is_empty() {
        x.push_str(&format!("<t:CompanyName>{}</t:CompanyName>", esc(input.organization.trim())));
    }
    let emails: Vec<&Labeled> = input.emails.iter().filter(|e| !e.value.trim().is_empty()).take(3).collect();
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
        }
    }
    if !phones.is_empty() {
        x.push_str(&format!("<t:PhoneNumbers>{phones}</t:PhoneNumbers>"));
    }
    x.push_str("</t:Contact>");
    x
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

pub fn event_of(n: &Node, calendar: &str) -> Option<Event> {
    let id = n.child("ItemId")?.attr("Id")?.to_string();
    let start = to_local(&n.text_of("Start"))?;
    let end = to_local(&n.text_of("End")).unwrap_or(start + Duration::hours(1));
    let all_day = n.text_of("IsAllDayEvent") == "true";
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
        time_zone: None,
        duration: duration_text((end - start).num_minutes(), all_day),
        all_day,
        organizer_email: organizer,
        participants,
        alerts,
        ..Default::default()
    })
}

async fn events(ews: &Ews) -> Result<(String, Vec<Event>), Error> {
    let r = ews.tree(r#"<m:GetFolder><m:FolderShape><t:BaseShape>IdOnly</t:BaseShape></m:FolderShape><m:FolderIds><t:DistinguishedFolderId Id="calendar"/></m:FolderIds></m:GetFolder>"#).await?;
    let cal = r.find("FolderId").and_then(|f| f.attr("Id")).unwrap_or("calendar").to_string();
    let now = Utc::now();
    let fmt = |t: chrono::DateTime<Utc>| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let body = format!(
        r#"<m:FindItem Traversal="Shallow"><m:ItemShape><t:BaseShape>IdOnly</t:BaseShape><t:AdditionalProperties><t:FieldURI FieldURI="item:Subject"/><t:FieldURI FieldURI="calendar:Start"/><t:FieldURI FieldURI="calendar:End"/><t:FieldURI FieldURI="calendar:IsAllDayEvent"/><t:FieldURI FieldURI="calendar:Location"/><t:FieldURI FieldURI="calendar:Organizer"/><t:FieldURI FieldURI="calendar:UID"/><t:FieldURI FieldURI="item:ReminderIsSet"/><t:FieldURI FieldURI="item:ReminderMinutesBeforeStart"/></t:AdditionalProperties></m:ItemShape><m:CalendarView MaxEntriesReturned="2000" StartDate="{}" EndDate="{}"/><m:ParentFolderIds><t:FolderId Id="{}"/></m:ParentFolderIds></m:FindItem>"#,
        fmt(now - Duration::days(PAST_DAYS)),
        fmt(now + Duration::days(FUTURE_DAYS)),
        esc(&cal)
    );
    let root = ews.tree(&body).await?;
    let mut nodes = Vec::new();
    root.find_all("CalendarItem", &mut nodes);
    Ok((cal.clone(), nodes.iter().filter_map(|n| event_of(n, &cal)).collect()))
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
    if let Ok((cal, list)) = events(ews).await {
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

fn times(input: &EventInput) -> Result<(NaiveDateTime, String, String), Error> {
    let start = crate::recurrence::parse_local(&input.start).ok_or_else(|| Error::Rejected("Waktu mulai tidak valid".into()))?;
    let length = crate::recurrence::parse_duration(&input.duration).ok_or_else(|| Error::Rejected("Durasi tidak valid".into()))?;
    let zone = input.time_zone.as_deref();
    let fmt = |t: chrono::DateTime<Utc>| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    Ok((start, fmt(utc_of(start, zone)), fmt(utc_of(start + length, zone))))
}

/// Isi `CalendarItem` baru, urutan elemen mengikuti skema EWS.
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
    x.push_str("</t:CalendarItem>");
    Ok(x)
}

fn set_field(uri: &str, inner: &str) -> String {
    format!(r#"<t:SetItemField><t:FieldURI FieldURI="{uri}"/><t:CalendarItem>{inner}</t:CalendarItem></t:SetItemField>"#)
}

fn has_attendees(input: &EventInput) -> bool {
    input.attendees.iter().any(|a| !a.trim().is_empty())
}

async fn save_event(ews: &Ews, input: &EventInput) -> Result<(), Error> {
    let invites = if has_attendees(input) { "SendToAllAndSaveCopy" } else { "SendToNone" };
    match input.id.as_deref().filter(|i| !i.is_empty() && !i.starts_with("local-")) {
        None => {
            let body = format!(
                r#"<m:CreateItem SendMeetingInvitations="{invites}"><m:SavedItemFolderId><t:DistinguishedFolderId Id="calendar"/></m:SavedItemFolderId><m:Items>{}</m:Items></m:CreateItem>"#,
                event_xml(input)?
            );
            ews.tree(&body).await.map(|_| ())
        }
        Some(id) => {
            let (_, s, e) = times(input)?;
            let mut u = set_field("item:Subject", &format!("<t:Subject>{}</t:Subject>", esc(input.title.trim())));
            u.push_str(&set_field("item:Body", &format!(r#"<t:Body BodyType="Text">{}</t:Body>"#, esc(input.description.trim()))));
            u.push_str(&set_field("calendar:Start", &format!("<t:Start>{s}</t:Start>")));
            u.push_str(&set_field("calendar:End", &format!("<t:End>{e}</t:End>")));
            u.push_str(&set_field("calendar:IsAllDayEvent", &format!("<t:IsAllDayEvent>{}</t:IsAllDayEvent>", input.all_day)));
            u.push_str(&set_field("calendar:Location", &format!("<t:Location>{}</t:Location>", esc(input.location.trim()))));
            let changed = if has_attendees(input) { "SendToChangedAndSaveCopy" } else { "SendToNone" };
            let body = format!(
                r#"<m:UpdateItem ConflictResolution="AlwaysOverwrite" SendMeetingInvitationsOrCancellations="{changed}"><m:ItemChanges><t:ItemChange><t:ItemId Id="{}"/><t:Updates>{u}</t:Updates></t:ItemChange></m:ItemChanges></m:UpdateItem>"#,
                esc(id)
            );
            ews.tree(&body).await.map(|_| ())
        }
    }
}

/// Hapus ke Deleted Items (bisa dipulihkan dari Outlook/webmail).
async fn delete(ews: &Ews, id: &str, calendar: bool) -> Result<(), Error> {
    let extra = if calendar { r#" SendMeetingCancellations="SendToNone""# } else { "" };
    let body = format!(r#"<m:DeleteItem DeleteType="MoveToDeletedItems"{extra}><m:ItemIds><t:ItemId Id="{}"/></m:ItemIds></m:DeleteItem>"#, esc(id));
    match ews.tree(&body).await {
        Ok(_) => Ok(()),
        Err(Error::Rejected(m)) if m.contains("ErrorItemNotFound") || m.to_ascii_lowercase().contains("not found") => Ok(()),
        Err(e) => Err(e),
    }
}

async fn save_contact(ews: &Ews, input: &ContactInput) -> Result<(), Error> {
    let item = if input.kind == "group" { group_xml(input) } else { contact_xml(input) };
    let body = format!(r#"<m:CreateItem><m:SavedItemFolderId><t:DistinguishedFolderId Id="contacts"/></m:SavedItemFolderId><m:Items>{item}</m:Items></m:CreateItem>"#);
    ews.tree(&body).await?;
    // Ubah = buat yang baru dulu, baru hapus yang lama (tidak ada data hilang bila gagal di tengah).
    if let Some(old) = input.id.as_deref().filter(|i| !i.is_empty() && !i.starts_with("local-")) {
        delete(ews, old, false).await?;
    }
    Ok(())
}

/// Jalankan satu aksi kontak/acara dari antrean.
pub async fn execute(ews: &Ews, op: &crate::store::Op) -> Result<(), Error> {
    let id = op.payload["id"].as_str().unwrap_or_default();
    match op.kind.as_str() {
        "contact_save" => {
            let input: ContactInput = serde_json::from_value(op.payload.clone()).map_err(|e| Error::Rejected(e.to_string()))?;
            save_contact(ews, &input).await
        }
        "contact_delete" => delete(ews, id, false).await,
        "event_save" => {
            let input: EventInput = serde_json::from_value(op.payload.clone()).map_err(|e| Error::Rejected(e.to_string()))?;
            save_event(ews, &input).await
        }
        "event_delete" => delete(ews, id, true).await,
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

pub fn vacation_of(root: &Node) -> crate::vacation::Vacation {
    let state = root.find("OofState").map(|n| n.text.trim().to_string()).unwrap_or_default();
    let scheduled = state == "Scheduled";
    let dur = root.find("Duration");
    let at = |name: &str| dur.and_then(|d| d.child(name)).map(|n| n.text.trim().to_string()).filter(|s| !s.is_empty());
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
    ews.tree(&vacation_xml(email, v)).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ews::parse_tree;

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
    fn acara_dibaca_dan_ditulis() {
        let xml = r#"<R><t:CalendarItem xmlns:t="t"><t:ItemId Id="E1"/><t:Subject>Rapat</t:Subject><t:Start>2026-12-10T02:00:00Z</t:Start><t:End>2026-12-10T03:30:00Z</t:End><t:IsAllDayEvent>false</t:IsAllDayEvent><t:ReminderIsSet>true</t:ReminderIsSet><t:ReminderMinutesBeforeStart>10</t:ReminderMinutesBeforeStart></t:CalendarItem></R>"#;
        let e = event_of(parse_tree(xml).find("CalendarItem").unwrap(), "K").unwrap();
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
