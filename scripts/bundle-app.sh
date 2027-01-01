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
# The release workflow builds and signs in two jobs, so that no build code
# (build scripts, procedural macros) runs while the signing key is usable:
#
#   CHIBECHI_TEAM_ID=ABCDE12345 scripts/bundle-app.sh --build-only <dir>
#     builds in release mode and puts chibechi, chibechi-helper and a file
#     named version in <dir>. It needs no signing identity.
#   CHIBECHI_SIGN_IDENTITY=... scripts/bundle-app.sh --from-binaries <dir>
#     checks that those files are plain files and Apple Silicon programs,
#     then bundles and signs them as <dir>/ChiBeChi.app. It runs no cargo.
#
# Both parts get the hardened runtime and a secure timestamp from Apple, so
# signing with a real identity needs a network connection. An ad hoc
# identity (-) gets no timestamp. For a release, notarize the result:
# docs/release.md.
set -eu

usage="usage: scripts/bundle-app.sh [--release | --build-only <dir> | --from-binaries <dir>]"
mode=all
profile=debug
cargo_flags=""
case "${1:-}" in
  "") ;;
  --release)
    profile=release
    cargo_flags=--release
    ;;
  --build-only | --from-binaries)
    if [ $# -ne 2 ]; then
      echo "$usage" >&2
      exit 2
    fi
    mode=${1#--}
    if [ "$mode" = build-only ]; then
      profile=release
      cargo_flags=--release
      mkdir -p "$2"
    fi
    # The script works from the repository root, so make <dir> absolute.
    dir=$(cd "$2" && pwd)
    ;;
  *)
    echo "$usage" >&2
    exit 2
    ;;
esac

if [ "$mode" != from-binaries ]; then
  : "${CHIBECHI_TEAM_ID:?set CHIBECHI_TEAM_ID to the Apple Developer Team ID that signs ChiBeChi}"
  export CHIBECHI_TEAM_ID
  # The Helper turns every app away when it was built with anything else. The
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
fi
if [ "$mode" != build-only ]; then
  : "${CHIBECHI_SIGN_IDENTITY:?set CHIBECHI_SIGN_IDENTITY to a signing identity of that team (see: security find-identity -v -p codesigning)}"
fi

cd "$(dirname "$0")/.."

# Where the two programs and their version come from.
case "$mode" in
  from-binaries)
    binaries=$dir
    # Another job built these files. Sign only plain files of the expected
    # kind, never a link to some other file on this Mac.
    for program in chibechi chibechi-helper; do
      if [ -L "$dir/$program" ] || [ ! -f "$dir/$program" ] ||
        [ "$(file -b "$dir/$program")" != "Mach-O 64-bit executable arm64" ]; then
        echo "error: $dir/$program is not an Apple Silicon program" >&2
        exit 1
      fi
    done
    if [ -L "$dir/version" ] || [ ! -f "$dir/version" ]; then
      echo "error: $dir/version is not a plain file" >&2
      exit 1
    fi
    version=$(cat "$dir/version")
    ;;
  *)
    binaries=target/$profile
    version=$(cargo pkgid -p chibechi | sed 's/.*[#@]//')
    # shellcheck disable=SC2086 # cargo_flags is empty or one flag
    cargo build --locked $cargo_flags -p chibechi -p chibechi-helper
    ;;
esac

if [ "$mode" = build-only ]; then
  cp "$binaries/chibechi" "$binaries/chibechi-helper" "$dir/"
  echo "$version" >"$dir/version"
  echo "Built chibechi and chibechi-helper $version in $dir (Team ID $CHIBECHI_TEAM_ID)."
  exit 0
fi

# The identifiers live in crates/helper/src/config.rs; the property lists
# repeat them, and a test checks that they agree.
helper_label=$(plutil -extract Label raw bundle/helper-launchd.plist)
icon=$(plutil -extract CFBundleIconFile raw bundle/Info.plist)

app="$binaries/ChiBeChi.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Library/LaunchDaemons" "$app/Contents/Resources/Licenses"
cp bundle/Info.plist "$app/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$version" "$app/Contents/Info.plist"
# -c clones the files on APFS, so the bundle takes almost no extra disk space.
cp -c "$binaries/chibechi" "$app/Contents/MacOS/chibechi"
cp -c "$binaries/chibechi-helper" "$app/Contents/MacOS/chibechi-helper"
cp bundle/helper-launchd.plist "$app/Contents/Library/LaunchDaemons/$helper_label.plist"
# Made by scripts/make-icons.sh.
cp "bundle/$icon" "$app/Contents/Resources/$icon"
# The fonts are built into the app, and their license asks that every copy
# comes with its text. Each font project's license is named <project>-OFL.txt
# (Geist's covers Geist Mono too). The Rust libraries built into both programs
# ask the same. A test (crates/helper/tests/license_notices.rs) checks that
# their two files are complete.
cp LICENSE crates/app/fonts/*-OFL.txt \
  bundle/licenses/Rust-libraries.txt bundle/licenses/Rust-standard-library.html \
  "$app/Contents/Resources/Licenses/"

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

echo "Built $app (version $version)."
