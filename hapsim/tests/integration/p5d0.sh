#!/bin/sh
# P5-D0 acceptance: the minimal hello page runs on the image 1.1 ArkTS runtime.
#
# Proves, on the real image runtime:
#   1. --with-arkui writes the arkui_page_* conf keys and nothing else changes
#      by default (the OFF conf has no key and the OFF run prints no ArkUI line);
#   2. the bootstrap installs the ArkUI facade (ViewPU/Column/Text) and the
#      merged app abc executes its page entry on the same VM;
#   3. the page builds a node tree and the host frame sink is called
#      (HAPSIM-VIEW-TREE / HAPSIM-FRAME-SINK-CALL), with appStarted=false;
#   4. each failure path is typed and distinct: page-missing, page-invalid,
#      page-entry-missing, page-failed; all exit 2 with appStarted=false.
#      The entry precheck matches a whole panda string-table name (length tag
#      + bytes + NUL), not a substring: Render/in/arkuiRend inside
#      arkuiRender/initialRender must not reach PAGE-OK.  Long (>=64 UTF-16
#      units) and non-ASCII names prove the ULEB128/MUTF-8 paths.
#   5. a top-level ViewPU in the merged abc makes the facade install fail
#      (facade-init already-present) -> bootstrap-failed, exit 1.
#
# The page is not a separate abc: the 1.1 JSNApi VM executes exactly one abc
# (a second ExecuteModuleBufferSecure fails for any buffer), so
# arkts/page/build.sh merges bootstrap.js + hello.js into one record.  See
# spikes/p5d/README.md §8.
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
[ -f "$loader" ] || { echo "p5d0: missing $loader (extract the image sysroot first)" >&2; exit 2; }
[ -f "$ark_lib" ] || { echo "p5d0: missing $ark_lib (image runtime)" >&2; exit 2; }

es2abc=${ES2ABC:-/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/ets-loader/bin/ark/build/bin/es2abc}
[ -x "$es2abc" ] || { echo "p5d0: missing es2abc at $es2abc (set ES2ABC)" >&2; exit 2; }
api=${HAPSIM_API:-26}

toolchain=$root/.work/toolchain
cargo_bin=${CARGO:-}
if [ -z "$cargo_bin" ]; then
    if command -v cargo >/dev/null 2>&1; then
        cargo_bin=cargo
    elif [ -x "$toolchain/cargo/bin/cargo" ]; then
        cargo_bin=$toolchain/cargo/bin/cargo
    else
        echo "p5d0: cargo not found" >&2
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
"$root/arkts/page/build.sh" "$sysroot/system/framework/hapsim-arkui.abc" >/dev/null
arkui_abc=$sysroot/system/framework/hapsim-arkui.abc
[ -f "$arkui_abc" ] || fail "arkts/page/build.sh produced no $arkui_abc"
head -c 5 "$arkui_abc" | grep -q PANDA || fail "the merged page abc is not panda"
# The build script verifies the exports; assert them here too so a change in
# that script cannot hide a missing entry.
disasm=${ARK_DISASM:-/opt/command-line-tools/sdk/default/openharmony/toolchains/ark_disasm}
if [ -x "$disasm" ]; then
    pa=$(mktemp "${TMPDIR:-/tmp}/hapsim-p5d0-pa.XXXXXX")
    "$disasm" "$arkui_abc" "$pa" >/dev/null 2>&1 || fail "ark_disasm failed"
    grep -q 'local_name: main,' "$pa" || fail "merged abc does not export main"
    grep -q 'local_name: arkuiRender,' "$pa" || fail "merged abc does not export arkuiRender"
    rm -f "$pa"
fi

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p5d0.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# P3's dev-sysroot libffrt overlay: the documented runtime order has no ndk
# entry, so a full image has libffrt under /system/lib64.
host_pack=$sysroot/system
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
fi

make_conf() {
    instance=$1
    shift
    "$cli" run com.hapsim.bootstrap --config-only --profile phone \
        --host "$host_pack" --sysroot "$sysroot" \
        --data-root "$tmp/data" --instance "$instance" "$@" >"$tmp/$instance.conf.txt" \
        || fail "--config-only ($instance) failed"
    sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/$instance.conf.txt"
}

