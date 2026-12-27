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

# P5 soft gate.  The predicate mirrors what tests/integration/p5.sh (and
# native/shims/build.sh, which p5.sh calls) actually requires to reach a real
# run, so run-all never skips work p5.sh could have done:
#   - missing image loader or libark_jsruntime.so -> skip reason=sysroot
#   - missing p06 closure AND no images       -> skip reason=p06-images
#     (p06 missing alone is fine: p5.sh rebuilds it from the images)
#   - missing OHOS_SRC header dirs            -> skip reason=ohos-src
#     (build.sh needs them for local_sa.cpp)
# A visible image package with p06 present is fine; images are only the
# self-heal source.  Note p06-missing + images-visible is not free: p5.sh
# extracts the P0.6 closure into .work/sysroot-p06 (tens of MB, 39 MB measured
# inside the workspace), which is the documented cost of running instead of
# skipping.
# Everything else p5.sh/build.sh rejects (extraction failure, missing cargo,
# missing SDK clang/libutils) is a real failure whose rc=2 propagates as-is,
# not a skip.  A skip is not a pass.
p5_gate() {
    local sysroot=${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}
    local p06=${HAPSIM_P06_SYSROOT:-$root/.work/sysroot-p06}
    # Same HOME the child sees: the drill never rewrites HOME.
    local images=${HAPSIM_IMAGES:-$HOME/.Huawei/Emulator/deployed/phone7}
    local ohos_src=${OHOS_SRC:-/home/frankq/openharmony}
    local reason=""
    if [ ! -f "$sysroot/system/lib/ld-musl-x86_64.so.1" ] ||
        [ ! -f "$sysroot/system/lib64/platformsdk/libark_jsruntime.so" ]; then
        reason=sysroot
    elif [ ! -f "$p06/system/lib64/platformsdk/libruntime.z.so" ] &&
        [ ! -d "$images" ]; then
        reason=p06-images
    elif [ ! -d "$ohos_src/foundation/systemabilitymgr/samgr/interfaces/innerkits/samgr_proxy/include" ] ||
        [ ! -d "$ohos_src/foundation/communication/ipc/interfaces/innerkits/ipc_core/include" ] ||
        [ ! -d "$ohos_src/commonlibrary/c_utils/base/include" ]; then
        reason=ohos-src
    fi
    # Deterministic drill hook: force the missing branch on a machine that has
    # everything, so the skip assertion never depends on the host's contents.
    if [ "${HAPSIM_P5_FORCE_MISSING_SYSROOT:-0}" = "1" ] && [ -z "$reason" ]; then
        reason=forced
    fi
    if [ -n "$reason" ]; then
        # stderr: the `| tail -1` summaries below must not swallow the marker.
        echo "HAPSIM-P5-SKIPPED reason=$reason" >&2
        return 2
    fi
    return 0
}

# The single READY/SKIP consumer.  Every caller goes through this function, so
# the skip branch cannot drift between the drill/self-proof path and the real
# run.  `p5_gate` prints HAPSIM-P5-SKIPPED on a skip and returns 2.
#   - READY + mode=run: execute p5.sh, then return 0.
#   - READY + mode=decide: print HAPSIM-P5-GATE-READY, then return 0.
#   - SKIP: exit 0 when HAPSIM_ALLOW_P5_SKIP=1, else exit 2.  It never falls
#     through to the caller's success path.
p5_gate_apply() {
    local mode=${1:-run}
    local rc=0
    p5_gate || rc=$?
    if [ "$rc" -eq 0 ]; then
        if [ "$mode" = "run" ]; then
            echo "== P5 (image vtable + shim ABI)"
            "$root/tests/integration/p5.sh" | tail -1
        else
            echo "HAPSIM-P5-GATE-READY" >&2
        fi
        return 0
    fi
    if [ "${HAPSIM_ALLOW_P5_SKIP:-0}" = "1" ]; then
        exit 0
    fi
    exit "$rc"
}

