#!/usr/bin/env bash
# P8-A gate mutation drill: deleting one implemented global's shape assertion
# must turn the baseline gate red with HAPSIM-P8-ASSERTION-MISSING, and the
# untouched table must still pass the baseline.
#
#   tests/integration/p8-facade-gate-mutation.sh
#
# Independent of run-all.  Exits 0 only when both halves hold:
#   1. assertions with the Text row removed -> rc=1 +
#      HAPSIM-P8-ASSERTION-MISSING name=Text;
#   2. the committed assertions + committed baseline -> rc=0 +
#      HAPSIM-P8-FACADE-GATE-BASELINE-OK.
# Prerequisite failures (rc=2) are reported as failures, not skipped: the
# drill is only meaningful when the engine path runs.
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
gate=$root/tests/integration/p8-facade-gate.sh
assertions=$root/tools/p8/facade-assertions.tsv
baseline=$root/tools/p8/expected-gap.tsv

fail() {
    echo "HAPSIM-P8-MUTATION-FAIL detail=$*" >&2
    exit 1
}

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p8-mutation.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# Keep the header comments; drop exactly the Text data line.
grep -v -E '^Text[[:space:]]' "$assertions" >"$tmp/assertions.tsv"
if grep -q -E '^Text[[:space:]]' "$tmp/assertions.tsv"; then
    fail "could not delete the Text assertion row"
fi

set +e
"$gate" --assertions "$tmp/assertions.tsv" --baseline "$baseline" \
    >"$tmp/mutated.log" 2>&1
mutated_rc=$?
set -e
if [ "$mutated_rc" -ne 1 ]; then
    sed -n '1,40p' "$tmp/mutated.log" >&2
    fail "mutated assertions expected rc=1, got rc=$mutated_rc"
fi
grep -q 'HAPSIM-P8-ASSERTION-MISSING name=Text' "$tmp/mutated.log" || {
    tail -20 "$tmp/mutated.log" >&2
    fail "mutated assertions did not report ASSERTION-MISSING name=Text"
}
# The red must be the deleted assertion itself, not unrelated baseline drift or
# a probe failure: those would make the drill pass for the wrong reason.
if grep -q -E 'HAPSIM-P8-BASELINE-(NEW|STALE)|HAPSIM-P8-PROBE-FAIL' \
    "$tmp/mutated.log"; then
    tail -20 "$tmp/mutated.log" >&2
    fail "mutation red came from baseline drift or probe failure, not the assertion"
fi

set +e
"$gate" --assertions "$assertions" --baseline "$baseline" \
    >"$tmp/restored.log" 2>&1
restored_rc=$?
set -e
if [ "$restored_rc" -ne 0 ]; then
    sed -n '1,40p' "$tmp/restored.log" >&2
    fail "restored assertions expected rc=0, got rc=$restored_rc"
fi
grep -q 'HAPSIM-P8-FACADE-GATE-BASELINE-OK' "$tmp/restored.log" || {
    tail -20 "$tmp/restored.log" >&2
    fail "restored assertions did not report BASELINE-OK"
}

grep 'HAPSIM-P8-ASSERTION-MISSING' "$tmp/mutated.log"
grep 'HAPSIM-P8-FACADE-GATE-BASELINE-OK' "$tmp/restored.log"
echo "HAPSIM-P8-MUTATION-OK mutation=Text-assertion-removed assertion-missing-rc=1 restored-rc=0"
