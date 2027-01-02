#!/bin/sh
# Publishes the GitHub Release of one ChiBeChi version with its disk image:
#
#   scripts/publish-release.sh 0.2.0 ChiBeChi-0.2.0.dmg <commit> <prerelease>
#
# commit is the full SHA of the commit that the disk image was built from.
# GitHub makes the tag v0.2.0 on it, if there is no such tag yet. prerelease is
# true or false, as scripts/release-plan.sh says it.
#
# The release page starts with packaging/release-notes.md, and GitHub's list of
# the merged pull requests follows. A draft that a stopped run left is
# finished: it gets this disk image and these notes in place of its own.
#
# It uses the gh login, or GH_TOKEN if set: a token that may write the contents
# of the repository.
set -eu

if [ $# -ne 4 ]; then
  echo "usage: scripts/publish-release.sh <version> <ChiBeChi-version.dmg> <commit> <prerelease>" >&2
  exit 2
fi
version=$1
dmg=$2
commit=$3
prerelease=$4
repository=mohokh67/chibechi
tag=v$version

# GitHub only writes the list here and saves nothing. A draft's own list can be
# of an older commit, and gh makes a new one only for a new release, so both
# cases below take this one.
install=$(cat "$(dirname "$0")/../packaging/release-notes.md")
changes=$(gh api "repos/$repository/releases/generate-notes" \
  -f tag_name="$tag" -f target_commitish="$commit" --jq .body)
notes() {
  printf '%s\n\n%s\n' "$install" "$changes"
}

if gh release view "$tag" --repo "$repository" >/dev/null 2>&1; then
  gh release upload "$tag" "$dmg" --repo "$repository" --clobber
  notes | gh release edit "$tag" --repo "$repository" --target "$commit" \
    --notes-file - --prerelease="$prerelease" --draft=false
else
  notes | gh release create "$tag" "$dmg" --repo "$repository" --target "$commit" \
    --title "ChiBeChi $version" --notes-file - --prerelease="$prerelease"
fi