# P5-D3e real-emulator soft gate.  The script itself probes the host and
# exits 2 with `HAPSIM-EMU-SKIPPED reason=<why>`; this consumer turns a
# visible skip into rc=2 unless HAPSIM_ALLOW_EMU_SKIP=1.  A skip never prints
# HAPSIM-P1-P3-OK.  Any other non-zero exit is a real failure and propagates.
p5d3e_real_apply() {
    local out err rc
    out=$(mktemp "${TMPDIR:-/tmp}/hapsim-emu-real-out.XXXXXX")
    err=$(mktemp "${TMPDIR:-/tmp}/hapsim-emu-real-err.XXXXXX")
    set +e
    "$root/tests/integration/p5d3e-real.sh" >"$out" 2>"$err"
    rc=$?
    set -e
    if [ "$rc" -eq 0 ]; then
        tail -1 "$out"
        rm -f "$out" "$err"
        return 0
    fi
    if [ "$rc" -eq 2 ] && grep -q '^HAPSIM-EMU-SKIPPED reason=' "$err"; then
        grep 'HAPSIM-EMU-SKIPPED' "$err" >&2
        rm -f "$out" "$err"
        # Mirror p5_gate_apply: an allowed skip exits 0 *without* ever
        # reaching HAPSIM-P1-P3-OK, because a skip is not a pass.
        if [ "${HAPSIM_ALLOW_EMU_SKIP:-0}" = "1" ]; then
            exit 0
        fi
        exit 2
    fi
    sed -n '1,40p' "$err" >&2
    tail -20 "$out" >&2
    rm -f "$out" "$err"
    exit "$rc"
}

# Drill both branches deterministically with HAPSIM_EMU_FORCE_MISSING=1, so
# the skip assertion never depends on what this machine has and no emulator
# is booted.
#
# The forced skip must be rc=2 even when the caller exported
# HAPSIM_ALLOW_EMU_SKIP=1 (the documented CI/no-emulator usage): the drill
# owns its own ALLOW decision and must never inherit the caller's.  A shell
# function cannot be handed to `env -u`, so the helper unsets it in its own
# subshell; the exported-caller case below locks that unset.
p5d3e_forced_apply() {
    ( unset HAPSIM_ALLOW_EMU_SKIP; HAPSIM_EMU_FORCE_MISSING=1 p5d3e_real_apply )
}

p5d3e_real_drill() {
    local err rc
    err=$(mktemp "${TMPDIR:-/tmp}/hapsim-emu-drill.XXXXXX")
    set +e
    env -u HAPSIM_ALLOW_EMU_SKIP HAPSIM_EMU_FORCE_MISSING=1 \
        "$root/tests/integration/p5d3e-real.sh" >/dev/null 2>"$err"
    rc=$?
    set -e
    if [ "$rc" -ne 2 ] || ! grep -q 'HAPSIM-EMU-SKIPPED reason=forced' "$err"; then
        sed -n '1,20p' "$err" >&2
        rm -f "$err"
        echo "run-all: emulator soft-gate drill expected rc=2 + reason=forced, got rc=$rc" >&2
        exit 1
    fi
    set +e
    p5d3e_forced_apply >/dev/null 2>"$err"
    rc=$?
    set -e
    if [ "$rc" -ne 2 ]; then
        sed -n '1,20p' "$err" >&2
        rm -f "$err"
        echo "run-all: forced emulator skip expected rc=2, got rc=$rc" >&2
        exit 1
    fi
    # A caller with ALLOW=1 exported must not turn the forced drill green.
    set +e
    ( export HAPSIM_ALLOW_EMU_SKIP=1; p5d3e_forced_apply ) >/dev/null 2>"$err"
    rc=$?
    set -e
    if [ "$rc" -ne 2 ]; then
        sed -n '1,20p' "$err" >&2
        rm -f "$err"
        echo "run-all: forced emulator skip must ignore the caller's ALLOW=1, got rc=$rc" >&2
        exit 1
    fi
    # The real consumer still honours an explicit ALLOW=1.
    set +e
    ( HAPSIM_EMU_FORCE_MISSING=1 HAPSIM_ALLOW_EMU_SKIP=1 p5d3e_real_apply ) >/dev/null 2>"$err"
    rc=$?
    set -e
    if [ "$rc" -ne 0 ]; then
        sed -n '1,20p' "$err" >&2
        rm -f "$err"
        echo "run-all: forced emulator skip + ALLOW expected rc=0, got rc=$rc" >&2
        exit 1
    fi
    rm -f "$err"
    echo "HAPSIM-EMU-GATE-DRILL-OK forced-rc=2 allow-rc=0" >&2
}

