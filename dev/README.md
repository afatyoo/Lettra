# Stalwart lokal

1. `docker compose -f dev/docker-compose.yml up -d`
2. Ambil password sementara: `docker logs lettra-stalwart 2>&1 | grep -A8 'bootstrap mode'`
3. Buka http://127.0.0.1:8080/admin, login `admin`, selesaikan wizard dengan domain `lettra.test`. Simpan password admin permanen yang tampil sekali.
4. `docker compose -f dev/docker-compose.yml restart`
5. Management > Directory: buat akun tes `uji@lettra.test`.
6. Management > Directory > OAuth Clients: client id `lettra`, redirect URI `http://127.0.0.1/callback`, tanpa secret, scope `mail`.
