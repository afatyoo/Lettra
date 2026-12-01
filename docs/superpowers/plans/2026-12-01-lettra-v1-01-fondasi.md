# Lettra v1, Rencana 1: Fondasi dan Pembuktian Risiko

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Aplikasi Tauri yang bisa login OAuth ke Stalwart lokal, menampilkan daftar folder lewat JMAP, dan merender HTML email dengan aman, di macOS dan Windows.

**Architecture:** Inti Rust (`src-tauri/src`) berisi modul kecil: `sanitize`, `discovery`, `auth`, `jmap`, `commands`. React hanya memanggil perintah Tauri dan tidak pernah memegang token.

**Tech Stack:** Tauri 2, React + TypeScript, pnpm, Rust 1.91, jmap-client 0.4.5, reqwest 0.13, ammonia 4, keyring 4, Stalwart `stalwartlabs/stalwart:v1`.

**Spec:** `docs/superpowers/specs/2026-12-01-lettra-v1-design.md`

## Urutan rencana

1. **Fondasi dan risiko (dokumen ini)**
2. Store SQLite dan sync (ditulis setelah temuan rencana 1)
3. Antarmuka baca dan tulis email
4. Antrean offline, notifikasi, rilis

## Global Constraints

* Token tidak pernah dikirim ke webview.
* HTTPS wajib. HTTP hanya untuk `127.0.0.1` dan `[::1]` saat development.
* Tidak ada opsi mengabaikan error sertifikat.
* HTML email selalu disanitasi di Rust, lalu dirender di iframe `sandbox=""`.
* Teks antarmuka Bahasa Indonesia.
* Kerja di branch `feat/fondasi`, bukan `main`.
* Pesan commit diakhiri baris `By Luminus (Agent TYO)`. Tanpa `Co-Authored-By`.
* Jangan push tanpa diminta.
* Hanya akun tes. Password dan token tidak ditulis ke berkas yang di-commit.

## Struktur berkas

| Berkas | Tanggung jawab |
|---|---|
| `src-tauri/src/sanitize.rs` | Membersihkan HTML email |
| `src-tauri/src/discovery.rs` | Alamat email menjadi URL server |
| `src-tauri/src/auth/pkce.rs` | PKCE, URL authorize, parsing callback |
| `src-tauri/src/auth/flow.rs` | Loopback server dan tukar token |
| `src-tauri/src/auth/token_store.rs` | Keychain |
| `src-tauri/src/jmap.rs` | Daftar folder |
| `src-tauri/src/commands.rs` | Perintah Tauri |
| `src/App.tsx` | Layar bukti konsep |
| `src/MailFrame.tsx` | iframe isi email |
| `dev/docker-compose.yml`, `dev/README.md` | Stalwart lokal |

---

### Task 1: Kerangka aplikasi

**Files:** Create: seluruh kerangka Tauri di akar repo

- [ ] **Step 1: Buat branch**

```bash
cd ~/claude-project/exc-lettra && git switch -c feat/fondasi
```

- [ ] **Step 2: Buat kerangka di folder sementara lalu salin**

```bash
T=$(mktemp -d) && (cd "$T" && pnpm create tauri-app@4.7.5 lettra --template react-ts --manager pnpm --identifier id.co.excellent.lettra --yes) && cp -R "$T/lettra/." ~/claude-project/exc-lettra/
```

- [ ] **Step 3: Tambah dependency**

```bash
cd ~/claude-project/exc-lettra && pnpm install && cd src-tauri && cargo add ammonia@4 url@2 sha2@0.10 base64@0.22 rand@0.9 keyring@4 && cargo add jmap-client@0.4.5 && cargo add reqwest@0.13 --features json,form && cargo add tokio@1 --features macros,rt-multi-thread,net,io-util,time
```

- [ ] **Step 4: Pastikan build jalan**

