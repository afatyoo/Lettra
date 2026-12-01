# Lettra v1: desain

Tanggal: 1 Desember 2026
Status: menunggu review

## 1. Tujuan

Lettra adalah aplikasi email desktop untuk pelanggan cluster Stalwart. Aplikasi berjalan di Windows dan macOS dan berbicara ke server hanya lewat JMAP.

thunderbird-jmap dipakai sebagai acuan daftar fitur. Kode dan tampilannya tidak disalin.

Versi pertama dianggap berhasil kalau pelanggan bisa memasukkan akunnya, membaca dan mengirim email sehari hari, dan tidak kehilangan email saat koneksi atau node server bermasalah.

## 2. Cakupan

### Masuk v1

* Satu akun per aplikasi
* Login OAuth, alamat server ditemukan otomatis
* Folder: Kotak Masuk, Terkirim, Draft, Arsip, Junk, Sampah, dan folder buatan pengguna
* Daftar email per percakapan, dikelompokkan per tanggal, dengan filter Semua dan Belum dibaca
* Baca email, lampiran (unduh dan buka)
* Tulis, balas, balas semua, teruskan, lampirkan berkas, simpan draft otomatis
* Teks berformat dasar: tebal, miring, daftar, tautan
* Saran alamat penerima dari email yang pernah ada di cache
* Tandai dibaca atau belum, bendera, pindah folder, arsip, hapus
* Pencarian di server
* Notifikasi email baru
* Cache offline dan antrean aksi
* Mode terang dan gelap mengikuti OS
* Antarmuka Bahasa Indonesia, teks disimpan terpisah supaya bahasa lain mudah ditambah

### Tidak masuk v1

Kontak, kalender, berkas, filter Sieve, balasan cuti, kuota, tanda tangan email, multi akun, shared mailbox, kelola folder (buat, ganti nama, hapus), enkripsi PGP atau S/MIME, asisten AI, Linux, dan mobile.

Cluster Stalwart adalah proyek terpisah. Dari sisi aplikasi hanya ada satu alamat server.

## 3. Arsitektur

Tauri 2. Antarmuka React dan TypeScript. Inti aplikasi Rust.

```
React (UI)
   |  perintah dan event Tauri
Rust core
   +-- auth    : cari server, OAuth, token di keychain
   +-- jmap    : komunikasi ke Stalwart (crate jmap-client)
   +-- store   : SQLite, cache dan antrean
   +-- sync    : tarik perubahan, push
   +-- notify  : notifikasi OS
   |  HTTPS
Stalwart
```

| Modul | Tugas | Bergantung pada |
|---|---|---|
| auth | Penemuan server, login, perbarui token | keychain OS, HTTPS |
| jmap | Panggilan JMAP, batas request server | auth |
| store | Skema, query, migrasi, antrean | SQLite |
| sync | Menyamakan store dengan server, menjalankan antrean | jmap, store |
| notify | Notifikasi email baru | sync |
| ui | Tampilan | perintah dan event Tauri saja |

Aturan:

* UI hanya membaca dari store dan tidak pernah memanggil server langsung.
* Pencarian dijalankan Rust core ke server, hasilnya ditulis ke store lalu dibaca UI. Saat offline, pencarian tidak tersedia dan aplikasi memberi tahu pengguna.
* Token tidak pernah dikirim ke webview.
* Perubahan oleh pengguna ditulis ke store dan antrean dulu, lalu dikirim ke server.

## 4. Login

1. Pengguna memasukkan alamat email.
2. Aplikasi mencari server lewat `_jmap._tcp` (SRV) dan `https://<domain>/.well-known/jmap`. Kalau gagal, pengguna bisa mengisi alamat server.
3. Login OAuth 2.0 dengan PKCE di browser bawaan OS, redirect ke `127.0.0.1`.
4. Refresh token disimpan di Keychain (macOS) atau Credential Manager (Windows).

Server perlu mendaftarkan OAuth client `lettra` tanpa client secret. Login password tidak disediakan di v1.