libpath_of() {
    sed -n 's/^env *= *LD_LIBRARY_PATH=//p' "$1" | head -n 1 \
        | sed "s|\${H}|$host_pack|g; s|\${SYSROOT}|$sysroot|g"
}

# The engine takes the instance from launcher.conf; passing --instance here
# would make every copied failure conf a config-error instead of reaching the
# page preflight.
run_engine() {
    conf=$1
    log=$2
    libpath=$(libpath_of "$conf")
    set +e
    LD_LIBRARY_PATH="$libpath" "$engine" "$conf" \
        --bundle com.hapsim.bootstrap --module entry --headless >"$log" 2>&1
    code=$?
    set -e
}

echo "== OFF (default) conf and run are unchanged"
off_conf=$(make_conf p5d0-off)
if grep -q 'arkui_page' "$off_conf"; then
    fail "the default conf leaked an arkui_page key"
fi
grep -q 'classpath_abc = ${SYSROOT}/system/framework/hapsim-bootstrap.abc' "$off_conf" \
    || fail "the default conf no longer points at the bootstrap abc"
run_engine "$off_conf" "$tmp/off.log"
[ "$code" -eq 0 ] || { tail -20 "$tmp/off.log"; fail "OFF engine exited $code"; }
grep -q 'HAPSIM-BOOTSTRAP-OK instance=p5d0-off' "$tmp/off.log" \
    || fail "OFF run has no BOOTSTRAP-OK"
grep -q 'HAPSIM-ENGINE-READY instance=p5d0-off .*appStarted=false bootstrapOnly=true' \
    "$tmp/off.log" || fail "OFF run is not bootstrap-only appStarted=false"
if grep -q 'HAPSIM-ARKUI' "$tmp/off.log"; then
    fail "OFF run emitted an ArkUI line"
fi

echo "== ON conf carries the page keys"
on_conf=$(make_conf p5d0-on --with-arkui)
grep -q 'arkui_page_abc = ${SYSROOT}/system/framework/hapsim-arkui.abc' "$on_conf" \
    || fail "ON conf has no arkui_page_abc"
grep -q 'arkui_page_module = com.hapsim.Bootstrap' "$on_conf" \
    || fail "ON conf has no arkui_page_module"
grep -q 'arkui_page_entry = arkuiRender' "$on_conf" \
    || fail "ON conf has no arkui_page_entry"
grep -q 'classpath_abc = ${SYSROOT}/system/framework/hapsim-bootstrap.abc' "$on_conf" \
    || fail "ON conf changed the default classpath_abc contract"

echo "== ON run: facade, node tree, frame sink, page OK"
run_engine "$on_conf" "$tmp/on.log"
[ "$code" -eq 0 ] || { tail -30 "$tmp/on.log"; fail "ON engine exited $code"; }
grep -q 'HAPSIM-ARKUI-FACADE-OK globals=ViewPU,Column,Text sink=log scope=simulated appStarted=false' \
    "$tmp/on.log" || fail "the facade was not installed"
grep -q 'HAPSIM-VIEW-TREE n=2 types=Column>Text text="hello" appStarted=false' \
    "$tmp/on.log" || fail "the page did not produce the expected node tree"
grep -q 'HAPSIM-FRAME-SINK-CALL frame=1 nodes=2 types=Column>Text sink=log appStarted=false' \
    "$tmp/on.log" || fail "the host frame sink was not called"
grep -q 'HAPSIM-ARKUI-PAGE-OK module=com.hapsim.Bootstrap entry=arkuiRender appStarted=false' \
    "$tmp/on.log" || fail "the page entry did not report OK"
grep -q 'HAPSIM-ENGINE-READY instance=p5d0-on .*appStarted=false bootstrapOnly=true' \
    "$tmp/on.log" || fail "ON READY is not bootstrap-only appStarted=false"
grep -q 'HAPSIM-BOOTSTRAP-OK instance=p5d0-on' "$tmp/on.log" \
    || fail "ON run has no BOOTSTRAP-OK"
if grep -q 'appStarted=true' "$tmp/on.log"; then
    fail "an ON line claims appStarted=true"
