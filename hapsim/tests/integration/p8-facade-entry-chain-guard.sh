#!/usr/bin/env bash
# P8-E CLI chain-guard negative cell (end to end).
#
# `hapsim run --entry-chain` requires `--entry-mocks-abc`: the chain taps run
# the committed HAP's real handlers, whose @ohos:hilog/router imports must
# resolve.  This cell invokes the real CLI without --entry-mocks-abc and
# requires:
#   * exit 2 (Error::Usage),
#   * the typed usage text "--entry-chain requires --entry-mocks-abc",
#   * the data root itself does not exist afterwards (the refusal happens
#     during argument parsing, before any data-root/instance directory or
#     launcher.conf is created).
#
# It complements the launcher-side config-error guard in
# p8-facade-entry-conf-tamper.sh: the CLI guard and the engine guard are
# separate producers, and neither emits the reason token entry-mocks-missing
# (see tools/reason-exits.tsv).  This cell needs only the CLI (no engine or
# image sysroot).
#
# Output (green): HAPSIM-P8-ENTRY-CHAIN-GUARD-OK exit=2 text=entry-chain-requires-mocks
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

bundle=com.hapsim.p6complex
ohm='@bundle:&entry/src/main/ets/pages/Index&'

fail() {
    echo "HAPSIM-P8-ENTRY-CHAIN-GUARD-FAIL reason=$*" >&2
    exit 1
}

cli=$root/target/debug/hapsim
if [ ! -x "$cli" ]; then
    if command -v cargo >/dev/null 2>&1; then
        cargo build -q -p hapsim-cli || fail "cli-build"
    elif [ -x "$root/.work/toolchain/cargo/bin/cargo" ]; then
        RUSTUP_HOME=$root/.work/toolchain/rustup \
        CARGO_HOME=$root/.work/toolchain/cargo \
            "$root/.work/toolchain/cargo/bin/cargo" build -q -p hapsim-cli \
            || fail "cli-build"
    else
        fail "cargo"
    fi
fi
[ -x "$cli" ] || fail "cli-missing"

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p8-entry-chain-guard.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

set +e
out=$("$cli" run "$bundle" --entry-ohm "$ohm" \
    --entry-preload-abc "$tmp/does-not-exist.abc" --entry-chain \
    --data-root "$tmp/data" --instance p8-entry-chain-guard 2>&1)
rc=$?
set -e

[ "$rc" -eq 2 ] || fail "exit=${rc} want=2"
printf '%s\n' "$out" | grep -q -- '--entry-chain requires --entry-mocks-abc' \
    || fail "missing-guard-text"
# The refusal happens before any data-root write, so the directory must not
# exist at all.  (Checking only for launcher.conf was vacuously true: the CLI
# refuses while parsing and never creates the data directory.)
[ ! -e "$tmp/data" ] || fail "data-root-created-before-refusal"

echo "HAPSIM-P8-ENTRY-CHAIN-GUARD-OK exit=${rc} text=entry-chain-requires-mocks"
