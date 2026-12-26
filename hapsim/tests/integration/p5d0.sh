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
#      The entry precheck reads the build-time LOCAL_EXPORT manifest
#      (<page abc>.exports): a name that is merely a panda string-table entry
#      (initialRender, hello, ViewPU) is NOT an export and must not reach
#      PAGE-OK; a missing or mismatched manifest is fail-closed.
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

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p5d0.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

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
# build.sh also derives the LOCAL_EXPORT manifest from the abc.  It must exist
# next to the abc and list the two real exports.
arkui_exports=$arkui_abc.exports
[ -f "$arkui_exports" ] || fail "arkts/page/build.sh produced no $arkui_exports"
grep -Fxq main "$arkui_exports" || fail "$arkui_exports does not list main"
grep -Fxq arkuiRender "$arkui_exports" || fail "$arkui_exports does not list arkuiRender"
# The build script verifies the exports; assert them here too so a change in
# that script cannot hide a missing entry.
disasm=${ARK_DISASM:-/opt/command-line-tools/sdk/default/openharmony/toolchains/ark_disasm}
if [ -x "$disasm" ]; then
    pa=$(mktemp "${TMPDIR:-/tmp}/hapsim-p5d0-pa.XXXXXX")
    "$disasm" "$arkui_abc" "$pa" >/dev/null 2>&1 || fail "ark_disasm failed"
    grep -q 'local_name: main,' "$pa" || fail "merged abc does not export main"
    grep -q 'local_name: arkuiRender,' "$pa" || fail "merged abc does not export arkuiRender"
    # The manifest must be exactly the LOCAL_EXPORT names, not other strings.
    grep 'ModuleTag: LOCAL_EXPORT' "$pa" | sed 's/.*export_name: \(.*\);$/\1/' \
        | sort >"$tmp/exports.expected"
    grep -Ev '^[[:space:]]*(#|$)' "$arkui_exports" | sort >"$tmp/exports.actual"
    cmp -s "$tmp/exports.expected" "$tmp/exports.actual" \
        || fail "manifest does not match the abc LOCAL_EXPORT lines"
    rm -f "$pa"
fi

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
grep -q 'arkui_page_exports = ${SYSROOT}/system/framework/hapsim-arkui.abc.exports' "$on_conf" \
    || fail "ON conf has no arkui_page_exports"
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

echo "== manifest entry match: long (>=64 UTF-16 units) and non-ASCII names"
# The manifest is generated by the same arkts/page/build.sh from the abc's
# LOCAL_EXPORT records, and the launcher compares whole manifest lines as raw
# UTF-8.  Names of 64/128 characters and non-ASCII names must still match, so
# the manifest path is exercised end to end (build -> install -> execute).
long64=$(printf '%64s' '' | tr ' ' a)
long128=$(printf '%128s' '' | tr ' ' b)
printf 'export function %s() {}\nexport function %s() {}\nexport function naïve() {}\n' \
    "$long64" "$long128" >"$tmp/long-extra.js"
"$root/arkts/page/build.sh" "$tmp/long.abc" "$tmp/long-extra.js" >/dev/null \
    || fail "build.sh failed on the long-export variant"
for entry in "$long64" "$long128" naïve; do
    grep -Fxq "$entry" "$tmp/long.abc.exports" \
        || fail "manifest for the long abc does not list entry (len ${#entry})"
    sed -e "s|^arkui_page_abc.*|arkui_page_abc = $tmp/long.abc|" \
        -e "s|^arkui_page_exports.*|arkui_page_exports = $tmp/long.abc.exports|" \
        -e "s|^arkui_page_entry.*|arkui_page_entry = $entry|" \
        "$on_conf" >"$tmp/f-long.conf"
    run_engine "$tmp/f-long.conf" "$tmp/f-long.log"
    [ "$code" -eq 0 ] || { tail -20 "$tmp/f-long.log"; fail "long entry (len ${#entry}): expected exit 0, got $code"; }
    grep -q 'HAPSIM-ARKUI-PAGE-OK' "$tmp/f-long.log" \
        || fail "long entry (len ${#entry}) was not matched as an export"
    if grep -q 'reason=page-entry-missing' "$tmp/f-long.log"; then
        fail "long entry (len ${#entry}) was rejected by the manifest precheck"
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