fi
# The node tree must precede the frame sink: build -> tree -> sink.
tree_line=$(grep -n 'HAPSIM-VIEW-TREE ' "$tmp/on.log" | head -n 1 | cut -d: -f1)
sink_line=$(grep -n 'HAPSIM-FRAME-SINK-CALL ' "$tmp/on.log" | head -n 1 | cut -d: -f1)
[ -n "$tree_line" ] && [ -n "$sink_line" ] && [ "$tree_line" -lt "$sink_line" ] \
    || fail "the node tree was not emitted before the frame-sink call"

echo "== exact entry match: long (>=64 UTF-16 units) and non-ASCII names"
# The precheck compares the panda string-table tag, bytes and NUL.  The tag is
# a ULEB128 (utf16_length << 1) | is_ascii, so names of 64/128 characters use
# a multi-byte tag, and non-ASCII names use the even-tag MUTF-8 form.  A
# one-byte ASCII-only matcher would fail these as page-entry-missing.
long64=$(printf '%64s' '' | tr ' ' a)
long128=$(printf '%128s' '' | tr ' ' b)
{
    cat "$root/arkts/bootstrap/bootstrap.js"
    cat "$root/arkts/page/hello.js"
    printf '\nexport function %s() {}\nexport function %s() {}\nexport function naïve() {}\n' \
        "$long64" "$long128"
} >"$tmp/long.js"
"$es2abc" --module --merge-abc --target-api-version "$api" \
    --record-name com/hapsim/Bootstrap --output "$tmp/long.abc" "$tmp/long.js" >/dev/null \
    || fail "es2abc failed on the long-export variant"
for entry in "$long64" "$long128" naïve; do
    sed -e "s|^arkui_page_abc.*|arkui_page_abc = $tmp/long.abc|" \
        -e "s|^arkui_page_entry.*|arkui_page_entry = $entry|" \
        "$on_conf" >"$tmp/f-long.conf"
    run_engine "$tmp/f-long.conf" "$tmp/f-long.log"
    [ "$code" -eq 0 ] || { tail -20 "$tmp/f-long.log"; fail "long entry (len ${#entry}): expected exit 0, got $code"; }
    grep -q 'HAPSIM-ARKUI-PAGE-OK' "$tmp/f-long.log" \
        || fail "long entry (len ${#entry}) was not matched as an export"
    if grep -q 'reason=page-entry-missing' "$tmp/f-long.log"; then
        fail "long entry (len ${#entry}) was rejected by the string-table precheck"
    fi
done

echo "== typed failure: page abc missing"
sed 's|^arkui_page_abc.*|arkui_page_abc = /nonexistent/hapsim-arkui.abc|' \
    "$on_conf" >"$tmp/f-missing.conf"
run_engine "$tmp/f-missing.conf" "$tmp/f-missing.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/f-missing.log"; fail "page-missing: expected exit 2, got $code"; }
grep -q 'HAPSIM-ARKUI-FAIL reason=page-missing .*appStarted=false' "$tmp/f-missing.log" \
    || fail "page-missing did not emit its typed event"
grep -q 'reason=arkui-page-missing' "$tmp/f-missing.log" \
    || fail "page-missing did not map to arkui-page-missing"

echo "== typed failure: page abc invalid"
sed "s|^arkui_page_abc.*|arkui_page_abc = /etc/hostname|" \
    "$on_conf" >"$tmp/f-invalid.conf"
run_engine "$tmp/f-invalid.conf" "$tmp/f-invalid.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/f-invalid.log"; fail "page-invalid: expected exit 2, got $code"; }
grep -q 'HAPSIM-ARKUI-FAIL reason=page-invalid .*appStarted=false' "$tmp/f-invalid.log" \
    || fail "page-invalid did not emit its typed event"
grep -q 'reason=arkui-page-invalid' "$tmp/f-invalid.log" \
    || fail "page-invalid did not map to arkui-page-invalid"

echo "== typed failure: page entry missing"
sed 's|^arkui_page_entry.*|arkui_page_entry = noSuchExport|' \
    "$on_conf" >"$tmp/f-entry.conf"
run_engine "$tmp/f-entry.conf" "$tmp/f-entry.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/f-entry.log"; fail "page-entry-missing: expected exit 2, got $code"; }
grep -q 'HAPSIM-ARKUI-FAIL reason=page-entry-missing .*appStarted=false' "$tmp/f-entry.log" \
    || fail "page-entry-missing did not emit its typed event"
