# Lettra

A desktop email client for macOS and Windows that talks to the server over [JMAP](https://jmap.io). Developed and tested against [Stalwart](https://stalw.art).

> **Status: early development.** There are no releases yet. Do not use it with an important email account.

The user interface is currently in Indonesian only.

## Features

* OAuth 2.0 sign-in (PKCE) in the system browser, refresh token stored in Keychain or Credential Manager
* Local SQLite cache, incremental sync, push over EventSource, desktop notifications
* Read, search, attachments, conversations within a folder
* Compose, reply and forward with basic formatting and attachments
* Star, mark as read or unread, archive, spam, move, delete
* Offline queue for actions and outgoing mail
* Email HTML is sanitized in Rust and rendered in a script-free iframe, remote images are blocked by default
* Light and dark mode

## Not done yet

Contacts, calendars, filters, multiple accounts, server discovery via SRV records, inline `cid:` images, server-side drafts, signed installers and auto update. The flows in the application window have not been fully tested, especially on Windows. Details are in [docs/temuan-rencana-1.md](docs/temuan-rencana-1.md) (in Indonesian).

## Running

You need Rust 1.91 or newer, Node 22 or newer, pnpm, and the [Tauri 2 prerequisites](https://tauri.app/start/prerequisites/).

```bash
pnpm install
pnpm tauri dev
```

To only look at the interface, run `pnpm dev`, open `http://localhost:1420`, and choose **Lihat dengan data contoh** (view with sample data).

### Server requirements

Full setup guide: [docs/server-setup.en.md](docs/server-setup.en.md) ([Bahasa Indonesia](docs/server-setup.md)).

* JMAP Mail and Submission over HTTPS with a valid certificate
* A public OAuth client with id `lettra`, redirect URI `http://127.0.0.1/callback`, scope `mail`

### Local test server

See [dev/README.md](dev/README.md) (in Indonesian). A server on `127.0.0.1` may use plain HTTP, for development only.

## Tests

```bash
cargo test --manifest-path src-tauri/Cargo.toml
```

## Layout

| Path | Contents |
|---|---|
| `src/` | React and TypeScript interface |
| `src-tauri/src/` | Rust core: auth, jmap, store, sync, ops |
| `dev/` | Local Stalwart and sample emails |
| `docs/` | Design, plans and findings (in Indonesian) |

## License

[MIT](LICENSE)