# Gate-only decision mode, used by the drill: exercise the shared decision
# without running the chain.  p5_gate_apply owns the exit semantics.
if [ "${HAPSIM_P5_GATE_SELFTEST:-0}" = "1" ]; then
    p5_gate_apply decide
    exit 0
fi

# gate_run <fake-dir> <label> <want-rc> <want-stderr> [VAR=value ...]
# One gate-only sub-run of this script against the synthetic tree.
gate_run() {
    local fake=$1
    local gate_label=$2
    local gate_want_rc=$3
    local gate_want_text=$4
    shift 4
    local gate_err gate_rc
    gate_err=$(mktemp "${TMPDIR:-/tmp}/hapsim-p5-drill.XXXXXX")
    set +e
    # Unset caller switches: FORCE would mask the per-reason drills, ALLOW
    # would turn an rc=2 drill into rc=0, and GATE_ONLY_MAIN would re-enter
    # this function in the child.
    env -u HAPSIM_ALLOW_P5_SKIP -u HAPSIM_P5_FORCE_MISSING_SYSROOT \
        -u HAPSIM_P5_GATE_ONLY_MAIN HAPSIM_P5_GATE_SELFTEST=1 "$@" \
        "$root/tests/integration/run-all.sh" >/dev/null 2>"$gate_err"
    gate_rc=$?
    set -e
    if [ "$gate_rc" -ne "$gate_want_rc" ] ||
        ! grep -q "$gate_want_text" "$gate_err"; then
        sed -n '1,20p' "$gate_err" >&2
        rm -f "$gate_err"
        echo "run-all: P5 gate drill '$gate_label' expected rc=$gate_want_rc + '$gate_want_text', got rc=$gate_rc" >&2
        exit 1
    fi
    rm -f "$gate_err"
}

# gate_run_main <fake-dir> <label> <want-rc> <want-stderr> <forbidden-stdout>
#                     [VAR=value ...]
# One sub-run through the real main gate path: HAPSIM_P5_GATE_ONLY_MAIN=1
# skips cargo/integration but calls the same p5_gate_apply the normal run
# does.  HAPSIM_P5_GATE_SKIP_DRILL=1 keeps that child from recursing into the
# drill.  The forbidden marker proves a skip did not fall through to
# HAPSIM-P1-P3-OK.
gate_run_main() {
    local fake=$1
    local gate_label=$2
    local gate_want_rc=$3
    local gate_want_text=$4
    local gate_forbid=$5
    shift 5
    local gate_out gate_err gate_rc
    gate_out=$(mktemp "${TMPDIR:-/tmp}/hapsim-p5-main.XXXXXX")
    gate_err=$(mktemp "${TMPDIR:-/tmp}/hapsim-p5-main.XXXXXX")
    set +e
    env -u HAPSIM_ALLOW_P5_SKIP -u HAPSIM_P5_FORCE_MISSING_SYSROOT \
        -u HAPSIM_P5_GATE_SELFTEST -u HAPSIM_P5_GATE_SKIP_DRILL \
        HAPSIM_P5_GATE_ONLY_MAIN=1 HAPSIM_P5_GATE_SKIP_DRILL=1 "$@" \
        "$root/tests/integration/run-all.sh" >"$gate_out" 2>"$gate_err"
    gate_rc=$?
    set -e
    if [ "$gate_rc" -ne "$gate_want_rc" ] ||
        ! grep -q "$gate_want_text" "$gate_err" ||
        grep -q "$gate_forbid" "$gate_out"; then
        sed -n '1,20p' "$gate_err" >&2
        sed -n '1,20p' "$gate_out" >&2
        rm -f "$gate_out" "$gate_err"
        echo "run-all: P5 main-gate drill '$gate_label' expected rc=$gate_want_rc + '$gate_want_text' and no '$gate_forbid', got rc=$gate_rc" >&2
        exit 1
    fi
    rm -f "$gate_out" "$gate_err"
}

