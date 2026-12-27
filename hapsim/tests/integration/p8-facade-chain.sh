#!/usr/bin/env bash
# P8-E interaction-chain gate: seven real page interactions on the image 1.1
# runtime through the product CLI, the shared facade, the committed HAP's own
# sibling records and the runtime's kit-mock registration.
#
#   p8-facade-chain.sh [--baseline FILE]
#
# Default (full): strict + committed baseline, three negative drills and both
# mutation drills.  Exit 0 only when everything is green.
#   strict        seven snapshots match tools/p8/chain-expected.tsv and the P6
#                 canonical UITrees (documented diffs only); real handler
#                 hilog lines and router events present; three click-induced
#                 changes proven; List is honest "full build + offset".
#   baseline      ratchet over tools/p8/chain-baseline.tsv (duplicate keys
#                 rejected).
#   negatives     (1) event-missing, (2) event-import-missing, (3) the
#                 product-form gutted-mock drill: committed mock sources with
#                 the registration marker removed and the bodies emptied,
#                 rebuilt with --no-verify; the handler's own TypeError must
#                 be a typed red with ZERO HILOG/ROUTER echo.  Sources are
#                 restored from /tmp with cp and the canonical abc is rebuilt
#                 and sha-verified.
#   mutations     (1) onClick dispatch no-op, (2) pushUrl no-op; each must be
#                 red with its typed reason; the source is restored from /tmp
#                 with cp and the gate reruns green.
#
# Exit codes: 0 green, 1 red, 2 prerequisite/skip (sysroot, HAP, cargo,
# es2abc, baseline).  A 120 s timeout is mapped to an explicit red, never to
# success.
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
py=$root/tools/p8/p8_chain.py
baseline=$root/tools/p8/chain-baseline.tsv
facade=$root/arkts/facade/facade.js
router=$root/arkts/mocks/mockrouter.ts
hilog=$root/arkts/mocks/mockhilog.ts
mocks_build=$root/arkts/mocks/build.sh

usage() { sed -n '2,25p' "$0" | sed 's/^# \{0,1\}//'; }

while [ $# -gt 0 ]; do
    case "$1" in
        --baseline)
            [ $# -ge 2 ] || { echo "p8-facade-chain: --baseline needs a file" >&2; exit 2; }
            baseline=$2
            shift 2
            ;;
        -h|--help) usage; exit 0 ;;
        *) echo "p8-facade-chain: unknown argument: $1" >&2; exit 2 ;;
    esac
done

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p8-chain-gate.XXXXXX")
facade_saved=$tmp/facade.js
router_saved=$tmp/mockrouter.ts
hilog_saved=$tmp/mockhilog.ts
gut_saved=0
restore_needed=0
cleanup() {
    if [ "$gut_saved" -eq 1 ]; then
        [ -f "$hilog_saved" ] && cp "$hilog_saved" "$hilog"
        [ -f "$router_saved" ] && cp "$router_saved" "$router"
    fi
    if [ "$restore_needed" -eq 1 ]; then
        [ -f "$facade_saved" ] && cp "$facade_saved" "$facade"
        [ -f "$router_saved" ] && cp "$router_saved" "$router"
    fi
    rm -rf "$tmp"
}
trap cleanup EXIT

chain() {
    local rc
    set +e
    timeout 120 python3 "$py" "$@"
    rc=$?
    set -e
    if [ "$rc" -eq 124 ]; then
        echo "HAPSIM-P8-CHAIN-STRICT-RED reason=timeout"
        return 1
    fi
    return "$rc"
}

# 1. Strict + committed baseline (one run).
chain --baseline "$baseline" || exit $?

# 2. Negative event drills: typed reds, never silent success.
chain --negative event-missing \
    --expect-red HAPSIM-P8-CHAIN-EVENT-MISSING || exit $?
echo "HAPSIM-P8-CHAIN-NEGATIVE-OK negative=event-missing red=event-missing"
chain --negative event-import-missing \
    --expect-red HAPSIM-P8-CHAIN-EVENT-IMPORT-MISSING || exit $?
echo "HAPSIM-P8-CHAIN-NEGATIVE-OK negative=event-import-missing red=event-import-missing"

# 3. Negative drill: product-form "no usable mock".  The committed mock sources
#    are gutted (registration marker removed, hilog/router bodies empty) and
#    rebuilt with --no-verify; the chain then runs against that abc.  The
#    compiled handler's own TypeError is the typed red, and there must be zero
#    HILOG/ROUTER lines: an echo would mean the gutted shim still served a call.
cp "$hilog" "$hilog_saved"
cp "$router" "$router_saved"
gut_saved=1
python3 - "$hilog" "$router" <<'PY'
import re
import sys

hilog_path, router_path = sys.argv[1], sys.argv[2]

with open(hilog_path, encoding="utf-8") as fh:
    text = fh.read()
marker = """const G: any = globalThis as any;
if (G.__hapsimKitMocks === undefined) {
  G.__hapsimKitMocks = {};
}
G.__hapsimKitMocks.hilog = true;
"""
if text.count(marker) != 1:
    raise SystemExit("p8-facade-chain: hilog marker needle not unique")
