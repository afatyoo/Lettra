# Temuan rencana 1

Diperbarui: 1 Desember 2026

## Pertanyaan risiko

| Pertanyaan | Status |
|---|---|
| `jmap-client` 0.4.5 cocok dengan Stalwart 1.2.2? | Tidak dipakai untuk sekarang: library memakai URL sesi apa adanya, jadi tidak bisa ke server dev yang mengumumkan hostname lain. Diganti lapisan JMAP kecil di `jmap.rs` (reqwest). `Mailbox/get` ke Stalwart 1.2.2 lulus |
| OAuth loopback jalan dan refresh token diberikan? | Lulus. Login akun uji, consent, callback, tukar token, refresh token diberikan, 5 folder terbaca (`examples/login_uji.rs`) |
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

## Setup Stalwart lokal

Dilakukan lewat `stalwart-cli` (image `ghcr.io/stalwartlabs/cli`): `update Bootstrap` (domain `lettra.test`, hostname `mail.lettra.test`, tanpa TLS otomatis dan DKIM), restart, `create Account/User`, `create OAuthClient` (`lettra`, redirect `http://127.0.0.1/callback`, scope `mail`, grant authorizationCode dan refreshToken). Password tersimpan di `dev/secrets.local` (diabaikan git).

Setelah setup, Stalwart mengumumkan semua URL sebagai `https://mail.lettra.test`. Keputusan: untuk server di `127.0.0.1` atau `[::1]`, aplikasi memakai alamat server itu dan hanya mengambil path dari URL yang diumumkan (`discovery::resolve_advertised`). Server lain tetap wajib HTTPS. Jalur HTTPS asli diuji nanti di server staging.

## Perlu ditindaklanjuti

* CSP aplikasi (`tauri.conf.json`) masih `null`. Perlu diperketat tanpa memblokir gambar yang diizinkan di iframe, karena iframe `srcdoc` mewarisi CSP induk.
* Spec menyebut crate `jmap-client`. Perlu diputuskan: tetap lapisan sendiri, atau kembali ke `jmap-client` kalau server dev memakai HTTPS asli.
* Parameter `iss` di callback belum dicek terhadap issuer metadata.

## Setelah sync, aksi, dan antarmuka (1 Desember 2026)

Terbukti ke Stalwart 1.2.2 lokal lewat `examples/sync_uji.rs` (Basic auth, tanpa jendela aplikasi): sync awal, isi email, bintang dan tanda dibaca sampai di server, kirim dengan lampiran sampai di inbox, pesan yang sama tidak terkirim dua kali, sync perubahan, pencarian, unduh lampiran, koneksi EventSource.

Temuan:

* Filter `header: ["Message-ID", ...]` tidak mengembalikan hasil. Pengaman kirim ganda memeriksa isi folder Draft dan Terkirim.
* Stalwart tidak membuat folder Arsip. Aplikasi membuatnya saat sync pertama.

Belum diuji: alur di jendela aplikasi dengan akun asli (login, push, notifikasi), build Windows, dan skenario mematikan server saat kirim.

Belum dikerjakan dari spec:

* Penemuan server lewat SRV `_jmap._tcp`
* Gambar tertanam `cid:`
* Kelompok daftar per tanggal (desain baru memakai daftar tanpa judul tanggal)
* Percakapan hanya menggabungkan email di folder yang sama
* Draft disimpan lokal, belum ke folder Draft di server
* Daftar email dibatasi 500 per folder
* Test komponen antarmuka
* Installer bertanda tangan dan auto update (butuh sertifikat)