# Drill every branch deterministically against synthetic paths, so no branch
# depends on what this machine has.  Shared by the normal flow and by the
# self-proof child (HAPSIM_P5_GATE_ONLY_MAIN=1).
p5_drill() {
    local fake
    fake=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p5-gate.XXXXXX")
    mkdir -p "$fake/sysroot/system/lib" \
        "$fake/sysroot/system/lib64/platformsdk" \
        "$fake/loader-only/system/lib" \
        "$fake/p06/system/lib64/platformsdk" "$fake/images" "$fake/no-ohos-src"
    : >"$fake/sysroot/system/lib/ld-musl-x86_64.so.1"
    : >"$fake/sysroot/system/lib64/platformsdk/libark_jsruntime.so"
    : >"$fake/loader-only/system/lib/ld-musl-x86_64.so.1"
    : >"$fake/p06/system/lib64/platformsdk/libruntime.z.so"
    local dir
    for dir in \
        foundation/systemabilitymgr/samgr/interfaces/innerkits/samgr_proxy/include \
        foundation/communication/ipc/interfaces/innerkits/ipc_core/include \
        commonlibrary/c_utils/base/include; do
        mkdir -p "$fake/ohos/$dir"
    done
    # forced skip, then the same skip explicitly allowed; neither prints OK.
    gate_run "$fake" forced 2 'HAPSIM-P5-SKIPPED reason=forced' \
        HAPSIM_IMAGE_SYSROOT="$fake/sysroot" HAPSIM_P06_SYSROOT="$fake/p06" \
        HAPSIM_IMAGES="$fake/images" OHOS_SRC="$fake/ohos" \
        HAPSIM_P5_FORCE_MISSING_SYSROOT=1
    gate_run "$fake" forced-allow 0 'HAPSIM-P5-SKIPPED reason=forced' \
        HAPSIM_IMAGE_SYSROOT="$fake/sysroot" HAPSIM_P06_SYSROOT="$fake/p06" \
        HAPSIM_IMAGES="$fake/images" OHOS_SRC="$fake/ohos" \
        HAPSIM_P5_FORCE_MISSING_SYSROOT=1 HAPSIM_ALLOW_P5_SKIP=1
    # Per-reason predicates, all independent of this machine's real contents.
    gate_run "$fake" sysroot 2 'HAPSIM-P5-SKIPPED reason=sysroot' \
        HAPSIM_IMAGE_SYSROOT="$fake/empty"
    # A loader-only sysroot must skip as sysroot, not slip into p5.sh and die
    # at libutils.z.so with a message that points at the wrong file.
    gate_run "$fake" sysroot-no-ark 2 'HAPSIM-P5-SKIPPED reason=sysroot' \
        HAPSIM_IMAGE_SYSROOT="$fake/loader-only" HAPSIM_P06_SYSROOT="$fake/p06" \
        HAPSIM_IMAGES="$fake/images" OHOS_SRC="$fake/ohos"
    gate_run "$fake" p06-images 2 'HAPSIM-P5-SKIPPED reason=p06-images' \
        HAPSIM_IMAGE_SYSROOT="$fake/sysroot" HAPSIM_P06_SYSROOT="$fake/empty" \
        HAPSIM_IMAGES="$fake/no-images"
    gate_run "$fake" ohos-src 2 'HAPSIM-P5-SKIPPED reason=ohos-src' \
        HAPSIM_IMAGE_SYSROOT="$fake/sysroot" HAPSIM_P06_SYSROOT="$fake/p06" \
        HAPSIM_IMAGES="$fake/images" OHOS_SRC="$fake/no-ohos-src"
    # Reachability: a missing p06 alone is not a skip (p5.sh self-heals it from
    # the images), and a missing image package alone is not a skip either.
    gate_run "$fake" p06-selfheal 0 'HAPSIM-P5-GATE-READY' \
        HAPSIM_IMAGE_SYSROOT="$fake/sysroot" HAPSIM_P06_SYSROOT="$fake/empty" \
        HAPSIM_IMAGES="$fake/images" OHOS_SRC="$fake/ohos"
    gate_run "$fake" p06-only 0 'HAPSIM-P5-GATE-READY' \
        HAPSIM_IMAGE_SYSROOT="$fake/sysroot" HAPSIM_P06_SYSROOT="$fake/p06" \
        HAPSIM_IMAGES="$fake/no-images" OHOS_SRC="$fake/ohos"
    # Real main-gate path, not the decision-only copy: a forced skip must
    # exit 2 and must never fall through to HAPSIM-P1-P3-OK.  This is what
    # catches a skip branch that was turned into "continue".
    gate_run_main "$fake" forced-main 2 'HAPSIM-P5-SKIPPED reason=forced' \
        'HAPSIM-P1-P3-OK' \
        HAPSIM_IMAGE_SYSROOT="$fake/sysroot" HAPSIM_P06_SYSROOT="$fake/p06" \
        HAPSIM_IMAGES="$fake/images" OHOS_SRC="$fake/ohos" \
        HAPSIM_P5_FORCE_MISSING_SYSROOT=1
    rm -rf "$fake"
    echo "HAPSIM-P5-GATE-DRILL-OK forced-rc=2 allow-rc=0 reasons=sysroot,p06-images,ohos-src selfheal=ready main=skip-rc-2" >&2
}