Run: `cd ~/claude-project/exc-lettra && pnpm build && cargo test --manifest-path src-tauri/Cargo.toml`
Expected: keduanya selesai tanpa error. Kalau cargo menolak versi Rust, catat versi minimumnya dan jalankan `rustup update stable`.

- [ ] **Step 5: Commit**

```bash
git add -A && git commit -m "chore: kerangka Tauri 2 dan React" -m "By Luminus (Agent TYO)"
```

Sebelum commit, cek `git status`: `node_modules`, `dist`, dan `src-tauri/target` tidak boleh ikut.

---

### Task 2: Stalwart lokal

**Files:** Create: `dev/docker-compose.yml`, `dev/README.md`

- [ ] **Step 1: Tulis `dev/docker-compose.yml`**

```yaml
services:
  stalwart:
    image: stalwartlabs/stalwart:v1
    container_name: lettra-stalwart
    init: true
    ports:
      - "127.0.0.1:8080:8080"
    volumes:
      - etc:/etc/stalwart
      - data:/var/lib/stalwart
volumes:
  etc:
  data:
```

- [ ] **Step 2: Tulis `dev/README.md`**

````markdown
# Stalwart lokal

1. `docker compose -f dev/docker-compose.yml up -d`
2. Ambil password sementara: `docker logs lettra-stalwart 2>&1 | grep -A8 'bootstrap mode'`
3. Buka http://127.0.0.1:8080/admin, login `admin`, selesaikan wizard dengan domain `lettra.test`. Simpan password admin permanen yang tampil sekali.
4. `docker compose -f dev/docker-compose.yml restart`
5. Management > Directory: buat akun tes `uji@lettra.test`.
6. Management > Directory > OAuth Clients: client id `lettra`, redirect URI `http://127.0.0.1/callback`, tanpa secret, scope `mail`.
````

Langkah 3, 5, dan 6 dikerjakan pengguna di browser, karena melibatkan password.

- [ ] **Step 3: Verifikasi**

Run: `curl -s http://127.0.0.1:8080/.well-known/oauth-authorization-server`
Expected: JSON berisi `authorization_endpoint` dan `token_endpoint`. Run juga `curl -si http://127.0.0.1:8080/.well-known/jmap`, Expected: 401 atau redirect, bukan 404.

Catat host yang muncul di URL endpoint. Kalau bukan `127.0.0.1:8080` (misalnya `https://<hostname>`), atur public URL server ke `http://127.0.0.1:8080` atau tulis temuannya di `docs/temuan-rencana-1.md` dan berhenti untuk diskusi.

- [ ] **Step 4: Commit**

```bash
git add dev && git commit -m "chore: Stalwart lokal untuk development" -m "By Luminus (Agent TYO)"
```

---

### Task 3: Sanitasi HTML email

**Files:** Create: `src-tauri/src/sanitize.rs`; Modify: `src-tauri/src/lib.rs` (tambah `mod sanitize;`)

**Produces:** `sanitize::clean(html: &str, allow_remote: bool) -> String`

- [ ] **Step 1: Tulis test yang gagal** di `src-tauri/src/sanitize.rs`

```rust
#[cfg(test)]
mod tests {
    use super::clean;

    #[test]
    fn membuang_script_dan_event_handler() {
        let out = clean(r#"<p onclick="x()">hai</p><script>alert(1)</script><iframe src="https://a.test"></iframe>"#, false);
        assert!(out.contains("hai"));
        for bad in ["script", "onclick", "iframe", "alert"] {
            assert!(!out.contains(bad), "{bad} masih ada: {out}");
        }
    }

    #[test]
    fn memblokir_gambar_luar_secara_bawaan() {
        let html = r#"<img src="https://pelacak.test/p.gif"><img src="//pelacak.test/q.gif">"#;
        assert!(!clean(html, false).contains("pelacak.test"));
        assert!(clean(html, true).contains("https://pelacak.test/p.gif"));
    }

    #[test]
    fn membuang_url_javascript_dan_tautan_data() {
        let out = clean(r#"<a href="javascript:alert(1)">a</a><a href="data:text/html,x">b</a>"#, true);
        assert!(!out.contains("javascript:"));
        assert!(!out.contains("data:"));
    }

    #[test]
    fn mempertahankan_gaya_dan_gambar_tertanam() {
        let out = clean(r#"<p style="color:red">x</p><img src="data:image/png;base64,AAAA">"#, false);
        assert!(out.contains("color:red"));
        assert!(out.contains("data:image/png"));
    }
}
```

