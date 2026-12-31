# Releasing Lettra

1. Bump the version in `package.json`, `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml` (they must match), run `cargo check` in `src-tauri` so `Cargo.lock` follows, and put the version and date above its section in `CHANGELOG.md`.
2. Merge to `main`, then push a tag: `git tag v0.1.0 && git push origin v0.1.0`.
3. The `release` workflow builds macOS (universal), Windows (NSIS) and Linux (deb, rpm, AppImage on x86_64), signs the update packages and creates a draft with `latest.json`, which lists every system and each Linux package type. A version with a hyphen (`0.2.0-beta.1`) becomes a pre-release, one without (`0.1.0`) a full release.
   Before publishing, check that the draft has all of these, each package for updates with its `.sig`:
   `lettra_<version>_universal.dmg`, `lettra_<version>_universal.app.tar.gz`, `lettra_<version>_x64-setup.exe`,
   `lettra_<version>_amd64.deb`, `lettra-<version>-1.x86_64.rpm`, `lettra_<version>_amd64.AppImage` and `latest.json`.
4. Copy the notes from `CHANGELOG.md` and publish the draft.
5. On publish, the `updater` workflow copies `latest.json` to the release tagged `updater`. That release holds two lists:
   - `latest.json`: full releases only. Every installed app reads it.
   - `beta.json`: the newest version, beta or full. Only apps with **Get beta versions** turned on in Settings > About read it.

   A version with a hyphen goes to `beta.json` only, so other users are not offered a beta. A version older than the one
   already in a list never replaces it. Apps see the new version within 12 hours, or right away with
   Settings > About > Check for updates.
   Versions up to 0.1.2 do not have the beta setting and always read `latest.json`.
6. Update the download links on the landing page (macOS, Windows and the three Linux files).
7. Add the version to the Linux package repository. Only full releases go in, because apt sorts `0.2.0-beta.1` above `0.2.0`.

## Before publishing 0.1.0

Points still open when 0.1.0 is published belong in its release notes. All of them should be done before 1.0.0.

- [ ] macOS build signed and notarized with an Apple Developer ID ([signing.md](signing.md)), and installed once on a clean Mac without a warning.
- [ ] Windows build signed, or the SmartScreen warning kept in the install guide.
- [ ] Main flows tried on a real Windows computer: add an account, read, send, attachments, notifications, tray, update.
- [ ] The same on a real Linux desktop, with at least one of the `.deb`, `.rpm` and `.AppImage` files, including the update.
- [x] Exchange tried against a real Microsoft Exchange server, or labelled experimental in the README and on the landing page.
- [ ] Update from the previous beta tried on every system: accounts, mail, drafts and notification permission are kept.
- [ ] A few weeks of daily use without losing mail, sending twice or needing a restart.
- [ ] Private vulnerability reporting turned on in the repository settings, then named in `SECURITY.md`.
- [x] Beta warnings removed from the README, install guide and landing page.
- [x] Decide how later betas reach people. Betas have their own update list, read only by users who turn on **Get beta versions**.

## Update signing key

- The public key is in `src-tauri/tauri.conf.json` (`plugins.updater.pubkey`).
- The private key lives outside the repository at `~/.tauri/lettra-updater.key` and in the repository secret
  `TAURI_SIGNING_PRIVATE_KEY`. It has no password.
- If the private key is lost, installed apps can no longer verify new updates: users must download the next version by hand.
  Keep a backup of the key file somewhere safe.
- Version 0.1.0-beta.2 and older have no updater. Users on those versions download once by hand.
