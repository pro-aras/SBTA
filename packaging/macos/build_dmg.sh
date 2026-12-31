#!/usr/bin/env bash
set -euo pipefail

# Build a native macOS SBTA.app bundle and drag-to-Applications .dmg installer.
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "${SCRIPT_DIR}/../.." && pwd)"
VERSION="$(awk -F'"' '/^version *= *"/ {print $2; exit}' "${REPO}/Cargo.toml")"
ARCH="${1:-$(uname -m)}"
BIN_PATH="${2:-${REPO}/target/release/sbta-live}"
OUT_DIR="${REPO}/target/downloads"
mkdir -p "$OUT_DIR"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

APP_BUNDLE="${STAGE}/SBTA.app"
mkdir -p "${APP_BUNDLE}/Contents/MacOS" "${APP_BUNDLE}/Contents/Resources"

install -m 0755 "$BIN_PATH" "${APP_BUNDLE}/Contents/MacOS/sbta-live"
cp "${REPO}/assets/sbta-logo.png" "${APP_BUNDLE}/Contents/Resources/sbta-logo.png"

if command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
  ICONSET="${STAGE}/AppIcon.iconset"
  mkdir -p "$ICONSET"
  for sz in 16 32 128 256 512; do
    sips -z "$sz" "$sz" "${REPO}/assets/sbta-logo.png" --out "${ICONSET}/icon_${sz}x${sz}.png" >/dev/null
    sz2=$((sz * 2))
    sips -z "$sz2" "$sz2" "${REPO}/assets/sbta-logo.png" --out "${ICONSET}/icon_${sz}x${sz}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET" -o "${APP_BUNDLE}/Contents/Resources/AppIcon.icns" || true
  rm -rf "$ICONSET"
fi

cat > "${APP_BUNDLE}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>SBTA</string>
  <key>CFBundleDisplayName</key>
  <string>SBTA</string>
  <key>CFBundleIdentifier</key>
  <string>app.proaras.sbta</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleExecutable</key>
  <string>sbta-live</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

ln -s /Applications "${STAGE}/Applications"
DMG_OUT="${OUT_DIR}/SBTA-${VERSION}-macOS-${ARCH}.dmg"
hdiutil create -volname "SBTA ${VERSION}" -srcfolder "$STAGE" -ov -format UDZO "$DMG_OUT"
echo "Built ${DMG_OUT}"
