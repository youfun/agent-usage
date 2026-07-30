#!/usr/bin/env bash
# Build release tray binary and package "Agent Usage.app".
# Does NOT register a macOS login item (no auto-start).
# Set INSTALL_APP=0 to build dist without copying into ~/Applications.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_NAME="Agent Usage"
APP_DIR="${ROOT}/dist/${APP_NAME}.app"
BIN_NAME="agent-usage-tray"
BIN_SRC="${ROOT}/target/release/${BIN_NAME}"
ICNS="${ROOT}/crates/agent-usage-tray/assets/AppIcon.icns"
BUNDLE_ID="dev.selftool.agent-usage"
INSTALL_APP="${INSTALL_APP:-1}"
VERSION="$(awk '
  /^\[workspace.package\]$/ { in_workspace_package = 1; next }
  /^\[/ { in_workspace_package = 0 }
  in_workspace_package && /^version = "/ { split($0, parts, "\""); print parts[2]; exit }
' "${ROOT}/Cargo.toml")"
test -n "${VERSION}" || { echo "failed to read workspace version"; exit 1; }

cd "${ROOT}"
echo "==> cargo build --release -p agent-usage-tray"
cargo build --release -p agent-usage-tray

test -x "${BIN_SRC}" || { echo "missing ${BIN_SRC}"; exit 1; }
test -f "${ICNS}" || { echo "missing ${ICNS}"; exit 1; }

echo "==> assemble ${APP_DIR}"
rm -rf "${ROOT}/dist/Grok Usage.app" "${APP_DIR}"
mkdir -p "${APP_DIR}/Contents/MacOS" "${APP_DIR}/Contents/Resources"
cp "${BIN_SRC}" "${APP_DIR}/Contents/MacOS/${BIN_NAME}"
chmod +x "${APP_DIR}/Contents/MacOS/${BIN_NAME}"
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
  <string>${BIN_NAME}</string>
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
if [[ "${INSTALL_APP}" == "1" ]]; then
  install_copy "${HOME}/Applications/${APP_NAME}.app"
fi

echo ""
echo "Done. Bundle: ${APP_DIR}"
if [[ "${INSTALL_APP}" == "1" ]]; then
  echo "Installed: ${HOME}/Applications/${APP_NAME}.app"
  echo "Launch: open \"${HOME}/Applications/${APP_NAME}.app\""
else
  echo "Install skipped (INSTALL_APP=${INSTALL_APP})."
fi
echo "Note: login item is NOT configured (no auto-start)."
echo "Note: an existing ~/Applications/Grok Usage.app is not removed automatically."
