#!/bin/sh
# Packs a signed ChiBeChi.app into a disk image (.dmg) with a link to
# /Applications, and signs the image with a secure timestamp:
#
#   CHIBECHI_SIGN_IDENTITY="Developer ID Application: Your Name (ABCDE12345)" \
#   scripts/make-dmg.sh target/release/ChiBeChi.app target/release/ChiBeChi-0.1.0.dmg
#
# Use CHIBECHI_SIGN_IDENTITY=- (ad hoc) to try it without a Developer ID.
# For a release, notarize the app before and the image after, with
# scripts/notarize.sh (see docs/release.md).
set -eu

if [ $# -ne 2 ]; then
  echo "usage: scripts/make-dmg.sh <ChiBeChi.app> <output.dmg>" >&2
  exit 2
fi
app=$1
dmg=$2

: "${CHIBECHI_SIGN_IDENTITY:?set CHIBECHI_SIGN_IDENTITY to the identity that signed the app (- for ad hoc)}"

if [ ! -d "$app" ]; then
  echo "error: $app is not an app bundle" >&2
  exit 1
fi
codesign --verify --strict "$app"

staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
# ditto keeps the app's signature, stapled ticket and extended attributes.
ditto "$app" "$staging/ChiBeChi.app"
ln -s /Applications "$staging/Applications"

# hdiutil sometimes fails with "Resource busy" on CI runners, so try again.
tries=1
until hdiutil create -volname ChiBeChi -srcfolder "$staging" -format UDZO -ov "$dmg"; do
  if [ "$tries" -ge 3 ]; then
    echo "error: hdiutil failed $tries times" >&2
    exit 1
  fi
  tries=$((tries + 1))
  sleep 5
done

# On its own, codesign leaves most of the version out of the identifier.
# scripts/check-dmg.sh needs it there, to tell this image from an older one.
codesign --force --timestamp --identifier "$(basename "$dmg" .dmg)" \
  --sign "$CHIBECHI_SIGN_IDENTITY" "$dmg"
codesign --verify --strict --verbose=2 "$dmg"

echo "Built $dmg."
