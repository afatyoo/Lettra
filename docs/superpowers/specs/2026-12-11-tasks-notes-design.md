# Tasks, Notes and PST import completion: design

Date: 11 Dec 2026. Status: draft for review.

## Goal

Add two new sections to Lettra, Tasks and Notes, stored on the user's own mail server in standard formats. Then finish PST import: recurring events, tasks, notes, and old ANSI PST files.

## Scope and order

The work ships as four parts, each with its own PR. Every part works without the ones after it.

1. Recurring events from PST, and ANSI PST files.
2. Tasks.
3. Notes.
4. PST import of tasks and notes.

Out of scope: native sync with Exchange's Tasks and Notes folders, JMAP Tasks, CalDAV VTODO. The storage format below keeps those possible later.

## Storage (all parts)

Tasks and notes are messages in two folders on the mail server. Lettra creates the folders the first time they are needed.

| Account | Where |
|---|---|
| JMAP | Mailboxes "Tasks" and "Notes" (created with Mailbox/set, top level) |
| IMAP | Folders "Tasks" and "Notes" |
| Exchange (EWS) | Mail folders "Lettra Tasks" and "Lettra Notes" under the mailbox root. Not the Outlook Tasks and Notes folders, whose item types are not mail. |
| POP3 | Local only, in the SQLite store. The UI shows "Stored on this computer only". |

If a "Tasks" or "Notes" folder already exists, Lettra uses it; messages in it that are not Lettra or Apple Notes items are shown read-only as plain notes (Notes) or ignored (Tasks).

These folders are hidden from the mail folder list and from mail search, unread counts and new-mail notifications.

### Edit model

A message cannot be changed in place. Saving a task or note uploads a new message and deletes the old one (expunge, not move to Trash). The item keeps a stable identity across saves:

- Tasks: the VTODO `UID`.
- Notes: the header `X-Universally-Unique-Identifier` (the Apple Notes header).

If two copies with the same identity are found after a sync (edited on two devices offline), the one with the newer `LAST-MODIFIED` (tasks) or `Date` (notes) wins and the other is deleted. No merge.

Saves go through the existing offline queue (`ops`), so they work offline and are sent on the next connection.

### Note message format

Compatible with Apple Notes on IMAP accounts.

```
Subject: <note title>
Date: <last modified>
X-Uniform-Type-Identifier: com.apple.mail-note
X-Universally-Unique-Identifier: <uuid>
X-Mail-Created-Date: <created>
X-Lettra-Pinned: yes            (only when pinned)
X-Lettra-Labels: Kerja, Ide      (only when labelled)
Content-Type: multipart/related  (text/html body plus inline images)
             or multipart/mixed  (when it also has attachments)
```

The title is the first line of the note, as Apple Notes does. Unknown headers are kept when Lettra rewrites a note.

### Task message format

```
Subject: <task title>
X-Lettra-Type: task
Content-Type: multipart/mixed
  text/plain          readable summary: title, due date, status, notes
  text/calendar       method none, one VCALENDAR with one VTODO
```

VTODO fields used:

| Field | Meaning |
|---|---|
| UID | identity |
| SUMMARY, DESCRIPTION | title, notes (plain text) |
| DUE (date or date-time), DTSTART | due date, optional start |
| PRIORITY | 1 high, 5 normal, 9 low (0 or absent = normal) |
| STATUS, COMPLETED, PERCENT-COMPLETE | NEEDS-ACTION, IN-PROCESS, COMPLETED |
| RRULE | repeat; when a repeating task is completed, Lettra completes this one and creates the next with a new UID and the next due date |
| VALARM (TRIGGER) | reminder |
| RELATED-TO;RELTYPE=PARENT | subtask of another task UID (one level only) |
| CATEGORIES | list name (Kerja, Pribadi) |
| X-LETTRA-EMAIL | Message-ID of the email the task was made from |
| CREATED, LAST-MODIFIED | timestamps |

## Part 1: recurring events and ANSI PST

### Recurring events

Read `PidLidAppointmentRecur` (PSETID_Appointment, LID 0x8216), the binary recurrence blob documented in [MS-OXOCAL] 2.2.1.44. Convert it into Lettra's existing `Rule` (JMAP recurrenceRules) plus `excluded` dates:

- Daily, weekly (with days), monthly by date, monthly by nth weekday, yearly by date and nth weekday.
- End: after N, by date, or never.
- Deleted instances become excluded dates. Modified instances (changed time or title) are imported as overrides when the exception data is readable, otherwise as excluded dates with the event title noted in the import result.

A blob Lettra cannot parse imports the event as a single occurrence, as today, and counts it under "partly imported".

### ANSI PST

`outlook-pst` already has `AnsiPstFile` and `AnsiStore`. Make the PST reader generic over the store type, or open by detecting the version byte and dispatching to two copies of the same functions through a small trait. ANSI string properties (String8) are decoded with the message code page (0x3FFD), falling back to the store code page, then Windows-1252.

