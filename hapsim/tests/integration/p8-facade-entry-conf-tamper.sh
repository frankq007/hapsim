#!/usr/bin/env bash
# P8-E tampered-launcher.conf guard cell (end to end).
#
# The CLI writes a valid P8-E entry conf (entry_ohm + entry_preload_abc +
# entry_mocks_abc + entry_chain) with --config-only.  This cell deletes the
# `entry_mocks_abc` line from that conf and runs the *product engine* directly
# on the tampered file.  The launcher's own preflight must refuse the
# combination `entry_chain` without `entry_mocks_abc` with the typed reason
# config-error and exit 2, before any runtime work, so no HAPSIM-P8-MOCKS-OK
# line may appear.
#
# The preload is the real product preload (arkts/p8/build.sh): the engine
# preflights it for panda magic before the chain guard, so a dummy file would
# stop at entry-preload-invalid instead of reaching the guard.  The mocks abc
# is the canonical committed build; its conf line is deleted before the engine
# runs, so the engine never opens it.  Sources/artifacts are built under a
# scratch mktemp dir; nothing in the workspace is written.
#
# Red-able: the companion mutation drill removes the launcher guard, rebuilds
# the engine through native/engine/build-ohos.sh, and reruns this cell, which
# must then fail (no config-error).  The engine is only built here when the
# binary is missing, so the drill's rebuilt engine is the one under test.
#
# Output (green): HAPSIM-P8-ENTRY-CONF-TAMPER-OK exit=2 token=config-error
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

hap=$root/tools/apps/complex/dist/entry-default-signed.hap
bundle=com.hapsim.p6complex
ohm='@bundle:&entry/src/main/ets/pages/Index&'
table=$root/tools/reason-exits.tsv
token=config-error
sysroot=${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}
engine=${HAPSIM_ENGINE:-$root/native/engine/out/hapsim_engine_ohos}
es2abc=${ES2ABC:-/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/ets-loader/bin/ark/build/bin/es2abc}

fail() {
    echo "HAPSIM-P8-ENTRY-CONF-TAMPER-FAIL reason=$*" >&2
    exit 1
}
skip() {
    echo "HAPSIM-P8-ENTRY-CONF-TAMPER-SKIPPED reason=$*" >&2
    exit 2
}

[ -f "$hap" ] || skip "missing-fixture-hap"
[ -f "$table" ] || skip "missing-reason-table"
[ -f "$sysroot/system/lib/ld-musl-x86_64.so.1" ] || skip "image-sysroot"
[ -f "$sysroot/system/lib64/platformsdk/libark_jsruntime.so" ] || skip "image-sysroot"
[ -x "$es2abc" ] || skip "es2abc"

# The reason table must allow exit 2 for config-error (the observed rc is
# checked against the table, not only against a literal).
allowed=$(awk -F'\t' -v t="$token" '$1 == t { print $3; exit }' "$table")
[ -n "$allowed" ] || fail "token-absent-from-table"
case ",$allowed," in
    *,2,*) ;;
    *) fail "table-allows=${allowed} want includes 2" ;;
esac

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

# Build the engine only when it is absent: the mutation drill rebuilds it
# itself and this cell must exercise that rebuilt binary.
if [ ! -x "$engine" ]; then
    "$root/native/engine/build-ohos.sh" >/dev/null || fail "engine-build"
fi
[ -x "$engine" ] || fail "engine-missing"

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p8-entry-conf-tamper.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# Real product preload: must pass the engine's panda preflight so control
# reaches the chain/mocks guard.
ES2ABC="$es2abc" "$root/arkts/p8/build.sh" "$tmp/preload.abc" >/dev/null \
    || fail "preload-build"
# Canonical mocks abc (sha-verified by build.sh).  The CLI writes its path into
# launcher.conf; this cell deletes that line, so the engine never reads it.
ES2ABC="$es2abc" "$root/arkts/mocks/build.sh" "$tmp/mocks.abc" >/dev/null \
    || fail "mocks-build"

# P3's dev-sysroot libffrt overlay: the documented runtime order has no ndk
# entry, so a full image has libffrt under /system/lib64.
host=$sysroot/system
if [ ! -e "$host/lib64/libffrt.so" ] && [ -e "$host/lib64/ndk/libffrt.so" ]; then
    host=$tmp/host
    mkdir -p "$host/lib64"
    for entry in "$sysroot/system"/*; do
        name=${entry##*/}
        [ "$name" = lib64 ] || ln -s "$entry" "$host/$name"
    done
    for entry in "$sysroot/system/lib64"/*; do
        ln -s "$entry" "$host/lib64/${entry##*/}"
    done
    ln -s "$sysroot/system/lib64/ndk/libffrt.so" "$host/lib64/libffrt.so"
fi

# 1. Product CLI writes a complete P8-E entry conf.
set +e
"$cli" run "$bundle" --hap "$hap" --entry-ohm "$ohm" \
    --entry-preload-abc "$tmp/preload.abc" --entry-mocks-abc "$tmp/mocks.abc" \
    --entry-chain --config-only --host "$host" --sysroot "$sysroot" \
    --data-root "$tmp/data" --instance p8-entry-conf-tamper \
    >"$tmp/conf.out" 2>&1
rc=$?
set -e
[ "$rc" -eq 0 ] || { cat "$tmp/conf.out" >&2; fail "config-only-exit=${rc}"; }
conf=$(sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/conf.out" | head -n 1)
[ -n "$conf" ] && [ -f "$conf" ] || fail "config-only-wrote-no-conf"
grep -q '^entry_chain[[:space:]]*=[[:space:]]*1' "$conf" \
    || fail "conf-lacks-entry-chain"
grep -q '^entry_mocks_abc[[:space:]]*=' "$conf" \
    || fail "conf-lacks-entry-mocks"

# 2. Tamper: drop the mocks key but keep entry_chain=1.
sed -i '/^entry_mocks_abc[[:space:]]*=/d' "$conf"
if grep -q '^entry_mocks_abc[[:space:]]*=' "$conf"; then
    fail "tamper-left-mocks-key"
fi

# The conf's own documented library order, with ${H}/${SYSROOT} resolved, is
# what the engine needs to start (the interpreter and libc++.so live there).
libpath=$(sed -n 's/^env *= *LD_LIBRARY_PATH=//p' "$conf" | head -n 1 \
    | sed "s|\${H}|$host|g; s|\${SYSROOT}|$sysroot|g")
[ -n "$libpath" ] || fail "conf-lacks-ld-library-path"

# 3. Run the product engine directly on the tampered conf.
set +e
LD_LIBRARY_PATH="$libpath" timeout 60 "$engine" "$conf" --headless \
    >"$tmp/engine.out" 2>"$tmp/engine.err"
erc=$?
set -e
[ "$erc" -ne 124 ] || fail "engine-timeout"
[ "$erc" -eq "$allowed" ] || {
    tail -n 5 "$tmp/engine.err" >&2
    fail "engine-exit=${erc} want=${allowed} (table)"
}
grep -q "reason=${token}" "$tmp/engine.out" || {
    tail -n 5 "$tmp/engine.out" >&2
    fail "missing-reason-token"
}
grep -q 'entry_chain requires entry_mocks_abc' "$tmp/engine.err" \
    || fail "missing-guard-message"
if grep -q 'HAPSIM-P8-MOCKS-OK' "$tmp/engine.out" "$tmp/engine.err"; then
    fail "mocks-ok-despite-tamper"
fi

echo "HAPSIM-P8-ENTRY-CONF-TAMPER-OK exit=${erc} token=${token}"
