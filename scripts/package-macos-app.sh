#!/usr/bin/env bash
# Build release tray binary and package "Grok Usage.app".
# Does NOT register a macOS login item (no auto-start).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_NAME="Grok Usage"
APP_DIR="${ROOT}/dist/${APP_NAME}.app"
BIN_SRC="${ROOT}/target/release/grok-usage-tray"
ICNS="${ROOT}/crates/grok-usage-tray/assets/AppIcon.icns"
BUNDLE_ID="dev.selftool.grok-usage"
VERSION="0.1.1"

cd "${ROOT}"
echo "==> cargo build --release -p grok-usage-tray"
cargo build --release -p grok-usage-tray

test -x "${BIN_SRC}" || { echo "missing ${BIN_SRC}"; exit 1; }
test -f "${ICNS}" || { echo "missing ${ICNS}"; exit 1; }

echo "==> assemble ${APP_DIR}"
rm -rf "${APP_DIR}"
mkdir -p "${APP_DIR}/Contents/MacOS" "${APP_DIR}/Contents/Resources"
cp "${BIN_SRC}" "${APP_DIR}/Contents/MacOS/grok-usage-tray"
chmod +x "${APP_DIR}/Contents/MacOS/grok-usage-tray"
cp "${ICNS}" "${APP_DIR}/Contents/Resources/AppIcon.icns"

cat > "${APP_DIR}/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>${APP_NAME}</string>
  <key>CFBundleExecutable</key>
  <string>grok-usage-tray</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>${BUNDLE_ID}</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>${APP_NAME}</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>LSUIElement</key>
  <true/>
  <key>NSPrincipalClass</key>
  <string>NSApplication</string>
</dict>
</plist>
PLIST

echo "==> ad-hoc codesign"
codesign --force --deep --sign - "${APP_DIR}"

install_copy() {
  local dest="$1"
  mkdir -p "$(dirname "${dest}")"
  rm -rf "${dest}"
  cp -R "${APP_DIR}" "${dest}"
  codesign --force --deep --sign - "${dest}"
  echo "installed: ${dest}"
}

# Single install location: per-user Applications (no /Applications copy).
# ~/Applications is the right default for a personal menu-bar utility:
# no admin rights, no multi-user pollution, Launch Services still finds it.
install_copy "${HOME}/Applications/${APP_NAME}.app"

echo ""
echo "Done. Bundle: ${APP_DIR}"
echo "Installed: ${HOME}/Applications/${APP_NAME}.app"
echo "Launch: open \"${HOME}/Applications/${APP_NAME}.app\""
echo "Note: login item is NOT configured (no auto-start)."
echo "Note: only one install path — not copied to /Applications."
