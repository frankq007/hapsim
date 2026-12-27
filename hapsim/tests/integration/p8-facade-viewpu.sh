#!/usr/bin/env bash
# P8-D ViewPU semantics gate: partial update, if/else, ForEach, @Prop/@Link,
# lifecycle — on the product CLI/engine path, with the shared facade only.
#
#   p8-facade-viewpu.sh [--baseline FILE] [--emit-baseline]
#
# The gate (tools/p8/p8_viewpu.py) builds target/debug/hapsim, the image
# engine and two preload/driver abc files from the single shared
# arkts/facade/facade.js, then runs:
#   * the committed P6 complex HAP's pages/Index, driving one real @State
#     change and a ForEach add/remove through the page's compiled setters;
#   * the committed unsigned ViewPU fixture HAP (tools/apps/viewpu), driving
#     if/else, @Link, @Prop, ForEach and aboutToAppear/aboutToDisappear.
#
# The gate also asserts the partial-update half: for every drive flush the
# updateFn elmtId multiset must equal the recorded dependents, each id exactly
# once (an extra id is `over-render`), and a third run of the same complex
# driver with options.updates false must produce byte-identical n/text at
# every step (HAPSIM-P8-VIEWPU-TRACE-EQUIV).
#
# Default (strict): every snapshot is asserted (before/after n and text); any
# mismatch prints HAPSIM-P8-VIEWPU-ASSERT-FAIL + ...-STRICT-RED and exits 1.
# --baseline FILE additionally checks the observed n/text-sha facts against
# the committed ratchet in tools/p8/viewpu-expected.tsv.
# --emit-baseline prints the canonical facts for a real run (regeneration).
#
# Exit codes: 0 green, 1 red (assert/baseline drift), 2 prerequisite missing
# (sysroot, HAP or .sha256, es2abc, cargo, baseline).  A 120 s wrapper timeout
# is an explicit red, never a pass.
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)

usage() { sed -n '2,24p' "$0" | sed 's/^# \{0,1\}//'; }

args=()
baseline=
while [ $# -gt 0 ]; do
    case "$1" in
        --baseline)
            [ $# -ge 2 ] || { echo "p8-facade-viewpu: --baseline needs a file" >&2; exit 2; }
            baseline=$2
            args+=(--baseline "$2")
            shift 2
            ;;
        --emit-baseline)
            args+=(--emit-baseline)
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "p8-facade-viewpu: unknown argument: $1" >&2
            exit 2
            ;;
    esac
done

set +e
cd "$root"
timeout 120 python3 "$root/tools/p8/p8_viewpu.py" ${args[@]+"${args[@]}"}
rc=$?
set -e
if [ "$rc" -eq 124 ]; then
    if [ -n "$baseline" ]; then
        echo "HAPSIM-P8-VIEWPU-BASELINE-MISMATCH expected=within-budget observed=timeout"
    else
        echo "HAPSIM-P8-VIEWPU-STRICT-RED reason=timeout"
    fi
    exit 1
fi
exit "$rc"