# Self-proof short circuit: the self-proof only needs the drill plus the real
# main gate path (it guards env leakage, markers and rc).  Running
# cargo/selftests/p1/p3/p4/p5 here would double the runtime and would expose
# this child to unrelated unit-test flakes.  p5_gate_apply is the same
# function the normal run uses, so this child exercises the real skip branch.
# HAPSIM_P5_GATE_SKIP_DRILL=1 lets gate_run_main reuse this path without
# recursing into the drill.
if [ "${HAPSIM_P5_GATE_ONLY_MAIN:-0}" = "1" ]; then
    if [ "${HAPSIM_P5_GATE_SKIP_DRILL:-0}" != "1" ]; then
        p5_drill
    fi
    p5_gate_apply run
    exit 0
fi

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

# Tool hard gate: extract_sysroot.py must not report a zero-entry extraction as
# success.  Uses synthetic ext2 images only (mke2fs/debugfs, no emulator and no
# image package); a qcow2-only deploy dir is the documented 0-entry input.
echo "== extract_sysroot.py empty-extract gate"
"$root/tests/integration/p6i-extract.sh" | tail -1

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

# P6-D hard gate: deterministic HAP preflight mutation fuzzing.  No network,
# no emulator; the fuzz body is capped at 60 s and the case list is
# byte-identical across runs.  Placed right after P4 so a preflight regression
# surfaces next to the fixture acceptance it extends.
echo "== P6-D (deterministic HAP preflight mutation fuzz)"
"$root/tests/integration/p6d-fuzz.sh" | tail -1

# P6-E hard gate: deterministic engine conf/param/argv mutation fuzzing.  The
# oracle is the host engine (native/engine/build.sh) plus the real CLI; no
# network, no emulator, no KVM.  Placed right after P6-D so a parsing
# regression surfaces next to the other mutation gate.  The body is capped at
# 60 s and is run twice to prove byte-identical output.
echo "== P6-E (deterministic engine conf/arg parsing mutation fuzz)"
"$root/tests/integration/p6e-fuzz.sh" | tail -1

# P6-H hard gate: deterministic module.json/config.json mutation fuzzing.  The
# oracle is the same real CLI (P4-A preflight), so it needs no engine or
# emulator.  Placed right after P6-E so a JSON-parser/whitelist regression
# surfaces next to the other parsing gates.  The wrapper gives each of its two
# runs a 60 s cap and then checks the combined elapsed time against the same
# 60 s budget, so the worst case is ~2x60 s before it fails (normal ~1 s).
# HAPSIM_P6H_TIMEOUT is unset so a caller's environment cannot enlarge the gate.
echo "== P6-H (deterministic HAP metadata JSON mutation fuzz)"
env -u HAPSIM_P6H_TIMEOUT "$root/tests/integration/p6h-fuzz.sh" | tail -1

# P7-A hard gate: host replay of the committed O5 fixture plus the hostile
# input matrix.  Host-only (no hdc/emulator/uitest/engine/sysroot), so it is
# unconditional and unaffected by the P3 sysroot skip below.  The body is
# capped at 5 s and a missing cargo/python is a failure, never a skip.
echo "== P7-A (O5 replay fixture + hostile matrix)"
"$root/tests/integration/p7a-replay.sh" | tail -1

# P7-B ③ hard gate: the unattended skip exit pair (2 default, 0 with
# HAPSIM_ALLOW_EMU_SKIP=1) with a fake hdc and no display.  Host-only, no
# emulator/KVM/network, runs in seconds; it is the machine guard for the
# `2,0` rows that tools/docs-token-check.py cannot see.
echo "== P7-B unattended skip semantics (fake hdc)"
"$root/tests/integration/p7b-unattended.sh" | tail -1

