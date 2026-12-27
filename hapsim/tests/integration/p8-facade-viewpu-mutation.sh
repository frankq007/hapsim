#!/usr/bin/env bash
# P8-D ViewPU mutation self-check: both directions of the partial-update
# promise, plus three drills on the keyed ForEach diff (P8 mainline).
#
# Direction under-mark: disable the one dependency-tracking line in the shared
# facade (`markDependentsDirty` no longer marks the recorded elmtIds dirty).
# The driver still runs and still flushes, but no updateFn runs for the @State
# step: the @State snapshot keeps the old text AND the update-id assertion
# reports `under-render ... missing=...`.  The gate must print
# ASSERT-FAIL/STRICT-RED and exit 1.
#
# Direction over-mark: keep that line but also mark `id + 1` dirty.  The extra
# elmtId really runs updateFn (pristine complex @State sequence 8,9 becomes
# 8,9,10), so the old text-only snapshots would stay green.  The update-id
# assertion must catch it as `over-render ids=8,9,10 extra=10` and the gate
# must be red.
#
# The three keyed-ForEach drills (P8-D dynamic ForEach) each mutate one part
# of the shared facade's keyed diff and must be red with a typed line:
#   (a) ignore-array-change: the diff returns early on update, so the tree
#       keeps the old rows/order -> `fixture-add` stale red;
#   (b) delete-not-applied: removed keys are neither cleared nor dropped ->
#       `residue=three` red;
#   (c) over-mark: an unrelated Text elmtId is also marked dirty during the
#       ForEach update -> `foreach-multiset` red (extra id in the trace).
#
# After each direction the source is restored from a /tmp backup with `cp`
# (never git checkout/reset/stash) and the strict gate must be green again.
# The trap restores on every exit path.
#
# Output: a MUTATION-OK line per direction plus the final
#   HAPSIM-P8-VIEWPU-MUTATION-OK directions=under-mark,over-mark,
#     ignore-array-change,delete-not-applied,over-mark-forEach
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

mutate_under() {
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
}

mutate_over() {
    python3 - "$facade" <<'PY'
import sys
path = sys.argv[1]
needle = "                owner.dirt_[id] = true;\n"
text = open(path, encoding="utf-8").read()
if text.count(needle) != 1:
    raise SystemExit("mutation: expected exactly one dependents-marking line")
text = text.replace(
    needle,
    needle + "                owner.dirt_[Number(id) + 1] = true;\n")
open(path, "w", encoding="utf-8").write(text)
PY
}

mutate_ignore_array_change() {
    python3 - "$facade" <<'PY'
import sys
path = sys.argv[1]
needle = "        var prev = rec.forEachState;\n"
if open(path, encoding="utf-8").read().count(needle) != 1:
    raise SystemExit("mutation: expected exactly one forEachState line")
text = open(path, encoding="utf-8").read()
text = text.replace(
    needle,
    needle +
    "        if (prev !== undefined) {\n"
    "            return; /* P8 mutation: array change ignored */\n"
    "        }\n")
open(path, "w", encoding="utf-8").write(text)
PY
}

mutate_delete_not_applied() {
    python3 - "$facade" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
guard = "            if (known[prev.keys[r]] !== true) {\n"
assign = "        rec.node.children = nextNodes;\n"
if text.count(guard) != 1 or text.count(assign) != 1:
    raise SystemExit("mutation: expected one delete guard and one reorder assignment")
text = text.replace(
    guard, "            if (false) { /* P8 mutation: delete not applied */\n")
text = text.replace(
    assign, "        /* P8 mutation: reorder/delete not applied */\n")
open(path, "w", encoding="utf-8").write(text)
PY
}

mutate_overmark_unrelated() {
    python3 - "$facade" <<'PY'
import sys
path = sys.argv[1]
needle = "        rec.node.children = nextNodes;\n"
if open(path, encoding="utf-8").read().count(needle) != 1:
    raise SystemExit("mutation: expected exactly one reorder assignment")
text = open(path, encoding="utf-8").read()
inject = (
    needle +
    "        for (var um in registry) {\n"
    "            if (Object.prototype.hasOwnProperty.call(registry, um) &&\n"
    "                    registry[um].owner === rec.owner &&\n"
    "                    registry[um].type === \"Text\") {\n"
    "                rec.owner.dirt_[um] = true; /* P8 mutation: over-mark */\n"
    "                break;\n"
    "            }\n"
    "        }\n")
text = text.replace(needle, inject)
open(path, "w", encoding="utf-8").write(text)
PY
}

run_gate() {
    set +e
    out=$(tests/integration/p8-facade-viewpu.sh 2>&1)
    rc=$?
    set -e
}

