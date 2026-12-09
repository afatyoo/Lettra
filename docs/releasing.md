# Releasing Lettra

1. Bump the version in `package.json`, `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml` (they must match).
2. Merge to `main`, then push a tag: `git tag v0.1.0-beta.3 && git push origin v0.1.0-beta.3`.
3. The `release` workflow builds macOS (universal) and Windows (NSIS), signs the update packages and creates a draft pre-release with `latest.json`.
4. Edit the release notes and publish the draft.
5. On publish, the `updater` workflow copies `latest.json` to the release tagged `updater`. Installed apps read
   `https://github.com/afatyoo/Lettra/releases/download/updater/latest.json`, so they see the new version within 12 hours,
   or right away with Settings > About > Check for updates.
6. Update the download links on the landing page.

## Update signing key

- The public key is in `src-tauri/tauri.conf.json` (`plugins.updater.pubkey`).
- The private key lives outside the repository at `~/.tauri/lettra-updater.key` and in the repository secret
  `TAURI_SIGNING_PRIVATE_KEY`. It has no password.
- If the private key is lost, installed apps can no longer verify new updates: users must download the next version by hand.
  Keep a backup of the key file somewhere safe.
- Version 0.1.0-beta.2 and older have no updater. Users on those versions download once by hand.
