#!/usr/bin/env bash
# Jalankan tes ke server sungguhan (pim_live_tests.rs) di Stalwart sekali pakai.
# Server dibuat kosong, disiapkan lewat API, lalu dibuang lagi. Data dan server uji lain tidak tersentuh.
# Butuh docker, python3, openssl. Argumen diteruskan ke cargo test, boleh beberapa nama: dev/live-tests.sh pim_live_imap _ews
set -euo pipefail
cd "$(dirname "$0")/.."

IMAGE="${LETTRA_LIVE_IMAGE:-stalwartlabs/stalwart@sha256:387e8b7a1ff8b51356c67b7f9df2e4832d6f9015ed17237324a5d0207619028a}" # v1.3.2
NAME="lettra-live-$$"
HTTP="${LETTRA_LIVE_HTTP_PORT:-18080}"
IMAPS="${LETTRA_LIVE_IMAPS_PORT:-11993}"
SMTPS="${LETTRA_LIVE_SMTPS_PORT:-11465}"
POP3S="${LETTRA_LIVE_POP3S_PORT:-11995}"
SIEVE="${LETTRA_LIVE_SIEVE_PORT:-14190}"
ADMIN_PASS="$(openssl rand -hex 16)"
export LETTRA_LIVE_USER="uji@lettra.test" LETTRA_LIVE_GUEST="tamu@lettra.test" LETTRA_LIVE_PASS="$(openssl rand -hex 16)"
export LETTRA_LIVE_HTTP_PORT="$HTTP" LETTRA_LIVE_IMAPS_PORT="$IMAPS" LETTRA_LIVE_SMTPS_PORT="$SMTPS" LETTRA_LIVE_POP3S_PORT="$POP3S" LETTRA_LIVE_SIEVE_PORT="$SIEVE"

# Kompilasi dulu, supaya batas waktu di bawah hanya menghitung tesnya.
cargo test --manifest-path src-tauri/Cargo.toml --lib --no-run

finish() {
  code=$?
  if [ "$code" -ne 0 ]; then
    echo "--- log server" >&2
    docker logs "$NAME" 2>&1 | grep -E "WARN|ERROR" | tail -30 >&2 || true
  fi
  docker rm -f -v "$NAME" >/dev/null 2>&1 || true
  exit "$code"
}
trap finish EXIT

docker run -d --name "$NAME" --init -e STALWART_RECOVERY_ADMIN="admin:$ADMIN_PASS" \
  -p "127.0.0.1:$HTTP:8080" -p "127.0.0.1:$IMAPS:993" -p "127.0.0.1:$SMTPS:465" -p "127.0.0.1:$POP3S:995" -p "127.0.0.1:$SIEVE:4190" "$IMAGE" >/dev/null

setup() { ADMIN_PASS="$ADMIN_PASS" python3 dev/live_setup.py "http://127.0.0.1:$HTTP" "$1"; }
setup bootstrap
docker restart -t 5 "$NAME" >/dev/null
setup account

# Sertifikat server buatan sendiri, dipercaya lewat pin. Port IMAP bisa siap sedikit setelah HTTP.
for _ in $(seq 1 30); do
  LETTRA_LIVE_CERT="$( (openssl s_client -connect "127.0.0.1:$IMAPS" </dev/null 2>/dev/null | openssl x509 -outform DER 2>/dev/null | base64 | tr -d '\n') || true)"
  [ -n "$LETTRA_LIVE_CERT" ] && break
  sleep 1
done
[ -n "$LETTRA_LIVE_CERT" ] || { echo "IMAP tidak siap" >&2; exit 1; }
export LETTRA_LIVE_CERT

# Satu per satu: semua tes memakai akun yang sama. Hasil dicetak saat itu juga dengan detik ke berapa,
# supaya pesan gagal dan tes yang lambat tetap terlihat kalau batas waktunya habis.
[ $# -gt 0 ] || set -- pim_live
python3 -u - "$@" <<'PY'
import os, signal, subprocess, sys, threading, time
LIMIT = int(os.environ.get("LETTRA_LIVE_TIMEOUT", "900"))
cmd = ["cargo", "test", "--manifest-path", "src-tauri/Cargo.toml", "--lib", "--", *sys.argv[1:], "--ignored", "--test-threads=1", "--nocapture"]
start, late, empty = time.monotonic(), [], False
p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace", start_new_session=True)
def stop():
    late.append(True)
    os.killpg(p.pid, signal.SIGKILL)
timer = threading.Timer(LIMIT, stop)
timer.start()
for line in p.stdout:
    empty = empty or "test result: ok. 0 passed" in line
    print(f"[{time.monotonic() - start:4.0f}s] {line}", end="")
code = p.wait()
timer.cancel()
if late:
    sys.exit(f"Tes belum selesai setelah {LIMIT} detik")
# Nama tes yang berubah tidak boleh membuat pemeriksaan ini lolos tanpa menjalankan apa pun.
if code == 0 and empty:
    sys.exit("Tidak ada tes yang berjalan")
sys.exit(code)
PY
