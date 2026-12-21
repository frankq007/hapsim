#!/bin/sh
# P3 acceptance: engine creates the instance, seeds params, dlopens the image
# ArkVM and executes arkts/bootstrap (53 SAs: 2 hand-written, 51 stubs; every
# query answered and every stub reported as a stub).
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

echo "== launcher.conf"
"$cli" run com.hapsim.bootstrap --config-only --profile phone \
    --host "$sysroot/system" --sysroot "$sysroot" \
    --data-root "$tmp/data" --instance p3 >"$tmp/conf.txt" || fail "--config-only failed"
conf=$(sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/conf.txt")
grep -q 'classpath_abc = ${SYSROOT}/system/framework/hapsim-bootstrap.abc' "$conf" \
    || fail "conf does not point at the bootstrap abc"

echo "== engine + ArkVM bootstrap"
libpath=$sysroot/system/lib64
for sub in chipset-pub-sdk chipset-sdk platformsdk priv-platformsdk priv-module \
           module module/data module/multimedia module/security llndk chipset-sdk-sp ndk; do
    [ -d "$sysroot/system/lib64/$sub" ] && libpath="$libpath:$sysroot/system/lib64/$sub"
done

set +e
LD_LIBRARY_PATH="$libpath" "$engine" "$conf" --instance p3 \
    --bundle com.hapsim.bootstrap --module entry --headless >"$tmp/engine.txt" 2>&1
code=$?
set -e
[ "$code" -eq 0 ] || { tail -30 "$tmp/engine.txt"; fail "engine exited $code"; }
grep -q 'HAPSIM-BOOTSTRAP-OK sas=53' "$tmp/engine.txt" || fail "bootstrap did not register 53 SAs"
# Real SAs are found by their OpenHarmony id and name; the rest stay stubs.
grep -q 'HAPSIM-SA-REAL-OK id=180 name=ability_manager' "$tmp/engine.txt" \
    || fail "ability_manager (180) was not registered as a real SA"
grep -q 'HAPSIM-SA-REAL-OK id=401 name=bundle_manager' "$tmp/engine.txt" \
    || fail "bundle_manager (401) was not registered as a real SA"
grep -q 'HAPSIM-SA-STUB-OK id=3 name=window_manager' "$tmp/engine.txt" \
    || fail "window_manager was not reported as a stub"
grep -q 'HAPSIM-SA-CAPS real=2 stub=51' "$tmp/engine.txt" \
    || fail "SA capabilities are not real=2 stub=51"
grep -q 'HAPSIM-SA-QUERY-OK count=53' "$tmp/engine.txt" || fail "SA query did not return 53"
grep -q 'HAPSIM-BOOTSTRAP-OK instance=p3' "$tmp/engine.txt" || fail "engine did not report bootstrap success"
if grep -q 'uncaught exception' "$tmp/engine.txt"; then
    tail -30 "$tmp/engine.txt"
    fail "bootstrap raised an uncaught exception"
fi

echo "== instance side effects"
dir=$tmp/data/run/p3
[ -d "$dir/data/param" ] || fail "instance param dir missing"
[ -S "$dir/control.sock" ] || fail "control.sock missing"
grep -qx 'const.hapsim.instance=p3' "$dir/data/param/persist.para" || fail "persist.para missing instance param"
[ -f "$dir/launcher.conf" ] || fail "instance launcher.conf missing"

echo "P3-INTEGRATION-OK"
