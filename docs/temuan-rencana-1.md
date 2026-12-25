# Temuan dan hal yang belum selesai

Diperbarui: 23 Desember 2026

## Keputusan

* **Lapisan JMAP sendiri.** `jmap-client` memakai URL sesi apa adanya, jadi tidak bisa ke server uji yang mengumumkan hostname lain. Lettra memakai lapisan kecil di `src-tauri/src/jmap.rs`.
* **Alamat server lokal.** Untuk server di `127.0.0.1` atau `[::1]`, Lettra memakai alamat itu dan hanya mengambil path dari URL yang diumumkan (`discovery::resolve_advertised`). Server lain wajib HTTPS.
* **Pengaman kirim ganda.** Filter `header: ["Message-ID", ...]` di Stalwart 1.2.2 tidak mengembalikan hasil, jadi Lettra memeriksa isi folder Draft dan Terkirim.
* **Folder Arsip.** Stalwart tidak membuatnya, jadi Lettra membuatnya saat sinkron pertama.

## Perilaku Carbonio dan Zimbra

Diuji ke Carbonio 26.9 dengan `pim_live_tests.rs`.

* Nama berkas acara baru di CalDAV harus sama dengan UID acaranya. UID yang berisi garis miring ditolak.
* Huruf di luar ASCII dalam SEARCH harus dikirim sebagai literal, bukan dalam tanda kutip.
* Label alamat email kontak, misalnya kerja atau pribadi, tidak disimpan server.
* Anggota grup kontak bisa ditulis berulang dalam jawaban server.
* Penyelenggara tidak ditulis sebagai peserta acara.
* ManageSieve (port 4190) tertutup, jadi aturan dan blokir pengirim dijalankan Lettra.
* `QUOTA` diumumkan, tetapi `GETQUOTAROOT INBOX` dijawab tanpa quota root, sehingga pemakaian penyimpanan tidak bisa ditampilkan.
* Menghapus folder memutus koneksi IMAP lain yang sedang membuka folder itu.
* 25 perintah yang sama persis berturut turut membuat koneksi diputus. APPEND dianggap sama bila folder, tanda, dan ukurannya sama.

## Belum selesai

* Installer belum ditandatangani dengan sertifikat Apple atau Windows, dan belum dinotarisasi.
* Alur di jendela aplikasi belum diuji lengkap, terutama di Windows.
* Parameter `iss` di callback login belum dicocokkan dengan metadata server (RFC 9207).
* Aturan email akun Exchange dijalankan Lettra di komputer ini, dan label Lettra di akun itu hanya tersimpan di komputer.
* Microsoft 365 belum didukung karena butuh cara login modern.

## Setup Stalwart lokal

Dilakukan lewat `stalwart-cli` (image `ghcr.io/stalwartlabs/cli`): `update Bootstrap` (domain `lettra.test`, hostname `mail.lettra.test`, tanpa TLS otomatis dan DKIM), restart, `create Account/User`, `create OAuthClient` (`lettra`, redirect `http://127.0.0.1/callback`, scope `mail`, grant authorizationCode dan refreshToken). Password tersimpan di `dev/secrets.local` (diabaikan git).
