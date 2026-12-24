#!/usr/bin/env bash
# P5-D3e real-emulator end-to-end (soft gate).
#
# Probes the host (emulator binary, hdc, /dev/kvm, a signed HAP, a display)
# and either runs the real `hapsim run --via-emulator` twice against phone7 or
# prints `HAPSIM-EMU-SKIPPED reason=<why>` on stderr and exits 2.  A skip is
# not a pass: run-all.sh turns it into rc=2 unless HAPSIM_ALLOW_EMU_SKIP=1.
#
# The emulator is started from a *copy* of the deployed instance (via
# tools/emulator/start.sh) and stopped on exit; the original instance's
# config files and qcow2 mtimes are compared before/after.
#
# Environment:
#   HAPSIM_EMU_EMULATOR  emulator binary (default /opt/command-line-tools/bin/Emulator)
#   HAPSIM_EMU_HDC       hdc binary
#   HAPSIM_EMU_HAP       signed HAP (default tools/emulator/app/dist/entry-default-signed.hap)
#   HAPSIM_EMU_FORCE_MISSING=1  force the skip branch (deterministic drill)
#   HAPSIM_EMU_KEEP=1    keep the temporary work/evidence directory
#   O4_WORK              emulator work tree (default /tmp/o4)
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

skip() {
    echo "HAPSIM-EMU-SKIPPED reason=$1" >&2
    exit 2
}

emulator=${HAPSIM_EMU_EMULATOR:-/opt/command-line-tools/bin/Emulator}
hdc=${HAPSIM_EMU_HDC:-/opt/command-line-tools/sdk/default/openharmony/toolchains/hdc}
hap=${HAPSIM_EMU_HAP:-$root/tools/emulator/app/dist/entry-default-signed.hap}
expected_hap_sha=165b2d33a86d21c495d9fc7ae70e087f01440ac5f91fb9ea5afc5732018d282c

[ -x "$emulator" ] || skip emulator
[ -x "$hdc" ] || skip hdc
[ -r /dev/kvm ] || skip kvm
[ -f "$hap" ] || skip hap
[ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] || skip display
# Deterministic drill hook: force the missing branch on a machine that has
# everything, so the skip assertion never depends on this host.
[ "${HAPSIM_EMU_FORCE_MISSING:-0}" = "1" ] && skip forced

# shellcheck source=../../tools/emulator/common.sh
. "$root/tools/emulator/common.sh"
o4_defaults
export O4_EMULATOR="$emulator" O4_HDC="$hdc" O4_HAP="$hap"
export O4_INSTANCE="${O4_INSTANCE:-phone7}"
[ -d "$O4_DEPLOYED_ROOT/$O4_INSTANCE" ] || skip instance
if [ -n "$(o4_running_pid)" ]; then
    # Never stop someone else's emulator to make room for this run.
    skip already-running
fi

work=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p5d3e-real.XXXXXX")
data=$work/data
evidence=$data/run/e2e/evidence
stopped=0
cleanup() {
    if [ "$stopped" -eq 0 ]; then
        "$root/tools/emulator/stop.sh" >/dev/null 2>&1 || true
    fi
    if [ "${HAPSIM_EMU_KEEP:-0}" = "1" ]; then
        echo "p5d3e-real: kept work dir $work" >&2
    else
        rm -rf "$work"
    fi
}
trap 'cleanup' EXIT
trap 'cleanup; exit 130' INT
trap 'cleanup; exit 143' TERM HUP

json_get() {
    python3 -I -c '
import json, sys
value = json.load(open(sys.argv[1]))
for key in sys.argv[2].split("."):
    value = value[key]
if value is True:
    print("true")
elif value is False:
    print("false")
elif value is None:
    print("null")
else:
    print(value)
' "$1" "$2"
}

ordered() {
    local file=$1
    shift
    local prev=0
    local n needle
    for needle in "$@"; do
        n=$(grep -n "$needle" "$file" | head -n 1 | cut -d: -f1)
        [ -n "$n" ] || { echo "FAIL: $file missing '$needle'" >&2; exit 1; }
        [ "$n" -gt "$prev" ] || { echo "FAIL: $file '$needle' out of order" >&2; exit 1; }
        prev=$n
    done
}

echo "== build CLI"
toolchain=$root/.work/toolchain
cargo_bin=${CARGO:-}
if [ -z "$cargo_bin" ]; then
    if command -v cargo >/dev/null 2>&1; then
        cargo_bin=cargo
    elif [ -x "$toolchain/cargo/bin/cargo" ]; then
        cargo_bin=$toolchain/cargo/bin/cargo
    else
        echo "p5d3e-real: cargo not found" >&2
        exit 1
    fi
