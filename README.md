# Lettra

Email client desktop untuk macOS dan Windows yang berbicara ke server lewat [JMAP](https://jmap.io). Dikembangkan dan diuji dengan [Stalwart](https://stalw.art).

> **Status: tahap awal.** Belum ada rilis. Jangan dipakai untuk akun email penting.

## Fitur

* Login OAuth 2.0 (PKCE) di browser, refresh token disimpan di Keychain atau Credential Manager
* Cache lokal SQLite, sync perubahan, push lewat EventSource, notifikasi
* Baca, cari, lampiran, percakapan per folder
* Tulis, balas, teruskan dengan format dasar dan lampiran
* Bintang, tandai dibaca, arsip, spam, pindah, hapus
* Antrean untuk aksi dan kirim saat offline
* HTML email disanitasi di Rust dan dirender di iframe tanpa script, gambar luar diblokir secara bawaan
* Mode terang dan gelap

## Belum ada

Kontak, kalender, filter, multi akun, penemuan server lewat SRV, gambar `cid:`, draft di server, installer bertanda tangan, dan auto update. Alur di jendela aplikasi belum diuji menyeluruh, terutama di Windows. Rinciannya di [docs/temuan-rencana-1.md](docs/temuan-rencana-1.md).

## Menjalankan

Butuh Rust 1.91 atau lebih baru, Node 22 atau lebih baru, pnpm, dan [prasyarat Tauri 2](https://tauri.app/start/prerequisites/).

```bash
pnpm install
pnpm tauri dev
```

Untuk melihat tampilannya saja, jalankan `pnpm dev`, buka `http://localhost:1420`, lalu pilih **Lihat dengan data contoh**.

### Kebutuhan server

* JMAP Mail dan Submission, lewat HTTPS dengan sertifikat valid
* OAuth client publik dengan id `lettra`, redirect `http://127.0.0.1/callback`, scope `mail`

### Server uji lokal

Lihat [dev/README.md](dev/README.md). Alamat `127.0.0.1` boleh memakai HTTP, khusus untuk development.

## Test

```bash
cargo test --manifest-path src-tauri/Cargo.toml
```

## Susunan

| Bagian | Isi |
|---|---|
| `src/` | Antarmuka React dan TypeScript |
| `src-tauri/src/` | Inti Rust: auth, jmap, store, sync, ops |
| `dev/` | Stalwart lokal dan email contoh |
| `docs/` | Desain, rencana, dan temuan |

## Lisensi

[MIT](LICENSE)
