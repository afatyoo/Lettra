<p align="center"><img src="design/icon-1024.png" width="96" alt="Lettra logo"></p>

# Lettra

A desktop email client for macOS, Windows and Linux that talks to the server over [JMAP](https://jmap.io), with IMAP, POP3 and Microsoft Exchange (EWS) accounts as well. Developed and tested against [Stalwart](https://stalw.art).

> **Status: 0.1.3**, with 0.2.0-beta.1 for people who turn on **Get beta versions** in Settings > About. Lettra is still young. Exchange support is experimental, and the encryption has not been reviewed by an outside expert. Please report problems in [Issues](https://github.com/afatyoo/Lettra/issues).

## Download

Get the installer for your system from [Releases](https://github.com/afatyoo/Lettra/releases): `.dmg` for macOS (Apple Silicon and Intel), `-setup.exe` for Windows, and `.deb`, `.rpm` or `.AppImage` for Linux. On Linux you can also add the [package repository](https://packages.lettra.afatyo.web.id) and install Lettra with apt, dnf or zypper.

The installers are not signed yet, so the system warns you the first time:

* **macOS:** open Lettra once, then go to **System Settings > Privacy & Security** and click **Open Anyway**. On macOS 14 or older, right-click Lettra in Applications and choose **Open**.
* **Windows:** when SmartScreen appears, click **More info**, then **Run anyway**.
* **Linux:** no warning. Lettra needs WebKitGTK 4.1 and a password store such as GNOME Keyring or KWallet.

Step by step, with a Terminal alternative: [docs/install.md](docs/install.md).

For the full feature set you need a JMAP server with OAuth, see [docs/server-setup.en.md](docs/server-setup.en.md). Other servers work through IMAP or POP3 (with SMTP), or Exchange Web Services.

## Features

* OAuth 2.0 sign-in (PKCE) in the system browser, refresh token stored in Keychain, Credential Manager or the Linux Secret Service
* Multiple accounts: switch from the sidebar, all accounts sync in the background, unread counts per account
* Snooze: hide an email until a chosen time, stored on this computer only
* All inboxes: one list for every account; replies, moves and deletes always go through the account that owns the email
* Server discovery via SRV records
* Local SQLite cache, incremental sync, push over EventSource, desktop notifications (click one to open its email), tray icon
* Read, search (including advanced search), attachments, inline `cid:` images, conversations within a folder
* Compose, reply and forward with formatting, attachments, several drafts at once and reply templates
* Scheduled send: pick a date and time; Lettra sends the email itself, so it has to be open (an email that is overdue goes out on the next start)
* OpenPGP and S/MIME: sign, encrypt, decrypt and check signatures on every account type, with your own keys and the keys of your contacts kept on this computer
* Optional lookup of recipients' OpenPGP keys at their email domain (Web Key Directory), off by default
* Star, labels, mark as read or unread, archive, spam, move, delete
* Folders: create, rename, delete, mark all as read, empty Trash and Junk
* Filter rules and block sender on every account type: on the server through JMAP Sieve or ManageSieve (IMAP), otherwise run by Lettra while it is open
* Vacation reply (JMAP, Exchange, and IMAP servers with ManageSieve), read receipts, storage quota where the server reports it
* One-click unsubscribe
* Contacts, and a calendar (on JMAP servers that offer the Contacts and Calendars capabilities and scopes, on Exchange, and on IMAP accounts over CardDAV and CalDAV) with month, week and day views, attendees, reminders, repeating events (change one occurrence or the whole series), meeting invitations (accept, maybe, decline) and .ics import
* Tasks: lists, subtasks, due dates, priority, repeat and reminders, shown in the calendar
* Notes: formatted text, checklists, images, attachments, labels, pinning and search
* Tasks and notes sync through mail folders on JMAP, IMAP and Exchange accounts, and can be created from an email
* Automatic updates, checked in the background or from Settings > About; on Linux the `.deb` and `.rpm` packages ask for an administrator password, and a copy from the package repository is updated by the system
* Contact groups, vCard import and export, duplicate merging
* Interface in Indonesian or English, chosen in Settings, including tray, notifications and error messages
* Command palette (Cmd+Shift+P, or Ctrl+Shift+P on Windows and Linux): open folders and screens, act on the open or selected emails, change settings
* Keyboard reachable controls, labelled for screen readers, colours checked against WCAG AA contrast
* Offline queue for actions, outgoing mail, contacts and calendar events
* Email HTML is sanitized in Rust and rendered in an isolated iframe that runs no script from the email, remote images are blocked by default
* Light and dark mode
* IMAP and POP3 accounts with SMTP, including self signed server certificates you choose to trust
* Exchange accounts over EWS (Exchange 2010 SP2 and later, Stalwart), experimental because they have only been tested with Stalwart, not with Microsoft Exchange itself: Autodiscover, mail, contacts and contact groups, calendar, meeting invitation replies and vacation reply
* Import from Outlook data files (.pst, including Outlook 97 to 2002 files): mail with the original folder layout into a folder you choose, skipping messages already there; tasks and notes; contacts and calendar events, including recurring ones, for JMAP and Exchange accounts, and for IMAP accounts with a writable address book or calendar

## Not done yet

The installers are not signed or notarized yet, so the system warns on first launch. JMAP servers get the full feature set. IMAP and POP3 accounts (with SMTP on port 465 or 587) cover mail, tasks and notes (POP3 keeps tasks and notes on this computer only). Filter rules on Exchange, POP3, and IMAP servers without ManageSieve only work while Lettra is open, and those IMAP servers and POP3 have no vacation reply. IMAP accounts get contacts and calendars over CardDAV and CalDAV, and meeting invitations can be answered from the email. On Exchange accounts Lettra labels stay on the device. Encrypted email does not hide the subject. Keys are only looked up online if you turn that on, and only at the recipient's email domain. Lettra does not check online whether a certificate was revoked. Microsoft 365 needs modern sign-in and is not supported. The flows in the application window have not been fully tested, especially on Windows. Details are in [docs/temuan-rencana-1.md](docs/temuan-rencana-1.md) (in Indonesian).

Privacy: [docs/privacy.md](docs/privacy.md). Reporting a vulnerability: [SECURITY.md](SECURITY.md). Changes per version: [CHANGELOG.md](CHANGELOG.md).

## Running

You need Rust 1.91 or newer, Node 22 or newer, pnpm, and the [Tauri 2 prerequisites](https://tauri.app/start/prerequisites/).

```bash
pnpm install
pnpm tauri dev
```

To only look at the interface, run `pnpm dev`, and open `http://localhost:1420`. In a browser, Lettra opens with sample data.

### Server requirements

Full setup guide: [docs/server-setup.en.md](docs/server-setup.en.md) ([Bahasa Indonesia](docs/server-setup.md)).

* JMAP Mail and Submission over HTTPS with a valid certificate
* A public OAuth client with id `lettra`, redirect URI `http://127.0.0.1/callback`, scope `mail`, plus `contacts` and `calendars` when the server offers them

### Local test server

See [dev/README.md](dev/README.md) (in Indonesian). A server on `127.0.0.1` may use plain HTTP, for development only.

## Tests

```bash
cargo test --manifest-path src-tauri/Cargo.toml
pnpm test
dev/live-tests.sh   # against a throwaway Stalwart, needs Docker
```

## Layout

| Path | Contents |
|---|---|
| `src/` | React and TypeScript interface |
| `src-tauri/src/` | Rust core: auth, jmap, imap, ews, crypt, store, sync, ops |
| `dev/` | Local Stalwart and sample emails |
| `design/` | Logo source and icon generator |
| `docs/` | User and server guides, release steps, and design notes (partly in Indonesian) |

## License

[MIT](LICENSE)