text = text.replace(marker, "const G: any = globalThis as any;\n")
sink = """function sink(level: string, tag: string, fmt: string, args: any[]): void {
  requireRegistered();
  const message: string = render(stringify(fmt), args, 0);
  print("HAPSIM-P8-CHAIN-HILOG " + level + " " + stringify(tag) + " " + message);
}
"""
if text.count(sink) != 1:
    raise SystemExit("p8-facade-chain: hilog sink needle not unique")
text = text.replace(sink, """function sink(level: string, tag: string, fmt: string, args: any[]): void {
  /* gutted: registration marker absent, no sink output at all */
}
""")
with open(hilog_path, "w", encoding="utf-8") as fh:
    fh.write(text)

with open(router_path, encoding="utf-8") as fh:
    text = fh.read()
marker = """const G: any = globalThis as any;
if (G.__hapsimKitMocks === undefined) {
  G.__hapsimKitMocks = {};
}
G.__hapsimKitMocks.router = true;
"""
if text.count(marker) != 1:
    raise SystemExit("p8-facade-chain: router marker needle not unique")
text = text.replace(marker, "const G: any = globalThis as any;\n")
pattern = re.compile(r"export default \{.*?\n\};", re.S)
if len(pattern.findall(text)) != 1:
    raise SystemExit("p8-facade-chain: router export needle not unique")
text = pattern.sub("export default {};", text)
with open(router_path, "w", encoding="utf-8") as fh:
    fh.write(text)
PY
ES2ABC=${ES2ABC:-/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/ets-loader/bin/ark/build/bin/es2abc} \
    "$mocks_build" "$tmp/gutted-mocks.abc" --no-verify >/dev/null
chain --mocks-abc "$tmp/gutted-mocks.abc" \
    --expect-red HAPSIM-P8-CHAIN-EVENT-IMPORT-MISSING --expect-no-echo || exit $?
cp "$hilog_saved" "$hilog"
cp "$router_saved" "$router"
gut_saved=0
# Rebuild the canonical abc: build.sh verifies the committed sha256 sidecar.
ES2ABC=${ES2ABC:-/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/ets-loader/bin/ark/build/bin/es2abc} \
    "$mocks_build" "$tmp/canon-mocks.abc" >/dev/null
chain --baseline "$baseline" --mocks-abc "$tmp/canon-mocks.abc" || exit $?
echo "HAPSIM-P8-CHAIN-NEGATIVE-OK negative=gutted-mocks red=event-import-missing echo=0"

# 4. Mutation 1: the facade's onClick dispatch becomes a no-op.  The tap
#    returns "ok" (a handler is registered) but nothing navigates, so the
#    driver's expected nav event is missing.
cp "$facade" "$facade_saved"
restore_needed=1
python3 - "$facade" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
needle = "                h.onClick({});"
if text.count(needle) != 1:
    raise SystemExit("p8-facade-chain: onClick dispatch needle not unique")
open(path, "w", encoding="utf-8").write(
    text.replace(needle, "                void 0; /* mutated: onClick no-op */"))
PY
chain --expect-red "HAPSIM-P8-CHAIN-FAIL reason=nav-missing" || exit $?
cp "$facade_saved" "$facade"
echo "HAPSIM-P8-CHAIN-MUTATION-RESTORED mutation=onclick-noop green=1"
# Prove the restore: rerun strict+baseline.
chain --baseline "$baseline" || exit $?
restore_needed=0
echo "HAPSIM-P8-CHAIN-MUTATION-OK mutation=onclick-noop red=nav-missing"

# 5. Mutation 2: pushUrl resolves without pushing a route or recording the nav
#    event.  The mock source is mutated and rebuilt with --no-verify (the
#    canonical sha sidecar only covers the committed source); after restoring,
#    the canonical rebuild verifies the sha again.
cp "$router" "$router_saved"
restore_needed=1
python3 - "$router" <<'PY'
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
push = "    s.stack.push({ url: urlOf(options), params: params });"
record = '    record("pushUrl", urlOf(options), params);'
if text.count(push) != 1 or text.count(record) != 1:
    raise SystemExit("p8-facade-chain: pushUrl needles not unique")
text = text.replace(push, "    /* mutated: pushUrl no-op */")
text = text.replace(record, "    /* mutated: no nav event */")
open(path, "w", encoding="utf-8").write(text)
PY
ES2ABC=${ES2ABC:-/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/ets-loader/bin/ark/build/bin/es2abc} \
    "$mocks_build" "$tmp/mut-mocks.abc" --no-verify >/dev/null
chain --mocks-abc "$tmp/mut-mocks.abc" \
    --expect-red "HAPSIM-P8-CHAIN-FAIL reason=nav-missing" || exit $?
cp "$router_saved" "$router"
# Rebuild the canonical abc: build.sh verifies the committed sha256 sidecar.
ES2ABC=${ES2ABC:-/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/ets-loader/bin/ark/build/bin/es2abc} \
    "$mocks_build" "$tmp/canon-mocks.abc" >/dev/null
chain --baseline "$baseline" --mocks-abc "$tmp/canon-mocks.abc" || exit $?
restore_needed=0
echo "HAPSIM-P8-CHAIN-MUTATION-OK mutation=pushurl-noop red=nav-missing"

echo "HAPSIM-P8-CHAIN-GATE-OK strict=1 baseline=1 negatives=3 mutations=2"
