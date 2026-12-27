#!/usr/bin/env bash
# P8-C entry-abc-missing classifier negative test (end to end).
#
# `hapsim run --entry-ohm` materializes the HAP's own ets/modules.abc before
# writing launcher.conf.  A valid committed HAP fixture that has module.json
# but no ets/modules.abc (tests/hap/installable-v1.hap) must therefore be
# refused with the typed reason entry-abc-missing and exit code 2.
#
# This asserts the *exit code itself*, not only the token text: the observed
# rc is compared with the allowed code in tools/reason-exits.tsv.  It also
# requires that no launcher.conf was written, so the refusal really happened
# in the pre-conf extraction step.  No engine is built or started.
#
# Output: HAPSIM-P8-ENTRY-ABC-MISSING-OK exit=2 token=entry-abc-missing
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

hap=$root/tests/hap/installable-v1.hap
bundle=com.example.app
ohm='@bundle:&entry/src/main/ets/pages/Index&'
table=$root/tools/reason-exits.tsv
token=entry-abc-missing

fail() {
    echo "HAPSIM-P8-ENTRY-ABC-MISSING-FAIL reason=$*" >&2
    exit 1
}

[ -f "$hap" ] || fail "missing-fixture-hap"
[ -f "$table" ] || fail "missing-reason-table"
if ! unzip -l "$hap" | grep -q 'module.json'; then
    fail "fixture-has-no-module-json"
fi
if unzip -l "$hap" | grep -q 'ets/modules.abc'; then
    fail "fixture-has-modules-abc"
fi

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

allowed=$(awk -F'\t' -v t="$token" '$1 == t { print $3; exit }' "$table")
[ -n "$allowed" ] || fail "token-absent-from-table"
case ",$allowed," in
    *,2,*) ;;
    *) fail "table-allows=${allowed} want includes 2" ;;
esac

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p8-entry-abc-missing.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

set +e
out=$("$cli" run "$bundle" --hap "$hap" --entry-ohm "$ohm" \
    --entry-preload-abc "$tmp/does-not-exist.abc" \
    --instance p8-entry-abc-missing --data-root "$tmp/data" 2>&1)
rc=$?
set -e

printf '%s\n' "$out" | grep -E 'HAPSIM-HAP-PREFLIGHT-OK|entry-abc-missing' || true
[ "$rc" -eq "$allowed" ] \
    || fail "exit=${rc} want=${allowed} (table)"
printf '%s\n' "$out" | grep -q "reason=${token}" \
    || fail "missing-reason-token"
printf '%s\n' "$out" | grep -q 'archive has no "ets/modules.abc"' \
    || fail "missing-extraction-detail"
if printf '%s\n' "$out" | grep -q 'HAPSIM-ENTRY-OK'; then
    fail "printed-entry-ok"
fi
if find "$tmp/data" -name launcher.conf 2>/dev/null | grep -q .; then
    fail "launcher-conf-written-before-refusal"
fi

echo "HAPSIM-P8-ENTRY-ABC-MISSING-OK exit=${rc} token=${token}"