- [ ] **Step 2: Pastikan gagal**

Run: `cargo test --manifest-path src-tauri/Cargo.toml sanitize`
Expected: error kompilasi, `clean` tidak ditemukan.

- [ ] **Step 3: Implementasi** (letakkan di atas blok test)

```rust
use ammonia::{Builder, UrlRelative};
use std::borrow::Cow;

/// Membersihkan HTML email. Gambar dari luar hanya lolos kalau `allow_remote`.
pub fn clean(html: &str, allow_remote: bool) -> String {
    Builder::default()
        .add_generic_attributes(["style"])
        .add_url_schemes(["data", "cid"])
        .url_relative(UrlRelative::Deny)
        .attribute_filter(move |element, attribute, value| {
            let lower = value.trim().to_ascii_lowercase();
            let keep = match (element, attribute) {
                ("img", "src") => {
                    lower.starts_with("data:image/")
                        || lower.starts_with("cid:")
                        || (allow_remote && lower.starts_with("https://"))
                }
                (_, "href") | (_, "cite") => {
                    !lower.starts_with("data:") && !lower.starts_with("cid:")
                }
                _ => true,
            };
            keep.then(|| Cow::Owned(value.to_string()))
        })
        .clean(html)
        .to_string()
}
```

`style` boleh lolos karena iframe memakai CSP `default-src 'none'` (Task 8), sehingga `url()` di CSS tidak bisa memuat apa pun dari luar saat gambar diblokir.

- [ ] **Step 4: Pastikan lulus**

Run: `cargo test --manifest-path src-tauri/Cargo.toml sanitize`
Expected: 4 passed. Kalau closure ditolak karena lifetime, pindahkan ke fungsi `fn filter<'u>(element: &str, attribute: &str, value: &'u str, allow_remote: bool) -> Option<Cow<'u, str>>`.

- [ ] **Step 5: Commit**

```bash
git add src-tauri && git commit -m "feat: sanitasi HTML email" -m "By Luminus (Agent TYO)"
```

---

### Task 4: Penemuan server

**Files:** Create: `src-tauri/src/discovery.rs`; Modify: `src-tauri/src/lib.rs`

**Produces:** `discovery::server_url(email: &str, manual: Option<&str>) -> Result<url::Url, String>`

Pencarian SRV `_jmap._tcp` masuk rencana 2. Di sini cukup domain email atau alamat isian manual.

- [ ] **Step 1: Tulis test yang gagal**

```rust
#[cfg(test)]
mod tests {
    use super::server_url;

    #[test]
    fn dari_domain_email() {
        assert_eq!(server_url("Budi@Contoh.test", None).unwrap().as_str(), "https://contoh.test/");
    }

    #[test]
    fn isian_manual_menang() {
        let u = server_url("a@contoh.test", Some("https://mail.contoh.test")).unwrap();
        assert_eq!(u.as_str(), "https://mail.contoh.test/");
    }

    #[test]
    fn http_hanya_untuk_loopback() {
        assert!(server_url("a@x.test", Some("http://127.0.0.1:8080")).is_ok());
        assert!(server_url("a@x.test", Some("http://mail.x.test")).is_err());
    }

    #[test]
    fn email_tidak_valid_ditolak() {
        for e in ["", "budi", "@x.test", "budi@", "a@x.test/path"] {
            assert!(server_url(e, None).is_err(), "{e}");
        }
    }
}
```

