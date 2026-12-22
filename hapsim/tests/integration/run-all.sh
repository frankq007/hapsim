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
# Not `-q`: quiet mode suppresses cargo's `Running <target>` lines, and the
# test-count gate below needs them to split unit tests from the CLI contract
# binary.  The output is tee'd so the same run both reports and is parsed.
# No CARGO_TARGET_DIR: p1.sh/p4.sh hard-code <root>/target/debug/hapsim.
test_log=$(mktemp "${TMPDIR:-/tmp}/hapsim-cargo-test.XXXXXX")
trap 'rm -f "$test_log"' EXIT
"$cargo_bin" test --workspace 2>&1 | tee "$test_log"

# Test-count gate.  README carries exactly one authoritative declaration
#   `cargo test`（workspace N 个：U 单元 + C CLI 黑盒契约）
# and every other mention refers to it instead of repeating numbers.  Sum the
# `test result: ok. N passed` that follows each `Running <target>` line;
# doc-test groups have no `Running` line and are ignored.  Bucket by binary
# name: run_contract is the CLI black-box contract suite, everything else is
# a unit-test binary.  Refuse on any drift in the total or the split.
counts=$(awk '
  /^[[:space:]]*Running / {
    line = $0
    sub(/^[^(]*\(/, "", line)
    sub(/\)[[:space:]]*$/, "", line)
    n = split(line, part, "/")
    bin = part[n]
    sub(/-[0-9a-f]+$/, "", bin)
    want = 1
    next
  }
  want && /^test result: ok\. [0-9]+ passed/ {
    n = $0
    sub(/^test result: ok\. /, "", n)
    sub(/ passed.*/, "", n)
    total += n
    if (bin == "run_contract") cli += n; else unit += n
    want = 0
    next
  }
  END { printf "%d %d %d\n", total, unit, cli }
' "$test_log")
read -r total unit cli <<EOF
$counts
EOF
if [ "$total" -eq 0 ]; then
    echo "test-count gate: parsed no test results from the cargo output" >&2
    exit 1
fi
if [ "$total" -ne $((unit + cli)) ]; then
    echo "test-count gate: parsed total $total != unit $unit + cli $cli" >&2
    exit 1
fi

doc=$(grep -E '`cargo test`（workspace [0-9]+ 个：[0-9]+ 单元 \+ [0-9]+ CLI 黑盒契约）' README.md || true)
doc_lines=$(printf '%s\n' "$doc" | grep -c . || true)
if [ "$doc_lines" -ne 1 ]; then
    echo "test-count gate: README.md must carry exactly one authoritative test-count declaration, found $doc_lines" >&2
    exit 1
fi
doc_total=$(printf '%s\n' "$doc" | sed -E 's/.*workspace ([0-9]+) 个.*/\1/')
doc_unit=$(printf '%s\n' "$doc" | sed -E 's/.*个：([0-9]+) 单元.*/\1/')
doc_cli=$(printf '%s\n' "$doc" | sed -E 's/.*\+ ([0-9]+) CLI 黑盒契约.*/\1/')
if [ "$total" -ne "$doc_total" ] || [ "$unit" -ne "$doc_unit" ] || [ "$cli" -ne "$doc_cli" ]; then
    echo "test-count gate: actual total=$total (unit=$unit, cli=$cli) != README total=$doc_total (unit=$doc_unit, cli=$doc_cli)" >&2
    exit 1
fi
echo "== test counts: $total = $unit unit + $cli CLI contract (matches README)"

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

echo "== P4 (profiles trust + HAP preflight/signature boundary)"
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
