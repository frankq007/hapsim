#!/usr/bin/env bash
# P8-A ArkUI facade gap gate.
#
#   p8-facade-gate.sh [--baseline FILE] [--assertions FILE]
#
# Default mode is strict: every HAPSIM-P8-GLOBAL-MISSING event is printed and
# the gate exits 1.  This is the honest state until P8-B implements the gap.
#
# --baseline FILE compares the observed (app, record, name, calls) missing set
# with the committed baseline row-for-row.  A new missing name, a changed call
# count, or a baseline row that became present is a red gate (baseline drift).
# This is the green ratchet wired into tests/integration/run-all.sh.
#
# --assertions FILE swaps the shape-assertion table; the mutation drill uses
# it to delete one implemented global's assertion.  The default is
# tools/p8/facade-assertions.tsv.
#
# The gate does not grep source or trust the abc string table: tools/p8/
# p8_surface.py builds one probe per app from the real HAP records, compiles
# it with arkts/page/build.sh, and runs it in native/engine/out/
# hapsim_engine_ohos.  A missing global is a ReferenceError observed there.
#
# Exit codes: 0 green (baseline matches and assertions pass), 1 red (gap,
# baseline drift, assertion failure/missing, probe failure), 2 prerequisite
# missing (sysroot/engine/cli/es2abc/ark_disasm/baseline/assertions).
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
assertions=$root/tools/p8/facade-assertions.tsv
baseline=

usage() { sed -n '2,25p' "$0" | sed 's/^# \{0,1\}//'; }

while [ $# -gt 0 ]; do
    case "$1" in
        --baseline)
            [ $# -ge 2 ] || { echo "p8-facade-gate: --baseline needs a file" >&2; exit 2; }
            baseline=$2
            shift 2
            ;;
        --assertions)
            [ $# -ge 2 ] || { echo "p8-facade-gate: --assertions needs a file" >&2; exit 2; }
            assertions=$2
            shift 2
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "p8-facade-gate: unknown argument: $1" >&2
            exit 2
            ;;
    esac
done

args=(gate --assertions "$assertions")
if [ -n "$baseline" ]; then
    args+=(--baseline "$baseline")
fi

cd "$root"
exec python3 "$root/tools/p8/p8_surface.py" "${args[@]}"
