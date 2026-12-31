#!/bin/sh
# Makes ChiBeChi's icon files from their vector drawings:
#
#   scripts/make-icons.sh
#
# crates/app/icons/che.svg becomes bundle/ChiBeChi.icns, which bundle-app.sh
# puts in ChiBeChi.app. Each drawing in crates/app/icons also becomes a .png
# next to it, which is built into the app for the icon choice in Settings. Run
# it after a change of a drawing and commit what it made. The release job
# cannot make the files: it has no rsvg-convert.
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

# 256 pixels: the Dock shows an icon at 128 points at most, so 256 pixels on a
# Retina display.
for drawing in crates/app/icons/*.svg; do
  draw "$drawing" 256 "${drawing%.svg}.png"
done

echo "Made bundle/ChiBeChi.icns and crates/app/icons/*.png."
