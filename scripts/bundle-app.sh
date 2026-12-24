#!/bin/sh
# Builds ChiBeChi.app with the Helper inside, and signs both.
#
# The Helper answers only an app signed by the Team ID it was built with, and
# macOS runs it only from a signed ChiBeChi.app, so both values are required:
#
#   CHIBECHI_TEAM_ID=ABCDE12345 \
#   CHIBECHI_SIGN_IDENTITY="Developer ID Application: Your Name (ABCDE12345)" \
#   scripts/bundle-app.sh [--release]
#
# The app lands in target/debug/ChiBeChi.app (target/release with --release).
# Move it to /Applications before you install the Helper from its menu.
# See docs/release-checklist.md for the checks to run on it.
#
# Both parts get the hardened runtime and a secure timestamp from Apple, so
# signing with a real identity needs a network connection. An ad hoc
# identity (-) gets no timestamp. For a release, notarize the result:
# docs/release.md.
set -eu

cd "$(dirname "$0")/.."

profile=debug
cargo_flags=""
case "${1:-}" in
  "") ;;
  --release)
    profile=release
    cargo_flags=--release
    ;;
  *)
    echo "usage: scripts/bundle-app.sh [--release]" >&2
    exit 2
    ;;
esac

: "${CHIBECHI_TEAM_ID:?set CHIBECHI_TEAM_ID to the Apple Developer Team ID that signs ChiBeChi}"
: "${CHIBECHI_SIGN_IDENTITY:?set CHIBECHI_SIGN_IDENTITY to a signing identity of that team (see: security find-identity -v -p codesigning)}"
export CHIBECHI_TEAM_ID

# The identifiers live in crates/helper/src/config.rs; the property lists
# repeat them, and a test checks that they agree.
helper_label=$(plutil -extract Label raw bundle/helper-launchd.plist)
version=$(cargo pkgid -p chibechi | sed 's/.*[#@]//')

# shellcheck disable=SC2086 # cargo_flags is empty or one flag
cargo build --locked $cargo_flags -p chibechi -p chibechi-helper

app="target/$profile/ChiBeChi.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Library/LaunchDaemons"
cp bundle/Info.plist "$app/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$version" "$app/Contents/Info.plist"
# -c clones the files on APFS, so the bundle takes almost no extra disk space.
cp -c "target/$profile/chibechi" "$app/Contents/MacOS/chibechi"
cp -c "target/$profile/chibechi-helper" "$app/Contents/MacOS/chibechi-helper"
cp bundle/helper-launchd.plist "$app/Contents/Library/LaunchDaemons/$helper_label.plist"

# Sign the Helper first, then the app that seals it. The Helper is a bare
# executable, so its code-signing identifier is set here. Only the app gets
# entitlements: with the hardened runtime, macOS shows the Location dialog
# (for the Wi-Fi network name) only to an app entitled to ask.
codesign --force --options runtime --timestamp --identifier "$helper_label" \
  --sign "$CHIBECHI_SIGN_IDENTITY" "$app/Contents/MacOS/chibechi-helper"
codesign --force --options runtime --timestamp \
  --entitlements bundle/chibechi.entitlements \
  --sign "$CHIBECHI_SIGN_IDENTITY" "$app"
codesign --verify --strict --verbose=2 "$app"

echo "Built $app (version $version, Team ID $CHIBECHI_TEAM_ID)."
