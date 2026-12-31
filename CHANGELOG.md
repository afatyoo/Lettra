# Changelog

Full notes and installers for each version are on the [releases page](https://github.com/afatyoo/Lettra/releases).

## Unreleased

### New

* Find recipients' OpenPGP keys: when you encrypt an email to someone whose key you do not have, Lettra can ask their email domain for it (Web Key Directory). You see the fingerprint first, and the key is only used after you save it. Off by default, in Settings > Encryption.

### Fixed

* "Sign every new email from this account" is now saved. Since 0.1.0 Lettra rejected the setting and showed an error, so new emails were not signed automatically.

## 0.1.3 (December 2026)

### New

* Get beta versions: a setting in Settings > About for people who want new features early. It is off by default, and everyone else only gets stable versions.

### Fixed

* Linux: update the D-Bus libraries (`zbus`, `zvariant`) to versions that fix three known vulnerabilities. A malformed message could cut Lettra off from D-Bus, use up its memory or cause a crash.

## 0.1.2 (December 2026)

### New

* Move the Settings window by its top, and drag any edge or corner to resize it. Lettra remembers the size and place. Double-click the top to put it back in the middle.

### Fixed

* The Settings menu scrolls when it does not fit, so About can always be reached, and the window is a little taller.

## 0.1.1 (December 2026)

### New

* Optional post-quantum protection when you create an OpenPGP key (ML-KEM-768 with X25519, RFC 9980). It applies when you and every recipient have such a key, and the compose window says so. Signatures still use Ed25519, and S/MIME is unchanged. Apps without support can still send to your key the usual way. Thunderbird cannot import the backup of such a key yet.
* Linux: a signed [package repository](https://packages.lettra.afatyo.web.id) for apt, dnf and zypper, so Lettra can be installed and updated like your other apps.
* The keyboard shortcut list now also shows new email, send and search.

### Changed

* The sign-in page no longer offers sample data.
* On Linux, a copy of Lettra installed from the package repository leaves updates to the system and says so in Settings > About. The `.AppImage` still updates itself.

## 0.1.0 (December 2026)

The first release without a beta label.

### New

* Linux: `.deb`, `.rpm` and `.AppImage` packages, with tray icon, notifications, `mailto:` links and passwords in GNOME Keyring or KWallet.
* Email encryption and signatures with OpenPGP and S/MIME on every account type: create an OpenPGP key or import your own keys and certificates, back them up in Settings, encrypt or sign while writing, and see who signed an email while reading.
* Snooze an email until a chosen time, schedule an email to send later, and save reply templates per account.
* Command palette (Cmd+Shift+P, or Ctrl+Shift+P on Windows and Linux), also while the cursor is inside an email.
* Combined inbox for all accounts, and a summary of today's mail, events and tasks.
* Undo send, rules, block sender, read receipts, quota and automatic replies on more account types.
* Search on IMAP and Exchange servers for mail that is not on this computer yet.
* Answer meeting invitations from the email on IMAP accounts.
* Change or delete a single occurrence of a repeating event, or the whole series, on JMAP, Exchange and IMAP accounts.
* Recipients are shown as separate addresses you can remove one by one. An address that is not valid is marked red and stops the email from being sent.
* Drop files on the compose window to attach them. Lettra asks before it sends an email without a subject.
* Encrypted emails are marked with a lock in the mail list.
* Rename and recolour labels. Each email being written keeps its own draft.
* Archiving, deleting, moving or snoozing the open email opens the next one. The display options menu can switch this back to the list.
* Archive, delete, read and snooze buttons on a row when you point at it.

### Changed

* Archiving or deleting a conversation row moves every email of that conversation in the folder, not only the newest one.
* Emptying a folder and deleting from Trash ask for confirmation.
* The buttons above the reading pane can be undone, like the keyboard shortcuts.
* Esc closes the compose window and keeps the draft.
* The signature and encryption details above an email take one line and open on click. A warning is always open.
* When a recipient has no key, one message says so, with buttons to open the Encryption settings or turn encryption off.
* The sidebar shrinks to icons in a narrow window, and the window has a smallest size.

### Fixed

* IMAP: the first email that arrives in an empty inbox now shows a notification and goes through your rules. Before, Lettra treated it as part of the first sync.
* Replies in English no longer warn about a missing attachment because of a word in the quoted email.
* Bcc recipients now receive the email when it is sent from an Exchange account.
* Sending no longer waits for a sync, and snoozed mail returns on time while Lettra is open.
* macOS asks for notification permission, and Settings shows when it is off.
* Blank rows in the mail list on macOS, and links that did not open in the built app.
* New mail no longer replaces the email you are reading when you return to the window. An email opens from a notification only when you click that notification, also for another account.
* Updated `serde_json` to 1.0.157, which closes three published security advisories.
* Signed emails without attachments no longer show the attachment icon, on every account type.
* Recipient names with punctuation, such as "Budi (IT) @ Office", no longer stop an email from being sent on IMAP and POP3 accounts.
* A file dropped outside the compose window no longer replaces the Lettra window.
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
