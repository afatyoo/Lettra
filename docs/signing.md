# Signing the installers

Until this is set up, macOS and Windows warn on first launch (see [install.md](install.md)). Update packages are signed separately with Lettra's own key, see [releasing.md](releasing.md).

## macOS

Needs a paid Apple Developer Program membership. The release workflow is ready: it signs and notarizes as soon as these repository secrets exist, and uses an ad hoc signature while none of them do. An ad hoc signature does not remove the first launch warning, but without it macOS refuses to let Lettra ask for notification permission. If only some are set, the release stops with an error. Not tried with a real certificate yet.

| Secret | Content |
|---|---|
| `APPLE_CERTIFICATE` | The "Developer ID Application" certificate with its private key, exported as .p12 and encoded with `openssl base64 -A -in cert.p12` |
| `APPLE_CERTIFICATE_PASSWORD` | Password chosen when exporting the .p12 |
| `APPLE_ID` | Email address of the Apple account |
| `APPLE_PASSWORD` | App-specific password from account.apple.com, not the account password |
| `APPLE_TEAM_ID` | Team ID from the membership page |

Check a finished build with `spctl -a -vv /Applications/lettra.app`; it should say "Notarized Developer ID".

## Windows

Not wired up, because the steps depend on the provider:

- **SignPath Foundation**: free for open source projects, after review. The publisher shown to users is SignPath Foundation. Signs from CI.
- **Certum Open Source Code Signing in the Cloud**: paid, issued to a person. Signing uses the SimplySign app, so automating it in CI needs extra work.
- **Azure Artifact Signing**: limited to certain countries. Check availability first.

A signature does not remove the SmartScreen warning at once: a new certificate builds reputation as people download the app.

The installer must be signed before the updater signature (`.sig`) is made, otherwise the built-in update rejects it.
