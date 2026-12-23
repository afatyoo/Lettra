//! Undangan rapat dari email: baca isi .ics, terapkan jawaban pada salinan di kalender, dan susun balasan untuk penyelenggara.
//! Isi .ics datang dari luar, jadi dibersihkan dulu sebelum disimpan atau dikirim lagi.
use super::*;
use crate::tasks::When;

const NOT_LISTED: &str = "Anda tidak tercantum sebagai peserta.";
const CANCELLED: &str = "Acara ini sudah dibatalkan";
const STALE: &str = "Undangan ini sudah diganti dengan yang lebih baru";

type Moment = (When, Option<Tz>);

pub struct Invite {
    /// Satu acara tanpa METHOD, siap disimpan di kalender.
    pub text: String,
    /// Huruf kecil; kosong bila tidak ditulis.
    pub method: String,
    pub event: Event,
    /// Undangan hanya untuk satu kejadian dari seri.
    part: Option<Moment>,
}

fn same_moment(a: &Moment, b: &Moment) -> bool {
    if a.0.timed && b.0.timed { local_to_utc(a.1, a.0.at) == local_to_utc(b.1, b.0.at) } else { a.0.at.date() == b.0.at.date() }
}

fn is_event(c: &Comp) -> bool {
    c.name() == "VEVENT"
}

fn number(c: &Comp) -> u64 {
    c.shown("SEQUENCE").parse().unwrap_or(0)
}

fn cancelled(c: &Comp) -> bool {
    c.shown("STATUS").eq_ignore_ascii_case("CANCELLED")
}

/// Bagian setelah nama properti, mulai dari `;` atau `:`.
fn tail(l: &Line) -> &str {
    l.text.find([':', ';']).map_or("", |i| &l.text[i..])
}

fn address(l: &Line) -> String {
    split_prop(&l.text).map(|p| mail_of(p.value)).unwrap_or_default()
}

/// Alamat pengguna yang tercantum sebagai peserta. Alamat utama didahulukan.
fn listed<'a>(c: &Comp, mine: &'a [String]) -> Option<&'a String> {
    mine.iter().find(|m| c.props("ATTENDEE").any(|l| address(l) == **m))
}

/// Tulis jawaban pada baris peserta itu. `false`: tidak ada yang berubah.
fn set_status(c: &mut Comp, me: &str, status: &str) -> bool {
    let status = status.to_ascii_uppercase();
    let mut changed = false;
    let mut found = false;
    for n in &mut c.items {
        let Node::Prop(l) = n else { continue };
        if l.name() != "ATTENDEE" || address(l) != me {
            continue;
        }
        found = true;
        if split_prop(&l.text).is_some_and(|p| p.param("PARTSTAT").is_some_and(|v| v.eq_ignore_ascii_case(&status))) {
            continue;
        }
        let rest = strip_param(&strip_param(tail(l), "PARTSTAT"), "RSVP");
        *l = Line::new(format!("ATTENDEE;PARTSTAT={status}{rest}"));
        changed = true;
    }
    if !found {
        let at = c.items.iter().rposition(|n| matches!(n, Node::Prop(l) if matches!(l.name().as_str(), "ATTENDEE" | "ORGANIZER"))).map_or(0, |i| i + 1);
        c.items.insert(at, Node::Prop(Line::new(format!("ATTENDEE;PARTSTAT={status}:mailto:{me}"))));
    }
    changed || !found
}

