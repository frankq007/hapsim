#!/bin/sh
# P5-A native shim spike acceptance.
#
# Proves, on the real image runtime:
#   1. hapsim-launch prepends the pack's shim directory to LD_LIBRARY_PATH and
#      the engine reports the effective order (first component = shim dir);
#   2. the two same-SONAME shims (libsamgr_proxy.z.so / libipc_single.z.so)
#      are what the loader resolves, so P0.6's missing-symbol/SIGSEGV failure
#      is gone and the interception entries are actually called;
#   3. the resolver reaches the real library without recursing into the shim;
#   4. HAPSIM_SHIM_MODE=off injects and logs nothing (pre-P5 behaviour).
#
# This is a spike, not P5-B: MessageParcel/IPC semantics stay unimplemented and
# the engine still only runs the bootstrap (appStarted=false).
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

sysroot=${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}
p06=${HAPSIM_P06_SYSROOT:-$root/.work/sysroot-p06}
loader=$sysroot/system/lib/ld-musl-x86_64.so.1
ark_lib=$sysroot/system/lib64/platformsdk/libark_jsruntime.so
[ -f "$loader" ] || { echo "p5: missing $loader (extract the image sysroot first)" >&2; exit 2; }

# The P0.6 closure is the only extracted tree with libruntime.z.so.  Rebuild
# it from the images when absent; a skip is never a pass.
if [ ! -f "$p06/system/lib64/platformsdk/libruntime.z.so" ]; then
    images=${HAPSIM_IMAGES:-$HOME/.Huawei/Emulator/deployed/phone7}
    if [ -d "$images" ]; then
        echo "== extract P0.6 closure into $p06"
        python3 -I "$root/tools/image/extract_sysroot.py" extract \
            --images "$images" --out "$p06" \
            --closure /system/lib64/platformsdk/libruntime.z.so >/dev/null \
            || { echo "p5: closure extraction failed" >&2; exit 2; }
    else
        echo "p5: missing $p06/system/lib64/platformsdk/libruntime.z.so" >&2
        echo "  extract it: tools/image/extract_sysroot.py extract --images <phone7> --out $p06 --closure /system/lib64/platformsdk/libruntime.z.so" >&2
        echo "  or set HAPSIM_P06_SYSROOT to an existing extraction" >&2
        exit 2
    fi
fi

toolchain=$root/.work/toolchain
cargo_bin=${CARGO:-}
if [ -z "$cargo_bin" ]; then
    if command -v cargo >/dev/null 2>&1; then
        cargo_bin=cargo
    elif [ -x "$toolchain/cargo/bin/cargo" ]; then
        cargo_bin=$toolchain/cargo/bin/cargo
    else
        echo "p5: cargo not found" >&2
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
"$root/native/shims/build.sh" >/dev/null
shim_src=$root/native/shims/out/x86_64
[ -f "$shim_src/libsamgr_proxy.z.so" ] || fail "shim build produced no libsamgr_proxy.z.so"
"$root/arkts/bootstrap/build.sh" "$sysroot/system/framework/hapsim-bootstrap.abc" >/dev/null

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p5.XXXXXX")
# HAPSIM_P5_KEEP=1 keeps the scratch directory so the shim logs quoted in a
# review can be inspected; the scenarios themselves are unchanged.
if [ "${HAPSIM_P5_KEEP:-0}" = "1" ]; then
    echo "p5: keeping scratch at $tmp" >&2
else
    trap 'rm -rf "$tmp"' EXIT
fi

# A dev pack layer with the real image closure and the shims in the installed
# location: <layer>/host/lib64/hapsim/shims/<arch>/.  lib64 entries are
# symlinked, not copied, so the layer stays cheap; only the shim directory is
# real (it must be writable by the build, not by the image).
layer=$tmp/layer
shim_arch=x86_64
shim_dir=$layer/host/lib64/hapsim/shims/$shim_arch
mkdir -p "$layer/host/lib64" "$shim_dir" "$tmp/data"
for entry in "$p06/system/lib64"/*; do
    ln -s "$entry" "$layer/host/lib64/${entry##*/}"
done
[ -d "$p06/vendor" ] && ln -s "$p06/vendor" "$layer/vendor"
[ -d "$p06/sys_prod" ] && ln -s "$p06/sys_prod" "$layer/sys_prod"
# The reduced dev sysroot keeps libffrt.so only under ndk; a full image has it
# in lib64.  Same test-environment detail as p3.sh: place it where the image
# order expects it instead of adding ndk to the path.
if [ ! -e "$layer/host/lib64/libffrt.so" ] && [ -e "$layer/host/lib64/ndk/libffrt.so" ]; then
    ln -s "$layer/host/lib64/ndk/libffrt.so" "$layer/host/lib64/libffrt.so"
