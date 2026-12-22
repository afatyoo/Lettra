# Contacts and calendar for IMAP accounts (CardDAV and CalDAV): design

Date: 22 Dec 2026. Status: steps 1 (read only), 2 (contacts) and 3 (calendar) built.

## Goal

IMAP accounts get the same Contacts and Calendar screens that JMAP and Exchange accounts have, using CardDAV and CalDAV. The screens, local store and offline queue already exist; this adds a third way to fill them.

Out of scope: POP3 accounts, accounts without a mail server, sign-in with OAuth (Google, Microsoft), shared calendars of other people, VTODO sync (tasks stay in the mail folder), free/busy lookup.

## What was measured

Against an empty Stalwart 1.3.2:

| Question | Result |
|---|---|
| Discovery | `/.well-known/caldav` and `/.well-known/carddav` redirect; principal gives both home sets |
| Changes since last sync | `sync-collection` with a token returns changed and deleted items (deleted ones as 404) |
| Edit conflicts | `PUT` with an old `If-Match` is refused with 412 |
| Unknown calendar properties | An `X-` property survives a round trip |
| New event with attendees | The server sends the invitation |
| Time change | The server sends an update |
| **Title change** | **The server also sends an update**, unlike JMAP and Exchange in Lettra |
| Delete | The server sends a cancellation |
| `SCHEDULE-AGENT=NONE` on the attendee | Nothing is sent, neither for the edit nor for a delete after it |
| vCard | Written as 3.0, returned as 4.0; unknown fields kept |

Step 1 and 2 also pass on Nextcloud 35 and Radicale. Nextcloud lists read only collections first (birthdays, system address book), so Lettra reads `current-user-privilege-set` and picks the first writable one.

Not measured: Zimbra, Carbonio, iCloud, Fastmail.

## Setup and discovery

Runs after an IMAP account signs in, and once for existing IMAP accounts after the update. No new questions unless it fails.

1. SRV `_caldavs._tcp` and `_carddavs._tcp` for the mail domain, plus the TXT `path`.
2. `https://<IMAP host>/.well-known/caldav` and `carddav`, then the same on the mail domain.
3. `PROPFIND` for `current-user-principal`, then `calendar-home-set` and `addressbook-home-set`, then the collections.

Rules:
- The IMAP user name and password are used, over HTTPS only (plain HTTP only for loopback, as today).
- The password is sent only to the IMAP host, the mail domain, or a subdomain of the mail domain. If SRV or a redirect points anywhere else, Lettra asks first and shows the host name.
- Not found or refused: the Calendar and Contacts entries stay hidden, mail is unaffected. Settings > Accounts gets a "Calendar and contacts" row with a manual address and optional separate user name and password (needed for app passwords).
- One of the two may be missing. Each is switched on by itself.

The two home URLs, the optional user name and the approved hosts are kept in the account's local database (`dav.rs`, `DavState`). A separate password goes to the keychain, like the mail password.

## Modules

| File | Job |
|---|---|
| `dav.rs` | HTTP, host rule, discovery, sync and sending contact changes |
| `ical.rs` | VEVENT to `Event`, on the line parser in `tasks.rs` |
| `ical_edit.rs` | New events, and edits that leave unknown lines alone |
| `dav_events.rs` | Sending event changes: create, edit, move, delete, .ics import |
| `vcard.rs` | vCard 3.0 and 4.0 to `Contact`, and edits that leave unknown lines alone |

`refresh_mail` calls `dav::refresh` after mail, every 5 rounds or right after a local change, the same rhythm as Exchange. A DAV failure is reported but never stops mail sync.

## Sync

- Each collection stores its `getctag` and `sync-token`. When neither changed, nothing is fetched.
- Otherwise all ETags are listed and compared, and changed items come from `calendar-multiget` or `addressbook-multiget` in batches of 50. This works on every server, so `sync-collection` is not used.
- A cut off answer is an error, never a shorter list: items missing from a list are deleted locally.
- `Event.id` and `Contact.id` are the href. The ETag goes into `change_key`.
- A moved occurrence is its own event, with id `href#original-time`, and the series skips that time.
- From step 3: fetch the raw text before an edit. The edit changes only the lines Lettra understands and writes the rest back untouched, so nothing made by another app is lost.
- Items waiting in the queue are not overwritten by the sync.

## Writing

- New: `PUT` with `If-None-Match: *`, name `<uid>.ics` or `.vcf`.
- Edit and delete: `If-Match` with the stored ETag.
- 412: fetch the server version, apply only the fields the user changed, try once more. If the same field changed on both sides, keep the server version and report the item in the status bar, as the offline queue does today.
- Times are written with `TZID` and a `VTIMEZONE` built from `chrono-tz`, because not every server accepts zone names alone.
- A repeating event is one resource: master plus `RECURRENCE-ID` parts. Editing applies to the whole series, as on JMAP. Moved and removed occurrences are shown and kept.

## Invitations

| Action | Sent to attendees |
|---|---|
| New meeting, time, place or attendee change, delete | Yes, by the server |
| Title or description change | Yes, by the server. The form says so for these accounts. |
| Reminder change | Not expected, reminders are private. To be measured. |
| "Delete without notifying" | No: write `SCHEDULE-AGENT=NONE` first, then delete |

Title changes could be silenced with `SCHEDULE-AGENT=NONE` as well, but that value stays on the event and the server would stop handling replies from attendees. So we let the server send.

Servers without `calendar-auto-schedule` in the `DAV` header send nothing. For those the attendee field is disabled with an explanation. Sending invitations by email ourselves can come later.

Replying to an invitation in an email: find the event by UID in the calendar, set our `PARTSTAT`, `PUT`; the server informs the organiser. If the event is not there yet, add it from the email first.

## Order of work

Each step is its own PR and useful by itself.

1. **Read only**: `dav.rs`, discovery, calendar and contacts sync, manual settings. Edit buttons hidden.
2. **Contacts**: create, edit, delete, groups, .vcf and PST import.
3. **Calendar**: create, edit, delete, repeat rules, reminders, attendees, .ics and PST import.
4. **Invitations**: reply from an email.

## Tests

- Unit: parser round trips, malformed input, host rule, 412 merge, daylight saving in `VTIMEZONE`.
- Live, in `dev/live-tests.sh` and CI: two devices, conflict, delete, invitations received by the guest account.
- Second server in CI: Radicale, small and strict, without scheduling. It covers the fallback paths.
- By hand before release: Nextcloud and Zimbra or Carbonio.

## Risks

- **Lost data in other apps' events.** Biggest risk. Handled by editing the raw text and by step 1 being read only.
- **Password sent to the wrong host.** Handled by the host rule.
- **Servers differ.** Only Stalwart is known so far, hence Radicale in CI and the manual checks.

## Decisions for review

1. Title changes send an update on these accounts (recommended), or stay silent at the cost of attendee replies.
2. Start with read only (recommended), or wait until editing works too.
