#!/usr/bin/env bash
# P8-D ViewPU mutation self-check.
#
# The gate's job is to prove *partial update* semantics, not "no error".  This
# drill disables exactly one dependency-tracking line in the shared facade —
# `markDependentsDirty` no longer marks the recorded elmtIds dirty — so
# ObservedPropertySimplePU/ObjectPU set() stops scheduling re-renders.  The
# driver still runs and still flushes, but the @State count=1 snapshot keeps
# the old text, so the gate must print ASSERT-FAIL/STRICT-RED and exit 1.
#
# The source is restored from a /tmp backup with `cp` (never git
# checkout/reset/stash), and the restored facade must be green again.  The trap
# restores on every exit path.
#
# Output: HAPSIM-P8-VIEWPU-MUTATION-OK on success, exit 1 otherwise.
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

facade=$root/arkts/facade/facade.js
bak=$(mktemp "${TMPDIR:-/tmp}/hapsim-p8-viewpu-facade.XXXXXX")
cp "$facade" "$bak"
cleanup() {
    cp "$bak" "$facade"
    rm -f "$bak"
}
trap cleanup EXIT

fail() {
    echo "HAPSIM-P8-VIEWPU-MUTATION-FAIL reason=$*" >&2
    exit 1
}

python3 - "$facade" <<'PY'
import sys
path = sys.argv[1]
needle = "                owner.dirt_[id] = true;\n"
text = open(path, encoding="utf-8").read()
if text.count(needle) != 1:
    raise SystemExit("mutation: expected exactly one dependents-marking line")
text = text.replace(
    needle, "                /* P8-D mutation: dependents not marked dirty */\n")
open(path, "w", encoding="utf-8").write(text)
PY

set +e
out=$(tests/integration/p8-facade-viewpu.sh 2>&1)
rc=$?
set -e
printf '%s\n' "$out" | grep -E \
    'HAPSIM-P8-VIEWPU-(ASSERT-FAIL|STRICT-RED|OK)' | tail -4 || true
[ "$rc" -eq 1 ] || fail "mutated gate rc=${rc} want=1"
printf '%s\n' "$out" | grep -q 'HAPSIM-P8-VIEWPU-STRICT-RED' \
    || fail "mutated gate did not print STRICT-RED"
printf '%s\n' "$out" | grep -q 'HAPSIM-P8-VIEWPU-ASSERT-FAIL' \
    || fail "mutated gate did not print ASSERT-FAIL"
# The red must be the missing partial update, not a build/run failure.
printf '%s\n' "$out" | grep -q 'state-count-text' \
    || fail "mutated gate red was not the @State snapshot"
if printf '%s\n' "$out" | grep -q 'HAPSIM-P8-VIEWPU-OK'; then
    fail "mutated gate printed OK"
fi
echo "HAPSIM-P8-VIEWPU-MUTATION-RED mutation=markDependentsDirty-noop"

cp "$bak" "$facade"
set +e
out=$(tests/integration/p8-facade-viewpu.sh 2>&1)
rc=$?
set -e
printf '%s\n' "$out" | grep -E 'HAPSIM-P8-VIEWPU-(OK|STRICT-RED)' | tail -1 || true
[ "$rc" -eq 0 ] || fail "restored gate rc=${rc} want=0"
printf '%s\n' "$out" | grep -q 'HAPSIM-P8-VIEWPU-OK' \
    || fail "restored gate has no VIEWPU-OK"

trap - EXIT
rm -f "$bak"
echo "HAPSIM-P8-VIEWPU-MUTATION-OK mutation=markDependentsDirty restored-rc=0"
