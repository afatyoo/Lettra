# Releasing Lettra

1. Bump the version in `package.json`, `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml` (they must match).
2. Merge to `main`, then push a tag: `git tag v0.1.0-beta.3 && git push origin v0.1.0-beta.3`.
3. The `release` workflow builds macOS (universal), Windows (NSIS) and Linux (deb, rpm, AppImage on x86_64), signs the update packages and creates a draft with `latest.json`. A version with a hyphen (`0.1.0-beta.14`) becomes a pre-release, one without (`1.0.0`) a full release.
4. Copy the notes from `CHANGELOG.md` and publish the draft.
5. On publish, the `updater` workflow copies `latest.json` to the release tagged `updater`. Installed apps read
   `https://github.com/afatyoo/Lettra/releases/download/updater/latest.json`, so they see the new version within 12 hours,
   or right away with Settings > About > Check for updates.
6. Update the download links on the landing page.

## Before the first full release

- [ ] macOS build signed and notarized with an Apple Developer ID ([signing.md](signing.md)), and installed once on a clean Mac without a warning.
- [ ] Windows build signed, or the SmartScreen warning kept in the install guide.
- [ ] Main flows tried on a real Windows computer: add an account, read, send, attachments, notifications, tray, update.
- [ ] Exchange tried against a real Microsoft Exchange server, or labelled experimental in the README and the app.
- [ ] Update from the previous beta tried on both systems: accounts, mail, drafts and notification permission are kept.
- [ ] A few weeks of daily use without losing mail, sending twice or needing a restart.
- [ ] Private vulnerability reporting turned on in the repository settings, then named in `SECURITY.md`.
- [ ] Beta warnings removed from the README, install guide and landing page.
- [ ] Decide how later betas reach people. The app reads one update feed, so a beta published after 1.0.0 is offered to everyone.

## Update signing key

- The public key is in `src-tauri/tauri.conf.json` (`plugins.updater.pubkey`).
- The private key lives outside the repository at `~/.tauri/lettra-updater.key` and in the repository secret
  `TAURI_SIGNING_PRIVATE_KEY`. It has no password.
- If the private key is lost, installed apps can no longer verify new updates: users must download the next version by hand.
  Keep a backup of the key file somewhere safe.
- Version 0.1.0-beta.2 and older have no updater. Users on those versions download once by hand.