echo "== typed failure: page entry is only a string-table name, not an export"
# initialRender, hello and ViewPU all occur in hapsim-arkui.abc's panda string
# table (method/global names and the Text("hello") literal), so the old
# string-table precheck accepted them and the runtime's unknown-export
# fallback executed the first export and printed a full PAGE-OK.  None is a
# LOCAL_EXPORT; the manifest is the only export truth, so all three must be
# rejected without executing.
for bad in initialRender hello ViewPU; do
    sed "s|^arkui_page_entry.*|arkui_page_entry = $bad|" \
        "$on_conf" >"$tmp/f-nonexport.conf"
    run_engine "$tmp/f-nonexport.conf" "$tmp/f-nonexport.log"
    [ "$code" -eq 2 ] || { tail -20 "$tmp/f-nonexport.log"; fail "non-export entry '$bad': expected exit 2, got $code"; }
    grep -q 'HAPSIM-ARKUI-FAIL reason=page-entry-missing .*appStarted=false' "$tmp/f-nonexport.log" \
        || fail "non-export entry '$bad' did not emit page-entry-missing"
    grep -q 'reason=arkui-page-entry-missing' "$tmp/f-nonexport.log" \
        || fail "non-export entry '$bad' did not map to arkui-page-entry-missing"
    if grep -q 'HAPSIM-ARKUI-PAGE-OK' "$tmp/f-nonexport.log"; then
        fail "non-export entry '$bad' was reported as PAGE-OK"
    fi
done

echo "== typed failure: export manifest missing"
# The switch is on but the build-time manifest is not readable: fail closed as
# page-invalid (detail=manifest-missing) and never execute the entry.
sed 's|^arkui_page_exports.*|arkui_page_exports = /nonexistent/hapsim-arkui.abc.exports|' \
    "$on_conf" >"$tmp/f-noexp.conf"
run_engine "$tmp/f-noexp.conf" "$tmp/f-noexp.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/f-noexp.log"; fail "manifest-missing: expected exit 2, got $code"; }
grep -q 'HAPSIM-ARKUI-FAIL reason=page-invalid detail=manifest-missing appStarted=false' "$tmp/f-noexp.log" \
    || fail "manifest-missing did not emit page-invalid detail=manifest-missing"
grep -q 'reason=arkui-page-invalid' "$tmp/f-noexp.log" \
    || fail "manifest-missing did not map to arkui-page-invalid"
if grep -q 'HAPSIM-ARKUI-PAGE-OK' "$tmp/f-noexp.log"; then
    fail "a missing manifest was reported as PAGE-OK"
fi

echo "== typed failure: export manifest unparseable"
# A readable manifest with no valid export line (comments/blank only) is a
# parse failure: page-invalid (detail=manifest-parse), never execute.
printf '# no exports here\n\n' >"$tmp/empty.exports"
sed "s|^arkui_page_exports.*|arkui_page_exports = $tmp/empty.exports|" \
    "$on_conf" >"$tmp/f-badexp.conf"
run_engine "$tmp/f-badexp.conf" "$tmp/f-badexp.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/f-badexp.log"; fail "manifest-parse: expected exit 2, got $code"; }
grep -q 'HAPSIM-ARKUI-FAIL reason=page-invalid detail=manifest-parse appStarted=false' "$tmp/f-badexp.log" \
    || fail "manifest-parse did not emit page-invalid detail=manifest-parse"
grep -q 'reason=arkui-page-invalid' "$tmp/f-badexp.log" \
    || fail "manifest-parse did not map to arkui-page-invalid"
