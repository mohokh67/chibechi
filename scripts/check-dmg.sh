#!/bin/sh
# Checks that a downloaded disk image is the ChiBeChi release it says it is,
# before the Homebrew cask gets its checksum:
#
#   CHIBECHI_TEAM_ID=ABCDE12345 \
#   scripts/check-dmg.sh ChiBeChi-0.2.0.dmg 0.2.0 [sha256]
#
# With sha256, the file must be that exact one: the release workflow gives the
# checksum of the image it signed, when the same run published it. In every
# case the image must be signed for this version (scripts/make-dmg.sh puts the
# version in the signature) with a Developer ID of the team, and have a
# notarization ticket from Apple.
set -eu

if [ $# -lt 2 ] || [ $# -gt 3 ]; then
  echo "usage: scripts/check-dmg.sh <ChiBeChi-version.dmg> <version> [sha256]" >&2
  exit 2
fi
dmg=$1
version=$2
expected=${3:-}

: "${CHIBECHI_TEAM_ID:?set CHIBECHI_TEAM_ID to the Apple Developer Team ID that signs ChiBeChi}"

# Both go into the requirement below, where a quote could make it weaker. The
# letters are written out, because A-Z means more than them in some languages.
case "$CHIBECHI_TEAM_ID" in
  *[!ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789]*) valid=false ;;
  ??????????) valid=true ;;
  *) valid=false ;;
esac
if [ "$valid" = false ]; then
  echo "error: CHIBECHI_TEAM_ID is not a Team ID: it must be 10 capital letters and digits" >&2
  exit 2
fi
case "$version" in
  *[!0-9A-Za-z.-]*)
    echo "error: $version is not a version like 1.2.3" >&2
    exit 2
    ;;
esac

if [ -n "$expected" ]; then
  actual=$(shasum -a 256 "$dmg" | cut -d ' ' -f 1)
  if [ "$actual" != "$expected" ]; then
    echo "error: $dmg is not the disk image that was signed: its SHA-256 is $actual, not $expected." >&2
    exit 1
  fi
fi

# The two certificate fields mark a Developer ID Application certificate and
# the Apple authority that gives them out.
requirement="identifier \"ChiBeChi-$version\" and anchor apple generic \
and certificate 1[field.1.2.840.113635.100.6.2.6] exists \
and certificate leaf[field.1.2.840.113635.100.6.1.13] exists \
and certificate leaf[subject.OU] = \"$CHIBECHI_TEAM_ID\""
if ! codesign --verify --strict -R="$requirement" "$dmg"; then
  echo "error: $dmg is not signed as ChiBeChi $version by team $CHIBECHI_TEAM_ID." >&2
  exit 1
fi
if ! xcrun stapler validate "$dmg"; then
  echo "error: $dmg has no notarization ticket from Apple." >&2
  exit 1
fi

echo "$dmg is ChiBeChi $version, signed and notarized."