fi
cp "$shim_src"/*.so "$shim_dir/"
for probe in p5_probe resolve_probe; do cp "$shim_src/$probe" "$tmp/$probe"; done

# The conf-declared image order (no shim), used for the off scenario and to
# check that launch's fallback order is exactly that order.
"$cli" run com.hapsim.bootstrap --config-only --profile phone \
    --host "$layer/host" --sysroot "$sysroot" \
    --data-root "$tmp/data" --instance conf >"$tmp/conf.txt" || fail "--config-only failed"
conf=$(sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/conf.txt")
image_order=$(sed -n 's/^env *= *LD_LIBRARY_PATH=//p' "$conf" | head -n 1)
[ -n "$image_order" ] || fail "launcher.conf has no LD_LIBRARY_PATH"
image_order=$(printf '%s\n' "$image_order" | sed "s|\${H}|$layer/host|g; s|\${SYSROOT}|$sysroot|g")
case ":$image_order:" in
    *"/ndk:"*) fail "image order contains ndk: $image_order" ;;
esac

run_cli() {
    # Always start from no inherited LD_LIBRARY_PATH so the launcher's own
    # decision is what the child sees.
    ( unset LD_LIBRARY_PATH; "$@" )
}

echo "== A. bootstrap under launch-injected shims (real engine)"
set +e
run_cli "$cli" run com.hapsim.bootstrap --headless --instance p5 \
    --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$engine" >"$tmp/a.out" 2>"$tmp/a.err"
code=$?
set -e
[ "$code" -eq 0 ] || { tail -30 "$tmp/a.err"; fail "engine exited $code with shims injected"; }
grep -q 'HAPSIM-BOOTSTRAP-OK instance=p5' "$tmp/a.out" || fail "bootstrap did not succeed under shims"
line=$(grep -m 1 '^HAPSIM-LDPATH ' "$tmp/a.err") || fail "engine printed no HAPSIM-LDPATH line"
shim_field=$(printf '%s\n' "$line" | sed -n 's/.* shim="\([^"]*\)".*/\1/p')
first_field=$(printf '%s\n' "$line" | sed -n 's/.* first="\([^"]*\)".*/\1/p')
match_field=$(printf '%s\n' "$line" | sed -n 's/.* match=\([0-9]\).*/\1/p')
order_field=$(printf '%s\n' "$line" | sed -n 's/.* order="\([^"]*\)".*/\1/p')
[ "$shim_field" = "$shim_dir" ] || fail "HAPSIM-LDPATH shim is '$shim_field', expected '$shim_dir'"
[ "$first_field" = "$shim_dir" ] || fail "LD_LIBRARY_PATH does not start with the shim dir (first='$first_field')"
[ "$match_field" = "1" ] || fail "HAPSIM-LDPATH match is not 1: $line"
[ "$order_field" = "$shim_dir:$image_order" ] \
    || fail "effective order is not <shim>:<documented image order>"
grep -q 'HAPSIM-SHIM-HIT soname=libipc_single.z.so .*caller=engine' "$tmp/a.err" \
    || fail "no libipc_single interception was logged"
if grep -qiE 'symbol not found|undefined symbol|Segmentation fault|DLOPEN-FAIL' "$tmp/a.err" "$tmp/a.out"; then
    fail "runtime reported a missing symbol or crashed"
fi
instance_log=$tmp/data/run/p5/hapsim-shim.log
[ -f "$instance_log" ] || fail "no per-instance shim log at $instance_log"
grep -q 'HAPSIM-SHIM-HIT soname=libipc_single.z.so' "$instance_log" \
    || fail "the per-instance shim log has no interception line"
mode=$(stat -c %a "$instance_log")
[ "$mode" = "600" ] || fail "shim log mode is $mode, expected 600"

