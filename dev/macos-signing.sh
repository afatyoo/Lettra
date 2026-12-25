#!/usr/bin/env bash
# Dipakai workflow rilis: teruskan kredensial Apple ke Tauri lewat GITHUB_ENV, atau lewati bila belum ada.
set -euo pipefail

if [ -z "${CERT:-}${CERT_PASSWORD:-}${ID:-}${ID_PASSWORD:-}${TEAM:-}" ]; then
  # Tanda tangan ad hoc. Tanpa ini bundelnya tidak punya identitas, dan macOS menolak permintaan izin notifikasi.
  echo "APPLE_SIGNING_IDENTITY=-" >>"$GITHUB_ENV"
  echo "::notice::Belum ada sertifikat Apple, installer macOS hanya ditandatangani ad hoc"
  exit 0
fi
# Setengah terisi berarti salah atur: berhenti, jangan diam-diam merilis tanpa tanda tangan.
for name in CERT CERT_PASSWORD ID ID_PASSWORD TEAM; do
  [ -n "${!name:-}" ] || { echo "::error::Secret Apple belum lengkap: $name kosong (docs/signing.md)"; exit 1; }
done

put() {
  local mark="end-$RANDOM$RANDOM"
  printf '%s<<%s\n%s\n%s\n' "$1" "$mark" "$2" "$mark" >>"$GITHUB_ENV"
}
put APPLE_CERTIFICATE "$CERT"
put APPLE_CERTIFICATE_PASSWORD "$CERT_PASSWORD"
put APPLE_ID "$ID"
put APPLE_PASSWORD "$ID_PASSWORD"
put APPLE_TEAM_ID "$TEAM"
