#!/bin/sh
# Says what is left to publish for the version in Cargo.toml, by comparing it
# with the GitHub Releases of ChiBeChi and the cask in the Homebrew tap. It
# changes nothing:
#
#   scripts/release-plan.sh <commit>
#
# commit is the full SHA of the commit that a release would be built from.
# The answer is four lines for $GITHUB_OUTPUT, and the reason on stderr:
#
#   version=0.2.0
#   prerelease=false   true for a version such as 0.2.0-beta.1
#   publish=true       this version has no GitHub Release yet
#   cask=true          the cask does not have this version yet
#
# It fails when a person has to look first: the tag is on another commit, the
# release has no disk image, or the cask has this version with another
# checksum.
#
# It uses the gh login, or GH_TOKEN if set. When it cannot read the state, it
# fails and never guesses.
set -eu

if [ $# -ne 1 ]; then
  echo "usage: scripts/release-plan.sh <commit>" >&2
  exit 2
fi
commit=$1

cd "$(dirname "$0")/.."

version=$(awk -F '"' '
  /^\[/ { inside = ($0 == "[workspace.package]") }
  inside && /^version = "/ { print $2; exit }' Cargo.toml)
if ! printf '%s\n' "$version" | grep -Eqx '[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?'; then
  echo "error: the version in Cargo.toml is not one like 1.2.3 or 1.2.3-beta.1" >&2
  exit 1
fi
case "$version" in
  *-*) prerelease=true ;;
  *) prerelease=false ;;
esac

# One request, so a missing release, tag or cask is null in the answer and
# never looks like a failed request. latestRelease leaves out prereleases.
# shellcheck disable=SC2016 # $tag and $dmg are GraphQL variables
state=$(gh api graphql -f tag="v$version" -f ref="refs/tags/v$version" \
  -f dmg="ChiBeChi-$version.dmg" -f query='
  query($tag: String!, $ref: String!, $dmg: String!) {
    app: repository(owner: "mohokh67", name: "chibechi") {
      latestRelease { tagName }
      release(tagName: $tag) {
        isDraft
        releaseAssets(first: 1, name: $dmg) { nodes { digest } }
      }
      ref(qualifiedName: $ref) { target { oid ... on Tag { target { oid } } } }
    }
    tap: repository(owner: "mohokh67", name: "homebrew-chibechi") {
      object(expression: "HEAD:Casks/chibechi.rb") { ... on Blob { text } }
    }
  }')
field() {
  printf '%s\n' "$state" | jq -r ".data | $1"
}

latest=$(field '.app.latestRelease.tagName // "" | ltrimstr("v")')
# A draft is what a stopped run leaves. Nobody else sees it.
released=$(field '.app.release | . != null and (.isDraft | not)')
sha256=$(field '.app.release.releaseAssets.nodes[0].digest // "" | ltrimstr("sha256:")')
tagged=$(field '.app.ref.target | .target.oid // .oid // ""')
cask_text=$(field '.tap.object.text // ""')

# sort -V puts 1.2.3~beta before 1.2.3, as versions do, but not 1.2.3-beta.
newest=$(printf '%s\n' "$latest" "$version" | tr - '~' | sort -V | tail -n 1 | tr '~' -)
cask_has() {
  printf '%s\n' "$cask_text" | grep -Fqx "  $1"
}
stop() {
  echo "error: $1" >&2
  echo "See docs/release.md, \"When the workflow fails\"." >&2
  exit 1
}

publish=false
cask=false
if [ "$newest" != "$version" ]; then
  # Main went back to an old version, or an old run was started again.
  reason="Nothing to do: $version is older than the latest release, $latest."
elif [ "$released" = true ] && [ -z "$sha256" ]; then
  stop "the release v$version has no disk image ChiBeChi-$version.dmg."
elif cask_has "version \"$version\"" && ! { [ "$released" = true ] && cask_has "sha256 \"$sha256\""; }; then
  # One of the two was changed by somebody. Never choose for the owner.
  stop "the cask has version $version, but not with the checksum of the disk image on GitHub Releases (${sha256:-none})."
elif [ "$released" = true ]; then
  if [ "$prerelease" = true ] || cask_has "version \"$version\""; then
    reason="Nothing to do: $version is already released."
  else
    cask=true
    reason="$version is on GitHub Releases, but the cask does not have it yet."
  fi
elif [ -n "$tagged" ] && [ "$tagged" != "$commit" ]; then
  # Publishing would put this build under a tag of other code.
  stop "tag v$version is on commit $tagged, not on $commit, and has no release."
else
  publish=true
  if [ "$prerelease" = false ]; then
    cask=true
  fi
  reason="$version is not released yet."
fi

echo "$reason" >&2
echo "version=$version"
echo "prerelease=$prerelease"
echo "publish=$publish"
echo "cask=$cask"