- [ ] **Step 2: Pastikan gagal**: `cargo test --manifest-path src-tauri/Cargo.toml discovery`, Expected: `server_url` tidak ditemukan.

- [ ] **Step 3: Implementasi**

```rust
use url::Url;

pub fn server_url(email: &str, manual: Option<&str>) -> Result<Url, String> {
    let raw = match manual.map(str::trim).filter(|s| !s.is_empty()) {
        Some(m) => m.to_string(),
        None => {
            let (user, domain) = email.trim().split_once('@').ok_or("Alamat email tidak valid")?;
            let ok = !domain.is_empty()
                && domain.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
            if user.is_empty() || !ok {
                return Err("Alamat email tidak valid".into());
            }
            format!("https://{}", domain.to_ascii_lowercase())
        }
    };
    let url = Url::parse(&raw).map_err(|_| "Alamat server tidak valid".to_string())?;
    let loopback = matches!(url.host_str(), Some("127.0.0.1") | Some("[::1]"));
    match url.scheme() {
        "https" => Ok(url),
        "http" if loopback => Ok(url),
        _ => Err("Server harus memakai HTTPS".into()),
    }
}
```

- [ ] **Step 4: Pastikan lulus**: 4 passed.

- [ ] **Step 5: Commit**

```bash
git add src-tauri && git commit -m "feat: penemuan alamat server" -m "By Luminus (Agent TYO)"
```

---

### Task 5: OAuth dengan PKCE

**Files:** Create: `src-tauri/src/auth/mod.rs`, `src-tauri/src/auth/pkce.rs`, `src-tauri/src/auth/flow.rs`; Modify: `src-tauri/src/lib.rs`

**Produces:**
* `pkce::challenge(verifier: &str) -> String`
* `pkce::random_token() -> String`
* `pkce::authorize_url(endpoint: &str, redirect: &str, state: &str, challenge: &str, login_hint: &str) -> Result<Url, String>`
* `pkce::parse_callback(request_line: &str, state: &str) -> Result<String, String>`
* `flow::login(server: &Url, email: &str, open: impl FnOnce(&str) -> Result<(), String>) -> Result<flow::Tokens, String>`
* `flow::Tokens { access_token: String, refresh_token: Option<String> }`

- [ ] **Step 1: `auth/mod.rs`**

```rust
pub mod flow;
pub mod pkce;
```

- [ ] **Step 2: Test yang gagal** di `auth/pkce.rs` (vektor dari RFC 7636 lampiran B)

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_sesuai_rfc7636() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn url_authorize_lengkap() {
        let u = authorize_url("https://s.test/login", "http://127.0.0.1:5000/callback", "st", "ch", "a@s.test").unwrap();
        let q: std::collections::HashMap<_, _> = u.query_pairs().into_owned().collect();
        assert_eq!(q["response_type"], "code");
        assert_eq!(q["client_id"], "lettra");
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["scope"], "urn:ietf:params:oauth:scope:mail");
        assert_eq!(q["redirect_uri"], "http://127.0.0.1:5000/callback");
    }

    #[test]
    fn callback_memeriksa_state() {
        let line = "GET /callback?code=abc&state=st HTTP/1.1";
        assert_eq!(parse_callback(line, "st").unwrap(), "abc");
        assert!(parse_callback(line, "lain").is_err());
        assert!(parse_callback("GET /callback?error=access_denied&state=st HTTP/1.1", "st").is_err());
        assert!(parse_callback("GET /favicon.ico HTTP/1.1", "st").is_err());
    }
}
```

- [ ] **Step 3: Pastikan gagal**: `cargo test --manifest-path src-tauri/Cargo.toml pkce`

- [ ] **Step 4: Implementasi `auth/pkce.rs`**

```rust
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use sha2::{Digest, Sha256};
use url::Url;

