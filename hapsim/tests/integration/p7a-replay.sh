#!/usr/bin/env bash
# P7-A hard gate: host O5 replay of the committed fixture + hostile matrix.
#
# No network, no emulator, no KVM.  The oracle is the real CLI, so the shipped
# replay validator is what is under test.  p7a_replay.py checks:
#   - primary positive: tests/fixtures/o5, a real phone7 recording cropped to
#     the P6-COUNT/TAP region (300x120/frame, 323 KB), per-frame sha,
#     canonical UITree, final state, output SHA256SUMS, and two replays
#     byte-identical;
#   - secondary positive: tests/fixtures/o5-synthetic (48x32) covers the D1
#     PAM/RGBA formats and the size boundary;
#   - negative (on the real fixture, 22 cases): tampered sha / manifest not
#     covered by SHA256SUMS -> 1; SHA256SUMS present but missing the
#     manifest.json line / missing/extra/order/unsafe (symlink, `../`,
#     absolute, backslash, drive, NUL)/oversized manifest/oversized PNG/
#     over-2M-pixels/bad IDAT/oversized or aggregate SHA256SUMS/root file
#     over the asset cap/dangling input reference/bundle/out-exists -> 2,
#     each fail-closed with no partial output.  Shared reasons pin a
#     `failureDetail` substring, and the case count is asserted.
#   - the primary positive also asserts frames 1 and 2 differ (sha + pixels).
# The budget is 5 s for the body; the CLI build is cached and runs outside it
# (the same split as p6d/p6e/p6h).  A missing cargo is a failure, never a skip.
set -eu
set -o pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

fail() {
    echo "p7a-replay: $*" >&2
    exit 1
}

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
        echo "p7a-replay: cargo not found; install Rust or set CARGO" >&2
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
    else
        echo "p7a-replay: python3 not found; install Python 3 or set PYTHON" >&2
        exit 2
    fi
fi

"$python_bin" -I "$root/tests/integration/p7a_replay.py" \
    --cli "$cli" --fixture "$root/tests/fixtures/o5" \
    --synthetic-fixture "$root/tests/fixtures/o5-synthetic" | tail -1