# P7-B ③ stop identity hard gate: pidfile fallback must match the recorded
# O4_WORK/O4_INSTANCE and the pid's argv (`-start <instance>` and
# `-instancePath <workspace>/deployed`); an unrelated live pid is never
# signalled, a matching stand-in is stopped through o4_kill_pid, and a
# recorder TERM keeps the pidfile for the stop that follows.  Host-only, no
# emulator/KVM/network, a few seconds.
echo "== P7-B stop identity (pidfile + argv)"
"$root/tests/integration/p7b-stop-identity.sh" | tail -1

echo "== P1/P2 integration"
"$root/tests/integration/p1.sh" | tail -1

# Hard gate: fake hdc only, so it runs on every host (no emulator, no
# network, no KVM).  It also asserts the off path is byte-identical to the
# pre-change golden snapshots.
echo "== P5-D3e emulator orchestration (fake hdc)"
"$root/tests/integration/p5d3e.sh" | tail -1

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

echo "== P5-D0 page execution (1.1 runtime facade)"
"$root/tests/integration/p5d0.sh" | tail -1

echo "== P5-D1 software frame sink (CPU pixels)"
"$root/tests/integration/p5d1.sh" | tail -1

# P8-A hard gate: the real HAP page/ability records are probed in the host
# engine, not string-scanned.  Baseline mode is the green ratchet (assertion
# mutation is a separate drill); strict mode stays red until P8-B closes the
# 22-name gap.  Both are host-only and bounded (~1s each today).
echo "== P8-A ArkUI facade gap (HAP records -> host engine)"
timeout 120 "$root/tests/integration/p8-facade-gate.sh" \
    --baseline "$root/tools/p8/expected-gap.tsv" | tail -1
timeout 120 "$root/tests/integration/p8-facade-gate-mutation.sh" | tail -1

# P8-B entry hard gate: execute the committed complex HAP's Index record on
# the image 1.1 runtime with the entry facade and assert the first static
# frame.  Baseline mode is the ratchet; a mismatch is a failure, never a
# disguised strict pass.  The wrapper enforces a 120 s cap.  This runs after
# both P8-A stages because P8-A owns the per-record global-load census while
# this gate owns real entry execution.
echo "== P8-C product entry (CLI -> engine -> HAP Index record first frame)"
entry_log=$(mktemp "${TMPDIR:-/tmp}/hapsim-p8-entry-runall.XXXXXX")
set +e
timeout 120 "$root/tests/integration/p8-facade-entry.sh" \
    --baseline "$root/tools/p8/entry-expected.tsv" >"$entry_log" 2>&1
entry_rc=$?
set -e
tail -1 "$entry_log"
if [ "$entry_rc" -ne 0 ]; then
    sed -n '1,40p' "$entry_log" >&2
    rm -f "$entry_log"
    echo "run-all: P8-B entry gate failed rc=$entry_rc" >&2
    exit "$entry_rc"
fi
rm -f "$entry_log"

# P8-C classifier negative: a committed HAP with module.json but no
# ets/modules.abc must be refused with the typed exit code 2 before
# launcher.conf is written.  This is the end-to-end reference the reason
# table lacked; the other five entry-* classifiers stay marked
# "classifier-only" in tools/reason-exits.tsv.
echo "== P8-C entry-abc-missing classifier (no ets/modules.abc)"
timeout 120 "$root/tests/integration/p8-facade-entry-abc-missing.sh" | tail -1

# P8-E entry guard cells.  (1) The CLI guard: --entry-chain without
# --entry-mocks-abc is a usage error (exit 2) and writes no launcher.conf.
# (2) The launcher guard: a conf written by the product CLI has its
# entry_mocks_abc line deleted; the product engine must reject the resulting
# entry_chain-without-mocks conf as config-error (exit 2), not reach the
# runtime and not print MOCKS-OK.  The tamper cell is red-able: removing the
# launcher guard and rebuilding the engine makes it fail.  A 120 s wrapper
# timeout is a nonzero exit, never a pass.
echo "== P8-E entry chain guard (CLI usage: --entry-chain needs mocks)"
timeout 120 "$root/tests/integration/p8-facade-entry-chain-guard.sh" | tail -1
echo "== P8-E entry conf tamper guard (engine: entry_chain needs mocks)"
timeout 120 "$root/tests/integration/p8-facade-entry-conf-tamper.sh" | tail -1