pub const CLIENT_ID: &str = "lettra";
pub const SCOPE: &str = "urn:ietf:params:oauth:scope:mail";

pub fn random_token() -> String {
    B64.encode(rand::random::<[u8; 32]>())
}

pub fn challenge(verifier: &str) -> String {
    B64.encode(Sha256::digest(verifier.as_bytes()))
}

pub fn authorize_url(endpoint: &str, redirect: &str, state: &str, challenge: &str, login_hint: &str) -> Result<Url, String> {
    Url::parse_with_params(
        endpoint,
        [
            ("response_type", "code"),
            ("client_id", CLIENT_ID),
            ("redirect_uri", redirect),
            ("scope", SCOPE),
            ("state", state),
            ("code_challenge", challenge),
            ("code_challenge_method", "S256"),
            ("login_hint", login_hint),
        ],
    )
    .map_err(|e| e.to_string())
}

pub fn parse_callback(request_line: &str, state: &str) -> Result<String, String> {
    let path = request_line.split_whitespace().nth(1).ok_or("Permintaan tidak valid")?;
    let url = Url::parse("http://127.0.0.1").and_then(|b| b.join(path)).map_err(|e| e.to_string())?;
    if url.path() != "/callback" {
        return Err("Bukan callback".into());
    }
    let get = |k: &str| url.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
    if get("state").as_deref() != Some(state) {
        return Err("State tidak cocok".into());
    }
    if let Some(e) = get("error") {
        return Err(format!("Login ditolak: {e}"));
    }
    get("code").ok_or_else(|| "Kode login tidak ada".into())
}
```

- [ ] **Step 5: Implementasi `auth/flow.rs`**

```rust
use super::pkce;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use url::Url;

#[derive(serde::Deserialize)]
struct Metadata {
    authorization_endpoint: String,
    token_endpoint: String,
}

#[derive(serde::Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
}

