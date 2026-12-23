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
# Check the runtime library up front too: a loader-only sysroot used to slip
# through here and die later in build.sh at libutils.z.so, which pointed at the
# wrong missing file.  This is the same precondition run-all's P3/P5 gate uses.
[ -f "$ark_lib" ] || { echo "p5: missing $ark_lib (image runtime; run-all's P3/P5 gate checks the same file)" >&2; exit 2; }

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
# Host stub (HAPSIM_NO_RUNTIME): proves a shim-bearing pack does not make a
# stub run pretend to have a runtime.
"$root/native/engine/build.sh" >/dev/null
host_engine=$root/native/engine/out/hapsim_engine
"$root/native/shims/build.sh" >/dev/null
shim_src=$root/native/shims/out/x86_64
[ -f "$shim_src/libsamgr_proxy.z.so" ] || fail "shim build produced no libsamgr_proxy.z.so"
"$root/arkts/bootstrap/build.sh" "$sysroot/system/framework/hapsim-bootstrap.abc" >/dev/null

# The generated surface is checked in; regenerate and require no diff so a
# stale map/stub/coverage file cannot silently pass as the current surface.
echo "== surface reproducibility"
python3 -I "$root/native/shims/gen_surface.py" samgr_proxy >/dev/null
python3 -I "$root/native/shims/gen_surface.py" ipc_single >/dev/null
if ( cd "$root" && git rev-parse --git-dir >/dev/null 2>&1 ); then
    git -C "$root" diff --exit-code -- \
        native/shims/generated native/shims/surface/samgr_proxy.map \
        native/shims/surface/ipc_single.map native/shims/surface/samgr_proxy_coverage.md \
        native/shims/surface/ipc_single_coverage.md >/dev/null \
        || fail "gen_surface.py output is stale; rerun it and commit the result"
fi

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
for probe in p5_probe resolve_probe p5b_probe p5c_probe; do cp "$shim_src/$probe" "$tmp/$probe"; done

# A second layer with the same shims but WITHOUT the real libipc_single/
# libsamgr_proxy in the image order.  The engine can still start (the shims
# provide the imported symbols), but the first forwarded entry cannot reach a
# real library and must write the fail-closed status in this very process.
badlayer=$tmp/badlayer
bad_shim_dir=$badlayer/host/lib64/hapsim/shims/$shim_arch
mkdir -p "$badlayer/host/lib64" "$bad_shim_dir"
for entry in "$p06/system/lib64"/*; do
    name=${entry##*/}
    if [ -d "$entry" ]; then
        mkdir -p "$badlayer/host/lib64/$name"
        for inner in "$entry"/*; do
            base=${inner##*/}
            case "$base" in
                libipc_single.z.so|libsamgr_proxy.z.so) continue ;;
            esac
            ln -s "$inner" "$badlayer/host/lib64/$name/$base"
        done
    else
        ln -s "$entry" "$badlayer/host/lib64/$name"
    fi
done
[ -d "$p06/vendor" ] && ln -s "$p06/vendor" "$badlayer/vendor"
[ -d "$p06/sys_prod" ] && ln -s "$p06/sys_prod" "$badlayer/sys_prod"
if [ ! -e "$badlayer/host/lib64/libffrt.so" ] && [ -e "$badlayer/host/lib64/ndk/libffrt.so" ]; then
    ln -s "$badlayer/host/lib64/ndk/libffrt.so" "$badlayer/host/lib64/libffrt.so"
fi
cp "$shim_src"/*.so "$bad_shim_dir/"
# The bad layer must genuinely lack the real libraries, not merely shadow them.
# (The shim directory itself legitimately holds same-named shim files.)
for missing in libipc_single.z.so libsamgr_proxy.z.so; do
    found=$(find "$badlayer" -path '*/hapsim/shims' -prune -o -name "$missing" -print 2>/dev/null | head -n 1)
    [ -z "$found" ] || fail "bad layer still contains $missing ($found)"
done

# The ipc shim has a real libutils DT_NEEDED (its local SA stubs derive the
# image's RefBase, as the real libipc_single's objects do).  The restricted
# scenarios below use only the flat sysroot to make the *forwarded* real
# libraries unreachable; they still have to be able to load the shim itself, so
# give it its dependency closure without copying libipc_single/libsamgr_proxy.
shimdeps=$tmp/shimdeps
mkdir -p "$shimdeps"
for dep in libutils.z.so libsec_shared.z.so libclang_rt.ubsan_minimal.so; do
    src=$(find "$p06/system/lib64" -name "$dep" -print -quit)
    [ -n "$src" ] || fail "shim dependency $dep not found under $p06"
    ln -s "$src" "$shimdeps/$dep"
done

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

# The real libraries the resolver must reach (the layer symlinks into p06, so
# the logged candidate is the layer path and its canonical form is this file).
real_ipc=$p06/system/lib64/chipset-pub-sdk/libipc_single.z.so
real_samgr=$p06/system/lib64/chipset-pub-sdk/libsamgr_proxy.z.so
[ -f "$real_ipc" ] || fail "missing real p06 libipc_single.z.so at $real_ipc"
[ -f "$real_samgr" ] || fail "missing real p06 libsamgr_proxy.z.so at $real_samgr"
# What the resolver logs for the p06 real library, reached through the layer.
layer_ipc=$layer/host/lib64/chipset-pub-sdk/libipc_single.z.so
layer_samgr=$layer/host/lib64/chipset-pub-sdk/libsamgr_proxy.z.so

run_cli() {
    # Always start from no inherited LD_LIBRARY_PATH so the launcher's own
    # decision is what the child sees.
    ( unset LD_LIBRARY_PATH; "$@" )
}

echo "== A0. image vtable and local table match the committed baselines"
# The only naming source is the image's own _ZTV group (the _ZTC construction
# vtables are not filled with overrides: they are 32 __cxa_pure_virtual plus
# five RefBase slots and cannot name the interface).  vtable_check.py reads the
# .so's relocations and diffs both groups slot by slot against the two
# hand-transcribed lists under native/shims/surface/.  It never parses
# if_system_ability_manager.h: p5.sh must stay runnable without an OHOS source
# tree.  A mismatch is a real ABI break, not a skip.  The same run also reads
# our own table from local_sa.o (_ZTV8LocalSAM +0x30..+0x168) and compares it
# to baseline A, so a drift in local_sa.cpp's declarations is caught even when
# the image still matches.
local_obj=$shim_src/local_sa.o
[ -f "$local_obj" ] || fail "shim build produced no local_sa.o at $local_obj"
set +e
python3 -I "$root/native/shims/vtable_check.py" --so "$real_samgr" \
    --local-obj "$local_obj" >"$tmp/a0.out" 2>"$tmp/a0.err"
