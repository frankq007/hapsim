#!/usr/bin/env bash
# One entry point for the P1-P3 acceptance chain.
#
# Bash, not POSIX sh: the `| tail -1` summaries below must not hide a child's
# failure.  POSIX sh has no pipefail, so `false | tail -1` exits 0; with
# pipefail the pipeline reports the failing script and `set -e` stops before
# HAPSIM-P1-P3-OK.
set -eu
set -o pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

toolchain=$root/.work/toolchain
cargo_bin=${CARGO:-}
if [ -z "$cargo_bin" ]; then
    if command -v cargo >/dev/null 2>&1; then
        cargo_bin=cargo
    elif [ -x "$toolchain/cargo/bin/cargo" ]; then
        cargo_bin=$toolchain/cargo/bin/cargo
    else
        echo "run-all: cargo not found" >&2
        exit 2
    fi
fi
case "$cargo_bin" in
    "$toolchain"/*)
        RUSTUP_HOME=${RUSTUP_HOME:-$toolchain/rustup}
        CARGO_HOME=${CARGO_HOME:-$toolchain/cargo}
        export RUSTUP_HOME CARGO_HOME
        ;;
esac

echo "== cargo test"
"$cargo_bin" test --workspace -q

echo "== engine selftest"
"$root/native/engine/selftest.sh" | tail -1

echo "== bootstrap selftest"
if command -v node >/dev/null 2>&1; then
    node "$root/arkts/bootstrap/selftest.js"
elif [ -x "$toolchain/node/bin/node" ]; then
    "$toolchain/node/bin/node" "$root/arkts/bootstrap/selftest.js"
else
    echo "run-all: node not found (required for arkts/bootstrap/selftest.js)" >&2
    exit 2
fi

echo "== P4 pre-work (profiles trust + HAP signature boundary)"
"$root/tests/integration/p4.sh" | tail -1

echo "== P1/P2 integration"
"$root/tests/integration/p1.sh" | tail -1

sysroot=${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}
if [ -f "$sysroot/system/lib/ld-musl-x86_64.so.1" ] &&
    [ -f "$sysroot/system/lib64/platformsdk/libark_jsruntime.so" ]; then
    echo "== P3 integration"
    "$root/tests/integration/p3.sh" | tail -1
else
    echo "== P3 integration SKIPPED (no image sysroot at $sysroot)"
    # A skip is not a pass: a fresh checkout (or CI) has no .work/sysroot, so
    # printing OK here would turn "P3 never ran" into a green run.  HAPSIM-
    # P1-P3-OK therefore only ever follows a real P3 run.  Local checkouts
    # that knowingly accept the gap must opt in explicitly.
    echo "HAPSIM-P1-P3-SKIPPED"
    if [ "${HAPSIM_ALLOW_P3_SKIP:-0}" = "1" ]; then
        exit 0
    fi
    exit 2
fi

echo "HAPSIM-P1-P3-OK"
