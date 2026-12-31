# Security

## Reporting a problem

Please do not describe a vulnerability in a public issue. Open an [issue](https://github.com/afatyoo/Lettra/issues) that only says you have a security report, without any details, and the maintainer will reply with a private way to send it.

Useful details for the private report: the Lettra version, the operating system, the account type (JMAP, IMAP, POP3 or Exchange), the steps, and what happens. Please use a test account and never include real passwords or emails.

## Supported versions

Only the newest release gets fixes. Lettra checks for updates by itself, or use **Settings > About > Check for updates**.

## How Lettra protects you

* Email HTML is cleaned, then shown in an isolated frame that cannot reach the rest of the app. Images from the internet are blocked until you allow them.
* Passwords and sign-in tokens are kept in Keychain (macOS), Credential Manager (Windows) or the Secret Service (Linux).
* Server certificates are checked. A self signed certificate is only accepted after you choose to trust that exact one.
* On macOS and Windows, files saved from an email are marked as downloaded, so the system can check them before they open.
* Private keys for OpenPGP and S/MIME are sealed with AES-256-GCM, using a key kept in that same password store. Only the protected part of an email is shown. OpenPGP content that fails its integrity check is not shown, and S/MIME content without such a check cannot load images from the internet unless it has a valid signature.
* Update packages are signed, and the app checks the signature before installing.

Lettra has been reviewed by its own developers. It has not had an independent security audit. The libraries it uses are checked against the public GitHub and RustSec vulnerability lists every week and whenever they change.