pub async fn login(
    server: &Url,
    email: &str,
    open: impl FnOnce(&str) -> Result<(), String>,
) -> Result<Tokens, String> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let meta_url = server.join("/.well-known/oauth-authorization-server").map_err(|e| e.to_string())?;
    let meta: Metadata = http
        .get(meta_url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Server tidak bisa dihubungi: {e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    // Token hanya boleh dikirim lewat HTTPS atau loopback.
    for u in [&meta.authorization_endpoint, &meta.token_endpoint] {
        crate::discovery::server_url("", Some(u))?;
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let verifier = pkce::random_token();
    let state = pkce::random_token();
    let url = pkce::authorize_url(&meta.authorization_endpoint, &redirect, &state, &pkce::challenge(&verifier), email)?;
    open(url.as_str())?;

    let code = tokio::time::timeout(Duration::from_secs(300), wait_code(&listener, &state))
        .await
        .map_err(|_| "Login kelamaan, coba lagi".to_string())??;

    http.post(&meta.token_endpoint)
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", pkce::CLIENT_ID),
            ("code", code.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Gagal menukar kode login: {e}"))?
        .json()
        .await
        .map_err(|e| e.to_string())
}

async fn wait_code(listener: &TcpListener, state: &str) -> Result<String, String> {
    loop {
        let (mut stream, _) = listener.accept().await.map_err(|e| e.to_string())?;
        let mut line = String::new();
        BufReader::new(&mut stream).read_line(&mut line).await.map_err(|e| e.to_string())?;
        let result = pkce::parse_callback(&line, state);
        let body = if result.is_ok() { "Login berhasil. Kembali ke Lettra." } else { "Permintaan ditolak." };
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(reply.as_bytes()).await;
        // Permintaan asing atau state salah diabaikan, tetap menunggu.
        if let Ok(code) = result {
            return Ok(code);
        }
    }
}
```

- [ ] **Step 6: Pastikan lulus**: `cargo test --manifest-path src-tauri/Cargo.toml pkce`, Expected: 3 passed.

- [ ] **Step 7: Commit**

```bash
git add src-tauri && git commit -m "feat: login OAuth dengan PKCE" -m "By Luminus (Agent TYO)"
```

---

### Task 6: Simpan token di keychain

**Files:** Create: `src-tauri/src/auth/token_store.rs`; Modify: `src-tauri/src/auth/mod.rs` (tambah `pub mod token_store;`)

**Produces:** `token_store::save(email: &str, refresh_token: &str) -> Result<(), String>`, `token_store::load(email: &str) -> Result<Option<String>, String>`, `token_store::delete(email: &str) -> Result<(), String>`

- [ ] **Step 1: Test dan implementasi**

```rust
use keyring::{Entry, Error};

const SERVICE: &str = "id.co.excellent.lettra";

fn entry(email: &str) -> Result<Entry, String> {
    Entry::new(SERVICE, email).map_err(|e| e.to_string())
}

pub fn save(email: &str, refresh_token: &str) -> Result<(), String> {
    entry(email)?.set_password(refresh_token).map_err(|e| e.to_string())
}

pub fn load(email: &str) -> Result<Option<String>, String> {
    match entry(email)?.get_password() {
        Ok(v) => Ok(Some(v)),
        Err(Error::NoEntry) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

pub fn delete(email: &str) -> Result<(), String> {
    match entry(email)?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "menulis ke keychain OS"]
    fn simpan_baca_hapus() {
        let email = "uji-keychain@lettra.test";
        save(email, "nilai-uji").unwrap();
        assert_eq!(load(email).unwrap().as_deref(), Some("nilai-uji"));
        delete(email).unwrap();
        assert_eq!(load(email).unwrap(), None);
    }
}
```

- [ ] **Step 2: Jalankan**: `cargo test --manifest-path src-tauri/Cargo.toml token_store -- --ignored`, Expected: 1 passed. Batas panjang Windows Credential Manager harus dicek di Task 9 dengan token asli.

- [ ] **Step 3: Commit**

```bash
git add src-tauri && git commit -m "feat: simpan refresh token di keychain" -m "By Luminus (Agent TYO)"
```

---

### Task 7: Daftar folder lewat JMAP

**Files:** Create: `src-tauri/src/jmap.rs`; Modify: `src-tauri/src/lib.rs`

**Consumes:** `url::Url` dari Task 4, access token dari Task 5.
**Produces:** `jmap::Folder { id, name, role: Option<String>, unread: usize }`, `jmap::list_folders(server: &Url, access_token: &str) -> Result<Vec<Folder>, String>`

- [ ] **Step 1: Implementasi dan test integrasi**

```rust
use jmap_client::client::{Client, Credentials};
use jmap_client::mailbox::Role;
use url::Url;

#[derive(serde::Serialize, Debug)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub role: Option<String>,
    pub unread: usize,
}

fn role_name(role: Role) -> Option<String> {
    match role {
        Role::None => None,
        Role::Other(s) => Some(s),
        r => Some(format!("{r:?}").to_ascii_lowercase()),
    }
}

pub async fn list_folders(server: &Url, access_token: &str) -> Result<Vec<Folder>, String> {
    let host = server.host_str().ok_or("Alamat server tidak valid")?.to_string();
    let client = Client::new()
        .credentials(Credentials::bearer(access_token))
        .follow_redirects([host])
        .connect(server.as_str().trim_end_matches('/'))
        .await
        .map_err(|e| format!("Gagal tersambung: {e}"))?;
    let mut request = client.build();
    request.get_mailbox();
    let mut response = request.send_get_mailbox().await.map_err(|e| e.to_string())?;
    Ok(response
        .take_list()
        .into_iter()
        .map(|m| Folder {
            id: m.id().unwrap_or_default().to_string(),
            name: m.name().unwrap_or_default().to_string(),
            role: role_name(m.role()),
            unread: m.unread_emails(),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "butuh Stalwart lokal dan LETTRA_TEST_TOKEN"]
    async fn akun_uji_punya_inbox() {
        let token = std::env::var("LETTRA_TEST_TOKEN").expect("set LETTRA_TEST_TOKEN");
        let server = Url::parse("http://127.0.0.1:8080").unwrap();
        let folders = list_folders(&server, &token).await.unwrap();
        assert!(folders.iter().any(|f| f.role.as_deref() == Some("inbox")), "{folders:?}");
    }
}
```

- [ ] **Step 2: Pastikan terkompilasi**: `cargo test --manifest-path src-tauri/Cargo.toml`, Expected: semua lulus, test integrasi `ignored`. Verifikasi nyata dilakukan lewat aplikasi di Task 8.

- [ ] **Step 3: Commit**

```bash
git add src-tauri && git commit -m "feat: daftar folder lewat JMAP" -m "By Luminus (Agent TYO)"
```

---

### Task 8: Sambungkan ke antarmuka

**Files:** Create: `src-tauri/src/commands.rs`, `src/MailFrame.tsx`; Modify: `src-tauri/src/lib.rs`, `src/App.tsx`

**Produces:** perintah Tauri `login(email, server)` mengembalikan `Folder[]`, dan `preview_html(html, allowRemote)` mengembalikan `string`.

- [ ] **Step 1: Plugin pembuka URL** sudah ada di template (`tauri-plugin-opener`). Pastikan dengan `grep opener src-tauri/Cargo.toml`.

- [ ] **Step 2: `commands.rs`**

```rust
use crate::{auth, discovery, jmap, sanitize};
use tauri_plugin_opener::OpenerExt;

#[tauri::command]
pub async fn login(app: tauri::AppHandle, email: String, server: Option<String>) -> Result<Vec<jmap::Folder>, String> {
    let url = discovery::server_url(&email, server.as_deref())?;
    let tokens = auth::flow::login(&url, &email, |link| {
        app.opener().open_url(link, None::<&str>).map_err(|e| e.to_string())
    })
    .await?;
    if let Some(refresh) = &tokens.refresh_token {
        auth::token_store::save(&email, refresh)?;
    }
    jmap::list_folders(&url, &tokens.access_token).await
}

#[tauri::command]
pub fn preview_html(html: String, allow_remote: bool) -> String {
    sanitize::clean(&html, allow_remote)
}
```

- [ ] **Step 3: `lib.rs`** (ganti isinya, hapus perintah `greet`)

```rust
mod auth;
mod commands;
mod discovery;
mod jmap;
mod sanitize;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![commands::login, commands::preview_html])
        .run(tauri::generate_context!())
        .expect("gagal menjalankan Lettra");
}
```

- [ ] **Step 4: `src/MailFrame.tsx`**

```tsx
export function MailFrame({ html, allowRemote }: { html: string; allowRemote: boolean }) {
  const img = allowRemote ? "data: https:" : "data:";
  const doc = `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src ${img}">${html}`;
  return <iframe title="Isi email" sandbox="" srcDoc={doc} style={{ width: "100%", height: 320, border: 0, background: "#fff" }} />;
}
```

- [ ] **Step 5: `src/App.tsx`** (ganti isinya)

```tsx
import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { MailFrame } from "./MailFrame";

type Folder = { id: string; name: string; role: string | null; unread: number };

const SAMPLE = `<p style="color:#0a5">Halo dari <b>email uji</b></p><script>document.body.innerHTML="BOCOR"</script><img src="https://picsum.photos/80" alt="gambar luar"><p><a href="https://example.com">tautan</a></p>`;

export default function App() {
  const [email, setEmail] = useState("uji@lettra.test");
  const [server, setServer] = useState("http://127.0.0.1:8080");
  const [folders, setFolders] = useState<Folder[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [html, setHtml] = useState("");
  const [remote, setRemote] = useState(false);

  async function login() {
    setBusy(true);
    setError("");
    try {
      setFolders(await invoke<Folder[]>("login", { email, server }));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function preview(allowRemote: boolean) {
    setRemote(allowRemote);
    setHtml(await invoke<string>("preview_html", { html: SAMPLE, allowRemote }));
  }

  return (
    <main style={{ padding: 24, fontFamily: "system-ui" }}>
      <h1>Lettra</h1>
      <input value={email} onChange={(e) => setEmail(e.target.value)} aria-label="Email" />
      <input value={server} onChange={(e) => setServer(e.target.value)} aria-label="Server" />
      <button onClick={login} disabled={busy}>{busy ? "Menunggu login di browser" : "Masuk"}</button>
      {error && <p role="alert">{error}</p>}
      <ul>{folders.map((f) => <li key={f.id}>{f.name} ({f.unread})</li>)}</ul>
      <button onClick={() => preview(false)}>Tampilkan email uji</button>
      <button onClick={() => preview(true)}>Izinkan gambar luar</button>
      {html && <MailFrame html={html} allowRemote={remote} />}
    </main>
  );
}
```

- [ ] **Step 6: Verifikasi manual**: `pnpm tauri dev`

Expected:
1. "Masuk" membuka browser, setelah login daftar folder tampil termasuk Inbox.
2. "Tampilkan email uji": teks hijau tampil, tidak ada tulisan "BOCOR", gambar luar tidak dimuat.
3. "Izinkan gambar luar": gambar tampil.
4. Item `id.co.excellent.lettra` ada di Keychain.

Password diketik pengguna sendiri di browser.

- [ ] **Step 7: Commit**

```bash
git add src src-tauri && git commit -m "feat: bukti konsep login, folder, dan isi email" -m "By Luminus (Agent TYO)"
```

---

### Task 9: Build Windows dan macOS, catat temuan

**Files:** Create: `.github/workflows/build.yml`, `docs/temuan-rencana-1.md`

- [ ] **Step 1: Workflow**

```yaml
name: build
on:
  push:
    branches: [main, "feat/**"]
  pull_request:
jobs:
  build:
    strategy:
      fail-fast: false
      matrix:
        os: [macos-latest, windows-latest]
    runs-on: ${{ matrix.os }}
    steps:
      - uses: actions/checkout@v4
      - uses: pnpm/action-setup@v4
        with: { version: 10 }
      - uses: actions/setup-node@v4
        with: { node-version: 22, cache: pnpm }
      - uses: dtolnay/rust-toolchain@stable
      - run: pnpm install --frozen-lockfile
      - run: pnpm build
      - run: cargo test --manifest-path src-tauri/Cargo.toml
      - run: pnpm tauri build --debug
      - uses: actions/upload-artifact@v4
        with:
          name: lettra-${{ matrix.os }}
          path: |
            src-tauri/target/debug/bundle/**/*.dmg
            src-tauri/target/debug/bundle/**/*.msi
            src-tauri/target/debug/bundle/**/*.exe
```

Repo private: menit runner macOS dan Windows dihitung berlipat. Workflow baru berjalan setelah push, jadi **minta izin pengguna sebelum push**.

- [ ] **Step 2: `docs/temuan-rencana-1.md`** diisi dengan hasil nyata untuk tiap pertanyaan:

1. Apakah `jmap-client` 0.4.5 cocok dengan versi Stalwart yang dipakai (tulis versinya)?
2. Apakah OAuth loopback jalan, dan apakah refresh token diberikan?
3. Apakah email uji tampil sama dan aman di macOS dan Windows?
4. Apakah token muat di Windows Credential Manager?

Yang belum diuji ditulis "belum diuji", bukan dianggap lulus. Uji Windows butuh mesin Windows milik pengguna.

- [ ] **Step 3: Commit**

```bash
git add .github docs && git commit -m "ci: build Windows dan macOS, temuan rencana 1" -m "By Luminus (Agent TYO)"
```
