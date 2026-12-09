#!/bin/sh
# Build dist/OpenLabelr.app (release).
set -eu
cd "$(dirname "$0")/.."
cargo build --release
app=dist/OpenLabelr.app/Contents
rm -rf dist/OpenLabelr.app
mkdir -p "$app/MacOS"
cp target/release/openlabelr "$app/MacOS/openlabelr"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cat > "$app/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>OpenLabelr</string>
  <key>CFBundleIdentifier</key><string>app.openlabelr</string>
  <key>CFBundleExecutable</key><string>openlabelr</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF
codesign --force --sign - dist/OpenLabelr.app
echo "dist/OpenLabelr.app"