grep -q 'reason=arkui-page-entry-missing' "$tmp/f-entry.log" \
    || fail "page-entry-missing did not map to arkui-page-entry-missing"
if grep -q 'HAPSIM-ARKUI-PAGE-OK' "$tmp/f-entry.log"; then
    fail "a missing page entry was reported as PAGE-OK"
fi

echo "== typed failure: entry is only a substring of a real name"
# On hapsim-arkui.abc these occur inside arkuiRender/initialRender.  A bare
# substring precheck accepted them and the runtime's export fallback printed
# a full success sequence (PAGE-OK) for a name that is not an export.
for bad in Render in arkuiRend; do
    sed "s|^arkui_page_entry.*|arkui_page_entry = $bad|" \
        "$on_conf" >"$tmp/f-sub.conf"
    run_engine "$tmp/f-sub.conf" "$tmp/f-sub.log"
    [ "$code" -eq 2 ] || { tail -20 "$tmp/f-sub.log"; fail "substring entry '$bad': expected exit 2, got $code"; }
    grep -q 'HAPSIM-ARKUI-FAIL reason=page-entry-missing .*appStarted=false' "$tmp/f-sub.log" \
        || fail "substring entry '$bad' did not emit page-entry-missing"
    grep -q 'reason=arkui-page-entry-missing' "$tmp/f-sub.log" \
        || fail "substring entry '$bad' did not map to arkui-page-entry-missing"
    if grep -q 'HAPSIM-ARKUI-PAGE-OK' "$tmp/f-sub.log"; then
        fail "substring entry '$bad' was reported as PAGE-OK"
    fi
done

echo "== typed failure: page entry throws"
# main() called as the page entry with no argv throws inside the page step; the
# engine must report page-failed, not a bootstrap failure or success.
sed 's|^arkui_page_entry.*|arkui_page_entry = main|' \
    "$on_conf" >"$tmp/f-failed.conf"
run_engine "$tmp/f-failed.conf" "$tmp/f-failed.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/f-failed.log"; fail "page-failed: expected exit 2, got $code"; }
grep -q 'HAPSIM-ARKUI-FAIL reason=page-failed .*appStarted=false' "$tmp/f-failed.log" \
    || fail "page-failed did not emit its typed event"
grep -q 'reason=arkui-page-failed' "$tmp/f-failed.log" \
    || fail "page-failed did not map to arkui-page-failed"
if grep -q 'HAPSIM-ARKUI-PAGE-OK' "$tmp/f-failed.log"; then
    fail "a throwing page entry was reported as PAGE-OK"
fi

echo "== typed failure: facade already present at module top level"
# A real page abc may install a ViewPU global itself.  The bootstrap refuses
# to shadow it: the facade install throws during main(), which is a failed
# bootstrap (exit 1), not a page failure.  The top-level assignment runs at
# module evaluation, before main() installs the facade.
{
    echo 'globalThis.ViewPU = function () {};'
    cat "$root/arkts/bootstrap/bootstrap.js"
    cat "$root/arkts/page/hello.js"
} >"$tmp/stub.js"
"$es2abc" --module --merge-abc --target-api-version "$api" \
    --record-name com/hapsim/Bootstrap --output "$tmp/stub.abc" "$tmp/stub.js" >/dev/null \
    || fail "es2abc failed on the top-level-ViewPU variant"
sed "s|^arkui_page_abc.*|arkui_page_abc = $tmp/stub.abc|" \
    "$on_conf" >"$tmp/f-facade.conf"
run_engine "$tmp/f-facade.conf" "$tmp/f-facade.log"
[ "$code" -eq 1 ] || { tail -20 "$tmp/f-facade.log"; fail "facade-init: expected exit 1, got $code"; }
grep -q 'HAPSIM-ARKUI-FAIL reason=facade-init detail=already-present appStarted=false' \
    "$tmp/f-facade.log" || fail "facade-init did not emit its typed event"
grep -q 'reason=bootstrap-failed' "$tmp/f-facade.log" \
    || fail "facade-init did not map to bootstrap-failed"
if grep -q 'HAPSIM-ARKUI-PAGE-OK' "$tmp/f-facade.log"; then
    fail "a failed facade install was reported as PAGE-OK"
fi

echo "P5D0-INTEGRATION-OK"
