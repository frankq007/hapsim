#!/usr/bin/env bash
# P8-B baseline negative self-test (not wired into run-all).
#
# The entry baseline is a ratchet: duplicate keys could hide a changed value
# or a set difference, so p8_entry.py must reject them exactly like P8-A.
# This drill copies the committed baseline, appends a duplicate `record` line,
# and requires the gate to exit 1 with the fixed token
#   HAPSIM-P8-ENTRY-BASELINE-MISMATCH expected=duplicate-key observed=record
# It then runs the pristine baseline once to show the same observation is
# green, so the duplicate line is the cause.
#
# Everything happens under /tmp; the committed baseline is never modified.
# Output: HAPSIM-P8-ENTRY-BASELINE-NEGATIVE-OK key=record, exit 1 otherwise.
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

baseline=$root/tools/p8/entry-expected.tsv
tmp=$(mktemp "${TMPDIR:-/tmp}/hapsim-p8-entry-baseline.XXXXXX")
trap 'rm -f "$tmp"' EXIT

fail() {
    echo "HAPSIM-P8-ENTRY-BASELINE-NEGATIVE-FAIL reason=$*" >&2
    exit 1
}

[ -f "$baseline" ] || fail "missing-baseline"
cp "$baseline" "$tmp"
awk -F'\t' '$1 == "record" { print; exit }' "$baseline" >>"$tmp"
[ "$(awk -F'\t' '$1 == "record" { n += 1 } END { print n+0 }' "$tmp")" -eq 2 ] \
    || fail "duplicate-build"
printf '%s\n' "-- duplicate baseline copy:" >&2
tail -3 "$tmp" >&2

set +e
out=$(tests/integration/p8-facade-entry.sh --baseline "$tmp" 2>&1)
rc=$?
set -e
printf '%s\n' "$out" | grep -E 'HAPSIM-P8-ENTRY-BASELINE' || true
[ "$rc" -eq 1 ] || fail "duplicate gate rc=${rc} want=1"
printf '%s\n' "$out" | grep -q \
    'HAPSIM-P8-ENTRY-BASELINE-MISMATCH expected=duplicate-key observed=record' \
    || fail "duplicate gate did not name the duplicate key"

set +e
out=$(tests/integration/p8-facade-entry.sh --baseline "$baseline" 2>&1)
rc=$?
set -e
printf '%s\n' "$out" | grep -E 'HAPSIM-P8-ENTRY-BASELINE' | tail -1 || true
[ "$rc" -eq 0 ] || fail "pristine gate rc=${rc} want=0"

echo "HAPSIM-P8-ENTRY-BASELINE-NEGATIVE-OK key=record"
