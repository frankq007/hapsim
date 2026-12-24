#!/usr/bin/env bash
# P6-H hard gate: deterministic HAP metadata JSON mutation fuzzing.
#
# Runs tests/integration/p6h_fuzz.py (Python 3 standard library only) against
# the real CLI.  The oracle is target/debug/hapsim: preflight reads
# module.json/config.json and parses them with hapsim_profile::json, so the
# shipped binary is the parser under test.  No network, no emulator, no KVM.
#
# Each of the two mutator runs has a hard 60 s cap (override with
# HAPSIM_P6H_TIMEOUT), and the combined elapsed time is then checked against
# the same 60 s budget; the worst case is therefore ~2x60 s before the gate
# fails.  The CLI build is shared with p4.sh/p6d and is cached by cargo, so it
# is not part of the fuzz budget.
#
# Determinism: the Python stdout is the corpus + case list + a counts line and
# is byte-identical across runs on the same commit.  The wrapper runs the
# mutator twice and byte-compares the two outputs, then prints one; only the
# final `elapsed=` field on this wrapper's marker line may differ.
set -eu
set -o pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

fail() {
    echo "p6h: $*" >&2
    exit 1
}

# Same cargo discovery as p6d.sh / p6e.sh / p4.sh / run-all.sh.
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
        echo "p6h: cargo not found; install Rust or set CARGO" >&2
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
        echo "p6h: python3 not found (required for the deterministic mutator)" >&2
        exit 2
    fi
fi

fixtures=$root/tests/hap
[ -d "$fixtures" ] || fail "missing $fixtures"
mutator=$root/tests/integration/p6h_fuzz.py
[ -f "$mutator" ] || fail "missing $mutator"

budget=${HAPSIM_P6H_TIMEOUT:-60}
out=$(mktemp "${TMPDIR:-/tmp}/hapsim-p6h-out.XXXXXX")
out2=$(mktemp "${TMPDIR:-/tmp}/hapsim-p6h-out2.XXXXXX")
err=$(mktemp "${TMPDIR:-/tmp}/hapsim-p6h-err.XXXXXX")
trap 'rm -f "$out" "$out2" "$err"' EXIT

run_once() {
    dest=$1
    if command -v timeout >/dev/null 2>&1; then
        timeout "$budget" "$python_bin" "$mutator" --cli "$cli" \
            --fixtures "$fixtures" >"$dest" 2>"$err"
    else
        "$python_bin" "$mutator" --cli "$cli" --fixtures "$fixtures" >"$dest" 2>"$err"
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

total=$(sed -n 's/^HAPSIM-P6H-CASES total=\([0-9][0-9]*\).*$/\1/p' "$out")
[ -n "$total" ] || fail "mutator did not print HAPSIM-P6H-CASES"

elapsed_ms=$(( (end_ns - start_ns) / 1000000 ))
if [ "$elapsed_ms" -gt $((budget * 1000)) ]; then
    fail "fuzz body took ${elapsed_ms}ms, over the ${budget}s budget"
fi

echo "HAPSIM-P6H-OK cases=$total elapsed=$((elapsed_ms / 1000)).$(( (elapsed_ms % 1000) / 100 ))s"
