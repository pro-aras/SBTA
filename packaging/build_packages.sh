#!/usr/bin/env bash
set -euo pipefail

# Pure Rust + Bash packaging pipeline for SBTA v4.4.0.
# Modes:
#   ./packaging/build_packages.sh                       # Build local Linux .deb, .tar.gz, .zip
#   ./packaging/build_packages.sh --install-local       # Also install into ~/.local/bin
#   ./packaging/build_packages.sh --sign-release-dir D  # Sidecars + SHA256SUMS + Ed25519 release-manifest.json

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "${SCRIPT_DIR}/.." && pwd)"
VERSION="$(awk -F'"' '/^version *= *"/ {print $2; exit}' "${REPO}/Cargo.toml")"
DEB_ARCH="${SBTA_DEB_ARCH:-amd64}"
TAR_ARCH="${SBTA_TAR_ARCH:-x64}"
OUT_DIR="${SBTA_DOWNLOADS_DIR:-${REPO}/target/downloads}"
INSTALL_LOCAL=0
SIGN_RELEASE_DIR=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --install-local) INSTALL_LOCAL=1; shift ;;
    --sign-release-dir)
      SIGN_RELEASE_DIR="${2:-}"
      [[ -n "$SIGN_RELEASE_DIR" ]] || { echo "error: --sign-release-dir requires a directory" >&2; exit 2; }
      shift 2
      ;;
    *) echo "error: unknown arg: $1" >&2; exit 2 ;;
  esac
done

BIN_SRC="${REPO}/target/release/sbta-live"
ICON_512="${REPO}/assets/sbta-logo.png"
ICON_192="${REPO}/assets/sbta-logo-192.png"

if [[ ! -x "$BIN_SRC" ]]; then
  echo "Building release sbta-live..."
  (cd "$REPO" && cargo build --release --bin sbta-live)
fi

sign_release_dir() {
  local dir="$1"
  [[ -d "$dir" ]] || { echo "error: missing release dir: $dir" >&2; exit 1; }
  local seed_file="${SBTA_SIGN_SEED_FILE:-${HOME}/.config/sbta/release-signing.seed}"
  [[ -f "$seed_file" ]] || { echo "error: signing seed missing at $seed_file" >&2; exit 1; }

  local now_iso
  now_iso="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  local tmp_payload
  tmp_payload="$(mktemp)"
  trap 'rm -f "$tmp_payload"' RETURN

  local specs=(
    "sbta_${VERSION}_amd64.deb|linux|x64|deb"
    "sbta_${VERSION}_arm64.deb|linux|arm64|deb"
    "sbta-linux-x64.tar.gz|linux|x64|tar.gz"
    "sbta-linux-arm64.tar.gz|linux|arm64|tar.gz"
    "SBTA-${VERSION}-Windows-x64-Setup.exe|windows|x64|exe"
    "SBTA-${VERSION}-macOS-arm64.dmg|macos|arm64|dmg"
    "SBTA-${VERSION}-macOS-x86_64.dmg|macos|x64|dmg"
  )

  local arts=""
  local sums_file="${dir}/SHA256SUMS.txt"
  : > "$sums_file"

  for spec in "${specs[@]}"; do
    IFS='|' read -r fname os arch fmt <<< "$spec"
    local fpath="${dir}/${fname}"
    [[ -f "$fpath" ]] || continue
    local fsha fsize
    fsha="$(sha256sum "$fpath" | awk '{print $1}')"
    fsize="$(stat -c%s "$fpath")"
    printf '%s  %s\n' "$fsha" "$fname" > "${fpath}.sha256"
    printf '%s  %s\n' "$fsha" "$fname" >> "$sums_file"
    if [[ -n "$arts" ]]; then
      arts+=","
    fi
    arts+="
    {
      \"name\": \"${fname}\",
      \"os\": \"${os}\",
      \"arch\": \"${arch}\",
      \"format\": \"${fmt}\",
      \"size_bytes\": ${fsize},
      \"sha256\": \"${fsha}\",
      \"url\": \"/downloads/${fname}\"
    }"
  done

  [[ -n "$arts" ]] || { echo "error: no release packages found in $dir" >&2; exit 1; }

  cat > "$tmp_payload" <<EOF
{
  "app": "sbta-live",
  "version": "${VERSION}",
  "published_at_iso": "${now_iso}",
  "notes": [
    "Frameless desktop shell with unified outer frame, Material 3 Expressive window and toolbar controls, clickable SBTA version popover, and clean Settings navigation",
    "Redesigned equal-height Overview cards with subtle per-card tonal palettes across Dark and Light themes, icon-only expand controls, and smooth 2D responsive sizing across monitor, laptop, split, short, and narrow windows",
    "Merged Holdings & Trades card with live scrollable fills table, integrated Spot Protection telemetry inside Live Activity, and internal scrollable tables replacing in-card overflow accordions",
    "Continuous live Portfolio equity curve syncing on trades and price moves, refined 2-category Notification Center with cursor-leave auto-close, and clean press-and-hold execution control under Settings"
  ],
  "artifacts": [${arts}
  ]
}
EOF

  local sign_seed
  sign_seed="$(tr -d '[:space:]' < "$seed_file")"
  local manifest_out="${dir}/release-manifest.json"
  SBTA_SIGN_SEED_HEX="$sign_seed" "$BIN_SRC" --sign-manifest "$tmp_payload" "$manifest_out"
  unset sign_seed
  echo "Signed release manifest written to: $manifest_out"
  cat "$sums_file"
}