/// Buang karakter kendali dan baris dengan nama properti yang tidak sah, supaya tidak ada baris yang diselundupkan.
fn clean(text: &str) -> String {
    let plain: String = text.chars().filter(|c| matches!(c, '\n' | '\t') || !c.is_control()).collect();
    lines(&plain.replace('\n', "\r\n"))
        .into_iter()
        .filter(|l| l.text.find([':', ';']).is_some_and(|i| i > 0 && l.text[..i].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')))
        .map(|l| Line::new(l.text).raw)
        .collect()
}

impl Invite {
    /// Acara pertama di berkas. None bila tidak bisa dibaca.
    pub fn read(text: &str, machine: Option<Tz>) -> Option<Invite> {
        let text = clean(text.trim_start_matches('\u{feff}'));
        let whole = tree(&text)?;
        let mut method = whole.shown("METHOD").to_lowercase();
        if whole.comps().find(|c| is_event(c))?.shown("UID").is_empty() {
            return None;
        }
        let (_, one) = split(&text, "-").ok()?.into_iter().next()?;
        let mut root = tree(&one)?;
        if root.comps().filter(|c| is_event(c)).all(cancelled) {
            method = "cancel".into();
        }
        for c in events_mut(&mut root) {
            // Pengingat milik pengirim tidak ikut dipasang di komputer pengguna.
            c.items.retain(|n| matches!(n, Node::Prop(_)));
            if method == "cancel" {
                c.set("STATUS", Vec::new());
            }
            for n in &mut c.items {
                let Node::Prop(l) = n else { continue };
                if matches!(l.name().as_str(), "ORGANIZER" | "ATTENDEE") {
                    // Pengirim tidak boleh mematikan balasan dari server pengguna.
                    let rest = ["SCHEDULE-AGENT", "SCHEDULE-STATUS", "SCHEDULE-FORCE-SEND"].iter().fold(tail(l).to_string(), |t, p| strip_param(&t, p));
                    *l = Line::new(format!("{}{rest}", l.name()));
                }
            }
        }
        let text = root.text();
        let event = crate::ical::parse(&text, "x", "", "", machine).into_iter().next()?;
        let (_, zones) = blocks(&text);
        let r = Reader { zones: &zones, machine };
        let part = if root.comps().any(is_master) { None } else { Some(r.when(&root.comps().find_map(|c| c.prop("RECURRENCE-ID"))?.text)?) };
        Some(Invite { text, method, event, part })
    }

    /// Acara di cache ini yang dimaksud undangan? `series` = induk serinya bila ada.
    pub fn matches(&self, e: &Event, series: Option<&Event>) -> bool {
        match (&self.part, part_key(&e.id)) {
            (None, None) => true,
            (Some(want), Some(key)) => {
                let of = series.unwrap_or(e);
                parse_local(key).is_some_and(|at| same_moment(want, &(When { at, timed: !of.all_day }, tz_of(of.time_zone.as_deref()))))
            }
            _ => false,
        }
    }

    /// Jadwal di undangan sama dengan acara itu.
    pub fn same_time(&self, e: &Event) -> bool {
        let at = |e: &Event| Some((e.all_day, local_to_utc(tz_of(e.time_zone.as_deref()), parse_local(&e.start)?), parse_duration(&e.duration)?));
        at(&self.event) == at(e)
    }

    /// Undangan lama: di kalender sudah ada versi yang lebih baru dengan jadwal lain.
    pub fn check_stale(&self, e: &Event) -> Result<(), String> {
        if self.event.sequence < e.sequence && !self.same_time(e) { Err(STALE.into()) } else { Ok(()) }
    }

    /// Isi undangan dengan jawaban pengguna.
    pub fn answered(&self, mine: &[String], status: &str) -> Result<String, String> {
        let mut root = tree(&self.text).ok_or(UNREADABLE)?;
        let mut any = false;
        for c in events_mut(&mut root) {
            if let Some(me) = listed(c, mine) {
                set_status(c, me, status);
                any = true;
            }
        }
        if any { Ok(root.text()) } else { Err(NOT_LISTED.into()) }
    }

    /// Balasan iMIP (RFC 5546 3.2.3): hanya baris peserta milik pengguna yang disebut.
    pub fn reply(&self, mine: &[String], status: &str, now: DateTime<Utc>) -> Result<String, String> {
        const KEEP: [&str; 8] = ["UID", "SEQUENCE", "RECURRENCE-ID", "DTSTART", "DTEND", "DURATION", "ORGANIZER", "SUMMARY"];
        let mut root = tree(&self.text).ok_or(UNREADABLE)?;
        root.items.retain(|n| !matches!(n, Node::Comp(c) if is_event(c) && listed(c, mine).is_none()));
        if !root.comps().any(is_event) {
            return Err(NOT_LISTED.into());
        }
        root.set("PRODID", vec!["PRODID:-//Lettra//Calendar//EN".into()]);
        root.set("VERSION", vec!["VERSION:2.0".into()]);
        root.set("METHOD", vec!["METHOD:REPLY".into()]);
        for c in events_mut(&mut root) {
            let Some(me) = listed(c, mine) else { continue };
            c.items.retain(|n| matches!(n, Node::Prop(l) if KEEP.contains(&l.name().as_str())));
            c.set("DTSTAMP", vec![format!("DTSTAMP:{}", ics_stamp(now))]);
            set_status(c, me, status);
        }
        Ok(root.text())
    }
}

/// Isi undangan yang sudah dijawab, untuk disimpan lagi sebagai lampiran di cache.
pub fn as_request(text: &str) -> Option<String> {
    let mut root = tree(text)?;
    root.set("METHOD", vec!["METHOD:REQUEST".into()]);
    Some(root.text())
}

/// Terapkan jawaban pada berkas acara dari server. Isi undangan yang lebih baru menggantikan isi lama;
/// undangan yang lebih lama tidak pernah menimpa.
pub fn answer(text: &str, invite: &Invite, mine: &[String], status: &str, machine: Option<Tz>, now: DateTime<Utc>) -> Result<String, String> {
    let mut root = tree(text).ok_or(UNREADABLE)?;
    let ((_, zones), (_, own_zones)) = (blocks(text), blocks(&invite.text));
    let (r, own) = (Reader { zones: &zones, machine }, Reader { zones: &own_zones, machine });
    let moment = |c: &Comp, name: &str, r: &Reader| c.prop(name).and_then(|l| r.when(&l.text));
    let (mut touched, mut written) = (false, false);
    let mut defined = Vec::new();
    for n in tree(&invite.text).ok_or(UNREADABLE)?.items {
        let Node::Comp(mut new) = n else { continue };
        if !is_event(&new) {
            defined.push(new);
            continue;
        }
        let part = moment(&new, "RECURRENCE-ID", &own);
        let found = root.comps().filter(|c| is_event(c)).position(|c| match &part {
            None => is_master(c),
            Some(p) => moment(c, "RECURRENCE-ID", &r).is_some_and(|m| same_moment(&m, p)),
        });
        if let Some(series) = root.comps().find(|c| is_master(c)) {
            let dropped = found.is_none() && part.is_some_and(|p| {
                series.props("EXDATE").filter_map(|l| split_prop(&l.text).map(|v| (&l.text[..l.text.len() - v.value.len()], v.value))).any(|(head, list)| {
                    list.split(',').filter_map(|v| r.when(&format!("{head}{v}"))).any(|m| same_moment(&m, &p))
                })
            });
            if dropped || cancelled(series) && number(series) >= number(&new) {
                return Err(CANCELLED.into());
            }
            if found.is_none() && number(series) > number(&new) {
                return Err(STALE.into());
            }
        }
        let current = found.and_then(|i| events_mut(&mut root).nth(i));
        let me = listed(&new, mine).or_else(|| current.as_ref().and_then(|c| listed(c, mine))).ok_or(NOT_LISTED)?;
        match current {
            Some(c) if number(&new) > number(c) => {
                set_status(&mut new, me, status);
                // Pengingat yang dipasang pengguna tetap ada.
                new.items.extend(std::mem::take(&mut c.items).into_iter().filter(|n| matches!(n, Node::Comp(_))));
                let (whole, latest) = (is_master(&new), number(&new));
                *c = new;
                if whole {
                    // Perubahan satu kejadian dari jadwal lama sudah tidak berlaku.
                    root.items.retain(|n| !matches!(n, Node::Comp(c) if is_event(c) && !is_master(c) && number(c) < latest));
                }
                (touched, written) = (true, true);
            }
            Some(c) => {
                if cancelled(c) {
                    return Err(CANCELLED.into());
                }
                let starts = |c: &Comp, r: &Reader| moment(c, "DTSTART", r).map(|(w, z)| (w.timed, local_to_utc(z, w.at), length_of(c, r)));
                if number(&new) < number(c) && starts(&new, &own) != starts(c, &r) {
                    return Err(STALE.into());
                }
                if set_status(c, me, status) {
                    c.set("LAST-MODIFIED", vec![format!("LAST-MODIFIED:{}", ics_stamp(now))]);
                    touched = true;
                }
            }
            None => {
                set_status(&mut new, me, status);
                root.items.push(Node::Comp(new));
                (touched, written) = (true, true);
            }
        }
    }
    if !touched {
        return Ok(text.to_string());
    }
    if written {
        for z in defined {
            if !root.comps().any(|c| c.name() == "VTIMEZONE" && c.shown("TZID") == z.shown("TZID")) {
                let at = root.items.iter().position(|n| matches!(n, Node::Comp(_))).unwrap_or(root.items.len());
                root.items.insert(at, Node::Comp(z));
            }
        }
    }
    Ok(root.text())
}

#[cfg(test)]
#[path = "ical_reply_tests.rs"]
mod tests;
