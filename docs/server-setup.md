# Menyiapkan server untuk Lettra

[English](server-setup.en.md)

Panduan untuk administrator server email. Lettra berbicara ke server lewat JMAP dan masuk lewat OAuth 2.0 di browser, jadi pengguna tidak perlu mengatur IMAP, SMTP, atau mengetik password di aplikasi.

Panduan ini ditulis untuk [Stalwart](https://stalw.art). Diuji dengan Stalwart 1.2.2 di mesin lokal (HTTP ke `127.0.0.1`), dan login OAuth sampai membaca email sudah berhasil di satu server Stalwart publik lewat HTTPS. Server JMAP lain belum diuji.

## Yang dibutuhkan

| Kebutuhan | Keterangan |
|---|---|
| JMAP Mail dan Submission | Aktif secara bawaan di Stalwart |
| HTTPS dengan sertifikat valid | Lettra menolak HTTP dan sertifikat yang tidak dipercaya. Pengecualian hanya untuk alamat `127.0.0.1` saat development |
| Server OAuth | Authorization code dengan PKCE (`S256`) dan refresh token |
| OAuth client `lettra` | Langkah di bawah |
| Alamat publik yang benar | Hostname server harus alamat yang bisa dijangkau pengguna, lihat bagian "Alamat yang diumumkan" |

## 1. Daftarkan OAuth client

Lettra memakai client publik (tanpa secret) dengan nilai berikut.

| Isian | Nilai |
|---|---|
| Client ID | `lettra` |
| Jenis | Publik, tanpa client secret |
| Grant | Authorization code dan refresh token |
| Redirect URI | `http://127.0.0.1/callback` |
| Scope | `mail` (`urn:ietf:params:oauth:scope:mail`), ditambah `contacts` dan `calendars` kalau server menyediakannya |

Redirect memakai alamat loopback karena aplikasi membuka port acak di komputer pengguna untuk menerima hasil login. Stalwart mencocokkan port apa pun untuk alamat loopback, jadi cukup satu entri tanpa port.

### Lewat stalwart-cli

```bash
stalwart-cli --url https://mail.contoh.co.id create OAuthClient --json '{
  "clientId": "lettra",
  "description": "Lettra desktop",
  "redirectUris": {"http://127.0.0.1/callback": true},
  "scopes": {"mail": true},
  "grantTypes": {"authorizationCode": true, "refreshToken": true}
}'
```

Lettra selalu meminta `mail`. Lettra juga meminta `urn:ietf:params:oauth:scope:contacts` dan `urn:ietf:params:oauth:scope:calendars` kalau server mencantumkannya di `scopes_supported`. Kalau begitu, izinkan juga dua scope itu untuk client ini. Tanpa itu, kontak dan kalender tidak muncul.

### Lewat WebUI

Management, Directory, OAuth Clients, tambah client dengan nilai di tabel.

Kalau client belum didaftarkan, server menolak login.

### Nama yang tampil saat login

Stalwart menampilkan nama client di halaman persetujuan ("Authorize access"). Kalau nama atau description kosong, yang tampil "Unnamed application". Login tetap jalan, tapi isi kolom itu dengan `Lettra` supaya pengguna tahu aplikasi mana yang meminta akses.

### Kalau muncul "The redirect_uri parameter is missing or does not match"

Redirect URI yang terdaftar tidak cocok dengan yang dikirim Lettra (`http://127.0.0.1:<port>/callback`). Periksa penulisannya:

- harus `127.0.0.1`, bukan `localhost`
- harus `http`, bukan `https`
- tanpa garis miring di akhir dan tanpa spasi
- tanpa port

Nilai yang dikirim Lettra bisa dilihat di parameter `redirect_uri` pada address bar halaman error itu. Di server publik yang sudah dicoba, entri tanpa port diterima untuk port acak yang dipakai Lettra.

## 2. Alamat yang diumumkan server

Server mengumumkan alamat login, token, dan API JMAP dalam dokumen discovery. Lettra memakai alamat itu apa adanya, dan **menolak yang bukan HTTPS**.

Periksa bahwa alamat yang diumumkan bisa dijangkau dari luar:

```bash
curl -s https://mail.contoh.co.id/.well-known/oauth-authorization-server
curl -s -u user@contoh.co.id https://mail.contoh.co.id/jmap/session
```

Isi `issuer`, `token_endpoint`, `authorization_endpoint`, dan `apiUrl` harus berupa `https://mail.contoh.co.id/...`, bukan nama internal seperti nama container atau IP privat. Kalau salah, atur hostname server (`defaultHostname`) ke alamat publik.

## 3. Penemuan otomatis (opsional)

Pengguna cukup mengetik alamat email. Lettra mencari server dengan urutan:

1. Isian server manual, kalau pengguna mengisinya
2. Record DNS SRV `_jmap._tcp.<domain>`
3. `https://<domain>`

Tanpa SRV, server harus bisa dijangkau di `https://<domain email>`. Kalau server ada di nama lain, tambahkan SRV:

```
_jmap._tcp.contoh.co.id.  3600  IN  SRV  0 1 443 mail.contoh.co.id.
```

Hasil SRV tetap wajib HTTPS. Target `.` (layanan dinonaktifkan) diabaikan.

## 4. Cek dari sisi pengguna

1. Buka Lettra, masukkan alamat email.
2. Browser terbuka ke halaman login server. Masuk, lalu pilih **Allow**.
3. Lettra menampilkan kotak masuk.

## Masalah umum

| Gejala | Penyebab | Perbaikan |
|---|---|---|
| Login ditolak sebelum halaman masuk muncul | OAuth client belum dibuat, atau ID bukan `lettra` | Langkah 1 |
| `invalid_redirect_uri` | Redirect URI salah, atau memakai `localhost` | Pakai persis `http://127.0.0.1/callback` |
| "Server harus memakai HTTPS" | Alamat yang diumumkan bukan HTTPS | Langkah 2 |
| "Server tidak bisa dihubungi" | Hostname tidak terjangkau, atau sertifikat tidak dipercaya | Pasang sertifikat dari CA publik, periksa DNS |
| Login berhasil tapi kotak masuk gagal | Scope `mail` tidak diberikan | Tambahkan scope di OAuth client |
| Login berakhir setelah beberapa waktu | Refresh token kedaluwarsa atau dicabut | Masuk lagi. Atur masa berlaku refresh token di OIDC provider |
| Kontak atau Kalender tidak ada | Server tidak menyediakan JMAP Contacts dan Calendars, atau scope itu tidak diberikan | Tambahkan scope `contacts` dan `calendars` di OAuth client, lalu keluar dan masuk lagi |
| Email baru tidak muncul otomatis | Push (EventSource) diblokir proxy | Nonaktifkan buffering untuk `/jmap/eventsource`. Lettra tetap mencari email baru sekitar semenit sekali |
| Lampiran atau email besar gagal | Batas ukuran di server atau reverse proxy | Naikkan batas unggah di reverse proxy |

## Catatan keamanan

* Token tidak pernah masuk ke tampilan aplikasi. Refresh token disimpan di Keychain (macOS), Credential Manager (Windows), atau Secret Service (Linux).
* Setiap perangkat meminta persetujuan sendiri. Pengguna bisa mencabut akses dari daftar OAuth grants di server.
* Rotasi refresh token didukung: Lettra menyimpan token baru tiap kali menukar.
