# Temuan rencana 1

Diperbarui: 1 Desember 2026

## Pertanyaan risiko

| Pertanyaan | Status |
|---|---|
| `jmap-client` 0.4.5 cocok dengan Stalwart 1.2.2? | Belum diuji. Kode terkompilasi |
| OAuth loopback jalan dan refresh token diberikan? | Belum diuji. Metadata OAuth tersedia, PKCE S256 didukung |
| Email uji tampil sama dan aman di macOS dan Windows? | Belum diuji di keduanya |
| Token muat di Windows Credential Manager? | Belum diuji |

## Yang sudah terbukti

* 12 unit test lulus (sanitasi, penemuan server, PKCE, callback).
* Simpan, baca, dan hapus di Keychain macOS lulus.
* Stalwart 1.2.2 mode bootstrap: discovery OAuth di `http://127.0.0.1:8080`, `/.well-known/jmap` mengarah ke `/jmap/session`.
* `pnpm tauri build --debug` menghasilkan `lettra.app`. Pembuatan DMG lokal gagal (`hdiutil: Resource busy`).

## Perbedaan dari rencana

* Koneksi diam ke port callback menahan login. Sudah diperbaiki, ada test.
* Rust 1.91 membuat crate `tauri` tertahan di 2.12, jadi `@tauri-apps/api` dipatok `~2.12.0`.

## Perlu ditindaklanjuti

* CSP aplikasi (`tauri.conf.json`) masih `null`. Perlu diperketat tanpa memblokir gambar yang diizinkan di iframe, karena iframe `srcdoc` mewarisi CSP induk.
* Setelah wizard, cek apakah URL di sesi JMAP tetap `127.0.0.1:8080` atau berubah ke hostname server.
