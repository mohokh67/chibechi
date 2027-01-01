#!/bin/bash
# Sets up GitHub so that a merge into main can publish a release, step by step:
#
#   scripts/setup-release.sh           do the steps that are still missing
#   scripts/setup-release.sh --check   only say what is set up and what is missing
#
# It makes the "release" environment (only main can use it), protects main
# (changes only through a pull request with a green `ci` check), locks published
# releases, and stores the six secrets and the Team ID variable that
# .github/workflows/release.yml needs. It asks for each value, says where to find it, and tries it before
# GitHub gets it. Run it again at any time, for example to replace a token that
# expires: it asks before it replaces a value. Exit status: 0 when nothing is
# missing, else 1.
#
# A merge into main is the only approval of a release. So the script stops when
# anyone but the owner can write to the repository and the environment has no
# required reviewers.
#
# You need a Mac with the Xcode Command Line Tools and the gh CLI, logged in as
# the owner of the repository. docs/release.md, "One-time setup", has the rest.
#
# No secret is printed, written to a file or put in a command line, where other
# programs could see it. The key ID and the issuer ID of the notary key are an
# exception: notarytool takes them only as arguments.
set -euo pipefail

repo=mohokh67/chibechi
tap=mohokh67/homebrew-chibechi
environment=release
ruleset="Protect main"
required_check=ci # the Linux job in .github/workflows/ci.yml

certificate_secrets=(APPLE_DEVELOPER_ID_P12_BASE64 APPLE_DEVELOPER_ID_P12_PASSWORD)
notary_secrets=(APPLE_NOTARY_KEY_P8_BASE64 APPLE_NOTARY_KEY_ID APPLE_NOTARY_ISSUER_ID)
tap_secrets=(HOMEBREW_TAP_TOKEN)

p12="" # the certificate file, once the user names it

# Ctrl-C during a hidden question can leave the terminal silent.
at_exit() {
  stty echo 2>/dev/null || true
  if [ -n "$p12" ] && [ -e "$p12" ]; then
    echo "This file is still there. If it holds your certificate, delete it: $p12"
  fi
}
trap at_exit EXIT

# --- Questions. Each one puts what the user types in $answer, and fails when
# --- that is nothing.

ask() {
  answer=""
  printf '%s: ' "$1"
  read -r answer || true
  [ -n "$answer" ]
}

ask_hidden() {
  answer=""
  printf '%s (it does not show): ' "$1"
  # IFS= keeps a space at the start or end of a password.
  IFS= read -rs answer || true
  echo
  [ -n "$answer" ]
}