code=$?
set -e
if [ "$code" -ne 0 ]; then
    sed -n '1,200p' "$tmp/a0.err" >&2
    fail "image or local vtable does not match the committed baselines"
fi
grep -q 'P5-VTABLE-MATCH-OK group=A slots=40 group=B slots=40' "$tmp/a0.err" \
    || fail "the vtable check did not report P5-VTABLE-MATCH-OK"
grep -q 'P5-VTABLE-LOCAL-OK slots=40' "$tmp/a0.err" \
    || fail "the local _ZTV8LocalSAM table did not report P5-VTABLE-LOCAL-OK"
# Re-emit the markers on stderr: run-all pipes this script's stdout through
# `tail -1`, so a stdout-only marker would be swallowed.  They are greppable
# evidence that both tables were compared, not just that p5 passed.
grep 'P5-VTABLE-MATCH-OK' "$tmp/a0.err" >&2
grep 'P5-VTABLE-LOCAL-OK' "$tmp/a0.err" >&2
# Negative proof, one group at a time: tampering a single baseline line must
# turn the check red (exit 1, a mismatch, not a parse error).
tampered_a=$tmp/vtable_group_a.bad
tampered_b=$tmp/vtable_group_b.bad
awk 'BEGIN { done = 0 }
     /^[^#]/ && !done { sub(/^[A-Za-z0-9_]+/, "Tampered"); done = 1 }
     { print }' "$root/native/shims/surface/vtable_group_a.txt" >"$tampered_a"
awk 'BEGIN { done = 0 }
     /^[^#]/ && !done { sub(/^[A-Za-z0-9_]+/, "Tampered"); done = 1 }
     { print }' "$root/native/shims/surface/vtable_group_b.txt" >"$tampered_b"
set +e
python3 -I "$root/native/shims/vtable_check.py" --so "$real_samgr" \
    --baseline-a "$tampered_a" >/dev/null 2>"$tmp/a0-bad-a.err"
bad_a=$?
python3 -I "$root/native/shims/vtable_check.py" --so "$real_samgr" \
    --baseline-b "$tampered_b" >/dev/null 2>"$tmp/a0-bad-b.err"
bad_b=$?
set -e
[ "$bad_a" -eq 1 ] || { sed -n '1,20p' "$tmp/a0-bad-a.err" >&2; fail "a tampered group A baseline was not rejected with a mismatch (rc=$bad_a)"; }
[ "$bad_b" -eq 1 ] || { sed -n '1,20p' "$tmp/a0-bad-b.err" >&2; fail "a tampered group B baseline was not rejected with a mismatch (rc=$bad_b)"; }
grep -q 'group=A.*MISMATCH' "$tmp/a0-bad-a.err" \
    || fail "the group A tamper did not report a group=A mismatch"
grep -q 'group=B.*MISMATCH' "$tmp/a0-bad-b.err" \
    || fail "the group B tamper did not report a group=B mismatch"
# The negative proofs are part of the evidence; put each first mismatch on
# stderr next to the MATCH-OK marker.
sed -n '/MISMATCH/{p;q;}' "$tmp/a0-bad-a.err" >&2
sed -n '/MISMATCH/{p;q;}' "$tmp/a0-bad-b.err" >&2
# Negative proof for our own table: swapping the last two declared virtuals
# (OnUserStateChanged / SetSamgrIpcPrior) must turn the local comparison red.
# --local-swap performs exactly that swap on the resolved slots, i.e. the
# relocation layout a swapped declaration order produces in local_sa.o.
set +e
python3 -I "$root/native/shims/vtable_check.py" --so "$real_samgr" \
    --local-obj "$local_obj" --local-swap 0x160,0x168 \
    >/dev/null 2>"$tmp/a0-local-swap.err"
bad_swap=$?
set -e
[ "$bad_swap" -eq 1 ] || { sed -n '1,20p' "$tmp/a0-local-swap.err" >&2; fail "a swapped local vtable was not rejected with a mismatch (rc=$bad_swap)"; }
grep -q 'P5-VTABLE-LOCAL-SLOT .*MISMATCH' "$tmp/a0-local-swap.err" \
    || fail "the local swap did not report a P5-VTABLE-LOCAL-SLOT mismatch"
sed -n '/LOCAL-SLOT.*MISMATCH/{p;q;}' "$tmp/a0-local-swap.err" >&2

echo "== A. bootstrap under launch-injected shims (real engine)"
set +e
run_cli "$cli" run com.hapsim.bootstrap --headless --instance p5 \
    --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$engine" >"$tmp/a.out" 2>"$tmp/a.err"
code=$?
set -e
[ "$code" -eq 0 ] || { tail -30 "$tmp/a.err"; fail "engine exited $code with shims injected"; }
grep -q 'HAPSIM-BOOTSTRAP-OK instance=p5' "$tmp/a.out" || fail "bootstrap did not succeed under shims"
# Every AbilityHost line must keep one field per key: split on whitespace, it
# has exactly one appStarted= and at most one ability=/phase=/reason=.  The
# forged-name cases live in arkts/bootstrap/selftest.js; this pins the same
# line shape on the real image path so a sanitiser regression cannot pass here.
grep -q '^HAPSIM-ABILITY-CREATE ' "$tmp/a.out" || fail "bootstrap emitted no ability create line"
if ! awk '
    /^HAPSIM-ABILITY-(HOST|CREATE|DESTROY|FAIL) / {
        app = 0; phase = 0; ability = 0; reason = 0
        for (i = 1; i <= NF; i++) {
            if ($i ~ /^appStarted=/) app++
            if ($i ~ /^phase=/) phase++
            if ($i ~ /^ability=/) ability++
            if ($i ~ /^reason=/) reason++
        }
        if (app != 1 || phase > 1 || ability > 1 || reason > 1) {
            printf "bad ability line: %s\n", $0
            bad = 1
        }
    }
    END { exit bad }
' "$tmp/a.out"; then
    fail "an AbilityHost line has a forged or duplicated field"
fi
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
# P5-B: the bootstrap's ipc calls now land on hand-written semantics (most do
# not log a HIT per call).  Broker registration is the observable proof that
# the shim body ran, since it is forwarded and logged with a local index.
grep -q 'HAPSIM-SHIM-BROKER-REGISTER name=.* index=[0-9][0-9]* result=1 count=' "$tmp/a.err" \
    || fail "no libipc_single broker registration was logged"
grep -qF "HAPSIM-SHIM-REAL soname=libipc_single.z.so path=$layer_ipc status=ok" "$tmp/a.err" \
    || fail "the forwarding path never opened the real libipc_single.z.so"
if grep -qiE 'symbol not found|undefined symbol|Segmentation fault|DLOPEN-FAIL' "$tmp/a.err" "$tmp/a.out"; then
    fail "runtime reported a missing symbol or crashed"
fi
instance_log=$tmp/data/run/p5/hapsim-shim.log
[ -f "$instance_log" ] || fail "no per-instance shim log at $instance_log"
grep -q 'HAPSIM-SHIM-BROKER-REGISTER' "$instance_log" \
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
# Pin the real library: the layer candidate, not a shim-directory copy.  The
# canonical file must be the p06 real library.
grep -qF "HAPSIM-SHIM-REAL soname=libipc_single.z.so path=$layer_ipc status=ok" "$tmp/b.err" \
    || fail "the forward path did not open $layer_ipc"
[ "$(readlink -f "$layer_ipc")" = "$(readlink -f "$real_ipc")" ] \
    || fail "the pinned ipc candidate does not canonicalize to the p06 real library"
# The resolver-forwarded real call must return the real value.  StartStatistics
# returns 1 from the real library; a NULL resolver handle would report 0.
grep -qF "P5-PROBE-FORWARD-REAL real=$layer_ipc symbol=StartStatistics value=1" "$tmp/b.err" \
    || fail "the forwarded real call did not return the real library's value"
# ResetCallingIdentity is a hand-written sret entry: 24-byte buffer, valid
# empty short string.
grep -qF "P5-PROBE-SRET impl=shim path=$shim_dir/libipc_single.z.so size=24 first8=0000000000000000 all_zero=1" "$tmp/b.err" \
    || fail "IPCSkeleton::ResetCallingIdentity did not return a zeroed empty string"
grep -q 'HAPSIM-SHIM-HIT soname=libipc_single.z.so symbol=_ZN4OHOS11IPCSkeleton20ResetCallingIdentityEv .*via=entry' "$tmp/b.err" \
    || fail "ResetCallingIdentity was not intercepted/logged"
# The child's LD_LIBRARY_PATH is the shim dir in front of the documented order.
grep -qF "P5-PROBE-LDPATH value=\"$shim_dir:$image_order\"" "$tmp/b.err" \
    || fail "the child LD_LIBRARY_PATH is not <shim>:<image order>"
[ -f "$tmp/data/run/p5-probe/hapsim-shim.log" ] || fail "probe run wrote no per-instance shim log"
# P5-C: PreConnect reached the local stub and the broker guard refused to wrap
# it instead of handing the image a proxy over an ABI-limited object.
grep -q 'HAPSIM-SHIM-SA-GET via=GetSystemAbility saId=401 result=stub' "$tmp/b.err" \
    || fail "GetSystemAbility(401) did not return the local stub"
grep -q 'HAPSIM-SHIM-BROKER new-instance result=none reason=local-stub-unsupported rc=-38' "$tmp/b.err" \
    || fail "the broker did not reject the local stub with the typed -38 path"

echo "== B2. P5-C local SAM proxy through the image vtable"
set +e
run_cli "$cli" run com.hapsim.bootstrap --headless --instance p5c-probe \
    --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$tmp/p5c_probe" >"$tmp/b2.out" 2>"$tmp/b2.err"
code=$?
set -e
[ "$code" -eq 0 ] || { tail -40 "$tmp/b2.err"; fail "p5c_probe exited $code"; }
grep -q 'P5C-PROBE-OK checks=[0-9][0-9]* failures=0' "$tmp/b2.err" \
    || fail "the P5-C probe reported a failed check"
grep -q 'P5C-PROBE-IMPL manager=shim' "$tmp/b2.err" || fail "GetSystemAbilityManager is not the shim"
grep -q 'P5C-PROBE-MANAGER nonnull=1' "$tmp/b2.err" \
    || fail "GetSystemAbilityManager returned NULL on the framework path"
# The two Gets must be the same object and move the refcount by exactly one
# each.  This proves the shim side: the sret-written sptr and the local stub's
# real RefBase (vptr[-0x20]) are one object across calls.  The image's own
# inline sptr Inc/Dec is exercised in B (BundleMgrHelper::PreConnect), not
# here; B2 covers the shim-side sret/sptr construction and the four (now five)
# vtable slots it calls.
grep -q 'P5C-PROBE-GET saId=401 first=0x[0-9a-f]* second=0x[0-9a-f]* same=1 refs=1->2->3' "$tmp/b2.err" \
    || fail "GetSystemAbility(401) did not return one retained object"
grep -q 'P5C-PROBE-RELEASE refs=1 baseline=1' "$tmp/b2.err" \
    || fail "releasing the sptrs did not restore the stub refcount"
grep -q 'P5C-PROBE-MISS saId=999999 nonnull=0' "$tmp/b2.err" \
    || fail "GetSystemAbility(unregistered) returned an object"
grep -q 'P5C-PROBE-CHECK saId=401 nonnull=1 same=1' "$tmp/b2.err" \
    || fail "CheckSystemAbility(401) disagreed with GetSystemAbility"
# The 2-arg overload's bool& is an out-parameter: true on a hit, cleared false
# on a miss, and the returned object must be the same one Get hands out.
grep -q 'P5C-PROBE-CHECK-EXIST saId=401 nonnull=1 isExist=1 same=1' "$tmp/b2.err" \
    || fail "CheckSystemAbility(401, isExist) did not report isExist=true for a registered SA"
grep -q 'P5C-PROBE-CHECK-EXIST-MISS saId=999999 nonnull=0 isExist=0' "$tmp/b2.err" \
    || fail "CheckSystemAbility(unregistered, isExist) did not clear isExist"
grep -q 'P5C-PROBE-LIST all_zero=1' "$tmp/b2.err" \
    || fail "ListSystemAbilities did not return an empty vector"
grep -q 'P5C-PROBE-REGISTER saId=402 rc=0' "$tmp/b2.err" \
    || fail "registering a fake SA failed"
grep -q 'P5C-PROBE-DUPLICATE saId=402 rc=-17' "$tmp/b2.err" \
    || fail "duplicate registration was not rejected with -17"
grep -q 'P5C-PROBE-FAKE saId=402 nonnull=1' "$tmp/b2.err" \
    || fail "a probe-registered fake SA did not resolve through the vtable"
grep -q 'P5C-PROBE-SEND saId=402 code=7 rc=-22' "$tmp/b2.err" \
    || fail "local stub dispatch did not reject NULL parcels with -22"
grep -q 'P5C-PROBE-SEND2 saId=402 code=7 rc=-38' "$tmp/b2.err" \
    || fail "local stub dispatch with parcels did not reach the typed -38 path"
grep -q 'P5C-PROBE-REMOVE saId=402 rc=0 count=3->2' "$tmp/b2.err" \
    || fail "RemoveSystemAbility(402) did not unregister exactly one entry"
grep -q 'P5C-PROBE-GONE saId=402 nonnull=0' "$tmp/b2.err" \
    || fail "an unregistered SA still resolved"
grep -q 'P5C-PROBE-MANAGER-RELEASE refcount=1' "$tmp/b2.err" \
    || fail "the manager singleton lost its permanent reference"
grep -q 'HAPSIM-SHIM-SA-DEFAULT saId=180 name=ability_manager rc=0' "$tmp/b2.err" \
    || fail "ability_manager (180) was not registered"
grep -q 'HAPSIM-SHIM-SA-DEFAULT saId=401 name=bundle_manager rc=0' "$tmp/b2.err" \
    || fail "bundle_manager (401) was not registered"
grep -q 'HAPSIM-SHIM-SA-UNREGISTER saId=402' "$tmp/b2.err" \
    || fail "the unregister was not observable in the shim log"

echo "== A3. prepend keeps an inherited base after the shim dir"
set +e
( LD_LIBRARY_PATH="/sentinel:$image_order" HAPSIM_P5_PROBE_ENV_ONLY=1 \
    "$cli" run com.hapsim.bootstrap --headless --instance p5-inherit \
    --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$tmp/p5_probe" ) >"$tmp/a3.out" 2>"$tmp/a3.err"
code=$?
set -e
[ "$code" -eq 0 ] || { tail -20 "$tmp/a3.err"; fail "A3 probe exited $code"; }
grep -qF "P5-PROBE-LDPATH value=\"$shim_dir:/sentinel:$image_order\"" "$tmp/a3.err" \
    || fail "inherited LD_LIBRARY_PATH was not preserved after the shim dir"
grep -qF "HAPSIM-LDPATH mode=prepend shim=\"$shim_dir\" order=\"$shim_dir:/sentinel:$image_order\" first=\"$shim_dir\" match=1" "$tmp/a3.err" \
    || fail "A3 HAPSIM-LDPATH order does not match the child value"

echo "== A4. non-UTF-8 LD_LIBRARY_PATH component survives byte-for-byte"
# \377 is not valid UTF-8; a String/display() path would turn it into U+FFFD.
bad_component=$(printf '/tmp/\377')
set +e
( LD_LIBRARY_PATH="$image_order:$bad_component" HAPSIM_P5_PROBE_ENV_ONLY=1 \
    "$cli" run com.hapsim.bootstrap --headless --instance p5-nonutf8 \
    --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$tmp/p5_probe" ) >"$tmp/a4.out" 2>"$tmp/a4.err"
code=$?
set -e
[ "$code" -eq 0 ] || { tail -20 "$tmp/a4.err"; fail "A4 probe exited $code"; }
# -a: the value contains a raw 0xff byte, which grep would otherwise treat as
# binary.
grep -qaF "P5-PROBE-LDPATH value=\"$shim_dir:$image_order:/tmp/\\xff\"" "$tmp/a4.err" \
    || fail "non-UTF-8 LD_LIBRARY_PATH component was rewritten"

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
# Off must hand the child exactly the caller's value, byte for byte: not a
# reordered, extended or shim-appended variant.
grep -qF "P5-PROBE-LDPATH value=\"$image_order\"" "$tmp/c.err" \
    || fail "off mode changed the child LD_LIBRARY_PATH"
grep -q 'P5-PROBE-SRET impl=real .*size=24 ' "$tmp/c.err" \
    || fail "off-mode ResetCallingIdentity did not run against the real library"
grep -q 'P5-PROBE-FORWARD skipped=no-shim' "$tmp/c.err" \
    || fail "off mode tried to load the shim ipc library"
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
grep -qF "HAPSIM-SHIM-REAL soname=libsamgr_proxy.z.so path=$layer_samgr status=ok" "$tmp/d1.err" \
    || fail "the resolver did not open $layer_samgr"
grep -q 'P5-RESOLVE .*from_shim=1 from_real=1 same_handle=0 same_symbol=0' "$tmp/d1.err" \
    || fail "the resolver returned the shim itself or a missing symbol"
[ "$(sed -n 's/.*real_realpath=\([^ ]*\) .*/\1/p' "$tmp/d1.err")" = "$(readlink -f "$real_samgr")" ] \
    || fail "the resolved real library is not the p06 real libsamgr_proxy.z.so"

# Without HAPSIM_SHIM_DIR the dladdr own-file guard is the only protection.
set +e
( unset HAPSIM_SHIM_DIR; LD_LIBRARY_PATH="$shim_dir:$image_order" \
    "$tmp/resolve_probe" "$shim_dir/libsamgr_proxy.z.so" libsamgr_proxy.z.so ) \
    >"$tmp/d2.out" 2>"$tmp/d2.err"
code=$?
set -e
[ "$code" -eq 0 ] || { cat "$tmp/d2.err"; fail "resolve_probe (own-file guard) exited $code"; }
grep -q "reason=self" "$tmp/d2.err" || fail "the own-file guard did not fire without HAPSIM_SHIM_DIR"
grep -q 'P5-RESOLVE .*from_shim=1 from_real=1 same_handle=0 same_symbol=0' "$tmp/d2.err" \
    || fail "the own-file guard still recursed into the shim"
[ "$(sed -n 's/.*real_realpath=\([^ ]*\) .*/\1/p' "$tmp/d2.err")" = "$(readlink -f "$real_samgr")" ] \
    || fail "the own-file guard resolved something other than the p06 real library"

echo "== E1. a directory named like the SONAME is skipped, the real lib still loads"
bad_dir=$tmp/bad-dir
mkdir -p "$bad_dir/libipc_single.z.so"
set +e
( LD_LIBRARY_PATH="$bad_dir:$image_order" \
    "$cli" run com.hapsim.bootstrap --headless --instance p5-skip-dir \
    --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$tmp/p5_probe" ) >"$tmp/e1.out" 2>"$tmp/e1.err"
code=$?
set -e
[ "$code" -eq 0 ] || { tail -20 "$tmp/e1.err"; fail "E1 probe exited $code"; }
grep -q "HAPSIM-SHIM-SKIP soname=libipc_single.z.so dir=$bad_dir reason=not-regular" "$tmp/e1.err" \
    || fail "the resolver did not skip the directory candidate"
grep -qF "HAPSIM-SHIM-REAL soname=libipc_single.z.so path=$layer_ipc status=ok" "$tmp/e1.err" \
    || fail "the resolver did not fall through to the real library after a directory"
if grep -qF "HAPSIM-SHIM-REAL soname=libipc_single.z.so path=$bad_dir/libipc_single.z.so" "$tmp/e1.err"; then
    fail "the resolver tried to open the directory as a library"
fi
grep -qF "P5-PROBE-FORWARD-REAL real=$layer_ipc symbol=StartStatistics value=1" "$tmp/e1.err" \
    || fail "the forward did not reach the real library after skipping a directory"

echo "== E2. an unloadable regular file logs status=fail and the search continues"
bad_file=$tmp/bad-file
mkdir -p "$bad_file"
printf 'not an ELF shared object\n' >"$bad_file/libipc_single.z.so"
set +e
( LD_LIBRARY_PATH="$bad_file:$image_order" \
    "$cli" run com.hapsim.bootstrap --headless --instance p5-skip-file \
    --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$tmp/p5_probe" ) >"$tmp/e2.out" 2>"$tmp/e2.err"
code=$?
set -e
[ "$code" -eq 0 ] || { tail -20 "$tmp/e2.err"; fail "E2 probe exited $code"; }
grep -qF "HAPSIM-SHIM-REAL soname=libipc_single.z.so path=$bad_file/libipc_single.z.so status=fail" "$tmp/e2.err" \
    || fail "the unloadable candidate was not reported as status=fail"
grep -qF "HAPSIM-SHIM-REAL soname=libipc_single.z.so path=$layer_ipc status=ok" "$tmp/e2.err" \
    || fail "the resolver cached the failed candidate instead of continuing"
grep -qF "P5-PROBE-FORWARD-REAL real=$layer_ipc symbol=StartStatistics value=1" "$tmp/e2.err" \
    || fail "the forward did not reach the real library after status=fail"

echo "== G. P5-B semantics probe (parcel, handles, fd, dispatch, identity)"
set +e
run_cli "$cli" run com.hapsim.bootstrap --headless --instance p5b \
    --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$tmp/p5b_probe" >"$tmp/g.out" 2>"$tmp/g.err"
code=$?
set -e
[ "$code" -eq 0 ] || { tail -40 "$tmp/g.err"; fail "p5b_probe exited $code"; }
grep -q 'P5B-PROBE-MODE real=present' "$tmp/g.err" || fail "the probe could not reach the real library"
grep -q 'P5B-PARCEL empty=0 wrote=1 used=5 readback=1' "$tmp/g.err" || fail "raw buffer forwarding failed"
grep -q 'P5B-TOKEN wrote=1 roundtrip=1' "$tmp/g.err" || fail "interface token forwarding failed"
grep -q 'P5B-OBJ fake_write=1 fake_match=1' "$tmp/g.err" || fail "remote-object handle round-trip failed"
grep -q 'P5B-ASHMEM write=1 match=1' "$tmp/g.err" || fail "Ashmem handle round-trip failed"
grep -q 'P5B-FD write=1 contains=1 .*same_inode=1 data=1' "$tmp/g.err" || fail "fd round-trip failed"
grep -q 'P5B-FORGED obj_write=1 obj_read=1' "$tmp/g.err" || fail "a forged object id was not rejected"
grep -q 'P5B-FORGED bad_magic_read=1' "$tmp/g.err" || fail "a bad handle blob was not rejected"
grep -q 'P5B-FORGED fd_read=-1' "$tmp/g.err" || fail "a forged fd id was not rejected"
grep -q 'P5B-SA-REGISTER duplicate rc=-17' "$tmp/g.err" || fail "a duplicate saId was not rejected"
grep -q 'P5B-DISPATCH via=on-remote-request code=7 rc=0' "$tmp/g.err" || fail "OnRemoteRequest did not dispatch"
grep -q 'P5B-DISPATCH via=on-remote-request code=9 rc=123' "$tmp/g.err" || fail "a handler result was not returned"
grep -q 'P5B-DISPATCH invalid-parcel-null rc=-22' "$tmp/g.err" || fail "a NULL parcel was not rejected"
grep -q 'P5B-DISPATCH unknown-object rc=-2' "$tmp/g.err" || fail "an unknown stub was not rejected"
grep -q 'P5B-DISPATCH unimplemented rc=-38' "$tmp/g.err" || fail "a NULL handler did not return ENOSYS"
grep -q 'P5B-DISPATCH via=send-request rc=0' "$tmp/g.err" || fail "SendRequest did not dispatch"
grep -q 'P5B-DISPATCH via=send-request invalid-parcel rc=-22' "$tmp/g.err" \
    || fail "SendRequest did not reject a NULL parcel"
grep -q 'P5B-DISPATCH via=send-request unknown-object rc=-2' "$tmp/g.err" \
    || fail "SendRequest did not reject an unregistered stub"
grep -q 'P5B-DISPATCH via=process-proto rc=123' "$tmp/g.err" || fail "ProcessProto did not return the handler result"
grep -q 'P5B-ID .* marker=1 stable=1' "$tmp/g.err" || fail "the synthetic identity is not stable"
grep -q 'P5B-PROBE-OK checks=[0-9][0-9]* failures=0 real=1' "$tmp/g.err" \
    || fail "the probe reported failed checks"
# Fail-closed but non-fatal: a bad handle is visible in the log, never a crash.
grep -q 'HAPSIM-SHIM-FAIL reason=bad-handle' "$tmp/g.err" || fail "no bad-handle log line"
grep -q 'HAPSIM-SHIM-DISPATCH .*result=unimplemented' "$tmp/g.err" \
    || fail "the dispatch log has no unimplemented line"
# The real library was reachable, so the shim must not have written a failure.
# The launcher pre-creates the file empty, so "no failure" is empty-or-absent.
status_file=$tmp/data/run/p5b/hapsim-shim-status
if [ -f "$status_file" ]; then
    [ ! -s "$status_file" ] || fail "the shim wrote a failure status although the real library loaded"
fi
grep -q 'HAPSIM-SHIM-DISPATCH' "$tmp/data/run/p5b/hapsim-shim.log" \
    || fail "the per-instance log has no dispatch line"

echo "== H1. --trace-sa=<file> records the shim-observable SA traffic"
trace=$tmp/trace.tsv
# Pre-create the file 0644 under a permissive umask: O_CREAT's mode does not
# touch an existing file, so only an explicit fchmod can make it 0600.
: >"$trace"
chmod 644 "$trace"
set +e
( umask 000
  run_cli "$cli" run com.hapsim.bootstrap --headless --instance p5b-trace \
    --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$tmp/p5b_probe" --trace-sa="$trace" ) >"$tmp/h1.out" 2>"$tmp/h1.err"
code=$?
set -e
[ "$code" -eq 0 ] || { tail -20 "$tmp/h1.err"; fail "trace run exited $code"; }
grep -q 'P5B-TRACE spec=all' "$tmp/h1.err" || fail "the probe did not see the trace spec"
[ -f "$trace" ] || fail "no trace file was written"
[ "$(stat -c %a "$trace")" = "600" ] || fail "the pre-existing 0644 trace file was not tightened to 0600"
grep -q '^401[[:space:]]probe\.sa[[:space:]]' "$trace" \
    || fail "the trace file has no 401 record"
grep -q '^402[[:space:]]' "$trace" || fail "trace-all did not record the 402 dispatch"
grep -q 'P5B-TRACE spec=all lines=[1-9][0-9]* has401=1 has402=1' "$tmp/h1.err" \
    || fail "the probe did not observe both SAs in the trace file"

echo "== H2. --trace-sa=saId=401 filters out other SAs"
set +e
run_cli "$cli" run com.hapsim.bootstrap --headless --instance p5b-trace-one \
    --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$tmp/p5b_probe" --trace-sa=saId=401 >"$tmp/h2.out" 2>"$tmp/h2.err"
code=$?
set -e
[ "$code" -eq 0 ] || { tail -20 "$tmp/h2.err"; fail "filtered trace run exited $code"; }
grep -q 'P5B-TRACE spec=saId=401 file=none' "$tmp/h2.err" \
    || fail "the probe did not see the saId=401 spec"
grep -q 'HAPSIM-SA-TRACE saId=401 ' "$tmp/h2.err" || fail "401 traffic was not traced"
if grep -q 'HAPSIM-SA-TRACE saId=402 ' "$tmp/h2.err"; then
    fail "the saId=401 filter still traced 402"
fi

echo "== H3. tracing is off unless requested"
grep -q 'P5B-TRACE spec=unset file=none' "$tmp/g.err" || fail "default trace state is not unset"
if grep -q 'HAPSIM-SA-TRACE' "$tmp/g.err"; then fail "SA traffic was traced without --trace-sa"; fi

echo "== I. a forward that cannot reach the real library is fail-closed (status file)"
status=$tmp/g1.status
# Pre-create 0644 under umask 000: the shim must enforce 0600 itself.
: >"$status"
chmod 644 "$status"
set +e
( umask 000
  unset LD_LIBRARY_PATH
  HAPSIM_SHIM_STATUS="$status" HAPSIM_SHIM_LOG="$tmp/g1-shim.log" \
  LD_LIBRARY_PATH="$shim_dir:$shimdeps:$sysroot/system/lib64" \
      "$loader" "$tmp/p5b_probe" ) >"$tmp/i.out" 2>"$tmp/i.err"
code=$?
set -e
# The probe tolerates the missing real library; the point is that the shim
# reports it instead of returning 0 as if the forward had succeeded.
[ "$code" -eq 0 ] || { tail -30 "$tmp/i.err"; fail "bad-real-lib probe exited $code"; }
grep -q 'P5B-PROBE-MODE real=missing' "$tmp/i.err" || fail "the real library was unexpectedly reachable"
grep -q 'P5B-PROBE-OK checks=[0-9][0-9]* failures=0 real=0' "$tmp/i.err" \
    || fail "the probe did not survive the missing real library"
grep -q 'HAPSIM-SHIM-FAIL .*reason=real-unavailable' "$tmp/i.err" \
    || fail "the shim did not report the missing real symbol"
[ -f "$status" ] || fail "no shim status file was written"
[ "$(stat -c %a "$status")" = "600" ] || fail "the pre-existing 0644 status file was not tightened to 0600"
grep -q '^HAPSIM-SHIM-REAL-FAIL soname=libipc_single.z.so symbol=' "$status" \
    || fail "the status file has no REAL-FAIL line"

echo "== I2. an unopenable status destination hard-exits 3 (never a silent success)"
# A directory where the status file belongs: open() fails, the reason is
# logged, and the shim must _exit(3) rather than continue with a status channel
# that cannot record the failure.  The probe never reaches its own success line.
status_dir=$tmp/status-dir
mkdir -p "$status_dir"
set +e
( unset LD_LIBRARY_PATH
  HAPSIM_SHIM_STATUS="$status_dir" HAPSIM_SHIM_LOG="$tmp/g2-shim.log" \
  LD_LIBRARY_PATH="$shim_dir:$shimdeps:$sysroot/system/lib64" \
      "$loader" "$tmp/p5b_probe" ) >"$tmp/i2.out" 2>"$tmp/i2.err"
code=$?
set -e
[ "$code" -eq 3 ] || { tail -30 "$tmp/i2.err"; fail "directory-status probe exited $code, expected 3"; }
grep -q 'HAPSIM-SHIM-FAIL reason=status-open-failed' "$tmp/i2.err" \
    || fail "a directory status path was not reported as status-open-failed"
if grep -q 'P5B-PROBE-OK' "$tmp/i2.out" "$tmp/i2.err"; then
    fail "the probe reported success with an unopenable status channel"
fi

# An unwritable destination (non-root only: root ignores the mode bits).
if [ "$(id -u)" -ne 0 ]; then
    ro_dir=$tmp/ro-status
    mkdir -p "$ro_dir"
    chmod 500 "$ro_dir"
    set +e
    ( unset LD_LIBRARY_PATH
      HAPSIM_SHIM_STATUS="$ro_dir/status" HAPSIM_SHIM_LOG="$tmp/g3-shim.log" \
      LD_LIBRARY_PATH="$shim_dir:$shimdeps:$sysroot/system/lib64" \
          "$loader" "$tmp/p5b_probe" ) >"$tmp/i3.out" 2>"$tmp/i3.err"
    code=$?
    set -e
    chmod 700 "$ro_dir"
    [ "$code" -eq 3 ] || { tail -30 "$tmp/i3.err"; fail "unwritable-status probe exited $code, expected 3"; }
    grep -q 'HAPSIM-SHIM-FAIL reason=status-open-failed' "$tmp/i3.err" \
        || fail "an unwritable status path was not reported as status-open-failed"
else
    echo "p5: skipping I3 unwritable-status check as root"
fi

echo "== I4. open succeeds but write fails (RLIMIT_FSIZE) hard-exits 3, file stays empty"
# The only way to distinguish "no failure" from "could not write the failure":
# the launcher pre-creates an empty file, the shim opens it, then write(2)
# fails with EFBIG.  SIGXFSZ is ignored so the probe reaches the shim's own
# _exit(3) instead of dying by signal.  Both streams go to a pipe (not a
# regular file) because RLIMIT_FSIZE applies to redirected files too.
write_status=$tmp/write-fail.status
: >"$write_status"
set +e
i4_out=$(
  unset LD_LIBRARY_PATH
  HAPSIM_SHIM_STATUS="$write_status" HAPSIM_SHIM_LOG="$tmp/g4-shim.log" \
  LD_LIBRARY_PATH="$shim_dir:$shimdeps:$sysroot/system/lib64" \
  python3 -I -c '
import os, resource, signal, sys
resource.setrlimit(resource.RLIMIT_FSIZE, (0, 0))
signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
os.execve(sys.argv[1], sys.argv[1:], os.environ)
' "$loader" "$tmp/p5b_probe" 2>&1 )
code=$?
set -e
printf '%s\n' "$i4_out" >"$tmp/i4.err"
[ "$code" -eq 3 ] || { tail -30 "$tmp/i4.err"; fail "write-failure probe exited $code, expected 3"; }
grep -q 'HAPSIM-SHIM-FAIL reason=status-write-failed' "$tmp/i4.err" \
    || fail "a failed status write was not reported as status-write-failed"
[ -f "$write_status" ] || fail "the status file disappeared"
[ ! -s "$write_status" ] || fail "the status write reported failure but left bytes in the file"
if grep -q 'P5B-PROBE-OK' "$tmp/i4.err"; then
    fail "the probe reported success although the status write failed"
fi

echo "== J. a real shim forward failure in this process → engine reason=symbols / exit 3"
# End-to-end: the shims are injected, the real libraries are absent from the
# image order, so a forwarded entry writes the status file during this run.
# Nothing is pre-seeded; the engine must have read what the shim just wrote.
set +e
run_cli "$cli" run com.hapsim.bootstrap --headless --instance p5b-symbols \
    --host "$badlayer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$engine" >"$tmp/j.out" 2>"$tmp/j.err"
code=$?
set -e
[ "$code" -eq 3 ] || { tail -30 "$tmp/j.out"; tail -20 "$tmp/j.err"; fail "engine exited $code, expected 3"; }
grep -q 'reason=symbols' "$tmp/j.out" || fail "the engine did not report reason=symbols"
grep -q 'HAPSIM-RUN exit status=3' "$tmp/j.out" || fail "the CLI did not forward exit 3"
grep -q 'engine: shim forward failure: HAPSIM-SHIM-REAL-FAIL' "$tmp/j.err" \
    || fail "the engine did not log the shim failure"
# The bootstrap's own reason is preserved on stderr, not silently replaced.
grep -q 'engine: bootstrap result reason=' "$tmp/j.err" \
    || fail "the engine swallowed the bootstrap reason when the shim failed"
if grep -q 'HAPSIM-BOOTSTRAP-OK' "$tmp/j.out" "$tmp/j.err"; then
    fail "a shim forward failure was reported as a successful bootstrap"
fi
symbols_status=$tmp/data/run/p5b-symbols/hapsim-shim-status
[ -f "$symbols_status" ] || fail "no status file was written by this run"
grep -q '^HAPSIM-SHIM-REAL-FAIL' "$symbols_status" || fail "the status file has no REAL-FAIL line"
[ "$(stat -c %a "$symbols_status")" = "600" ] || fail "the status file is not 0600"

echo "== J2. the same instance succeeds once the pack is fixed (stale status removed)"
set +e
run_cli "$cli" run com.hapsim.bootstrap --headless --instance p5b-symbols \
    --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$engine" >"$tmp/j2.out" 2>"$tmp/j2.err"
code=$?
set -e
[ "$code" -eq 0 ] || { tail -30 "$tmp/j2.out"; tail -20 "$tmp/j2.err"; fail "fixed-pack rerun exited $code"; }
grep -q 'HAPSIM-BOOTSTRAP-OK instance=p5b-symbols' "$tmp/j2.out" \
    || fail "the fixed-pack rerun did not bootstrap"
if [ -f "$symbols_status" ]; then
    [ ! -s "$symbols_status" ] || fail "the stale status survived the rerun"
fi

echo "== J3. --fresh then rerun after a failed run also succeeds"
set +e
run_cli "$cli" run com.hapsim.bootstrap --headless --instance p5b-fresh \
    --host "$badlayer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$engine" >"$tmp/j3a.out" 2>"$tmp/j3a.err"
first=$?
run_cli "$cli" run com.hapsim.bootstrap --headless --instance p5b-fresh --fresh \
    --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$engine" >"$tmp/j3b.out" 2>"$tmp/j3b.err"
second=$?
set -e
[ "$first" -eq 3 ] || { tail -20 "$tmp/j3a.err"; fail "the failing run exited $first, expected 3"; }
[ "$second" -eq 0 ] || { tail -30 "$tmp/j3b.err"; fail "--fresh rerun exited $second"; }
grep -q 'HAPSIM-BOOTSTRAP-OK instance=p5b-fresh' "$tmp/j3b.out" \
    || fail "the --fresh rerun did not bootstrap"

echo "== J4. the engine treats a present-but-unreadable status as a failure"
# Direct engine run (no CLI): the launcher normally owns the pre-created file,
# so these cases exercise the engine's own fail-closed read path.
status_dir_engine=$tmp/engine-status-dir
mkdir -p "$status_dir_engine"
set +e
( unset LD_LIBRARY_PATH
  HAPSIM_SHIM_DIR="$shim_dir" HAPSIM_SHIM_STATUS="$status_dir_engine" \
  LD_LIBRARY_PATH="$shim_dir:$image_order" \
      "$engine" "$conf" --bundle com.hapsim.bootstrap --headless ) \
    >"$tmp/j4.out" 2>"$tmp/j4.err"
code=$?
set -e
[ "$code" -eq 3 ] || { tail -20 "$tmp/j4.out"; tail -10 "$tmp/j4.err"; fail "directory status: engine exited $code, expected 3"; }
grep -q 'reason=symbols' "$tmp/j4.out" || fail "directory status was not reason=symbols"
grep -q 'engine: shim status unreadable' "$tmp/j4.err" || fail "directory status was not logged"

# A symlink is refused by O_NOFOLLOW even if it points at a REAL-FAIL file
# (the old fopen followed it).
target=$tmp/engine-status-target
printf 'HAPSIM-SHIM-REAL-FAIL soname=x symbol=y reason=real-unavailable\n' >"$target"
link=$tmp/engine-status-link
ln -s "$target" "$link"
set +e
( unset LD_LIBRARY_PATH
  HAPSIM_SHIM_DIR="$shim_dir" HAPSIM_SHIM_STATUS="$link" \
  LD_LIBRARY_PATH="$shim_dir:$image_order" \
      "$engine" "$conf" --bundle com.hapsim.bootstrap --headless ) \
    >"$tmp/j5.out" 2>"$tmp/j5.err"
code=$?
set -e
[ "$code" -eq 3 ] || { tail -20 "$tmp/j5.out"; tail -10 "$tmp/j5.err"; fail "symlink status: engine exited $code, expected 3"; }
grep -q 'engine: shim status unreadable' "$tmp/j5.err" || fail "symlink status was followed instead of refused"

# The status channel is bound to shim injection: without HAPSIM_SHIM_DIR the
# same REAL-FAIL file must be ignored.
set +e
( unset LD_LIBRARY_PATH HAPSIM_SHIM_DIR
  HAPSIM_SHIM_STATUS="$target" \
  LD_LIBRARY_PATH="$shim_dir:$image_order" \
      "$engine" "$conf" --bundle com.hapsim.bootstrap --headless ) \
    >"$tmp/j6.out" 2>"$tmp/j6.err"
code=$?
set -e
[ "$code" -eq 0 ] || { tail -20 "$tmp/j6.err"; fail "status without HAPSIM_SHIM_DIR exited $code, expected 0"; }
grep -q 'HAPSIM-BOOTSTRAP-OK' "$tmp/j6.out" || fail "a status file without shim injection blocked a good run"

# An unreadable regular file (non-root: chmod 000 is meaningful).
if [ "$(id -u)" -ne 0 ]; then
    unreadable=$tmp/engine-status-unreadable
    printf 'HAPSIM-SHIM-REAL-FAIL x\n' >"$unreadable"
    chmod 000 "$unreadable"
    set +e
    ( unset LD_LIBRARY_PATH
      HAPSIM_SHIM_DIR="$shim_dir" HAPSIM_SHIM_STATUS="$unreadable" \
      LD_LIBRARY_PATH="$shim_dir:$image_order" \
          "$engine" "$conf" --bundle com.hapsim.bootstrap --headless ) \
        >"$tmp/j7.out" 2>"$tmp/j7.err"
    code=$?
    set -e
    chmod 600 "$unreadable"
    [ "$code" -eq 3 ] || { tail -20 "$tmp/j7.out"; tail -10 "$tmp/j7.err"; fail "unreadable status: engine exited $code, expected 3"; }
    grep -q 'engine: shim status unreadable' "$tmp/j7.err" || fail "an unreadable status was not reported"
else
    echo "p5: skipping J7 unreadable-status check as root"
fi

echo "== F. host stub with a shim-bearing pack stays a stub (no false green)"
set +e
( unset LD_LIBRARY_PATH; "$cli" run com.hapsim.bootstrap --headless --instance p5-stub \
    --host "$layer/host" --sysroot "$sysroot" --data-root "$tmp/data" \
    --engine "$host_engine" ) >"$tmp/f.out" 2>"$tmp/f.err"
code=$?
set -e
[ "$code" -eq 2 ] || { tail -20 "$tmp/f.err"; fail "host stub exited $code, expected 2"; }
grep -q 'runtime=stub' "$tmp/f.out" || fail "host stub did not report runtime=stub"
grep -q 'reason=runtime-stub' "$tmp/f.out" || fail "host stub did not report reason=runtime-stub"
grep -q 'HAPSIM-RUN exit status=2 ' "$tmp/f.out" || fail "host stub did not report exit status=2"
grep -q 'HAPSIM-UNIMPL runtime-stub' "$tmp/f.err" || fail "host stub did not print its honest UNIMPL line"
if grep -q 'HAPSIM-BOOTSTRAP-OK' "$tmp/f.out" "$tmp/f.err"; then
    fail "host stub faked a successful bootstrap"
fi
if grep -q 'HAPSIM-LDPATH\|HAPSIM-SHIM-HIT' "$tmp/f.err"; then
    fail "the host stub loaded/used a shim"
fi
if [ -e "$tmp/data/run/p5-stub/hapsim-shim.log" ]; then
    fail "the host stub produced a shim log"
fi

echo "P5-SHIM-SPIKE-OK"