fi
case "$cargo_bin" in
    "$toolchain"/*)
        RUSTUP_HOME=${RUSTUP_HOME:-$toolchain/rustup}
        CARGO_HOME=${CARGO_HOME:-$toolchain/cargo}
        export RUSTUP_HOME CARGO_HOME
        ;;
esac
"$cargo_bin" build -q -p hapsim-cli
cli=$root/target/debug/hapsim

# Cheap post-run proof that the source instance was never written.
orig=$O4_DEPLOYED_ROOT/$O4_INSTANCE
before=$work/original-before.txt
after=$work/original-after.txt
record_original() {
    for f in config.ini hardware-qemu.ini huawei-settings.cfg; do
        if [ -f "$orig/$f" ]; then
            sha256sum "$orig/$f"
        fi
    done
    for f in "$orig"/*.qcow2; do
        [ -e "$f" ] || continue
        stat -c '%Y %s %n' "$f"
    done
}
record_original >"$before"

echo "== start emulator ($O4_INSTANCE)"
if ! "$root/tools/emulator/start.sh" >"$work/start.log" 2>&1; then
    tail -30 "$work/start.log" >&2
    echo "FAIL: start.sh failed" >&2
    exit 1
fi
grep -E 'boot completed|hdc_target|gpu_evidence' "$work/start.log" >&2 || true

run_once() {
    local n=$1
    local rc path lines
    rm -rf "$evidence"
    set +e
    "$cli" run com.hapsim.o4demo --hap "$hap" --via-emulator --hdc "$hdc" \
        --data-root "$data" --instance e2e \
        --profile "$root/config/profiles/phone.json" \
        >"$work/run$n.json" 2>"$work/run$n.err"
    rc=$?
    set -e
    if [ "$rc" -ne 0 ]; then
        cat "$work/run$n.err" >&2
        cat "$work/run$n.json" >&2
        echo "FAIL: run $n exited $rc" >&2
        exit 1
    fi
    [ "$(json_get "$work/run$n.json" schemaVersion)" = 1 ] || { echo "FAIL: schemaVersion" >&2; exit 1; }
    [ "$(json_get "$work/run$n.json" viaEmulator)" = true ] || { echo "FAIL: viaEmulator" >&2; exit 1; }
    [ "$(json_get "$work/run$n.json" appStarted)" = true ] || { echo "FAIL: appStarted" >&2; exit 1; }
    [ "$(json_get "$work/run$n.json" exitCode)" = 0 ] || { echo "FAIL: exitCode" >&2; exit 1; }
    [ "$(json_get "$work/run$n.json" bundle)" = com.hapsim.o4demo ] || { echo "FAIL: bundle" >&2; exit 1; }
    [ "$(json_get "$work/run$n.json" ability)" = EntryAbility ] || { echo "FAIL: ability" >&2; exit 1; }
    [ "$(json_get "$work/run$n.json" hapSha256)" = "$expected_hap_sha" ] \
        || { echo "FAIL: hapSha256 is not the pinned HAP" >&2; exit 1; }
    for name in screenshot uitree hilog; do
        path=$(json_get "$work/run$n.json" "evidence.$name.path")
        [ -f "$path" ] || { echo "FAIL: missing $name at $path" >&2; exit 1; }
        [ "$(stat -c '%a' "$path")" = 600 ] || { echo "FAIL: $name is not 0600" >&2; exit 1; }
        [ "$(json_get "$work/run$n.json" "evidence.$name.sha256")" = "$(sha256sum "$path" | cut -d' ' -f1)" ] \
            || { echo "FAIL: $name sha256 mismatch" >&2; exit 1; }
    done
    [ "$(stat -c '%a' "$evidence")" = 700 ] || { echo "FAIL: evidence dir is not 0700" >&2; exit 1; }
    [ "$(od -An -tx1 -N8 "$evidence/screenshot.png" | tr -d ' \n')" = 89504e470d0a1a0a ] \
        || { echo "FAIL: screenshot is not a PNG" >&2; exit 1; }
    grep -q 'HAPSIM O4 DEMO' "$evidence/uitree.json" \
        || { echo "FAIL: UITree does not contain the app title" >&2; exit 1; }
    grep -q 'com.hapsim.o4demo' "$evidence/uitree.json" \
        || { echo "FAIL: UITree does not contain the bundle" >&2; exit 1; }
    lines=$(json_get "$work/run$n.json" hilogLines)
    [ "$lines" -gt 0 ] || { echo "FAIL: hilog has no lines" >&2; exit 1; }
    ordered "$work/run$n.err" \
        'HAPSIM-EMU-START ' 'HAPSIM-EMU-INSTALL ok ' \
        'HAPSIM-EMU-LAUNCH ok ' 'HAPSIM-EMU-COLLECT ok '
    if grep -q 'HAPSIM-EMU-FAIL' "$work/run$n.err"; then
        echo "FAIL: run $n emitted HAPSIM-EMU-FAIL" >&2
        exit 1
    fi
    screenshot_sha=$(json_get "$work/run$n.json" evidence.screenshot.sha256)
    uitree_sha=$(json_get "$work/run$n.json" evidence.uitree.sha256)
    echo "run$n ok screenshot_sha=$screenshot_sha uitree_sha=$uitree_sha hilog_lines=$lines"
}

echo "== run 1"
run_once 1
sha1=$screenshot_sha
echo "== run 2"
run_once 2
sha2=$screenshot_sha

echo "== stop emulator"
"$root/tools/emulator/stop.sh"
stopped=1

record_original >"$after"
if ! cmp -s "$before" "$after"; then
    diff -u "$before" "$after" >&2 || true
    echo "FAIL: the original deployed instance changed" >&2
    exit 1
fi

echo "P5D3E-REAL-OK runs=2 screenshot_sha_run1=$sha1 screenshot_sha_run2=$sha2 evidence=$evidence"
