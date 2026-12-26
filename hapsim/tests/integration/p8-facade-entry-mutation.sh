#!/usr/bin/env bash
# P8-B entry-gate mutation self-check (two groups).
#
# Group 1 -- FontWeight: a global the Index first frame really loads.  Remove
# its install line AND its REQUIRED entry, i.e. simulate a facade that forgot
# the name consistently (so the facade's own roster check passes).  The real
# HAP record must then still fail on its own `ReferenceError`: the gate prints
# HAPSIM-P8-ENTRY-MISSING name=FontWeight and HAPSIM-P8-ENTRY-STRICT-RED, and
# there must be no HAPSIM-P8-FACADE-FAIL.  This is the entry gate's second,
# independent layer.
#
# Group 2 -- SubscriberManager: a global the first frame does NOT call (it is
# loaded only by aboutToBeDeleted).  Remove only its install line, leaving it
# in REQUIRED.  Removing it used to leave the entry green.  It must now fail
# the facade's own check, printed as
# HAPSIM-P8-FACADE-FAIL reason=missing-global name=SubscriberManager, with the
# host reporting FACADE ok=0 (never a tree, never ENTRY-MISSING).
#
# After each group the source is restored with `cp` from a /tmp backup (never
# git checkout/reset) and the strict gate must be green again.  The trap
# restores on every exit path so an interrupted run cannot leave the facade
# mutated.
#
# Output: HAPSIM-P8-ENTRY-MUTATION-OK globals=... on success, exit 1 otherwise.
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

# The facade semantics live in exactly one file (arkts/facade/facade.js);
# arkts/p8/preload.js is a thin shell.  Mutating the shared file is what
# proves the product's preload path, not a test-only copy.
facade=$root/arkts/facade/facade.js
bak=$(mktemp "${TMPDIR:-/tmp}/hapsim-p8-facade.XXXXXX")
cp "$facade" "$bak"
restore() {
    cp "$bak" "$facade"
}
cleanup() {
    restore
    rm -f "$bak"
}
trap cleanup EXIT

fail() {
    echo "HAPSIM-P8-ENTRY-MUTATION-FAIL reason=$*" >&2
    exit 1
}

# Remove exactly one implemented global's installation line.
remove_install() {
    python3 - "$facade" "$1" <<'PY'
import sys
path, name = sys.argv[1], sys.argv[2]
needle = "        globalThis.%s = %s;\n" % (name, name)
text = open(path, encoding="utf-8").read()
if text.count(needle) != 1:
    raise SystemExit("mutation: expected exactly one install for %s" % name)
open(path, "w", encoding="utf-8").write(text.replace(needle, ""))
PY
}

# Remove the install line and the REQUIRED-roster entry together.
remove_install_and_required() {
    python3 - "$facade" "$1" <<'PY'
import sys
path, name = sys.argv[1], sys.argv[2]
install = "        globalThis.%s = %s;\n" % (name, name)
# The roster is wrapped across lines; FontWeight sits mid-line before a space.
required = '"%s", ' % name
text = open(path, encoding="utf-8").read()
if text.count(install) != 1 or text.count(required) != 1:
    raise SystemExit("mutation: expected one install and one roster entry")
text = text.replace(install, "").replace(required, "")
open(path, "w", encoding="utf-8").write(text)
PY
}

expect_red() { # name needle [forbidden-needle]
    local name=$1 needle=$2 forbidden=${3:-} out rc
    set +e
    out=$(tests/integration/p8-facade-entry.sh 2>&1)
    rc=$?
    set -e
    printf '%s\n' "$out" \
        | grep -E 'HAPSIM-P8-(ENTRY-MISSING|ENTRY-STRICT-RED|FACADE-FAIL)' \
        || true
    [ "$rc" -eq 1 ] || fail "mutated ${name} gate rc=${rc} want=1"
    printf '%s\n' "$out" | grep -q -- "$needle" \
        || fail "mutated ${name} gate did not print ${needle}"
    printf '%s\n' "$out" | grep -q 'HAPSIM-P8-ENTRY-STRICT-RED' \
        || fail "mutated ${name} gate did not report STRICT-RED"
    if [ -n "$forbidden" ] \
        && printf '%s\n' "$out" | grep -q -- "$forbidden"; then
        fail "mutated ${name} gate printed forbidden ${forbidden}"
    fi
}

expect_green() { # name
    local name=$1 out rc
    set +e
    out=$(tests/integration/p8-facade-entry.sh 2>&1)
    rc=$?
    set -e
    printf '%s\n' "$out" | grep -E 'HAPSIM-P8-ENTRY-(OK|STRICT-RED)' | tail -1 \
        || true
    [ "$rc" -eq 0 ] || fail "restored ${name} gate rc=${rc} want=0"
    printf '%s\n' "$out" | grep -q 'HAPSIM-P8-ENTRY-OK' \
        || fail "restored ${name} gate has no ENTRY-OK"
}

# Group 1: roster and installs agree, so the real HAP record must raise the
# first-frame ReferenceError (facade must not fail its own check).
remove_install_and_required FontWeight
expect_red FontWeight 'HAPSIM-P8-ENTRY-MISSING name=FontWeight' \
    'HAPSIM-P8-FACADE-FAIL'
echo "HAPSIM-P8-ENTRY-MUTATION-RED name=FontWeight stage=module-referenceerror"
restore
expect_green FontWeight

# Group 2: first frame never calls it, so only the REQUIRED check can catch
# the missing install; the module must not be reached.
remove_install SubscriberManager
expect_red SubscriberManager \
    'HAPSIM-P8-FACADE-FAIL reason=missing-global name=SubscriberManager' \
    'HAPSIM-P8-ENTRY-MISSING'
echo "HAPSIM-P8-ENTRY-MUTATION-RED name=SubscriberManager stage=facade-required"
restore
expect_green SubscriberManager

trap - EXIT
rm -f "$bak"
echo "HAPSIM-P8-ENTRY-MUTATION-OK globals=FontWeight,SubscriberManager"
