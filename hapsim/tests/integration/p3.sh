#!/bin/sh
# P3 acceptance: engine creates the instance, seeds params, dlopens the image
# ArkVM and executes arkts/bootstrap (the bootstrap registers its SA table,
# answers every query, and reports a hand-written/stub split consistent with
# that table).
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

sysroot=${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}
loader=$sysroot/system/lib/ld-musl-x86_64.so.1
ark_lib=$sysroot/system/lib64/platformsdk/libark_jsruntime.so
[ -f "$loader" ] || { echo "p3: missing $loader (extract the image sysroot first)" >&2; exit 2; }
[ -f "$ark_lib" ] || { echo "p3: missing $ark_lib" >&2; exit 2; }

toolchain=$root/.work/toolchain
cargo_bin=${CARGO:-}
if [ -z "$cargo_bin" ]; then
    if command -v cargo >/dev/null 2>&1; then
        cargo_bin=cargo
    elif [ -x "$toolchain/cargo/bin/cargo" ]; then
        cargo_bin=$toolchain/cargo/bin/cargo
    else
        echo "p3: cargo not found" >&2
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

echo "== build"
"$cargo_bin" build -q -p hapsim-cli
cli=$root/target/debug/hapsim
"$root/native/engine/build-ohos.sh" >/dev/null
engine=$root/native/engine/out/hapsim_engine_ohos
"$root/arkts/bootstrap/build.sh" "$sysroot/system/framework/hapsim-bootstrap.abc" >/dev/null
bootstrap=$sysroot/system/framework/hapsim-bootstrap.abc
[ -f "$bootstrap" ] || fail "bootstrap abc was not built"
head -c 5 "$bootstrap" | grep -q PANDA || fail "bootstrap is not a panda abc"

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p3.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

host_pack=$sysroot/system
# The reduced dev sysroot keeps libffrt.so only under lib64/ndk.  The
# documented runtime order deliberately has no ndk entry, so complete the host
# pack by placing the file in /system/lib64 (where a full image has it)
# instead of adding ndk to LD_LIBRARY_PATH.
if [ ! -e "$host_pack/lib64/libffrt.so" ] && [ -e "$host_pack/lib64/ndk/libffrt.so" ]; then
    host_pack=$tmp/host
    mkdir -p "$host_pack/lib64"
    for entry in "$sysroot/system"/*; do
        name=${entry##*/}
        [ "$name" = lib64 ] || ln -s "$entry" "$host_pack/$name"
    done
    for entry in "$sysroot/system/lib64"/*; do
        ln -s "$entry" "$host_pack/lib64/${entry##*/}"
    done
    ln -s "$sysroot/system/lib64/ndk/libffrt.so" "$host_pack/lib64/libffrt.so"
    echo "p3: dev-sysroot libffrt host overlay active: $host_pack/lib64/libffrt.so -> $sysroot/system/lib64/ndk/libffrt.so" >&2
fi

echo "== launcher.conf"
"$cli" run com.hapsim.bootstrap --config-only --profile phone \
    --host "$host_pack" --sysroot "$sysroot" \
    --data-root "$tmp/data" --instance p3 >"$tmp/conf.txt" || fail "--config-only failed"
conf=$(sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/conf.txt")
grep -q 'classpath_abc = ${SYSROOT}/system/framework/hapsim-bootstrap.abc' "$conf" \
    || fail "conf does not point at the bootstrap abc"

echo "== engine + ArkVM bootstrap"
# Use the conf-generated search path (the documented image order), not a
# hand-built list: ${H} is the host pack (the image's /system).
libpath=$(sed -n 's/^env *= *LD_LIBRARY_PATH=//p' "$conf" | head -n 1)
[ -n "$libpath" ] || fail "launcher.conf has no LD_LIBRARY_PATH"
libpath=$(printf '%s\n' "$libpath" | sed "s|\${H}|$host_pack|g; s|\${SYSROOT}|$sysroot|g")
case ":$libpath:" in
    ":$host_pack/lib64:"*) ;;
    *) fail "library path does not start with /system/lib64: $libpath" ;;
