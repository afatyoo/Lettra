# Changelog

Full notes and installers for each version are on the [releases page](https://github.com/afatyoo/Lettra/releases).

## Unreleased (0.1.0-beta.14)

### New

* Linux: `.deb`, `.rpm` and `.AppImage` packages, with tray icon, notifications, `mailto:` links and passwords in GNOME Keyring or KWallet.
* Email encryption and signatures with OpenPGP and S/MIME on every account type: create an OpenPGP key or import your own keys and certificates, back them up in Settings, encrypt or sign while writing, and see who signed an email while reading.
* Snooze an email until a chosen time, schedule an email to send later, and save reply templates per account.
* Command palette (Cmd+Shift+P, or Ctrl+Shift+P on Windows and Linux), also while the cursor is inside an email.
* Combined inbox for all accounts, and a summary of today's mail, events and tasks.
* Undo send, rules, block sender, read receipts, quota and automatic replies on more account types.
* Search on IMAP and Exchange servers for mail that is not on this computer yet.
* Answer meeting invitations from the email on IMAP accounts.
* Change or delete a single occurrence of a repeating event on IMAP accounts.
* Rename and recolour labels. Each email being written keeps its own draft.
* Archiving, deleting, moving or snoozing the open email opens the next one. The display options menu can switch this back to the list.
* Archive, delete, read and snooze buttons on a row when you point at it.

### Changed

* Archiving or deleting a conversation row moves every email of that conversation in the folder, not only the newest one.
* Emptying a folder and deleting from Trash ask for confirmation.
* The buttons above the reading pane can be undone, like the keyboard shortcuts.
* Esc closes the compose window and keeps the draft.

### Fixed

* Bcc recipients now receive the email when it is sent from an Exchange account.
* Sending no longer waits for a sync, and snoozed mail returns on time while Lettra is open.
* macOS asks for notification permission, and Settings shows when it is off.
* Blank rows in the mail list on macOS, and links that did not open in the built app.
* New mail no longer replaces the email you are reading when you return to the window. An email opens from a notification only when you click that notification, also for another account.
* Updated `serde_json` to 1.0.157, which closes three published security advisories.
* Signed emails without attachments no longer show the attachment icon on IMAP and POP3 accounts.
* The date and sender above an email stay on one line in a narrow reading pane.
* The account menu no longer runs past the sidebar, so unread counts and the active account are visible.
* Folders created by an Outlook import are named "Import" when Lettra is in English.
* The mail list says "1 message" instead of "1 messages".
* No more white flash when an email opens in dark mode.
* Shortcut hints show Ctrl instead of ⌘ on Windows and Linux.
* Keyboard shortcuts keep working after ticking the box of an email.

### Security

* Files saved from an email are marked as downloaded, so macOS and Windows can check them before they open.
* Attachment names can no longer hide their real file type with text direction characters.
* Updated the libraries that clean email HTML and build outgoing mail.

## 0.1.0-beta.13 (22 December 2026)

* Contacts and an editable calendar for IMAP accounts, over CardDAV and CalDAV.
* New look and motion on every screen.
* Fixed: a connection cut in the middle of an IMAP sync could empty the mail list on this computer until the next full sync.

## 0.1.0-beta.12 (22 December 2026)

* Attendees of meetings created on a JMAP account now receive invitations, updates and cancellations.
* Choose whether to tell attendees when you delete a meeting.

## 0.1.0-beta.11 (22 December 2026)

* Tasks and notes, synced through the mail server.
* PST import reads tasks, notes, recurring events and Outlook 97 to 2002 files.
* Fixed: IMAP sync could stop until Lettra was restarted.

Older versions are described on the releases page.
