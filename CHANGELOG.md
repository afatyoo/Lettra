# Changelog

Full notes and installers for each version are on the [releases page](https://github.com/afatyoo/Lettra/releases).

## 0.2.0-beta.1 (January 2027)

### New

* Find recipients' OpenPGP keys: when you encrypt an email to someone whose key you do not have, Lettra can ask their email domain for it (Web Key Directory). You see the fingerprint first, and the key is only used after you save it. Off by default, in Settings > Encryption.
* Drag emails onto your own folders in the sidebar.
* Add an IMAP, POP3 or Exchange account while you already have another account.

### Improved

* Undo after archiving, moving or deleting also works on IMAP and Exchange. Lettra waits 7 seconds before it moves the email on the server.
* A changed event form asks before it closes. Moving the start of an event keeps its length, and the form shows the real last day of an all day event.
* Exported contacts and files from notes are saved to Downloads, and Lettra shows where.
* Replies use the address that received the email. A new signature goes above the quoted text.
* Lettra asks before it deletes a template or replaces mail rules made by another app, and shows the folder name and number of emails before it deletes a folder.
* Lettra tells you when an email was sent but its copy could not be saved in Sent.
* Import and merge buttons that do not work on Exchange contacts are hidden.
* Theme, density and tray settings apply to the whole app, and one broken account no longer blocks the others. An Exchange password that changed can be entered again from the message about it.
* Dialogs and menus keep the keyboard focus and give it back when they close. Esc clears the search box.
* The undo message stays for its full time, and closes after you undo.

### Fixed

Email

* An email is no longer sent again and again when the connection drops right after it was handed to the SMTP or Exchange server. Lettra stops and lets you decide.
* A mail server that stops answering, or one address it cannot accept, no longer blocks everything else in the Outbox.
* An email with thousands of nested parts no longer crashes Lettra.
* IMAP servers without the MOVE command: an email is no longer duplicated when the connection drops while it is being moved.
* Send waits until attachments have been read. Empty files can be attached.
* An email is not sent from another address when the sender address you chose no longer exists.
* A draft that was sent or discarded while offline is also removed from the server.
* Replying to an email you sent from an alias goes to the original recipient, not to you.
* Changes made on another device are no longer missed while an action on the same email is waiting.
* Deleting several emails at once checks where each one is. Only emails already in Trash are deleted for good, after you confirm.
* Replying or forwarding before the email has finished loading keeps its content, and Reply all lists each recipient once.
* Text that follows an attachment is shown. Attachments that some apps mark as part of the message, such as PDFs from Gmail or Outlook, are no longer hidden.
* Text files and attached emails are saved exactly as they were sent. Encoded attachment names are readable.
* A conversation is no longer shown under another email, and marking it as read marks every email in it.
* One email that the server refuses for a while no longer holds up the rest of the Outbox, and you are notified when an email is refused.
* Clicking a notification works while you are searching.
* A link whose text shows a different address asks before it opens.
* Shortcuts no longer act on the mail list behind an open dialog.
* Actions on more than 500 emails are completed.
* A check for new mail no longer brings back an email that you moved, deleted or changed while the check was running.
* Local rules no longer run again on emails that stay in the Inbox after thousands of other emails.
* Search dates follow your local days.
* Block sender works when a rule for that sender was turned off, and rules follow a renamed folder.

Accounts and servers

* JMAP: emptying Trash or Junk, or deleting one email from there, no longer deletes an email that is also in another folder.
* JMAP: no emails are missing when the server sends small pages or when many emails have the same time, and whole conversations load on every server.
* IMAP: a refused folder list no longer removes the folders and emails on this computer. Emails that another app marked as deleted no longer hide the others or count as unread.
* Exchange: labels stay when an email is moved, and a second action right after a move works. New mail is found even when the number of emails did not change, and a folder recovers when the server no longer accepts its sync state.
* POP3: emails that exist only on this computer stay when you stop deleting mail from the server. More than 500 new emails are all downloaded, one refused deletion no longer blocks new mail, and a deleted email leaves no copy behind.
* IMAP: when the server refuses a command, Lettra no longer treats it as done. A refused search could make a folder, notes or tasks look empty on this computer.
* IMAP: deleting a draft no longer removes emails that another app had marked for deletion.
* IMAP: a flag or label set right after moving an email is kept.
* IMAP: more than 200 new emails at once no longer leave a gap in the list, also when other emails are marked for deletion.
* IMAP: renaming a folder with spaces inside another folder works, and the right folder is used for Trash and Sent.
* IMAP and Exchange: a folder that still holds emails or other folders cannot be deleted by accident. On Exchange a deleted folder goes to Deleted Items.
* POP3: very large emails are skipped and stay on the server, and a deletion is repeated until the server confirms it.
* A new account with an address similar to another one gets its own database. Two accounts that already share one keep sharing it until you remove one of them and add it again.
* On IMAP, POP3 and Exchange accounts, Bcc recipients are kept in your own Sent copy and drafts. They are never part of the email that is sent.
* JMAP and Exchange: replying works when a name contains a semicolon.
* Exchange: a draft that only has Cc or Bcc recipients no longer gets your own address, and a draft is no longer saved again and again when the old copy cannot be removed.
* Exchange: large emails and attachments are no longer cut off after 30 seconds on a slow connection.
* Exchange: when the server's answer is lost, a new event or contact is not created twice and people are not invited twice. Email addresses and phone numbers that do not fit in a new Exchange contact are kept in its notes.

Encryption

* A key offered in an email is trusted only for the address that sent it. Before this, a key that also listed another address, such as your bank, was accepted for that address too. S/MIME certificates from an unknown issuer with several addresses are not offered. If you saved a key from an email before, check its addresses in Settings > Encryption.
* Encrypted emails that wait in the Outbox, and drafts of encrypted emails, are now stored encrypted on this computer. Before this they were readable in Lettra's own files until they were sent. The key is in the system password store.
* An OpenPGP message that was only signed is no longer shown as encrypted, and signatures from version 6 keys are checked correctly.
* "Sign every new email from this account" is now saved. Since 0.1.0 Lettra rejected the setting and showed an error, so new emails were not signed automatically.
* Lettra no longer encrypts an email when you do not have your own private key, because you could not open your copy again.

Calendar and contacts

* A new event or contact is no longer created twice when the server's answer is lost, and an edit or deletion made while it is being sent is kept.
* A new event or contact that you delete before the server has answered stays deleted, and invited people get a cancellation.
* Changing one field of an event no longer undoes changes made on another device.
* Merging contacts keeps addresses, notes, birthdays and other details of the contacts that are removed.
* A task reminder that you missed because the computer was off or asleep appears when you are back, up to 7 days later. More than three missed tasks become one notification.
* Reminders more than a week ahead appear, a reminder at a fixed time appears once for a series, and a moved event is announced again.
* Events from other apps with long text or many people can be edited, and importing from Outlook keeps events with a long description.
* "Fourth Thursday of November" repeats in November on every server, not on the fourth Thursday of the year.
* Repeating events that started long ago no longer disappear, and more repeat rules and durations are understood.
* Events are shown on every day they cover. Events without a time zone use the time zone of your computer.
* Answering an invitation for one occurrence on a JMAP account works and no longer answers the whole series.
* Reminders missed while the computer was asleep appear if the event has not ended, and a changed reminder appears again.
* Editing a contact sends only what you changed, so photos, addresses and birthdays stay. Exchange contacts are updated in place.
* Merging contacts keeps your choice for each group of duplicates, and merged contacts stay in their contact groups.

Notes and tasks

* When a note or task was also changed on another device, your text is kept and marked as not saved. This did not work when Lettra was in English.
* Unticking a repeating task keeps the next one if you already changed it.
* A task reminder opens the task, also for another account.
* New labels and the last task of a list are no longer lost, and emoji are kept when you import from Outlook.

Settings and compose

* Long signatures, a signature for each address and the sender name are saved correctly.
* Settings shows the real state of "Hide to tray" and the sync interval.
* Automatic replies cover whole days in your time zone. Save an existing automatic reply once more to update it.
* A `mailto:` link keeps its Bcc and gets your signature, and links typed without `https://` work.
* A PST import keeps its progress when you leave the page, and only one can run at a time.

Linux

* Update the D-Bus library (`zbus`) to a version that fixes a known vulnerability (RUSTSEC-2026-0752): it could stop answering other programs.

All systems

* Update the library that cleans the HTML of emails (`ammonia`) for RUSTSEC-2026-0756. Lettra does not use the affected part.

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
