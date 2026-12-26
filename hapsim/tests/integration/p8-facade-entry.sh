#!/usr/bin/env bash
# P8-C product entry gate: run the committed complex HAP's Index record on the
# image 1.1 runtime through the real CLI/engine (shared facade preload) and
# assert the static first frame.
#
#   p8-facade-entry.sh [--baseline FILE]
#
# Default (strict): exit 0 only when entry execution has no pending
# ReferenceError AND the UITree assertions pass (node floor n>=22, title text,
# ForEach rows in array order).  This is the production entry gate; helper
# tests are not a substitute.  The driver builds target/debug/hapsim and the
# image engine and invokes `hapsim run --entry-ohm/--entry-preload-abc`; the
# test-only P8-B host is gone.
#
# --baseline FILE: ratchet over the committed observation in
# tools/p8/entry-expected.tsv.  A changed missing name, an early success, a
# different tree or a failed tree assertion is a red gate.
#
# Exit codes: 0 green, 1 red (entry/assert/baseline drift), 2 prerequisite
# missing (sysroot, HAP, toolchain, baseline).  A 120 s wrapper timeout is
# mapped to a red gate with an explicit reason, never to success.
#
# The gate is independent of P8-A's p8-facade-gate.sh: P8-A loads globals per
# record in a probe; this gate executes the real HAP record and asserts the
# rendered tree.  Their red states are different things.
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
baseline=

usage() { sed -n '2,25p' "$0" | sed 's/^# \{0,1\}//'; }

while [ $# -gt 0 ]; do
    case "$1" in
        --baseline)
            [ $# -ge 2 ] || { echo "p8-facade-entry: --baseline needs a file" >&2; exit 2; }
            baseline=$2
            shift 2
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "p8-facade-entry: unknown argument: $1" >&2
            exit 2
            ;;
    esac
done

args=()
if [ -n "$baseline" ]; then
    args+=(--baseline "$baseline")
fi

set +e
cd "$root"
timeout 120 python3 "$root/tools/p8/p8_entry.py" "${args[@]}"
rc=$?
set -e
if [ "$rc" -eq 124 ]; then
    if [ -n "$baseline" ]; then
        echo "HAPSIM-P8-ENTRY-BASELINE-MISMATCH expected=within-budget observed=timeout"
    else
        echo "HAPSIM-P8-ENTRY-STRICT-RED reason=timeout"
    fi
    exit 1
fi
exit "$rc"
