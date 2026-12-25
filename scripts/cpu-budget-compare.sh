#!/bin/sh
# Tells whether a change made the CPU budget test worse, on this Mac.
#
#   scripts/cpu-budget-compare.sh <checkout> <base-checkout> [rounds]
#
# Runs the cpu_budget test, on a release build as CI does, in <base-checkout>
# (usually main) and <checkout> in turn, base first, `rounds` times each
# (default 3), so both see the same load on the Mac. Prints each reading and
# both means. Exit status: 0 when the checkout's mean is at most 10% above the
# base's, 1 when it is higher, 2 when a reading could not be taken (a build or
# test error; see the log).
#
# The test still fails above 1%. This check is a compromise for merging while
# the whole app reads over that limit on this Mac: a PR may not make it worse.
# Issue #67 tracks removing it. Run it with no other builds going, as each
# reading depends on the whole Mac's load.
set -eu

if [ "$#" -lt 2 ] || [ "$#" -gt 3 ]; then
  echo "usage: scripts/cpu-budget-compare.sh <checkout> <base-checkout> [rounds]" >&2
  exit 2
fi
checkout=$(cd "$1" && pwd)
base=$(cd "$2" && pwd)
rounds=${3:-3}

logs="$checkout/target/ci-local"
mkdir -p "$logs"
rm -f "$logs"/cpu-budget-*.log

# Prints one reading, in % CPU, for the checkout in $1, logging to $2.
reading() {
  # The test fails above 1%; only its printed reading matters here.
  (cd "$1" && cargo test -p chibechi --release --locked --test cpu_budget -- --include-ignored --nocapture) >"$2" 2>&1 || true
  percent=$(sed -n 's/.* \([0-9.]*\)% CPU$/\1/p' "$2" | tail -n 1)
  if [ -z "$percent" ]; then
    echo "no reading from $1; see $2" >&2
    exit 2
  fi
  echo "$percent"
}

base_readings=""
readings=""
i=0
while [ "$i" -lt "$rounds" ]; do
  i=$((i + 1))
  b=$(reading "$base" "$logs/cpu-budget-base-$i.log")
  c=$(reading "$checkout" "$logs/cpu-budget-checkout-$i.log")
  echo "round $i: base $b%, checkout $c%"
  base_readings="$base_readings $b"
  readings="$readings $c"
done

echo "$base_readings" "|" "$readings" | awk '{
  n = 0; m = 0; base = 0; sum = 0
  for (i = 1; i <= NF; i++) {
    if ($i == "|") { m = 1; continue }
    if (m) { sum += $i; n++ } else { base += $i; nb++ }
  }
  base /= nb; sum /= n
  verdict = (sum <= base * 1.10) ? "not worse" : "WORSE"
  printf "mean: base %.3f%%, checkout %.3f%% (%+.0f%%): %s\n", base, sum, (sum / base - 1) * 100, verdict
  exit (verdict == "WORSE")
}'