Testing needs a sample ANSI file, created by the user in classic Outlook for Windows ("Outlook 97-2002 Data File").

## Part 2: Tasks

### Screens

A new rail icon "Tasks" after Contacts.

- Left: smart lists Today, Upcoming, All, Completed; below them the user's lists (CATEGORIES), with add, rename, delete.
- Middle: task rows with a checkbox, title, due date (red when overdue), priority mark, repeat icon, subtask count, and an email icon when made from an email. Quick add field at the top ("Add a task", Enter saves to the current list; typing "tomorrow" or a date is not parsed in this version).
- Right: detail pane with title, notes, due date and time, priority, list, repeat (same picker as events), reminder, subtasks (add, tick, reorder by drag), and "Open email" when linked.

### Tasks from email

- Reader toolbar and context menu: "Make a task". It opens the detail pane prefilled with the email subject as title, the sender and a link back, due empty.
- "Open email" finds the message by Message-ID in the local cache, then on the server; if not found it says so.

### Tasks in the calendar

Tasks with a due date appear in the calendar's month and week views as a compact row with a checkbox at the top of the day (not as timed blocks). A calendar filter toggles them. Ticking them there completes the task.

### Reminders

Reuse `reminders.rs`: due tasks with a VALARM produce the same system notification as events, with "Mark done" and "Snooze 10 minutes" actions where the OS supports them.

### Backend

- `tasks.rs`: VTODO parse and build (pure, unit-tested), Task and TaskInput types, validation, next-occurrence for repeating tasks.
- `pim_folder.rs`, shared by Tasks and Notes: find or create the folder per account type, list messages in it, upload a message, delete by id.
- Store: tables `tasks(id, uid, data)` and `notes(id, uid, data)` in the account SQLite, filled during sync from the two folders. POP3 accounts keep their items only here.
- Ops kinds `task_save`, `task_delete`, `note_save`, `note_delete`.
- Commands: `tasks_list`, `task_save`, `task_delete`, `task_toggle`, `task_from_email`, plus the note equivalents.

## Part 3: Notes

### Screens

A new rail icon "Notes".

- Left: All notes, Pinned, then labels (X-Lettra-Labels), with add, rename, delete.
- Middle: list with title, first line of text, modified date, pin mark, attachment mark. Search field across title and text.
- Right: editor. Reuses the composer's contentEditable editor and toolbar, plus a checklist button (checkbox list items, stored as `<ul class="checklist"><li data-checked>`). Images by paste or drop are stored inline (cid); other files are attachments shown under the note. Saves automatically 1.5 s after the last change and on leaving the note.

### Notes from email

"Make a note" in the reader toolbar: a new note with the email subject as title, the email's text, and a line "From: sender, date".

### Limits

- A note's attachments and images together up to 25 MB, the usual mail size limit; larger files are refused with a message.
- Apple Notes items created on an iPhone are read and edited. Apple's own checklists use a different internal format on newer iOS versions; those notes display as Apple stored them in the IMAP copy.

## Part 4: PST tasks and notes

- `IPM.Task` items: subject, body, `PidLidTaskDueDate` (PSETID_Task 0x8105), `PidLidTaskStartDate` (0x8104), `PidLidTaskStatus` (0x8101), `PidLidPercentComplete` (0x8102), `PidLidTaskDateCompleted` (0x810F), importance (0x0017) to priority, reminder (`PidLidReminderSet`, `PidLidReminderSignalTime`), categories (`Keywords` named property) to lists. Task recurrence uses the same recurrence parser as Part 1; when unreadable, the task is imported without repeat.
- `IPM.StickyNote` items: body text becomes the note (title = first line), categories become labels, the Outlook note colour is dropped.
- The PST import folder list shows Tasks and Notes folders as importable when the account has Tasks and Notes (always, after Part 2 and 3). Duplicates are skipped by title plus due date (tasks) and title plus text (notes).

## Error handling

- Folder creation refused by the server: the section shows the server message and a Retry button; nothing is stored locally for server accounts, so no data diverges.
- An item that fails to parse (broken VTODO) is listed with its subject under "Could not read" in the list footer and left untouched on the server.
- Queue errors use the existing failed-ops banner.

## Testing

- Rust unit tests: VTODO round trip (every field above), note MIME round trip (inline image, attachment, unknown headers kept), recurrence blob decoding with samples from [MS-OXOCAL], conflict resolution by LAST-MODIFIED, next occurrence of repeating tasks, ANSI string decoding.
- Ignored real-file tests for PST tasks, notes and ANSI files, run with `LETTRA_PST`.
- Vitest: task list filtering (Today, Upcoming, overdue), quick add, subtasks, notes list search and pin, editor checklist, calendar task rows.
- Demo mode: sample tasks and notes so both sections can be checked in the browser and on the landing demo.
- Manual check on the user's Stalwart account (JMAP), an IMAP account, and Apple Notes on an iPhone for note compatibility.
