# Lettra v1, Rencana 2: Store dan Sync

Spec: `docs/superpowers/specs/2026-12-01-lettra-v1-design.md`. Dikerjakan langsung (inline), test dulu untuk logika Rust.

**Goal:** Email asli dari Stalwart tampil di antarmuka, tersimpan di SQLite, dan tetap ada setelah aplikasi dibuka ulang.

## Global Constraints

Sama dengan rencana 1. Commit diakhiri `By Luminus (Agent TYO)`, tanpa push.

## Berkas

| Berkas | Tugas |
|---|---|
| `src-tauri/src/store.rs` | Skema SQLite dan query |
| `src-tauri/src/jmap.rs` | Sesi, panggilan, unduh blob |
| `src-tauri/src/sync.rs` | Sync awal, perubahan, email lama, isi, cari |
| `src-tauri/src/account.rs` | Akun tersimpan, refresh token, push |
| `src-tauri/src/commands.rs` | Perintah Tauri |
| `src/data/live.ts`, `src/ui/*` | Data asli di antarmuka |
| `dev/seed.py` | Email contoh untuk akun uji |

## Task

1. Store: tabel `mailboxes`, `emails`, `email_mailbox`, `bodies`, `meta`.
2. Sync: state diambil sebelum query supaya tidak ada perubahan yang terlewat; email 30 hari terakhir; `Email/changes`; ulang penuh saat `cannotCalculateChanges`.
3. Akun: refresh token di keychain (diputar ulang oleh server), akun terakhir di berkas lokal, EventSource dengan cek berkala 5 menit.
4. Antarmuka: aksi yang belum tersimpan ke server dinonaktifkan di mode asli.
5. Verifikasi ke Stalwart lokal.

## Di luar rencana 2

Kirim, balas, tandai, pindah, hapus, arsip, antrean offline, notifikasi, gambar `cid:`.

## Penyimpangan dari spec

* Folder diambil penuh tiap sync (`Mailbox/get`), bukan `Mailbox/changes`. Jumlahnya kecil.
* Daftar per email, belum per percakapan. Dikerjakan bersama rencana 3.