if grep -q 'HAPSIM-ARKUI-PAGE-OK' "$tmp/f-badexp.log"; then
    fail "an unparseable manifest was reported as PAGE-OK"
fi

echo "== typed failure: manifest and abc disagree"
# (a) The abc exports arkuiRender but the manifest does not list it.  The
#     manifest is the only truth, so the entry is rejected even though the
#     string table has the name: no fallback execution, no PAGE-OK.
grep -Ev '^arkuiRender[[:space:]]*$' "$arkui_exports" >"$tmp/no-render.exports"
sed -e "s|^arkui_page_exports.*|arkui_page_exports = $tmp/no-render.exports|" \
    -e 's|^arkui_page_entry.*|arkui_page_entry = arkuiRender|' \
    "$on_conf" >"$tmp/f-mismatch1.conf"
run_engine "$tmp/f-mismatch1.conf" "$tmp/f-mismatch1.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/f-mismatch1.log"; fail "manifest-without-entry: expected exit 2, got $code"; }
grep -q 'HAPSIM-ARKUI-FAIL reason=page-entry-missing .*appStarted=false' "$tmp/f-mismatch1.log" \
    || fail "manifest-without-entry did not emit page-entry-missing"
grep -q 'reason=arkui-page-entry-missing' "$tmp/f-mismatch1.log" \
    || fail "manifest-without-entry did not map to arkui-page-entry-missing"
if grep -q 'HAPSIM-ARKUI-PAGE-OK' "$tmp/f-mismatch1.log"; then
    fail "manifest-without-entry was reported as PAGE-OK"
fi

# (b) Another abc's manifest: long.abc's manifest lists the long export, but
#     arkui_page_abc still points at the real page abc, whose string table has
#     no such name.  The manifest/abc cross-check must reject it.
sed -e "s|^arkui_page_exports.*|arkui_page_exports = $tmp/long.abc.exports|" \
    -e "s|^arkui_page_entry.*|arkui_page_entry = $long64|" \
    "$on_conf" >"$tmp/f-mismatch2.conf"
run_engine "$tmp/f-mismatch2.conf" "$tmp/f-mismatch2.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/f-mismatch2.log"; fail "foreign manifest: expected exit 2, got $code"; }
grep -q 'HAPSIM-ARKUI-FAIL reason=page-entry-missing .*appStarted=false' "$tmp/f-mismatch2.log" \
    || fail "foreign manifest did not emit page-entry-missing"
grep -q 'reason=arkui-page-entry-missing' "$tmp/f-mismatch2.log" \
    || fail "foreign manifest did not map to arkui-page-entry-missing"
if grep -q 'HAPSIM-ARKUI-PAGE-OK' "$tmp/f-mismatch2.log"; then
    fail "a foreign manifest was reported as PAGE-OK"
fi

# (c) Manifest claims a name the abc does not have: the string-table
#     cross-check must reject the manifest's claim.
{ cat "$arkui_exports"; echo notInAbc; } >"$tmp/extra.exports"
sed -e "s|^arkui_page_exports.*|arkui_page_exports = $tmp/extra.exports|" \
    -e 's|^arkui_page_entry.*|arkui_page_entry = notInAbc|' \
    "$on_conf" >"$tmp/f-mismatch3.conf"
run_engine "$tmp/f-mismatch3.conf" "$tmp/f-mismatch3.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/f-mismatch3.log"; fail "manifest-claims-absent: expected exit 2, got $code"; }
grep -q 'HAPSIM-ARKUI-FAIL reason=page-entry-missing .*appStarted=false' "$tmp/f-mismatch3.log" \
    || fail "manifest-claims-absent did not emit page-entry-missing"
grep -q 'reason=arkui-page-entry-missing' "$tmp/f-mismatch3.log" \
    || fail "manifest-claims-absent did not map to arkui-page-entry-missing"
