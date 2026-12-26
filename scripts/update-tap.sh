#!/bin/sh
# Writes the cask for one ChiBeChi release to the Homebrew tap
# (Casks/chibechi.rb in mohokh67/homebrew-chibechi), as one commit on the
# tap's default branch, through the GitHub API:
#
#   scripts/update-tap.sh 0.1.0 target/release/ChiBeChi-0.1.0.dmg
#
# It uses the gh login, or GH_TOKEN if set: a token that may write the
# contents of the tap repository. Upload the disk image to the GitHub
# Release first, because the cask downloads it from there.
set -eu

if [ $# -ne 2 ]; then
  echo "usage: scripts/update-tap.sh <version> <ChiBeChi-version.dmg>" >&2
  exit 2
fi
version=$1
dmg=$2
tap=mohokh67/homebrew-chibechi
file=Casks/chibechi.rb

cask=$(mktemp)
trap 'rm -f "$cask"' EXIT
"$(dirname "$0")/render-cask.sh" "$version" "$dmg" >"$cask"

# GitHub replaces a file only when told the blob SHA of its current version.
# The first release has no cask yet.
current=$(gh api "repos/$tap/contents/$file" --jq .sha 2>/dev/null || true)
set -- --method PUT "repos/$tap/contents/$file" \
  -f message="chore: update chibechi to $version" \
  -f content="$(openssl base64 -A -in "$cask")"
if [ -n "$current" ]; then
  set -- "$@" -f sha="$current"
fi
gh api "$@" --jq '"Updated \(.content.path) in commit \(.commit.html_url)"'
