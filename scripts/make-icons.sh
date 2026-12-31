#!/bin/sh
# Makes ChiBeChi's icon file from its vector drawing:
#
#   scripts/make-icons.sh
#
# crates/app/icons/che.svg becomes bundle/ChiBeChi.icns, which bundle-app.sh
# puts in ChiBeChi.app. Run it after a change of the drawing and commit both.
# The release job cannot make the file: it has no rsvg-convert.
#
# Needs rsvg-convert (brew install librsvg). iconutil comes with macOS.
set -eu

cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
iconset="$work/ChiBeChi.iconset"
mkdir "$iconset"

# draw <drawing> <pixels> <output.png>
draw() {
  rsvg-convert --width "$2" --height "$2" "$1" --output "$3"
}

# No picture of 16 or 32 pixels: macOS 26 and later put a grey frame around
# those. Without them macOS makes the small sizes from the 64-pixel one,
# unframed. docs/agents/release.md says what else keeps the frame away.
draw crates/app/icons/che.svg 64 "$iconset/icon_32x32@2x.png"
for points in 128 256 512; do
  draw crates/app/icons/che.svg "$points" "$iconset/icon_${points}x$points.png"
  draw crates/app/icons/che.svg $((points * 2)) "$iconset/icon_${points}x$points@2x.png"
done
iconutil --convert icns --output bundle/ChiBeChi.icns "$iconset"

echo "Made bundle/ChiBeChi.icns."