echo "== A2. same run with eager binding (no missing symbols at load)"
set +e
( unset LD_LIBRARY_PATH; LD_BIND_NOW=1 "$cli" run com.hapsim.bootstrap --headless \
    --instance p5-bind --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$engine" ) >"$tmp/a2.out" 2>"$tmp/a2.err"
code=$?
set -e
[ "$code" -eq 0 ] || { tail -30 "$tmp/a2.err"; fail "eager-binding run exited $code"; }
grep -q 'HAPSIM-BOOTSTRAP-OK instance=p5-bind' "$tmp/a2.out" || fail "eager-binding bootstrap failed"

echo "== B. framework entry interception (BundleMgrHelper::PreConnect)"
set +e
run_cli "$cli" run com.hapsim.bootstrap --headless --instance p5-probe \
    --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$tmp/p5_probe" >"$tmp/b.out" 2>"$tmp/b.err"
code=$?
set -e
[ "$code" -eq 0 ] || { tail -30 "$tmp/b.err"; fail "p5_probe exited $code"; }
grep -q 'P5-PROBE-DLOPEN-OK' "$tmp/b.err" || fail "probe did not load libruntime.z.so"
grep -q 'P5-PROBE-IMPL impl=shim' "$tmp/b.err" || fail "probe did not resolve GetInstance to the shim"
grep -q 'P5-PROBE-PRECONNECT-OK' "$tmp/b.err" || fail "PreConnect did not return"
grep -q 'HAPSIM-SHIM-HIT soname=libsamgr_proxy.z.so symbol=_ZN4OHOS26SystemAbilityManagerClient11GetInstanceEv .*count=1' "$tmp/b.err" \
    || fail "SystemAbilityManagerClient::GetInstance was not intercepted"
grep -q 'HAPSIM-SHIM-HIT soname=libsamgr_proxy.z.so symbol=_ZN4OHOS26SystemAbilityManagerClient23GetSystemAbilityManagerEv .*count=1' "$tmp/b.err" \
    || fail "GetSystemAbilityManager was not intercepted"
grep -q 'HAPSIM-SHIM-HIT soname=libipc_single.z.so .*via=forward' "$tmp/b.err" \
    || fail "the forward entry was not called"
grep -q 'HAPSIM-SHIM-REAL soname=libipc_single.z.so path=.* status=ok' "$tmp/b.err" \
    || fail "the forward path did not open a real library"
[ -f "$tmp/data/run/p5-probe/hapsim-shim.log" ] || fail "probe run wrote no per-instance shim log"

echo "== C. HAPSIM_SHIM_MODE=off injects and logs nothing"
set +e
( HAPSIM_SHIM_MODE=off LD_LIBRARY_PATH="$image_order" "$cli" run com.hapsim.bootstrap --headless \
    --instance p5-off --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$tmp/p5_probe" ) >"$tmp/c.out" 2>"$tmp/c.err"
code=$?
set -e
[ "$code" -eq 0 ] || { tail -30 "$tmp/c.err"; fail "off-mode probe exited $code"; }
grep -q 'P5-PROBE-IMPL impl=real' "$tmp/c.err" || fail "off mode still resolved the shim"
grep -q 'P5-PROBE-PRECONNECT-OK' "$tmp/c.err" || fail "off-mode PreConnect did not return"
grep -q 'P5-PROBE-ENV shim_mode=unset shim_dir=unset shim_log=unset' "$tmp/c.err" \
    || fail "off mode leaked shim variables into the engine environment"
if grep -q 'HAPSIM-LDPATH' "$tmp/c.err"; then fail "off mode still printed HAPSIM-LDPATH"; fi
if grep -q 'HAPSIM-SHIM-HIT' "$tmp/c.err"; then fail "off mode still intercepted a call"; fi
if [ -e "$tmp/data/run/p5-off/hapsim-shim.log" ]; then fail "off mode created a shim log"; fi
# The switch changes no conf bytes: render the same instance with and without
# it and compare the files.  --config-only never spawns, so this isolates the
# conf generator from the environment switch.
cp "$conf" "$tmp/conf.on"
( HAPSIM_SHIM_MODE=off "$cli" run com.hapsim.bootstrap --config-only --profile phone \
    --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" --instance conf ) \
    >"$tmp/conf-off.txt" || fail "--config-only (off) failed"
conf_off=$(sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/conf-off.txt")
cmp -s "$tmp/conf.on" "$conf_off" || fail "the shim switch changed launcher.conf"

echo "== D. anti-self-recursion resolver"
set +e
HAPSIM_SHIM_DIR="$shim_dir" LD_LIBRARY_PATH="$shim_dir:$image_order" \
    "$tmp/resolve_probe" "$shim_dir/libsamgr_proxy.z.so" libsamgr_proxy.z.so \
    >"$tmp/d1.out" 2>"$tmp/d1.err"
code=$?
set -e
[ "$code" -eq 0 ] || { cat "$tmp/d1.err"; fail "resolve_probe (shim dir) exited $code"; }
grep -q "HAPSIM-SHIM-SKIP soname=libsamgr_proxy.z.so dir=$shim_dir reason=shim-dir" "$tmp/d1.err" \
    || fail "the resolver did not skip the shim directory"
grep -q 'HAPSIM-SHIM-REAL soname=libsamgr_proxy.z.so path=.* status=ok' "$tmp/d1.err" \
    || fail "the resolver did not open a real library"
grep -q 'P5-RESOLVE .*same_handle=0 same_symbol=0' "$tmp/d1.err" \
    || fail "the resolver returned the shim itself (self-recursion)"

# Without HAPSIM_SHIM_DIR the dladdr own-file guard is the only protection.
set +e
( unset HAPSIM_SHIM_DIR; LD_LIBRARY_PATH="$shim_dir:$image_order" \
    "$tmp/resolve_probe" "$shim_dir/libsamgr_proxy.z.so" libsamgr_proxy.z.so ) \
    >"$tmp/d2.out" 2>"$tmp/d2.err"
code=$?
set -e
[ "$code" -eq 0 ] || { cat "$tmp/d2.err"; fail "resolve_probe (own-file guard) exited $code"; }
grep -q "reason=self" "$tmp/d2.err" || fail "the own-file guard did not fire without HAPSIM_SHIM_DIR"
grep -q 'P5-RESOLVE .*same_handle=0 same_symbol=0' "$tmp/d2.err" \
    || fail "the own-file guard still recursed into the shim"

echo "P5-SHIM-SPIKE-OK"
