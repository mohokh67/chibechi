#!/bin/sh
# Prints the Homebrew cask for one ChiBeChi release: the template
# packaging/homebrew/chibechi.rb.template with the version and the SHA-256 of
# the release's disk image filled in.
#
#   scripts/render-cask.sh 0.1.0 target/release/ChiBeChi-0.1.0.dmg > chibechi.rb
#
# The disk image must be the exact file uploaded to the GitHub Release.
set -eu

if [ $# -ne 2 ]; then
  echo "usage: scripts/render-cask.sh <version> <ChiBeChi-version.dmg>" >&2
  exit 2
fi
version=$1
dmg=$2

# The version goes into Ruby code and a URL, so allow only what a version
# needs: for example 1.2.3 or 1.2.3-beta.1.
case "$version" in
  [0-9]*[!0-9A-Za-z.-]* | "" | [!0-9]*)
    echo "error: $version is not a version like 1.2.3" >&2
    exit 2
    ;;
esac
if [ ! -f "$dmg" ]; then
  echo "error: $dmg does not exist" >&2
  exit 1
fi

sha256=$(shasum -a 256 "$dmg" | cut -d ' ' -f 1)
sed -e "s/@VERSION@/$version/g" -e "s/@SHA256@/$sha256/g" \
  "$(dirname "$0")/../packaging/homebrew/chibechi.rb.template"
