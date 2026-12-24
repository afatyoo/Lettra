# Privacy

Lettra has no server of its own, no account to create, no ads, and no usage tracking.

## What stays on your computer

* A copy of your emails, contacts, events, tasks and notes, so they open fast and work offline. This copy is not encrypted by Lettra. Turn on FileVault (macOS), BitLocker (Windows) or LUKS (Linux) to protect the disk.
* Drafts, templates, signatures, snooze times and settings.
* Passwords and sign-in tokens, in Keychain (macOS), Credential Manager (Windows) or the Secret Service (Linux).

## What Lettra connects to

| Where | When | What is sent |
|---|---|---|
| Your mail, calendar and contacts server | While Lettra is open | What is needed to sign in, sync and send |
| Addresses under your email domain, and DNS | When you add an account | Your email address or its domain, to find the server settings |
| `autoconfig.thunderbird.net` | When you add an account and your domain does not publish its settings | Only the domain part of your email address |
| `github.com` | When checking for updates | A normal download request. GitHub sees your IP address |
| Servers of images in an email | Only after you allow images for that email or sender | A normal image request. The sender can see that you opened it |
| The unsubscribe address of a newsletter | Only when you press unsubscribe | The request the newsletter asks for |

When you add an Exchange account, Lettra also signs in to the usual Exchange addresses under your email domain to find the right one.

## Removing your data

Removing an account in Lettra deletes its local copy and its password or sign-in token. Unfinished drafts stay on this computer until you discard them, so discard them first if you do not want to keep them. Emails on the server are not affected.