if [[ -n "$SIGN_RELEASE_DIR" ]]; then
  sign_release_dir "$SIGN_RELEASE_DIR"
  exit 0
fi

[[ -f "$ICON_512" ]] || { echo "error: missing original icon at $ICON_512" >&2; exit 1; }
mkdir -p "$OUT_DIR"

WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT

# 1. Build Debian package (.deb)
DEB_ROOT="${WORK_DIR}/deb_pkg"
mkdir -p \
  "${DEB_ROOT}/DEBIAN" \
  "${DEB_ROOT}/usr/bin" \
  "${DEB_ROOT}/usr/share/applications" \
  "${DEB_ROOT}/usr/share/icons/hicolor/512x512/apps" \
  "${DEB_ROOT}/usr/share/icons/hicolor/192x192/apps"

install -m 0755 "$BIN_SRC" "${DEB_ROOT}/usr/bin/sbta-live"
ln -sf sbta-live "${DEB_ROOT}/usr/bin/sbta-app"
ln -sf sbta-live "${DEB_ROOT}/usr/bin/sbta-v2"
install -m 0644 "$ICON_512" "${DEB_ROOT}/usr/share/icons/hicolor/512x512/apps/sbta-live.png"
install -m 0644 "$ICON_512" "${DEB_ROOT}/usr/share/icons/hicolor/512x512/apps/sbta-live-hig-v3.png"
if [[ -f "$ICON_192" ]]; then
  install -m 0644 "$ICON_192" "${DEB_ROOT}/usr/share/icons/hicolor/192x192/apps/sbta-live.png"
  install -m 0644 "$ICON_192" "${DEB_ROOT}/usr/share/icons/hicolor/192x192/apps/sbta-live-hig-v3.png"
fi

cat > "${DEB_ROOT}/usr/share/applications/sbta-live.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=SBTA
GenericName=Halal Spot Finance Desktop App
Comment=Adaptive Halal spot-finance tracking, plain-language guidance, monthly statements, and Zakat records
Exec=/usr/bin/sbta-live
Icon=sbta-live
StartupWMClass=sbta-live
Terminal=false
Categories=Finance;Office;Utility;
StartupNotify=true
EOF

cat > "${DEB_ROOT}/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
# Remove obsolete empty previous-version model directory if dpkg left it behind
if [ -d /usr/share/sbta/models ]; then
  rm -f /usr/share/sbta/models/aras-cmm-v1.bin /usr/share/sbta/models/aras-jepa-v1.bin /usr/share/sbta/models/aras-core-v1.bin 2>/dev/null || true
  rmdir /usr/share/sbta/models 2>/dev/null || true
  rmdir /usr/share/sbta 2>/dev/null || true
fi
rm -f /usr/bin/sbta-infer 2>/dev/null || true
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database /usr/share/applications >/dev/null 2>&1 || true
exit 0
EOF
chmod 0755 "${DEB_ROOT}/DEBIAN/postinst"

INSTALLED_KB="$(du -sk "${DEB_ROOT}/usr" | awk '{print $1}')"
cat > "${DEB_ROOT}/DEBIAN/control" <<EOF
Package: sbta
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${DEB_ARCH}
Installed-Size: ${INSTALLED_KB}
Depends: libwebkit2gtk-4.1-0, libgtk-3-0
Maintainer: SBTA Engineering <engineering@proaras.app>
Description: SBTA Halal spot finance desktop app
 Fast, lightweight desktop software with exact capital and profit statements,
 optional Zakat tracking, verified automatic updates, and encrypted backups.
EOF

DEB_NAME="sbta_${VERSION}_${DEB_ARCH}.deb"
DEB_OUT="${OUT_DIR}/${DEB_NAME}"
dpkg-deb --root-owner-group --build "${DEB_ROOT}" "${DEB_OUT}"

