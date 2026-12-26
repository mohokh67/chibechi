#!/bin/sh
# Runs CI's checks on this Mac, so a PR can be checked without waiting for a
# GitHub macOS runner.
#
#   scripts/ci-local.sh [checkout]
#
# checkout is the folder to check, such as a worktree. It defaults to the
# checkout this script is in. The script reads that checkout's
# .github/workflows/ci.yml and runs each one-line `run: cargo ...` step in
# order, with the Rust version in its RUST_TOOLCHAIN, so the checks stay the
# same as CI's without a second list to keep in step.
#
# Each step's full output goes to <checkout>/target/ci-local/step-<n>.log.
# The terminal gets one line per step and, for a step that fails, the end of
# its log. Like CI, it stops at the first failing step. Exit status: 0 when
# every step passed, 1 when one failed, 2 for a usage or setup problem.
#
# The tests include the CPU budget test, as in CI. It measures this Mac, so
# other builds running at the same time can make it read high.
set -eu

if [ "$#" -gt 1 ]; then
  echo "usage: scripts/ci-local.sh [checkout]" >&2
  exit 2
fi

checkout=$(cd "${1:-$(dirname "$0")/..}" && pwd)
workflow="$checkout/.github/workflows/ci.yml"
if [ ! -f "$workflow" ]; then
  echo "no CI workflow at $workflow" >&2
  exit 2
fi

toolchain=$(sed -n 's/^ *RUST_TOOLCHAIN: *"\(.*\)".*$/\1/p' "$workflow")
if [ -z "$toolchain" ]; then
  echo "no RUST_TOOLCHAIN in $workflow" >&2
  exit 2
fi
# Use the pinned toolchain when it is installed under its number, else the
# default one if it is the same version (such as stable on release day).
if rustup toolchain list | grep -q "^$toolchain-"; then
  export RUSTUP_TOOLCHAIN="$toolchain"
elif [ "$(rustc --version | cut -d ' ' -f 2)" != "$toolchain" ]; then
  echo "Rust $toolchain is not installed. Install it with:" >&2
  echo "  rustup toolchain install $toolchain --profile minimal --component rustfmt,clippy" >&2
  exit 2
fi

steps=$(sed -n 's/^ *run: *\(cargo .*\)$/\1/p' "$workflow")
if [ -z "$steps" ]; then
  echo "no one-line 'run: cargo ...' steps in $workflow" >&2
  exit 2
fi

logs="$checkout/target/ci-local"
mkdir -p "$logs"
rm -f "$logs"/step-*.log

cd "$checkout"
echo "Local CI on $(git rev-parse --short HEAD) in $checkout (Rust $toolchain)"
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
  echo "warning: uncommitted changes are included, so this is not the pushed commit"
fi

started=$(date +%s)
n=0
# The steps come from the checkout's own ci.yml, which is as trusted as the
# code the tests run.
echo "$steps" | while IFS= read -r step; do
  n=$((n + 1))
  log="$logs/step-$n.log"
  step_started=$(date +%s)
  # </dev/null: a step must not read the rest of the step list.
  if sh -c "$step" </dev/null >"$log" 2>&1; then
    echo "PASS  $step  ($(($(date +%s) - step_started)) s)"
  else
    echo "FAIL  $step  ($(($(date +%s) - step_started)) s)"
    echo "--- end of $log ---"
    tail -n 40 "$log"
    exit 1
  fi
done || exit 1

echo "All steps passed in $(($(date +%s) - started)) s."