# P8-D ViewPU semantics hard gate: on the same product CLI/engine path, drive
# the committed complex Index's real @State/ForEach setters and the committed
# ViewPU fixture's if/else, @Prop, @Link, ForEach and lifecycle, asserting
# every before/after UITree snapshot.  Baseline mode is the ratchet.  The
# update-id assertions require each flush's updateFn elmtIds to equal the
# recorded dependents (each once), so the mutation drill is red in BOTH
# directions: under-mark (no dirty marking) and over-mark (id+1 marked too).
# A separate cell runs the same driver with options.updates false/true and
# requires byte-identical n/text on every step.  Host-only plus the image
# runtime, no emulator.
echo "== P8-D ViewPU semantics (partial update / if / ForEach / @Prop @Link / lifecycle)"
viewpu_log=$(mktemp "${TMPDIR:-/tmp}/hapsim-p8-viewpu-runall.XXXXXX")
set +e
timeout 180 "$root/tests/integration/p8-facade-viewpu.sh" \
    --baseline "$root/tools/p8/viewpu-expected.tsv" >"$viewpu_log" 2>&1
viewpu_rc=$?
set -e
tail -1 "$viewpu_log"
if [ "$viewpu_rc" -ne 0 ]; then
    sed -n '1,60p' "$viewpu_log" >&2
    rm -f "$viewpu_log"
    echo "run-all: P8-D ViewPU gate failed rc=$viewpu_rc" >&2
    exit "$viewpu_rc"
fi
rm -f "$viewpu_log"
timeout 300 "$root/tests/integration/p8-facade-viewpu-mutation.sh" | tail -1

# P8-E interaction-chain hard gate: the committed complex HAP's own
# pages/Index/Detail/Settings records run through the product CLI with the
# runtime's kit-mock registration (SetBundleName + SetMockModuleList, no
# symbol interception).  Strict and baseline cover seven snapshots against the
# seven P6 canonical UITrees 1:1 (documented diffs only), the real handler
# hilog lines, router push/back events, three click-induced changes and the
# honest "full build + offset" List.  Negative drills must be typed reds
# (EVENT-MISSING / EVENT-IMPORT-MISSING / the product-form gutted-mock abc with
# zero echo) and both mutation drills (onClick no-op, pushUrl no-op) must be
# red, then restored from /tmp via cp and green.  The mock abc is rebuilt from
# committed sources and sha-verified every run.
echo "== P8-E interaction chain (kit mocks / router stack / clicks / List scroll)"
chain_log=$(mktemp "${TMPDIR:-/tmp}/hapsim-p8-chain-runall.XXXXXX")
set +e
timeout 300 "$root/tests/integration/p8-facade-chain.sh" \
    --baseline "$root/tools/p8/chain-baseline.tsv" >"$chain_log" 2>&1
chain_rc=$?
set -e
tail -1 "$chain_log"
if [ "$chain_rc" -ne 0 ]; then
    sed -n '1,80p' "$chain_log" >&2
    rm -f "$chain_log"
    echo "run-all: P8-E chain gate failed rc=$chain_rc" >&2
    exit "$chain_rc"
fi
rm -f "$chain_log"

# P8-F components-app coverage gate: the second committed app's own
# Index/Detail records run through the same product CLI + runtime kit-mock
# registration, with the shared facade now owning Grid/GridItem/Swiper and the
# FlexAlign/TextAlign enum members.  It asserts the exact 60 ForEach cells
# under the Grid, TextAlign.Center recorded on every cell, a real tap through
# the compiled handler (hilog + router.pushUrl pages/Detail), the Detail
# record's Swiper with two FlexAlign.Center slides, and router.back restoring
# the home tree byte-for-byte.  The components bundle's mock abc is rebuilt
# from committed sources and its keyed sha256 sidecar entry is verified every
# run; three mutation drills (Grid install roster, TextAlign.Center, TextAlign
# dropped from REQUIRED+install) must be typed reds and restored from /tmp via
# cp.  The baseline run also asserts the facade's `FACADE-OK globals=` roster
# equals the committed tools/p8/facade-required.txt (`HAPSIM-P8-ROSTER-OK
# count=27`).  This app has no Toggle/List and the gate does not require them.
echo "== P8-F components app (Grid/GridItem/Swiper/FlexAlign/TextAlign)"
components_log=$(mktemp "${TMPDIR:-/tmp}/hapsim-p8-components-runall.XXXXXX")
set +e
timeout 300 "$root/tests/integration/p8-facade-components.sh" \
    --baseline "$root/tools/p8/components-baseline.tsv" >"$components_log" 2>&1
