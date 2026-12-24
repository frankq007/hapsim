#!/usr/bin/env bash
# P6-E hard gate: deterministic engine conf/arg parsing mutation fuzzing.
#
# Builds the two real oracles and runs tests/integration/p6e_fuzz.py (Python 3
# standard library only):
#   * native/engine/out/hapsim_engine — host engine from native/engine/build.sh
#     (cc -DHAPSIM_NO_RUNTIME).  It shares conf.c/launcher.c with the image
#     engine, so it is the real parser for launcher.conf, param merge order and
#     argv; no emulator, KVM or network is involved.
#   * target/debug/hapsim — the real Rust CLI for the switch parser.
#
# No network, no emulator, no KVM.  The fuzz body has a hard 60 s budget
# (override with HAPSIM_P6E_TIMEOUT); exceeding it fails the gate.  Builds are
# shared with earlier gates and are not part of the budget.
#
# Determinism: the Python stdout is case lines + a counts line and is
# byte-identical across runs on the same commit.  This wrapper runs the
# mutator twice and byte-compares the two outputs, then prints one; only the
# final `elapsed=` field on this wrapper's marker line may differ.
set -eu
set -o pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

fail() {
    echo "p6e: $*" >&2
    exit 1
}

# Same cargo discovery as p6d.sh / p4.sh / run-all.sh.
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
        # A hard gate that cannot run is a failure, never a silent skip.
        echo "p6e: cargo not found; install Rust or set CARGO" >&2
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

# The engine oracle is rebuilt from source so a stale checked-out binary can
# never turn the gate green.  Missing cc is a hard failure (exit 2), not a skip.
engine_build=$root/native/engine/build.sh
[ -x "$engine_build" ] || fail "missing $engine_build"
engine=$root/.work/p6e-engine/hapsim_engine
rm -rf "$root/.work/p6e-engine"
if ! command -v "${CC:-cc}" >/dev/null 2>&1; then
    echo "p6e: engine build failed: C compiler '${CC:-cc}' not found" >&2
    exit 2
fi
OUT="$root/.work/p6e-engine" "$engine_build" >/dev/null \
    || { echo "p6e: engine build failed (see native/engine/build.sh output)" >&2; exit 2; }
[ -x "$engine" ] || fail "missing $engine after build"

python_bin=${PYTHON:-}
if [ -z "$python_bin" ]; then
    if command -v python3 >/dev/null 2>&1; then
        python_bin=python3
    elif [ -x "$toolchain/python3/bin/python3" ]; then
        python_bin=$toolchain/python3/bin/python3
    else
        echo "p6e: python3 not found (required for the deterministic mutator)" >&2
        exit 2
    fi
fi

fixture=$root/native/engine/tests/launcher.conf
[ -f "$fixture" ] || fail "missing $fixture"
mutator=$root/tests/integration/p6e_fuzz.py
[ -f "$mutator" ] || fail "missing $mutator"

budget=${HAPSIM_P6E_TIMEOUT:-60}
out=$(mktemp "${TMPDIR:-/tmp}/hapsim-p6e-out.XXXXXX")
out2=$(mktemp "${TMPDIR:-/tmp}/hapsim-p6e-out2.XXXXXX")
err=$(mktemp "${TMPDIR:-/tmp}/hapsim-p6e-err.XXXXXX")
trap 'rm -f "$out" "$out2" "$err"' EXIT

run_once() {
    dest=$1
    if command -v timeout >/dev/null 2>&1; then
        timeout "$budget" "$python_bin" "$mutator" --engine "$engine" \
            --cli "$cli" --fixture "$fixture" >"$dest" 2>"$err"
    else
        "$python_bin" "$mutator" --engine "$engine" --cli "$cli" \
            --fixture "$fixture" >"$dest" 2>"$err"
    fi
}

start_ns=$(date +%s%N)
set +e
run_once "$out"
rc=$?
if [ "$rc" -eq 0 ]; then
    run_once "$out2"
    rc=$?
fi
end_ns=$(date +%s%N)
set -e

if [ "$rc" -eq 124 ]; then
    cat "$err" >&2
    fail "timed out after ${budget}s (hard gate budget)"
fi
if [ "$rc" -ne 0 ]; then
    cat "$out"
    cat "$err" >&2
    exit "$rc"
fi

# Determinism proof: the two independent runs must agree byte for byte.
if ! cmp -s "$out" "$out2"; then
    diff -u "$out" "$out2" | head -40 >&2 || true
    fail "two runs of the same commit produced different output"
fi

cat "$out"

total=$(sed -n 's/^HAPSIM-P6E-CASES total=\([0-9][0-9]*\).*$/\1/p' "$out")
[ -n "$total" ] || fail "mutator did not print HAPSIM-P6E-CASES"

elapsed_ms=$(( (end_ns - start_ns) / 1000000 ))
if [ "$elapsed_ms" -gt $((budget * 1000)) ]; then
    fail "fuzz body took ${elapsed_ms}ms, over the ${budget}s budget"
fi

echo "HAPSIM-P6E-OK cases=$total elapsed=$((elapsed_ms / 1000)).$(( (elapsed_ms % 1000) / 100 ))s"
