#!/usr/bin/env bash
# P8-F components-app coverage gate: the committed components HAP's own
# Index/Detail records on the image 1.1 runtime through the product CLI, the
# shared facade and the runtime's kit-mock registration.
#
#   p8-facade-components.sh [--baseline FILE]
#
# Default (full): strict + committed baseline and two mutation drills.
#   strict/baseline  home first frame (title/state/open/image, Grid with the
#                    exact 60 ForEach cells, TextAlign.Center recorded on each
#                    cell), tap cmp_home_open through the compiled handler
#                    (real hilog + router.pushUrl pages/Detail), the Detail
#                    record's Swiper with two FlexAlign.Center slides, and
#                    router.back restoring the home tree byte-for-byte.
#   mutations        (1) remove Grid from the install roster -> the facade's
#                    own REQUIRED check must fail with
#                    `HAPSIM-P8-FACADE-FAIL reason=missing-global name=Grid`;
#                    (2) delete TextAlign's Center member -> the driver's
#                    semantic check must fail with
#                    `HAPSIM-P8-CHAIN-FAIL reason=textalign-global`.
#                    Both restore the shared facade from /tmp with cp (never
#                    git checkout/reset) and rerun the baseline green.
#
# Exit codes: 0 green, 1 red, 2 prerequisite/skip (sysroot, HAP, cargo,
# es2abc, baseline).  A 120 s inner timeout and the 300 s run-all cap are
# mapped to explicit reds, never to success.
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
py=$root/tools/p8/p8_components.py
baseline=$root/tools/p8/components-baseline.tsv
facade=$root/arkts/facade/facade.js

usage() { sed -n '2,26p' "$0" | sed 's/^# \{0,1\}//'; }

while [ $# -gt 0 ]; do
    case "$1" in
        --baseline)
            [ $# -ge 2 ] || { echo "p8-facade-components: --baseline needs a file" >&2; exit 2; }
            baseline=$2
            shift 2
            ;;
        -h|--help) usage; exit 0 ;;
        *) echo "p8-facade-components: unknown argument: $1" >&2; exit 2 ;;
    esac
done

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p8-components-gate.XXXXXX")
facade_saved=$tmp/facade.js
restore_needed=0
cleanup() {
    if [ "$restore_needed" -eq 1 ] && [ -f "$facade_saved" ]; then
        cp "$facade_saved" "$facade"
    fi
    rm -rf "$tmp"
}
trap cleanup EXIT

components() {
    local rc
    set +e
    timeout 120 python3 "$py" "$@"
    rc=$?
    set -e
    if [ "$rc" -eq 124 ]; then
        echo "HAPSIM-P8-COMPONENTS-STRICT-RED reason=timeout"
        return 1
    fi
    return "$rc"
}

# 1. Strict + committed baseline (one run).
components --baseline "$baseline" || exit $?

# 2. Mutation 1: Grid is installed but the roster entry is gone, so the
#    facade's own REQUIRED self-check must fail before any page runs.
cp "$facade" "$facade_saved"
restore_needed=1
python3 - "$facade" <<'PY'
import sys
path = sys.argv[1]
needle = "        globalThis.Grid = Grid;\n"
text = open(path, encoding="utf-8").read()
if text.count(needle) != 1:
    raise SystemExit("p8-facade-components: Grid install needle not unique")
open(path, "w", encoding="utf-8").write(text.replace(needle, ""))
PY
components --expect-red \
    'HAPSIM-P8-FACADE-FAIL reason=missing-global name=Grid' || exit $?
cp "$facade_saved" "$facade"
components --baseline "$baseline" || exit $?
echo "HAPSIM-P8-COMPONENTS-MUTATION-RESTORED mutation=grid-roster green=1"

# 3. Mutation 2: TextAlign exists but no longer exposes Center.  The compiled
#    cell still builds (the modifier records undefined), so only the driver's
#    semantic check can catch it -- and it must.
python3 - "$facade" <<'PY'
import sys
path = sys.argv[1]
needle = "    var TextAlign = { Center: 1 };"
text = open(path, encoding="utf-8").read()
if text.count(needle) != 1:
    raise SystemExit("p8-facade-components: TextAlign needle not unique")
open(path, "w", encoding="utf-8").write(text.replace(
    needle, "    var TextAlign = {}; /* mutated: Center removed */"))
PY
components --expect-red \
    'HAPSIM-P8-CHAIN-FAIL reason=textalign-global' || exit $?
cp "$facade_saved" "$facade"
restore_needed=0
components --baseline "$baseline" || exit $?
echo "HAPSIM-P8-COMPONENTS-MUTATION-OK mutation=textalign-center red=textalign-global"

echo "HAPSIM-P8-COMPONENTS-GATE-OK strict=1 baseline=1 mutations=2"