esac
case ":$libpath:" in
    *":$host_pack/lib64/module/ani:"*) ;;
    *) fail "library path is missing module/ani: $libpath" ;;
esac
case ":$libpath:" in
    *"/ndk:"*) fail "library path contains ndk: $libpath" ;;
esac

# A user value in persist.para is the highest layer and must survive the run.
user_persist='hapsim.userKey=keep-me'
mkdir -p "$tmp/data/run/p3/data/param"
printf '%s\n' "$user_persist" >"$tmp/data/run/p3/data/param/persist.para"

set +e
LD_LIBRARY_PATH="$libpath" "$engine" "$conf" --instance p3 \
    --bundle com.hapsim.bootstrap --module entry --headless >"$tmp/engine.txt" 2>&1
code=$?
set -e
[ "$code" -eq 0 ] || { tail -30 "$tmp/engine.txt"; fail "engine exited $code"; }
# SA counts are relative to the table the bootstrap reports, not hardcoded:
# total comes from the bootstrap, and stub must equal total - real.
total=$(sed -n 's/.*HAPSIM-SA-REGISTRY-OK sas=\([0-9][0-9]*\).*/\1/p' "$tmp/engine.txt" | head -n 1)
[ -n "$total" ] || fail "bootstrap did not report its SA count"
caps=$(sed -n 's/.*HAPSIM-SA-CAPS real=\([0-9][0-9]*\) stub=\([0-9][0-9]*\).*/\1 \2/p' \
    "$tmp/engine.txt" | head -n 1)