expect_red() { # direction needle
    local direction=$1 needle=$2
    [ "$rc" -eq 1 ] || fail "${direction} gate rc=${rc} want=1"
    printf '%s\n' "$out" \
        | grep -E 'HAPSIM-P8-VIEWPU-(ASSERT-FAIL|STRICT-RED|OK)' | tail -3 || true
    printf '%s\n' "$out" | grep -q 'HAPSIM-P8-VIEWPU-STRICT-RED' \
        || fail "${direction} gate did not print STRICT-RED"
    printf '%s\n' "$out" | grep -q 'HAPSIM-P8-VIEWPU-ASSERT-FAIL' \
        || fail "${direction} gate did not print ASSERT-FAIL"
    printf '%s\n' "$out" | grep -qF -- "$needle" \
        || fail "${direction} gate did not print ${needle}"
    if printf '%s\n' "$out" | grep -q 'HAPSIM-P8-VIEWPU-OK'; then
        fail "${direction} gate printed OK"
    fi
}

expect_green() { # direction
    local direction=$1
    [ "$rc" -eq 0 ] || fail "restored ${direction} gate rc=${rc} want=0"
    printf '%s\n' "$out" | grep -q 'HAPSIM-P8-VIEWPU-OK' \
        || fail "restored ${direction} gate has no VIEWPU-OK"
    printf '%s\n' "$out" | grep -q 'HAPSIM-P8-VIEWPU-TRACE-EQUIV' \
        || fail "restored ${direction} gate has no TRACE-EQUIV"
}

# Direction 1: under-mark.  The old text-snapshot failure must still be there,
# and the update-id layer must name the missing dependents.
mutate_under
run_gate
expect_red under-mark 'under-render ids=- missing=8,9 flush=2 label=complex'
printf '%s\n' "$out" | grep -q 'state-count-text' \
    || fail "under-mark red was not the @State snapshot"
echo "HAPSIM-P8-VIEWPU-MUTATION-RED direction=under-mark" \
    "sequence= (no updateFn ran for @State 8,9) reason=under-render"
cp "$bak" "$facade"
run_gate
expect_green under-mark
echo "HAPSIM-P8-VIEWPU-MUTATION-OK direction=under-mark restored-rc=0"

# Direction 2: over-mark.  The text is unchanged, so only the update-id layer
# can catch the extra elmtId.  Anchor: pristine 8,9 -> mutated 8,9,10.
mutate_over
run_gate
expect_red over-mark 'over-render ids=8,9,10 extra=10 flush=2 label=complex'
printf '%s\n' "$out" \
    | grep -oE 'UPDATES flush=2 seq=[^ ]+' | head -1 || true
echo "HAPSIM-P8-VIEWPU-MUTATION-RED direction=over-mark" \
    "sequence=8,9,10 (pristine 8,9; pristine drive 8,9,11,11;" \
    "mutated drive 8,9,10,11,11) reason=over-render extra=10"
cp "$bak" "$facade"
run_gate
expect_green over-mark
echo "HAPSIM-P8-VIEWPU-MUTATION-OK direction=over-mark restored-rc=0"

# Direction 3 (keyed ForEach): array change ignored.  The ForEach updateFn
# still runs once, but the diff returns before touching the rows, so the
# snapshots keep the initial three rows in the initial order.
mutate_ignore_array_change
run_gate
expect_red ignore-array-change 'fixture-add'
cp "$bak" "$facade"
run_gate
expect_green ignore-array-change
echo "HAPSIM-P8-VIEWPU-MUTATION-OK direction=ignore-array-change restored-rc=0"

# Direction 4: delete not applied.  Removed keys are not cleared and the
# child list is not reordered, so the removed rows stay in the tree.
mutate_delete_not_applied
run_gate
expect_red delete-not-applied 'residue=three'
cp "$bak" "$facade"
run_gate
expect_green delete-not-applied
echo "HAPSIM-P8-VIEWPU-MUTATION-OK direction=delete-not-applied restored-rc=0"

# Direction 5: over-mark an unrelated elmtId.  The tree text is unchanged, so
# only the exact-multiset layer can catch the extra updateFn invocation.
mutate_overmark_unrelated
run_gate
expect_red over-mark-forEach 'foreach-multiset'
cp "$bak" "$facade"
run_gate
expect_green over-mark-forEach
echo "HAPSIM-P8-VIEWPU-MUTATION-OK direction=over-mark-forEach restored-rc=0"

trap - EXIT
rm -f "$bak"
echo "HAPSIM-P8-VIEWPU-MUTATION-OK directions=under-mark,over-mark,"\
"ignore-array-change,delete-not-applied,over-mark-forEach"