components_rc=$?
set -e
tail -1 "$components_log"
if [ "$components_rc" -ne 0 ]; then
    sed -n '1,80p' "$components_log" >&2
    rm -f "$components_log"
    echo "run-all: P8-F components gate failed rc=$components_rc" >&2
    exit "$components_rc"
fi
rm -f "$components_log"

echo "== P5-D2 local libwm window facade over the D1 sink"
"$root/tests/integration/p5d2.sh" | tail -1

echo "== P5 soft-gate drill"
p5_drill

# Outer self-proof: the caller-facing combination from the bug report
# (`FORCE + ALLOW` over a full run) must exit 0 with the marker on stderr, not
# 1.  The child takes the HAPSIM_P5_GATE_ONLY_MAIN short circuit: it runs the
# drill and the main gate decision, then exits, so it proves the env leak and
# rc semantics without re-running cargo/integration or re-exposing unrelated
# unit-test flakes.  HAPSIM_P5_SELFPROOF_ACTIVE keeps it from spawning another
# self-proof of its own.
if [ "${HAPSIM_P5_SELFPROOF_ACTIVE:-0}" != "1" ]; then
    self_out=$(mktemp "${TMPDIR:-/tmp}/hapsim-p5-self.XXXXXX")
    self_err=$(mktemp "${TMPDIR:-/tmp}/hapsim-p5-self.XXXXXX")
    set +e
    HAPSIM_P5_SELFPROOF_ACTIVE=1 HAPSIM_P5_GATE_ONLY_MAIN=1 \
        HAPSIM_P5_FORCE_MISSING_SYSROOT=1 HAPSIM_ALLOW_P5_SKIP=1 \
        "$root/tests/integration/run-all.sh" >"$self_out" 2>"$self_err"
    self_rc=$?
    set -e
    if [ "$self_rc" -ne 0 ] || ! grep -q 'HAPSIM-P5-SKIPPED' "$self_err"; then
        sed -n '1,20p' "$self_err" >&2
        tail -20 "$self_out" >&2
        rm -f "$self_out" "$self_err"
        echo "run-all: FORCE+ALLOW full run expected rc=0 + HAPSIM-P5-SKIPPED on stderr, got rc=$self_rc" >&2
        exit 1
    fi
    # FORCE without ALLOW must exit 2 through the same main gate path and
    # must not fall through to the success marker.  This is the direct
    # mutation lock on the main skip branch.
    set +e
    env -u HAPSIM_ALLOW_P5_SKIP \
        HAPSIM_P5_SELFPROOF_ACTIVE=1 HAPSIM_P5_GATE_ONLY_MAIN=1 \
        HAPSIM_P5_FORCE_MISSING_SYSROOT=1 \
        "$root/tests/integration/run-all.sh" >"$self_out" 2>"$self_err"
    self_rc=$?
    set -e
    if [ "$self_rc" -ne 2 ] || ! grep -q 'HAPSIM-P5-SKIPPED' "$self_err" ||
        grep -q 'HAPSIM-P1-P3-OK' "$self_out"; then
        sed -n '1,20p' "$self_err" >&2
        tail -20 "$self_out" >&2
        rm -f "$self_out" "$self_err"
        echo "run-all: FORCE full run expected rc=2 + HAPSIM-P5-SKIPPED and no P1-P3-OK, got rc=$self_rc" >&2
        exit 1
    fi
    rm -f "$self_out" "$self_err"
    echo "HAPSIM-P5-SELFPROOF-OK forced-rc=2 forced-allow-rc=0" >&2
fi

echo "== P5 gate"
p5_gate_apply run

# P5-D3e real-emulator soft gate.  The drill first proves both branches with a
# forced skip; the real call then either runs the e2e (prerequisites present),
# skips visibly (rc=2 unless HAPSIM_ALLOW_EMU_SKIP=1), or fails.  A skip never
# reaches HAPSIM-P1-P3-OK.
echo "== P5-D3e emulator soft gate"
p5d3e_real_drill
p5d3e_real_apply

echo "HAPSIM-P1-P3-OK"
