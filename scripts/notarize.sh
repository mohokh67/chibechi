#!/bin/sh
# Sends a signed ChiBeChi.app or .dmg to Apple's notary service, waits for the
# answer, staples the ticket to it, and checks that Gatekeeper accepts it:
#
#   CHIBECHI_NOTARY_KEY=/path/to/AuthKey_ABCDE12345.p8 \
#   CHIBECHI_NOTARY_KEY_ID=ABCDE12345 \
#   CHIBECHI_NOTARY_ISSUER=01234567-89ab-cdef-0123-456789abcdef \
#   scripts/notarize.sh target/release/ChiBeChi.app
#
# The three values are an App Store Connect team API key: the private key
# file, its key ID and the issuer ID. docs/release.md says how to make one.
# Apple notarizes only code signed with a Developer ID, the hardened runtime
# and a secure timestamp, as scripts/bundle-app.sh and scripts/make-dmg.sh
# sign it.
set -eu

if [ $# -ne 1 ]; then
  echo "usage: scripts/notarize.sh <ChiBeChi.app or .dmg>" >&2
  exit 2
fi
target=$1

: "${CHIBECHI_NOTARY_KEY:?set CHIBECHI_NOTARY_KEY to the path of the App Store Connect API key (.p8)}"
: "${CHIBECHI_NOTARY_KEY_ID:?set CHIBECHI_NOTARY_KEY_ID to the key ID of that API key}"
: "${CHIBECHI_NOTARY_ISSUER:?set CHIBECHI_NOTARY_ISSUER to the issuer ID of that API key}"

# What Gatekeeper checks: running an app, or opening a disk image.
case "$target" in
  *.app) assess="--type execute" ;;
  *.dmg) assess="--type open --context context:primary-signature" ;;
  *)
    echo "error: $target is not an .app or a .dmg" >&2
    exit 2
    ;;
esac
if [ ! -e "$target" ]; then
  echo "error: $target does not exist" >&2
  exit 1
fi

notarytool() {
  xcrun notarytool "$@" --key "$CHIBECHI_NOTARY_KEY" \
    --key-id "$CHIBECHI_NOTARY_KEY_ID" --issuer "$CHIBECHI_NOTARY_ISSUER"
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# The notary service takes a zip, a disk image or an installer package, not
# a bare .app.
upload=$target
case "$target" in
  *.app)
    upload="$work/$(basename "$target").zip"
    ditto -c -k --keepParent "$target" "$upload"
    ;;
esac

# notarytool can exit with an error for a rejected upload, so read its answer
# before deciding.
notarytool submit "$upload" --wait --timeout 1h --output-format plist \
  >"$work/result.plist" || true
status=$(plutil -extract status raw "$work/result.plist" 2>/dev/null || true)
if [ "$status" != Accepted ]; then
  echo "error: Apple did not notarize $target (status: ${status:-none})." >&2
  cat "$work/result.plist" >&2
  id=$(plutil -extract id raw "$work/result.plist" 2>/dev/null || true)
  if [ -n "$id" ]; then
    notarytool log "$id" >&2 || true
  fi
  exit 1
fi

xcrun stapler staple "$target"
xcrun stapler validate "$target"
# shellcheck disable=SC2086 # assess holds several flags
spctl --assess $assess --verbose=2 "$target"

echo "Notarized and stapled $target."