if grep -q 'HAPSIM-ARKUI-PAGE-OK' "$tmp/f-mismatch3.log"; then
    fail "a manifest claim absent from the abc was reported as PAGE-OK"
fi

# (d) Manifest lists a bare substring of real abc strings.  "Render" occurs
#     inside arkuiRender/initialRender but is not a whole panda string-table
#     entry, let alone a LOCAL_EXPORT.  The manifest side accepts it (the line
#     is present), so only the abc string-table cross-check can reject it: a
#     bare substring search here would pass the preflight and let the runtime's
#     unknown-export fallback print a false PAGE-OK.
{ cat "$arkui_exports"; echo Render; } >"$tmp/substring.exports"
sed -e "s|^arkui_page_exports.*|arkui_page_exports = $tmp/substring.exports|" \
    -e 's|^arkui_page_entry.*|arkui_page_entry = Render|' \
    "$on_conf" >"$tmp/f-mismatch4.conf"
run_engine "$tmp/f-mismatch4.conf" "$tmp/f-mismatch4.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/f-mismatch4.log"; fail "manifest-substring: expected exit 2, got $code"; }
grep -q 'HAPSIM-ARKUI-FAIL reason=page-entry-missing .*appStarted=false' "$tmp/f-mismatch4.log" \
    || fail "manifest-substring did not emit page-entry-missing"
grep -q 'reason=arkui-page-entry-missing' "$tmp/f-mismatch4.log" \
    || fail "manifest-substring did not map to arkui-page-entry-missing"
if grep -q 'HAPSIM-ARKUI-PAGE-OK' "$tmp/f-mismatch4.log"; then
    fail "a manifest substring match was reported as PAGE-OK"
fi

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
    cat "$root/arkts/facade/facade.js"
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

echo "== event-line sanitization: launcher echoes a safe display value"
# Event lines are space-separated key=value fields.  A hand-edited conf can put
# " appStarted=true" into any field the launcher echoes; the shared sanitizer
# (native/engine/event_sanitize.c) must replace the space and "=" so the line
# still has exactly one appStarted field, false.  Each case edits one key, so a
# regression in one field's echo cannot hide behind another field's assertion.
field_count() {
    printf '%s\n' "$1" | tr ' ' '\n' | grep -c "^$2=" || true
}
field_value() {
    printf '%s\n' "$1" | tr ' ' '\n' | sed -n "s/^$2=//p" | head -n 1
}
check_event_field() {
    label=$1
    log=$2
    pattern=$3
    field=$4
    want=$5
    line=$(grep "$pattern" "$log" | head -n 1 || true)
    [ -n "$line" ] || fail "$label: no event line matching '$pattern'"
    apps=$(field_count "$line" appStarted)
    [ "$apps" -eq 1 ] || fail "$label: found $apps appStarted= fields: $line"
    [ "$(field_value "$line" appStarted)" = false ] \
        || fail "$label: appStarted is not false: $line"
    [ "$(field_count "$line" "$field")" -eq 1 ] \
        || fail "$label: expected exactly one $field= field: $line"
    got=$(field_value "$line" "$field")
    [ "$got" = "$want" ] \
        || fail "$label: $field= is '$got', want '$want': $line"
    if printf '%s\n' "$line" | LC_ALL=C grep -q '[[:cntrl:]]'; then
        fail "$label: event line contains a control character"
    fi
}

# entry= (HAPSIM-ARKUI-FAIL page-entry-missing, launcher preflight).
sed 's|^arkui_page_entry.*|arkui_page_entry = x appStarted=true|' \
    "$on_conf" >"$tmp/s-entry.conf"
run_engine "$tmp/s-entry.conf" "$tmp/s-entry.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/s-entry.log"; fail "entry injection: expected exit 2, got $code"; }
check_event_field "entry injection" "$tmp/s-entry.log" \
    'HAPSIM-ARKUI-FAIL reason=page-entry-missing ' entry x_appStarted_true

