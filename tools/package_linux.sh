#!/usr/bin/env bash
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PARENT_DIR="$(dirname "$REPO")"
ASSETS="${SBTA_ASSETS_DIR:-$PARENT_DIR/assets}"
OUT_LINUX="${SBTA_OUT_LINUX:-$PARENT_DIR/packages/linux}"
OUT_SUMS="${SBTA_OUT_SUMS:-$PARENT_DIR/packages/checksums}"
VERSION="2.0.0"
PKG_DIR="$(mktemp -d)"
trap 'rm -rf "$PKG_DIR"' EXIT

mkdir -p "$OUT_LINUX" "$OUT_SUMS"
STAGE="$PKG_DIR/sbta-v2-$VERSION-linux-x86_64"
mkdir -p "$STAGE/bin" "$STAGE/share/applications" "$STAGE/share/icons/hicolor/512x512/apps"

cp "$REPO/target/release/sbta_v2" "$STAGE/bin/sbta-v2"
cp "$REPO/target/release/sbta_eval" "$STAGE/bin/sbta-eval"
cp "$REPO/target/release/sbta_bench" "$STAGE/bin/sbta-bench"
chmod 755 "$STAGE/bin/"*

cp "$ASSETS/brand/sbta-logo-512.png" "$STAGE/share/icons/hicolor/512x512/apps/sbta.png"
cat > "$STAGE/share/applications/sbta.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=SBTA
Comment=Halal finance tracking, monthly statements, Zakat records, and adaptive guidance
Exec=sbta-v2 --headless --port 8796
Icon=sbta
Terminal=false
Categories=Finance;Office;
EOF

TAR_OUT="$OUT_LINUX/sbta-v2-$VERSION-linux-x86_64.tar.gz"
tar -C "$PKG_DIR" -czf "$TAR_OUT" "sbta-v2-$VERSION-linux-x86_64"
sha256sum "$TAR_OUT" > "$OUT_SUMS/SHA256SUMS.txt"
echo "Packaged: $TAR_OUT ($(stat -c%s "$TAR_OUT") bytes)"
cat "$OUT_SUMS/SHA256SUMS.txt"
