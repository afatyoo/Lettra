# Privacy

Lettra has no server of its own, no account to create, no ads, and no usage tracking.

## What stays on your computer

* A copy of your emails, contacts, events, tasks and notes, so they open fast and work offline. This copy is not encrypted by Lettra. Turn on FileVault (macOS), BitLocker (Windows) or LUKS (Linux) to protect the disk.
* Drafts, templates, signatures, snooze times and settings.
* Passwords and sign-in tokens, in Keychain (macOS), Credential Manager (Windows) or the Secret Service (Linux).

## Encrypted email

* Your private keys stay on this computer, sealed with a key kept in the same password store. Lettra never uploads them. If you lose them without a backup, email encrypted for them cannot be opened again.
* An encrypted email is stored in its encrypted form and opened in memory each time you read it. The opened text is not saved and does not appear in search.
* Drafts and emails waiting in the Outbox are saved on this computer without encryption, except the ones you marked for encryption. Those are stored encrypted with a key in the system password store, and their drafts are not copied to the server.
* The subject, addresses and time of an encrypted email are not encrypted. Mail servers can read them.
* If someone you write to has no key, Lettra does not send the email instead of sending it unencrypted.
* Lettra does not look up keys online unless you turn on "Look up recipients' OpenPGP keys at their email domain" in Settings > Encryption. It is off by default. When it is on and you encrypt an email to someone whose OpenPGP key you do not have, Lettra asks their email domain for it (Web Key Directory). That domain then knows which address you looked for and your IP address. Lettra shows you the key and its fingerprint, and only uses it after you save it.
* Lettra does not ask certificate issuers whether a certificate was revoked.

## What Lettra connects to

| Where | When | What is sent |
|---|---|---|
| Your mail, calendar and contacts server | While Lettra is open | What is needed to sign in, sync and send |
| Addresses under your email domain, and DNS | When you add an account | Your email address or its domain, to find the server settings |
| `autoconfig.thunderbird.net` | When you add an account and your domain does not publish its settings | Only the domain part of your email address |
| `github.com` | When checking for updates | A normal download request. GitHub sees your IP address |
| Servers of images in an email | Only after you allow images for that email or sender | A normal image request. The sender can see that you opened it |
| A recipient's email domain (`openpgpkey.` and the domain name, or the domain itself) | Only if you turn on key lookup, when you encrypt an email to someone whose key you do not have | The address you looked for. The domain sees your IP address |
| The unsubscribe address of a newsletter | Only when you press unsubscribe | The request the newsletter asks for |

When you add an Exchange account, Lettra also signs in to the usual Exchange addresses under your email domain to find the right one.

## Removing your data

Removing an account in Lettra deletes its local copy and its password or sign-in token. Unfinished drafts stay on this computer until you discard them, so discard them first if you do not want to keep them. OpenPGP and S/MIME keys are shared by all accounts and stay too, until you delete them under **Settings > Encryption**. Emails on the server are not affected.