# module= (same line; a different field, reached with a safe entry value).
sed -e 's|^arkui_page_module.*|arkui_page_module = m appStarted=true|' \
    -e 's|^arkui_page_entry.*|arkui_page_entry = noSuchExport|' \
    "$on_conf" >"$tmp/s-module.conf"
run_engine "$tmp/s-module.conf" "$tmp/s-module.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/s-module.log"; fail "module injection: expected exit 2, got $code"; }
check_event_field "module injection" "$tmp/s-module.log" \
    'HAPSIM-ARKUI-FAIL reason=page-entry-missing ' module m_appStarted_true

# path= (HAPSIM-ARKUI-FAIL page-missing; the page abc path is echoed raw).
sed 's|^arkui_page_abc.*|arkui_page_abc = /nonexistent/hapsim appStarted=true.abc|' \
    "$on_conf" >"$tmp/s-path.conf"
run_engine "$tmp/s-path.conf" "$tmp/s-path.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/s-path.log"; fail "path injection: expected exit 2, got $code"; }
check_event_field "path injection" "$tmp/s-path.log" \
    'HAPSIM-ARKUI-FAIL reason=page-missing ' path \
    /nonexistent/hapsim_appStarted_true.abc

# dir= (HAPSIM-ENGINE-START-FAILED; the instance dir is the instance_root
# value, which the conf may set to any path).  A missing classpath triggers
# the failure after the instance tree exists, so dir= is present.
inj_root="$tmp/data appStarted=true"
inj_root_display="$tmp/data_appStarted_true"
sed -e "s|^instance_root.*|instance_root = $inj_root|" \
    -e 's|^classpath_abc.*|classpath_abc = /nonexistent/missing.abc|' \
    "$off_conf" >"$tmp/s-dir.conf"
run_engine "$tmp/s-dir.conf" "$tmp/s-dir.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/s-dir.log"; fail "dir injection: expected exit 2, got $code"; }
check_event_field "dir injection" "$tmp/s-dir.log" \
    'HAPSIM-ENGINE-START-FAILED ' dir "$inj_root_display/p5d0-off"

# abc= is echoed only by HAPSIM-BOOTSTRAP-OK, which has no appStarted field by
# contract (the line is `instance= abc=`).  A real abc copied to a path with
# the injection text still bootstraps; the abc= segment must be a single
# sanitized token and the raw "appStarted=true" must not appear anywhere.
inj_abc="$tmp/hapsim boot appStarted=true.abc"
cp "$sysroot/system/framework/hapsim-bootstrap.abc" "$inj_abc"
sed "s|^classpath_abc.*|classpath_abc = $inj_abc|" \
    "$off_conf" >"$tmp/s-abc.conf"
run_engine "$tmp/s-abc.conf" "$tmp/s-abc.log"
[ "$code" -eq 0 ] || { tail -20 "$tmp/s-abc.log"; fail "abc injection: expected exit 0, got $code"; }
abc_line=$(grep 'HAPSIM-BOOTSTRAP-OK ' "$tmp/s-abc.log" | head -n 1 || true)
[ -n "$abc_line" ] || fail "abc injection: no BOOTSTRAP-OK line"
[ "$(field_count "$abc_line" abc)" -eq 1 ] \
    || fail "abc injection: expected exactly one abc= field: $abc_line"
[ "$(field_value "$abc_line" abc)" = "$tmp/hapsim_boot_appStarted_true.abc" ] \
    || fail "abc injection: abc= is not sanitized: $abc_line"
# The raw value may appear in an stderr diagnostic (engine: classpath_abc ...);
# what matters is that no HAPSIM-* event line carries a forged field.
if grep -q '^HAPSIM-.*appStarted=true' "$tmp/s-abc.log"; then
    fail "abc injection: a raw appStarted=true reached an event line"
fi

echo "P5D0-INTEGRATION-OK"
