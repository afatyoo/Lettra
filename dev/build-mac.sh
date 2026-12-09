#!/usr/bin/env bash
# Build Lettra untuk macOS lalu tanda tangani dengan sertifikat lokal tetap, supaya macOS
# tidak menganggap tiap build sebagai aplikasi baru (izin Keychain tidak diminta ulang).
# Sertifikat "Lettra Local Signing" dibuat sekali di Keychain login. Lihat dev/README.md.
set -euo pipefail
cd "$(dirname "$0")/.."
IDENTITY="${LETTRA_SIGN_IDENTITY:-Lettra Local Signing}"
APP="src-tauri/target/debug/bundle/macos/lettra.app"

# Paket pembaruan bertanda tangan hanya dibuat kalau kunci updater ada di komputer ini.
KEY="$HOME/.tauri/lettra-updater.key"
if [ -f "$KEY" ]; then
  export TAURI_SIGNING_PRIVATE_KEY="$(cat "$KEY")" TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""
  pnpm tauri build --debug --bundles app
else
  pnpm tauri build --debug --bundles app --config '{"bundle":{"createUpdaterArtifacts":false}}'
fi
codesign --force --deep --options runtime --sign "$IDENTITY" "$APP"
codesign -dv "$APP" 2>&1 | grep -E 'Identifier|Signature'
echo "Siap: $APP"
