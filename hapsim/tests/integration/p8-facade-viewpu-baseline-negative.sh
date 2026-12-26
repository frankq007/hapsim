#!/usr/bin/env bash
# P8-D baseline negative self-test (not wired into run-all).
#
# Like the P8-A/P8-C ratchets, the ViewPU baseline rejects duplicate keys: a
# duplicate could otherwise hide a changed value.  This drill copies the
# committed baseline, appends a duplicate `fixture_frame1_n` line, and
# requires:
#   HAPSIM-P8-VIEWPU-BASELINE-MISMATCH expected=duplicate-key
#   observed=fixture_frame1_n  + exit 1.
# It then runs the pristine baseline once (must be green), so the duplicate is
# the cause.  Everything happens under /tmp; the committed baseline is never
# modified.
#
# Output: HAPSIM-P8-VIEWPU-BASELINE-NEGATIVE-OK key=fixture_frame1_n.
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

baseline=$root/tools/p8/viewpu-expected.tsv
tmp=$(mktemp "${TMPDIR:-/tmp}/hapsim-p8-viewpu-baseline.XXXXXX")
trap 'rm -f "$tmp"' EXIT

fail() {
    echo "HAPSIM-P8-VIEWPU-BASELINE-NEGATIVE-FAIL reason=$*" >&2
    exit 1
}

[ -f "$baseline" ] || fail "missing-baseline"
cp "$baseline" "$tmp"
awk -F'\t' '$1 == "fixture_frame1_n" { print; exit }' "$baseline" >>"$tmp"
[ "$(awk -F'\t' '$1 == "fixture_frame1_n" { n += 1 } END { print n+0 }' "$tmp")" -eq 2 ] \
    || fail "duplicate-build"

set +e
out=$(tests/integration/p8-facade-viewpu.sh --baseline "$tmp" 2>&1)
rc=$?
set -e
printf '%s\n' "$out" | grep -E 'HAPSIM-P8-VIEWPU-BASELINE' || true
[ "$rc" -eq 1 ] || fail "duplicate gate rc=${rc} want=1"
printf '%s\n' "$out" | grep -q \
    'HAPSIM-P8-VIEWPU-BASELINE-MISMATCH expected=duplicate-key observed=fixture_frame1_n' \
    || fail "duplicate gate did not name the duplicate key"

set +e
out=$(tests/integration/p8-facade-viewpu.sh --baseline "$baseline" 2>&1)
rc=$?
set -e
printf '%s\n' "$out" | grep -E 'HAPSIM-P8-VIEWPU-BASELINE' | tail -1 || true
[ "$rc" -eq 0 ] || fail "pristine gate rc=${rc} want=0"

echo "HAPSIM-P8-VIEWPU-BASELINE-NEGATIVE-OK key=fixture_frame1_n"
