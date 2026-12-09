#!/bin/sh
# Build dist/OpenLabelr.app (release).
set -eu
cd "$(dirname "$0")/.."
cargo build --release
app=dist/OpenLabelr.app/Contents
rm -rf dist/OpenLabelr.app
mkdir -p "$app/MacOS" "$app/Resources"
cp target/release/openlabelr "$app/MacOS/openlabelr"
cp assets/OpenLabelr.icns "$app/Resources/OpenLabelr.icns"
# Apple Intelligence helper; left out if this toolchain cannot build it.
if swiftc -O -parse-as-library apple/openlabelr-apple.swift -o "$app/MacOS/openlabelr-apple"; then
  helper="$app/MacOS/openlabelr-apple"
else
  echo "warning: ohne Apple-Intelligence-Helfer gebaut" >&2
  helper=
fi
# PDF page renderer; unlike the Apple helper a failed build stops the bundle.
swiftc -O apple/openlabelr-pdf.swift -o "$app/MacOS/openlabelr-pdf"
pdf_helper="$app/MacOS/openlabelr-pdf"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cat > "$app/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>OpenLabelr</string>
  <key>CFBundleIdentifier</key><string>app.openlabelr</string>
  <key>CFBundleExecutable</key><string>openlabelr</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleIconFile</key><string>OpenLabelr</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key><string>Für Etikett-Vorschläge von einem KI-Endpunkt in deinem Netzwerk.</string>
</dict></plist>
EOF
# Developer ID if the keychain has one (or SIGN_IDENTITY), else ad hoc.
identity=${SIGN_IDENTITY:-$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: .*\)"/\1/p' | head -1)}
if [ -n "$identity" ]; then
  [ -z "$helper" ] || codesign --force --options runtime --timestamp --sign "$identity" "$helper"
  codesign --force --options runtime --timestamp --sign "$identity" "$pdf_helper"
  codesign --force --options runtime --timestamp --sign "$identity" dist/OpenLabelr.app
else
  [ -z "$helper" ] || codesign --force --sign - "$helper"
  codesign --force --sign - "$pdf_helper"
  codesign --force --sign - dist/OpenLabelr.app
fi
codesign --verify --strict dist/OpenLabelr.app
if [ "${1:-}" = "--install" ]; then
  rm -rf /Applications/OpenLabelr.app
  ditto dist/OpenLabelr.app /Applications/OpenLabelr.app
  echo "installiert: /Applications/OpenLabelr.app"
fi
echo "dist/OpenLabelr.app"
