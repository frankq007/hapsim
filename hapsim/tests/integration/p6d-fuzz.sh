#!/usr/bin/env bash
# P6-D hard gate: deterministic HAP preflight mutation fuzzing.
#
# Runs tests/integration/p6d_fuzz.py (Python 3 standard library only) against
# the real CLI.  No network, no emulator, no KVM.  The fuzz body has a hard
# 60 s budget (override with HAPSIM_P6D_TIMEOUT); exceeding it fails the gate.
# The CLI build is shared with p4.sh and cached by cargo, so it is not part of
# the fuzz budget.
#
# Determinism: the Python stdout is the case list + a counts line and is
# byte-identical across runs on the same commit.  Only the final
# `elapsed=` field on this wrapper's marker line may differ.
set -eu
set -o pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

fail() {
    echo "p6d: $*" >&2
    exit 1
}

# Same cargo discovery as p4.sh / run-all.sh: the workspace toolchain lives in
# .work/toolchain and needs RUSTUP_HOME/CARGO_HOME pointed at it.
toolchain=$root/.work/toolchain
cargo_bin=${CARGO:-}
if [ -z "$cargo_bin" ]; then
    if command -v cargo >/dev/null 2>&1; then
        cargo_bin=cargo
    elif [ -x "$toolchain/cargo/bin/cargo" ]; then
        cargo_bin=$toolchain/cargo/bin/cargo
    elif [ -x "$HOME/.cargo/bin/cargo" ]; then
        cargo_bin=$HOME/.cargo/bin/cargo
    else
        echo "p6d: cargo not found; install Rust or set CARGO" >&2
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

"$cargo_bin" build -q -p hapsim-cli || fail "cargo build -p hapsim-cli failed"
cli=$root/target/debug/hapsim
[ -x "$cli" ] || fail "missing $cli"

python_bin=${PYTHON:-}
if [ -z "$python_bin" ]; then
    if command -v python3 >/dev/null 2>&1; then
        python_bin=python3
    elif [ -x "$toolchain/python3/bin/python3" ]; then
        python_bin=$toolchain/python3/bin/python3
    else
        # A hard gate that cannot run is a failure, never a silent skip.
        echo "p6d: python3 not found (required for the deterministic mutator)" >&2
        exit 2
    fi
fi

fixtures=$root/tests/hap
[ -d "$fixtures" ] || fail "missing $fixtures"
mutator=$root/tests/integration/p6d_fuzz.py
[ -f "$mutator" ] || fail "missing $mutator"

budget=${HAPSIM_P6D_TIMEOUT:-60}
out=$(mktemp "${TMPDIR:-/tmp}/hapsim-p6d-out.XXXXXX")
err=$(mktemp "${TMPDIR:-/tmp}/hapsim-p6d-err.XXXXXX")
trap 'rm -f "$out" "$err"' EXIT

start_ns=$(date +%s%N)
set +e
if command -v timeout >/dev/null 2>&1; then
    timeout "$budget" "$python_bin" "$mutator" --cli "$cli" --fixtures "$fixtures" \
        >"$out" 2>"$err"
    rc=$?
else
    # No coreutils timeout: enforce the same budget with a wall-clock assert.
    "$python_bin" "$mutator" --cli "$cli" --fixtures "$fixtures" >"$out" 2>"$err"
    rc=$?
fi
end_ns=$(date +%s%N)
set -e

# Surface the per-case lines and the counts line.
cat "$out"

if [ "$rc" -eq 124 ]; then
    cat "$err" >&2
    fail "timed out after ${budget}s (hard gate budget)"
fi
if [ "$rc" -ne 0 ]; then
    cat "$err" >&2
    exit "$rc"
fi

total=$(sed -n 's/^HAPSIM-P6D-CASES total=\([0-9][0-9]*\).*$/\1/p' "$out")
[ -n "$total" ] || fail "mutator did not print HAPSIM-P6D-CASES"

elapsed_ms=$(( (end_ns - start_ns) / 1000000 ))
if [ "$elapsed_ms" -gt $((budget * 1000)) ]; then
    fail "fuzz body took ${elapsed_ms}ms, over the ${budget}s budget"
fi

echo "HAPSIM-P6D-OK cases=$total elapsed=$((elapsed_ms / 1000)).$(( (elapsed_ms % 1000) / 100 ))s"
