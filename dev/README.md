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

`src-tauri/src/pim_live_tests.rs` menguji tugas, catatan, dan kalender lewat JMAP, IMAP, dan EWS. Tes ini menghapus folder Tasks dan Notes milik akunnya, jadi pakai hanya akun uji di server lokal.

- IMAP butuh port 993 kontainer di `127.0.0.1:1993`, dan sertifikatnya (DER, base64) di `LETTRA_LIVE_CERT`.
- EWS mati secara bawaan di Stalwart: nyalakan `Exchange.enable`, lalu jalankan aksi `ReloadSettings`.
- `LETTRA_LIVE_USER=.. LETTRA_LIVE_PASS=.. LETTRA_LIVE_CERT=.. cargo test --lib pim_live -- --ignored --test-threads=1`