ask_file() {
  answer=""
  printf '%s (drag the file into this window): ' "$1"
  # shellcheck disable=SC2162 # no -r: Terminal puts \ before spaces in a path
  read answer || true
  answer=${answer/#\~/$HOME}
  [ -n "$answer" ]
}

confirm() {
  ask "$1 [y/N]" && [[ "$answer" == [Yy]* ]]
}

# --- What is set up on GitHub.

# environment_has <jq condition>: fails too when there is no environment.
environment_has() {
  [ "$(gh api "repos/$repo/environments" \
    --jq ".environments[] | select(.name == \"$environment\") | $1")" = true ]
}

has_own_branches() {
  environment_has ".deployment_branch_policy.custom_branch_policies // false"
}

has_environment() {
  has_own_branches && [ "$(allowed_refs)" = "branch main" ]
}

# Everyone but the owner who can write to the repository, or is invited to.
other_writers() {
  gh api --paginate "repos/$repo/collaborators" \
    --jq ".[] | select(.permissions.push and .login != \"${repo%/*}\") | .login" &&
    gh api --paginate "repos/$repo/invitations" \
      --jq '.[] | select(.permissions != "read" and .permissions != "triage") | "\(.invitee.login) (invited)"'
}

only_the_owner_approves() {
  local others
  others=$(other_writers) || return 1
  [ -z "$others" ] || environment_has 'any(.protection_rules[]; .type == "required_reviewers")'
}

allowed_refs() {
  gh api "repos/$repo/environments/$environment/deployment-branch-policies" \
    --jq '.branch_policies[] | "\(.type) \(.name)"'
}

ruleset_id() {
  gh api "repos/$repo/rulesets" --jq ".[] | select(.name == \"$ruleset\") | .id"
}

has_ruleset() {
  local id
  id=$(ruleset_id) || return 1
  [ -n "$id" ] && [ "$(gh api "repos/$repo/rulesets/$id" --jq '.enforcement == "active"
    and (.bypass_actors | length == 0)
    and .conditions.ref_name.include == ["refs/heads/main"]
    and ([.rules[].type] | sort) == ["deletion", "non_fast_forward", "pull_request", "required_status_checks"]
    and [.rules[].parameters.required_status_checks[]?.context] == ["'"$required_check"'"]')" = true ]
}

has_locked_releases() {
  # GitHub answers 404 when it is off.
  [ "$(gh api "repos/$repo/immutable-releases" --jq .enabled 2>/dev/null)" = true ]
}

has_secrets() {
  local stored name
  stored=$(gh secret list --env "$environment" --repo "$repo" --json name --jq '.[].name' 2>/dev/null) || return 1
  for name in "$@"; do
    grep -Fqx "$name" <<<"$stored" || return 1
  done
}

has_certificate() {
  has_secrets "${certificate_secrets[@]}" &&
    grep -Fqx CHIBECHI_TEAM_ID <<<"$(gh variable list --repo "$repo" --json name --jq '.[].name')"
}

# Says what is set up. Fails when something is missing.
report() {
  local complete=0
  line() {
    if "${@:2}"; then
      echo "  ok       $1"
    else
      echo "  MISSING  $1"
      complete=1
    fi
  }
  line "the \"$environment\" environment, for main only" has_environment
  line "nobody but the owner can publish without a reviewer" only_the_owner_approves
  line "main takes changes only through a pull request with a green \"$required_check\" check" has_ruleset
  line "published releases are locked" has_locked_releases
  line "the notary key (${notary_secrets[*]})" has_secrets "${notary_secrets[@]}"
  line "the token for the Homebrew tap (${tap_secrets[*]})" has_secrets "${tap_secrets[@]}"
  line "the certificate (${certificate_secrets[*]} and CHIBECHI_TEAM_ID)" has_certificate
  return "$complete"
}

# --- The steps.

set_environment() {
  # GitHub clears each rule that the request leaves out, so send back the ones
  # that are there: a reviewer or a wait time that somebody turned on stays.
  local settings
  if ! has_own_branches; then
    settings=$(gh api "repos/$repo/environments" --jq "
      [.environments[] | select(.name == \"$environment\") | .protection_rules[]]
      | (map(select(.type == \"required_reviewers\")) | first) as \$review
      | {
          wait_timer: (map(select(.type == \"wait_timer\").wait_timer) | first // 0),
          prevent_self_review: (\$review.prevent_self_review // false),
          reviewers: [\$review.reviewers // [] | .[] | { type, id: .reviewer.id }],
          deployment_branch_policy: { protected_branches: false, custom_branch_policies: true }
        }")
    gh api --method PUT "repos/$repo/environments/$environment" --input - <<<"$settings" >/dev/null
  fi
  local id
  for id in $(gh api "repos/$repo/environments/$environment/deployment-branch-policies" \
    --jq '.branch_policies[] | select(.type != "branch" or .name != "main") | .id'); do
    gh api --method DELETE "repos/$repo/environments/$environment/deployment-branch-policies/$id"
  done
  if [ -z "$(allowed_refs)" ]; then
    gh api --method POST "repos/$repo/environments/$environment/deployment-branch-policies" \
      -f name=main -f type=branch >/dev/null
  fi
}

# No approval is needed: the owner cannot approve a pull request of their own.
# 15368 is GitHub Actions, so nothing else can report the check as passed.
set_ruleset() {
  local id method=POST path="repos/$repo/rulesets"
  id=$(ruleset_id)
  if [ -n "$id" ]; then
    method=PUT
    path="$path/$id"
  fi
  gh api --method "$method" "$path" --input - >/dev/null <<JSON
{
  "name": "$ruleset",
  "target": "branch",
  "enforcement": "active",
  "bypass_actors": [],
  "conditions": { "ref_name": { "include": ["refs/heads/main"], "exclude": [] } },
  "rules": [
    { "type": "deletion" },
    { "type": "non_fast_forward" },
    {
      "type": "pull_request",
      "parameters": {
        "required_approving_review_count": 0,
        "dismiss_stale_reviews_on_push": false,
        "require_code_owner_review": false,
        "require_last_push_approval": false,
        "required_review_thread_resolution": false
      }
    },
    {
      "type": "required_status_checks",
      "parameters": {
        "strict_required_status_checks_policy": false,
        "required_status_checks": [{ "context": "$required_check", "integration_id": 15368 }]
      }
    }
  ]
}
JSON
}

set_locked_releases() {
  gh api --method PUT "repos/$repo/immutable-releases"
}

# Stores what comes on stdin as a secret of the environment.
set_secret() {
  gh secret set "$1" --env "$environment" --repo "$repo" >/dev/null
  echo "  Stored $1."
}

notary_key_works() {
  local reply
  if ! grep -q "BEGIN PRIVATE KEY" "$1" 2>/dev/null; then
    echo "  That file is not a .p8 key."
    return 1
  fi
  if ! reply=$(xcrun notarytool history --key "$1" --key-id "$2" --issuer "$3" 2>&1); then
    echo "  Apple does not accept this key: $reply"
    return 1
  fi
}

ask_notary_key() {
  echo "  App Store Connect > Users and Access > Integrations > App Store Connect API > Team Keys"
  echo "  (https://appstoreconnect.apple.com/access/integrations/api). Use a key with the"
  echo "  Developer role. Apple lets you download its .p8 file only once."
  local key key_id
  while true; do
    ask_file "  The .p8 file" || return 0
    key=$answer
    ask "  Key ID" || return 0
    key_id=$answer
    ask "  Issuer ID (above the list of keys)" || return 0
    if notary_key_works "$key" "$key_id" "$answer"; then
      break
    fi
    echo "  Try again, or press Enter to skip this step."
  done
  base64 <"$key" | set_secret APPLE_NOTARY_KEY_P8_BASE64
  printf '%s' "$key_id" | set_secret APPLE_NOTARY_KEY_ID
  printf '%s' "$answer" | set_secret APPLE_NOTARY_ISSUER_ID
  echo "  Keep the .p8 file in a safe place, or delete it."
}

# Asks GitHub for a branch on a commit that does not exist. A token that may
# write gets "unprocessable" (422), any other "forbidden". Nothing changes.
tap_token_works() {
  local reply
  if [[ "$1" != github_pat_* ]]; then
    echo "  This is not a fine-grained token, so it could do more than write to the tap."
    return 1
  fi
  reply=$(GH_TOKEN=$1 gh api --method POST "repos/$tap/git/refs" -f ref=refs/heads/token-check \
    -f sha=0000000000000000000000000000000000000000 2>&1) || true
  if [[ "$reply" != *"HTTP 422"* ]]; then
    echo "  This token cannot write to $tap: $reply"
    return 1
  fi
}

ask_tap_token() {
  echo "  Open this page. It has all but the repository filled in:"
  echo "  https://github.com/settings/personal-access-tokens/new?name=ChiBeChi+Homebrew+tap&target_name=${tap%/*}&expires_in=366&contents=write"
  echo "  Under Repository access, choose Only select repositories and only ${tap#*/}."
  echo "  Click Generate token and copy the token."
  while true; do
    ask_hidden "  The token" || return 0
    if tap_token_works "$answer"; then
      break
    fi
    echo "  Try again, or press Enter to skip this step."
  done
  printf '%s' "$answer" | set_secret HOMEBREW_TAP_TOKEN
  local expires
  expires=$(GH_TOKEN=$answer gh api -i "repos/$tap" | tr -d '\r' |
    sed -n 's/^github-authentication-token-expiration: //Ip')
  echo "  It expires: ${expires:-never}. Make a new one before that, and run this script again."
}

# Reads the certificate file with the password in $1. macOS's own openssl also
# opens the old format that Keychain Access writes.
read_p12() {
  printf '%s\n' "$1" | /usr/bin/openssl pkcs12 -in "$p12" -passin stdin "${@:2}" 2>/dev/null
}

# Sets $team when the file in $p12 can sign a release.
certificate_works() {
  local certificate
  if ! certificate=$(read_p12 "$1" -nokeys -clcerts); then
    echo "  The file does not open. Is it the .p12 file, and is the password right?"
    return 1
  fi
  if [ "$(grep -c "BEGIN CERTIFICATE" <<<"$certificate")" != 1 ]; then
    echo "  The file must hold one certificate and its private key. Export only the"
    echo "  Developer ID Application one."
    return 1
  fi
  team=$(/usr/bin/openssl x509 -noout -subject -nameopt multiline <<<"$certificate" |
    sed -n 's/^ *commonName *= Developer ID Application: .*(\([A-Z0-9]\{10\}\))$/\1/p')
  if [ -z "$team" ]; then
    echo "  This is not a Developer ID Application certificate."
    return 1
  fi
  if ! /usr/bin/openssl x509 -noout -checkend 0 <<<"$certificate" >/dev/null; then
    echo "  This certificate has expired."
    return 1
  fi
  # The private key goes from one program to the next, never to a file.
  if [ "$(read_p12 "$1" -nocerts -nodes | /usr/bin/openssl pkey -pubout 2>/dev/null)" != \
    "$(/usr/bin/openssl x509 -noout -pubkey <<<"$certificate")" ]; then
    echo "  The file does not hold the private key of the certificate."
    return 1
  fi
  echo "  It expires: $(/usr/bin/openssl x509 -noout -enddate <<<"$certificate" | cut -d = -f 2)."
}

ask_certificate() {
  echo "  1. Open Keychain Access, and choose the login keychain and My Certificates."
  echo "  2. Find \"Developer ID Application: <your name> (<Team ID>)\"."
  echo "     If it is not there, make one: docs/release.md, \"One-time setup\", step 1."
  echo "  3. Click it with the right mouse button, choose Export, and save it as a .p12 file"
  echo "     with a strong password. macOS then also asks for your login password."
  while true; do
    ask_file "  The .p12 file" || return 0
    p12=$answer
    ask_hidden "  The password of that file" || return 0
    if certificate_works "$answer"; then
      break
    fi
    echo "  Try again, or press Enter to skip this step."
  done
  base64 <"$p12" | set_secret APPLE_DEVELOPER_ID_P12_BASE64
  printf '%s' "$answer" | set_secret APPLE_DEVELOPER_ID_P12_PASSWORD
  gh variable set CHIBECHI_TEAM_ID --body "$team" --repo "$repo" >/dev/null
  echo "  Stored CHIBECHI_TEAM_ID."
  if confirm "  GitHub has the certificate now. Delete $p12?"; then
    rm -f "$p12"
  fi
}

# step <title> <check> <command>: does a step that is missing.
step() {
  echo
  echo "$1"
  if "$2"; then
    echo "  Already done."
  else
    "$3"
    echo "  Done."
  fi
}

# step_with_values <title> <command> <check with its arguments>: GitHub never
# shows a secret again, so this also offers to replace one that is there.
step_with_values() {
  echo
  echo "$1"
  if "${@:3}" && ! confirm "  Already stored. Replace it?"; then
    return
  fi
  "$2"
}

case "${1:-}" in
  "" | --check) ;;
  *)
    echo "usage: scripts/setup-release.sh [--check]" >&2
    exit 2
    ;;
esac

# Also finds a gh that is missing or not logged in.
if [ "$(gh api "repos/$repo" --jq .permissions.admin)" != true ]; then
  echo "error: log in to gh as the owner of $repo (gh auth login)" >&2
  exit 1
fi
if ! only_the_owner_approves; then
  {
    echo "error: a merge into main gets signed with no other approval, but more people than the owner"
    echo "can write to $repo:"
    other_writers | sed 's/^/  /'
    echo "First turn on required reviewers in the \"$environment\" environment, or take that access away."
    echo "See docs/release.md, \"When somebody else gets write access\"."
  } >&2
  exit 1
fi

if [ "${1:-}" != --check ]; then
  echo "Press Enter at a question to skip its step."
  step "1. The \"$environment\" environment: only main can use its secrets" has_environment set_environment
  step "2. Main takes changes only through a pull request with a green \"$required_check\" check" has_ruleset set_ruleset
  step "3. Nobody can change a release that is published" has_locked_releases set_locked_releases
  step_with_values "4. The key for Apple's notary service" ask_notary_key has_secrets "${notary_secrets[@]}"
  step_with_values "5. The token for the Homebrew tap" ask_tap_token has_secrets "${tap_secrets[@]}"
  step_with_values "6. The Developer ID certificate" ask_certificate has_certificate
  echo
fi

echo "Setup of $repo:"
if ! report; then
  echo "Run scripts/setup-release.sh to do what is missing."
  exit 1
fi
echo "A merge into main that raises the version now publishes a release."