# 2. Build portable Linux tarball (.tar.gz) and desktop archive (.zip)
TAR_STAGE="${WORK_DIR}/sbta-${VERSION}-linux-${TAR_ARCH}"
mkdir -p "$TAR_STAGE"
install -m 0755 "$BIN_SRC" "${TAR_STAGE}/sbta-live"
install -m 0644 "$ICON_512" "${TAR_STAGE}/sbta-logo.png"
if [[ -f "${REPO}/README.md" ]]; then
  install -m 0644 "${REPO}/README.md" "${TAR_STAGE}/README.md"
fi

cat > "${TAR_STAGE}/install-user.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BIN_DIR="${HOME}/.local/bin"
APPS_DIR="${HOME}/.local/share/applications"
ICON_DIR="${HOME}/.local/share/icons/hicolor/512x512/apps"
SBTA_ROOT="${XDG_DATA_HOME:-${HOME}/.local/share}/sbta"

mkdir -p "$BIN_DIR" "$APPS_DIR" "$ICON_DIR"

# Install updated app binary and remove obsolete V1 engine/model files (preserving saved vault/ledger).
install -m 0755 "${HERE}/sbta-live" "${BIN_DIR}/sbta-live.new"
mv -f "${BIN_DIR}/sbta-live.new" "${BIN_DIR}/sbta-live"
ln -sf sbta-live "${BIN_DIR}/sbta-app"
ln -sf sbta-live "${BIN_DIR}/sbta-v2"

rm -f "${BIN_DIR}/sbta-infer" "${BIN_DIR}/sbta-live.old" 2>/dev/null || true
if [[ -d "${SBTA_ROOT}/models" ]]; then
  rm -f \
    "${SBTA_ROOT}/models/Nanbeige4.3-3B-Q4_K_M.gguf" \
    "${SBTA_ROOT}/models/aras-ai-4b-q4_k_m.gguf" \
    "${SBTA_ROOT}/models/aras-cmm-v1.bin" \
    "${SBTA_ROOT}/models/aras-jepa-v1.bin" \
    "${SBTA_ROOT}/models/aras-jepa-live.bin" \
    "${SBTA_ROOT}/models/aras-core-v1.bin" 2>/dev/null || true
  rmdir "${SBTA_ROOT}/models" 2>/dev/null || true
fi
rm -f "${SBTA_ROOT}/vault/infer_endpoint.json" 2>/dev/null || true

install -m 0644 "${HERE}/sbta-logo.png" "${ICON_DIR}/sbta-live.png"
install -m 0644 "${HERE}/sbta-logo.png" "${ICON_DIR}/sbta-live-hig-v3.png"
if [[ ! -f "${HOME}/.local/share/icons/hicolor/index.theme" && -f /usr/share/icons/hicolor/index.theme ]]; then
  cp /usr/share/icons/hicolor/index.theme "${HOME}/.local/share/icons/hicolor/index.theme"
fi

cat > "${APPS_DIR}/sbta-live.desktop" <<DESK
[Desktop Entry]
Type=Application
Name=SBTA
GenericName=Halal Spot Finance Desktop App
Comment=Adaptive Halal spot-finance tracking, plain-language guidance, monthly statements, and Zakat records
Exec=${BIN_DIR}/sbta-live
Icon=${ICON_DIR}/sbta-live.png
StartupWMClass=sbta-live
Terminal=false
Categories=Finance;Office;Utility;
StartupNotify=true
DESK

command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f -t "${HOME}/.local/share/icons/hicolor" >/dev/null 2>&1 || true
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$APPS_DIR" >/dev/null 2>&1 || true
echo "Installed SBTA to ${BIN_DIR}/sbta-live"
EOF
chmod 0755 "${TAR_STAGE}/install-user.sh"

TAR_NAME="sbta-linux-${TAR_ARCH}.tar.gz"
TAR_OUT="${OUT_DIR}/${TAR_NAME}"
tar -C "$WORK_DIR" -czf "$TAR_OUT" "sbta-${VERSION}-linux-${TAR_ARCH}"

ZIP_NAME="sbta-desktop.zip"
ZIP_OUT="${OUT_DIR}/${ZIP_NAME}"
rm -f "$ZIP_OUT"
if command -v zip >/dev/null 2>&1; then
  (cd "$WORK_DIR" && zip -qr "$ZIP_OUT" "sbta-${VERSION}-linux-${TAR_ARCH}")
fi

sha256sum "$DEB_OUT" | awk -v f="$DEB_NAME" '{print $1"  "f}' > "${DEB_OUT}.sha256"
sha256sum "$TAR_OUT" | awk -v f="$TAR_NAME" '{print $1"  "f}' > "${TAR_OUT}.sha256"

if [[ "$INSTALL_LOCAL" == "1" ]]; then
  bash "${TAR_STAGE}/install-user.sh"
fi

echo "Built Linux packages in ${OUT_DIR}:"
ls -lh "$DEB_OUT" "$TAR_OUT"