Koneksi wajib HTTPS dengan sertifikat valid. Tidak ada tombol untuk mengabaikan error sertifikat.

## 5. Tampilan

Gaya mengikuti pola umum Outlook. Ikon, warna merek, dan logo Microsoft tidak ditiru.

* Bar atas berwarna: nama Lettra, kotak pencarian di tengah, pengaturan, avatar.
* Rail ikon kiri untuk folder, bisa dilebarkan menjadi daftar folder lengkap.
* Daftar email: tombol Email baru, tab Semua dan Belum dibaca, kelompok tanggal, avatar inisial pengirim.
* Panel baca: toolbar Balas, Balas semua, Teruskan, Arsip, Hapus; subjek; info pengirim; lampiran; isi email utuh. Email lain dalam percakapan dilipat di bawahnya.
* Menulis dan membalas terjadi di panel kanan. Balasan menyertakan kutipan email sebelumnya.
* Shortcut: Ctrl atau Cmd + N email baru, R balas, E arsip, Ctrl atau Cmd + K cari. Shortcut satu huruf tidak aktif saat sedang mengetik.

## 6. Keamanan isi email

* HTML disanitasi di Rust sebelum sampai ke UI.
* Dirender di iframe sandbox tanpa script, dengan Content Security Policy ketat.
* Iframe tidak punya akses ke perintah Tauri.
* Gambar dan sumber dari luar diblokir sampai pengguna mengizinkan.
* Tautan dibuka di browser OS dan alamat aslinya bisa dilihat sebelum diklik.
* Lampiran berisiko (misalnya exe, script, installer) tidak dijalankan dari aplikasi, hanya ditunjukkan di folder.

## 7. Sync

* Login pertama mengambil daftar folder dan email 30 hari terakhir. Email lebih lama diambil saat pengguna scroll.
* Setelah itu hanya perubahan: `Mailbox/changes`, `Email/changes`, `Thread/changes`.
* Push lewat EventSource memicu sync. Kalau push putus, aplikasi cek berkala setiap 5 menit.
* Isi dan lampiran diunduh saat dibuka, lalu disimpan di cache.
* Kirim memakai `Email/set` dan `EmailSubmission/set`.

## 8. Penanganan error

| Kejadian | Perilaku |
|---|---|
| Offline atau node mati | Tampilkan status, coba lagi dengan jeda yang makin panjang |
| Kirim gagal | Email tetap di Kotak Keluar dengan pesan penyebabnya |
| Koneksi putus saat kirim | Cek status di server sebelum mengulang supaya tidak terkirim dobel |
| Token kedaluwarsa | Perbarui otomatis, kalau gagal minta login ulang tanpa menghapus antrean |
| `cannotCalculateChanges` | Sinkron ulang cache, antrean tetap dipertahankan |
| HTTP 429 | Tunggu sesuai permintaan server |
| Aksi antrean ditolak server | Batalkan perubahan lokal dan beri tahu pengguna |

## 9. Testing

* Unit test Rust untuk sync, antrean, store, dan sanitasi HTML.
* Test komponen untuk daftar, panel baca, dan editor.
* Test integrasi ke Stalwart lokal di Docker.
* Test keamanan: email berisi script, pelacak gambar, dan tautan menyamar.
* Test kegagalan: server dimatikan saat kirim dan saat sync.
* GitHub Actions membuat build Windows dan macOS. Uji manual di kedua OS.

## 10. Rilis

Build development tidak ditandatangani. Sebelum diberikan ke pelanggan dibutuhkan akun Apple Developer (tanda tangan dan notarisasi), sertifikat code signing Windows, auto update bertanda tangan, dan pengecekan merek serta domain untuk nama Lettra.

## 11. Risiko yang harus dibuktikan di awal

* Kecocokan `jmap-client` dengan versi Stalwart yang dipakai.
* Alur OAuth Stalwart dengan redirect `127.0.0.1`.
* Perbedaan webview Windows dan macOS saat menampilkan HTML email.

Tiga hal ini diuji dulu sebelum membangun antarmuka lengkap.
