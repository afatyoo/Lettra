# Stalwart lokal

1. `docker compose -f dev/docker-compose.yml up -d`
2. Ambil password sementara: `docker logs lettra-stalwart 2>&1 | grep -A8 'bootstrap mode'`
3. Buka http://127.0.0.1:8080/admin, login `admin`, selesaikan wizard dengan domain `lettra.test`. Simpan password admin permanen yang tampil sekali.
4. `docker compose -f dev/docker-compose.yml restart`
5. Management > Directory: buat akun tes `uji@lettra.test`.
6. Management > Directory > OAuth Clients: client id `lettra`, redirect URI `http://127.0.0.1/callback`, tanpa secret, scope `mail`.

## Sudah disetup lewat CLI

Setup di atas sudah dikerjakan lewat `stalwart-cli`, lihat `docs/temuan-rencana-1.md`. Password ada di `dev/secrets.local` (tidak di-commit).

Uji login: `cargo run --manifest-path src-tauri/Cargo.toml --example login_uji -- uji@lettra.test http://127.0.0.1:8080`, lalu buka URL yang dicetak.

## Build macOS tanpa dialog Keychain berulang

Build percobaan yang tidak ditandatangani mendapat tanda tangan sementara yang berubah di setiap build, sehingga macOS meminta izin Keychain lagi setiap kali. Solusi lokal: tanda tangan dengan sertifikat tetap.

1. Buat sertifikat tanda tangan kode di Keychain login, namanya `Lettra Local Signing` (Keychain Access, Certificate Assistant, Create a Certificate, jenis Code Signing, atau lewat `openssl` lalu `security import`).
2. Jalankan `dev/build-mac.sh`. Ganti identitas lewat `LETTRA_SIGN_IDENTITY` kalau namanya berbeda.
3. Saat dialog Keychain pertama kali muncul, pilih **Always Allow**. Setelah itu tidak muncul lagi di build berikutnya.

Ini hanya untuk development di mesin sendiri. Build rilis memakai Developer ID Apple.

## Tes ke server sungguhan

`dev/live-tests.sh` menjalankan `src-tauri/src/pim_live_tests.rs`: tugas, catatan, kalender, dan sinkron email lewat JMAP, IMAP, dan EWS. Skrip ini membuat Stalwart kosong sekali pakai di port 18080 dan 11993, menyiapkannya lewat API, lalu membuangnya lagi. CI menjalankan skrip yang sama di setiap PR.

- Satu tes saja: `dev/live-tests.sh pim_live_imap`
- Lebih cepat: `LETTRA_LIVE_SHARDS=3 dev/live-tests.sh` membagi tesnya ke tiga server yang jalan bersamaan, seperti di CI. Server ke-n memakai port bawaan ditambah 100 per server.
- Versi Stalwart dikunci lewat digest di skrip. Coba versi lain: `LETTRA_LIVE_IMAGE=stalwartlabs/stalwart:v1 dev/live-tests.sh`
- Tes menghapus folder Tasks dan Notes milik akunnya. Kalau dijalankan manual ke server lain, pakai hanya akun uji.
