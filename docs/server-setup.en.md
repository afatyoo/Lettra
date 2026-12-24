# Setting up a server for Lettra

[Bahasa Indonesia](server-setup.md)

A guide for mail server administrators. Lettra talks to the server over JMAP and signs in with OAuth 2.0 in the browser, so users do not configure IMAP or SMTP and never type a password into the app.

This guide is written for [Stalwart](https://stalw.art). It was tested with Stalwart 1.2.2 on a local machine (plain HTTP to `127.0.0.1`), and OAuth sign-in through to reading mail worked on one public Stalwart server over HTTPS. Other JMAP servers have not been tested.

## Requirements

| Requirement | Notes |
|---|---|
| JMAP Mail and Submission | Enabled by default in Stalwart |
| HTTPS with a valid certificate | Lettra refuses plain HTTP and untrusted certificates. The only exception is `127.0.0.1` during development |
| OAuth server | Authorization code with PKCE (`S256`) and refresh tokens |
| OAuth client `lettra` | Steps below |
| Correct public address | The server hostname must be an address users can reach, see "Advertised addresses" |

## 1. Register the OAuth client

Lettra uses a public client (no secret) with these values.

| Field | Value |
|---|---|
| Client ID | `lettra` |
| Type | Public, no client secret |
| Grants | Authorization code and refresh token |
| Redirect URI | `http://127.0.0.1/callback` |
| Scope | `mail` (`urn:ietf:params:oauth:scope:mail`), plus `contacts` and `calendars` when the server offers them |

The redirect uses a loopback address because the app opens a random local port on the user's computer to receive the sign-in result. Stalwart matches any port for loopback addresses, so a single entry without a port is enough.

### With stalwart-cli

```bash
stalwart-cli --url https://mail.example.com create OAuthClient --json '{
  "clientId": "lettra",
  "description": "Lettra desktop",
  "redirectUris": {"http://127.0.0.1/callback": true},
  "scopes": {"mail": true},
  "grantTypes": {"authorizationCode": true, "refreshToken": true}
}'
```

Lettra always asks for `mail`. It also asks for `urn:ietf:params:oauth:scope:contacts` and `urn:ietf:params:oauth:scope:calendars` when the server lists them in `scopes_supported`. In that case allow those two scopes for the client as well, otherwise contacts and calendars do not show up.

### With the WebUI

Management, Directory, OAuth Clients, then add a client with the values in the table.

If the client is not registered, the server rejects the sign-in.

### Name shown at sign-in

Stalwart shows the client name on the consent page ("Authorize access"). When the name or description is empty it shows "Unnamed application". Sign-in still works, but set it to `Lettra` so users know which app is asking for access.

### If you see "The redirect_uri parameter is missing or does not match"

The registered redirect URI does not match what Lettra sends (`http://127.0.0.1:<port>/callback`). Check how it is written:

- `127.0.0.1`, not `localhost`
- `http`, not `https`
- no trailing slash and no spaces
- no port

The value Lettra sent is in the `redirect_uri` parameter in the address bar of that error page. On the public server tested so far, an entry without a port accepts the random port Lettra uses.

## 2. Advertised addresses

The server advertises its sign-in, token and JMAP API addresses in the discovery documents. Lettra uses those addresses as they are and **rejects anything that is not HTTPS**.

Check that the advertised addresses are reachable from outside:

```bash
curl -s https://mail.example.com/.well-known/oauth-authorization-server
curl -s -u user@example.com https://mail.example.com/jmap/session
```

`issuer`, `token_endpoint`, `authorization_endpoint` and `apiUrl` must all be `https://mail.example.com/...`, not internal names such as a container name or a private IP. If they are wrong, set the server hostname (`defaultHostname`) to the public address.

## 3. Automatic discovery (optional)

Users only type their email address. Lettra looks for the server in this order:

1. The server address typed by the user, if any
2. The DNS SRV record `_jmap._tcp.<domain>`
3. `https://<domain>`

Without an SRV record, the server must be reachable at `https://<email domain>`. If it lives under a different name, add an SRV record:

```
_jmap._tcp.example.com.  3600  IN  SRV  0 1 443 mail.example.com.
```

An SRV result must still be HTTPS. A target of `.` (service disabled) is ignored.

## 4. Check from the user's side

1. Open Lettra and enter the email address.
2. The browser opens the server's sign-in page. Sign in and choose **Allow**.
3. Lettra shows the inbox.

## Troubleshooting

The app is available in English and Indonesian. Error messages are quoted as the English interface shows them.

| Symptom | Cause | Fix |
|---|---|---|
| Sign-in is rejected before the login page appears | The OAuth client does not exist, or its ID is not `lettra` | Step 1 |
| `invalid_redirect_uri` | Wrong redirect URI, or `localhost` was used | Use exactly `http://127.0.0.1/callback` |
| "The server must use HTTPS" | An advertised address is not HTTPS | Step 2 |
| "The server cannot be reached" | The hostname cannot be reached, or the certificate is not trusted | Install a certificate from a public CA and check DNS |
| "Your session ended, sign in again." | The refresh token expired or was revoked | Sign in again. Set the refresh token lifetime on the OIDC provider |
| Sign-in works but the inbox fails | The `mail` scope was not granted | Add the scope to the OAuth client |
| Contacts or Calendar are missing | The server does not offer JMAP Contacts and Calendars, or their scopes were not granted | Add the `contacts` and `calendars` scopes to the OAuth client, then sign out and sign in again |
| New mail does not appear automatically | A proxy blocks push (EventSource) | Disable buffering for `/jmap/eventsource`. Lettra still checks for new mail about once a minute |
| Large attachments or emails fail | A size limit on the server or reverse proxy | Raise the upload limit on the reverse proxy |

## Security notes

* Tokens never reach the app's interface. The refresh token is stored in Keychain (macOS), Credential Manager (Windows) or the Secret Service (Linux).
* Each device asks for its own consent. Users can revoke access from the list of OAuth grants on the server.
* Refresh token rotation is supported: Lettra stores the new token every time it exchanges one.