[ -n "$caps" ] || fail "bootstrap did not report SA capabilities"
real=${caps% *}
stub=${caps#* }
[ "$real" -gt 0 ] || fail "bootstrap reported no hand-written SAs"
[ "$stub" -eq $((total - real)) ] \
    || fail "stub count ($stub) != total - real ($total - $real)"
# Hand-written SAs are found in the bootstrap registry by their real id/name;
# the rest stay stubs.  The event also has to say the scope and that the
# methods are semantic, not wire, or the claim is not qualified.  Exact counts
# are asserted by arkts/bootstrap/selftest.js against an independent manifest.
grep -q 'HAPSIM-SA-HANDWRITTEN-OK id=180 name=ability_manager scope=registry-local methods="semantic hand-written, not wire-compatible"' "$tmp/engine.txt" \
    || fail "ability_manager (180) was not registered as a qualified hand-written SA"
grep -q 'HAPSIM-SA-HANDWRITTEN-OK id=401 name=bundle_manager scope=registry-local methods="semantic hand-written, not wire-compatible"' "$tmp/engine.txt" \
    || fail "bundle_manager (401) was not registered as a qualified hand-written SA"
# window_manager must stay the reserved placeholder 9000, not drift to the real
# OHOS id: assert the id and the name together.
grep -q 'HAPSIM-SA-STUB-OK id=9000 name=window_manager' "$tmp/engine.txt" \
    || fail "window_manager was not reported as the 9000 placeholder stub"
grep -q 'HAPSIM-SA-CAPS .*scope=registry-local methods="semantic hand-written, not wire-compatible"' \
    "$tmp/engine.txt" || fail "SA capabilities do not mark the scope and method names as non-wire"
queried=$(sed -n 's/.*HAPSIM-SA-QUERY-OK count=\([0-9][0-9]*\).*/\1/p' "$tmp/engine.txt" | head -n 1)
[ "$queried" = "$total" ] || fail "SA query count ($queried) != SA count ($total)"
grep -q 'HAPSIM-BOOTSTRAP-OK instance=p3' "$tmp/engine.txt" || fail "engine did not report bootstrap success"
# P1-P3 only runs the bootstrap: READY must say appStarted=false.
grep -q 'HAPSIM-ENGINE-READY instance=p3 .*runtime=arkvm appStarted=false bootstrapOnly=true' \
    "$tmp/engine.txt" || fail "engine did not report bootstrap-only appStarted=false"
if grep -q 'uncaught exception' "$tmp/engine.txt"; then
    tail -30 "$tmp/engine.txt"
    fail "bootstrap raised an uncaught exception"
fi

echo "== instance side effects"
dir=$tmp/data/run/p3
[ -d "$dir/data/param" ] || fail "instance param dir missing"
[ -S "$dir/control.sock" ] || fail "control.sock missing"
[ -f "$dir/launcher.conf" ] || fail "instance launcher.conf missing"
# persist.para holds only what the user set; derived params are not written.
[ "$(cat "$dir/data/param/persist.para")" = "$user_persist" ] \
    || fail "the engine rewrote persist.para"
grep -qx 'engine: param hapsim.userKey=keep-me' "$tmp/engine.txt" \
    || fail "persist.para user value was not applied"
if grep -q '^const.hapsim.instance=' "$dir/data/param/persist.para"; then
    fail "derived const.hapsim.instance leaked into persist.para"
fi

echo "== CLI launch (fd3 status + JSON)"
set +e
LD_LIBRARY_PATH="$libpath" "$cli" run com.hapsim.bootstrap --headless --instance p3-json \
    --host "$host_pack" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$engine" --json >"$tmp/p3.json" 2>"$tmp/p3.err"
json_code=$?
set -e
[ "$json_code" -eq 0 ] || { tail -30 "$tmp/p3.err"; fail "CLI bootstrap exited $json_code"; }
grep -q 'HAPSIM-ENGINE-READY .*runtime=arkvm appStarted=false bootstrapOnly=true' "$tmp/p3.err" \
    || fail "CLI run did not stream the bootstrap-only READY event"
grep -q '"runtime": "arkvm"' "$tmp/p3.json" || fail "JSON runtime is not arkvm"
grep -q '"appStarted": false' "$tmp/p3.json" || fail "JSON appStarted is not false"
grep -q '"bootstrapOnly": true' "$tmp/p3.json" || fail "JSON bootstrapOnly is not true"

echo "== missing abc failure reason"
# A missing classpath_abc is a pre-bootstrap failure: exit 2, START-FAILED
# reason=abc-missing, bootstrapOnly=false, and the event is captured even
# though the engine only wrote it to stdout.
no_abc=$tmp/no-abc-sysroot
mkdir -p "$no_abc/system/etc/param" "$no_abc/etc"
: >"$no_abc/system/etc/param/system.para"
set +e
LD_LIBRARY_PATH="$libpath" "$cli" run com.hapsim.bootstrap --headless --instance no-abc \
    --host "$host_pack" --sysroot "$no_abc" --data-root "$tmp/data" \
    --engine "$engine" --json >"$tmp/no-abc.json" 2>"$tmp/no-abc.err"
no_abc_code=$?
set -e
[ "$no_abc_code" -eq 2 ] || { tail -30 "$tmp/no-abc.err"; fail "missing abc: expected exit 2, got $no_abc_code"; }
grep -q 'HAPSIM-ENGINE-START-FAILED .*appStarted=false bootstrapOnly=false reason=abc-missing' \
    "$tmp/no-abc.err" || fail "missing abc did not emit START-FAILED reason=abc-missing on stderr"
grep -q '"failureReason": "abc-missing"' "$tmp/no-abc.json" \
    || fail "JSON failureReason is not abc-missing"
grep -q '"bootstrapOnly": false' "$tmp/no-abc.json" \
    || fail "a pre-bootstrap failure reported bootstrapOnly=true"
grep -q '"engineStdout": "HAPSIM-ENGINE-START-FAILED' "$tmp/no-abc.json" \
    || fail "engineStdout is empty or missing the failure event"

echo "P3-INTEGRATION-OK"
