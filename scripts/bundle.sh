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
# Without -target a helper would only start on the macOS it was built on. The app runs from
# macOS 14; FoundationModels exists from macOS 26, and the app offers the helper only there.
if swiftc -O -parse-as-library -target arm64-apple-macos26.0 apple/openlabelr-apple.swift -o "$app/MacOS/openlabelr-apple"; then
  helper="$app/MacOS/openlabelr-apple"
else
  echo "warning: ohne Apple-Intelligence-Helfer gebaut" >&2
  helper=
fi
# PDF page renderer; unlike the Apple helper a failed build stops the bundle.
swiftc -O -target arm64-apple-macos14.0 apple/openlabelr-pdf.swift -o "$app/MacOS/openlabelr-pdf"
pdf_helper="$app/MacOS/openlabelr-pdf"
# The release build (the notarization broker) assembles the bundle from the same Info.plist.
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
sed "s/__VERSION__/$version/g" assets/Info.plist > "$app/Info.plist"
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
