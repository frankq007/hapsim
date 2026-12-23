#!/bin/sh
# P5-D2 acceptance: local libwm.z.so (route A) behind the D1 frame sink.
#
# Route A was chosen by the owner from spikes/p5d/README.md §10.  The local
# library implements one Window::Create overload for its own facade but does
# not export it (the facade's call binds inside the same DSO); only the
# WindowOption members that call path needs and the hapsim_wm_* entries are
# in the dynamic table.  Everything else is hidden by the version script, so
# an image consumer fails at load time instead of binding to a half-object.
# The caller is our own facade, built from the same headers: no
# image-prebuilt ACE/AbilityRuntime compatibility is promised (the image and
# source vtables differ, see the ABI-DRIFT line below).
#
# This script is the hard gate for the whole batch:
#   * main sysroot only: DT_NEEDED is exactly libc++.so/libutils.z.so/libc.so
#   * export whitelist: no Window::Create export of any overload, no other
#     Window entries, the WindowOption members and the HAPSIM facade symbols
#   * local vtable baseline (506 entries / 503 function entries) and the
#     committed image baseline (WindowSceneSessionImpl main group 692,
#     SetPrivacyMode 108 vs source 88)
#   * behaviour on the image loader: --with-wm is explicit (no silent
#     downgrade), Window::Create/Show/Destroy produce the WM events, Show
#     writes the D1 frame file (same hash/frame number as the D1 path), the
#     surface is the frame-sink handle (GetSurfaceNode is null by contract),
#     and the three wm-* failures are typed (exit 2, no PAGE-OK/FRAME-WRITE).
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

sysroot=${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}
loader=$sysroot/system/lib/ld-musl-x86_64.so.1
[ -f "$loader" ] || { echo "p5d2: missing $loader (extract the image sysroot first)" >&2; exit 2; }

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p5d2.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

echo "== build local libwm.z.so"
"$root/native/wm/build.sh" >/dev/null
wm_out=$root/native/shims/out/x86_64
wm_so=$wm_out/libwm.z.so
[ -f "$wm_so" ] || fail "native/wm/build.sh produced no $wm_so"
[ -f "$wm_out/local_window.o" ] || fail "native/wm/build.sh produced no local_window.o"

echo "== DT_NEEDED gate (main sysroot only, no p06)"
needed=$(readelf -d "$wm_so" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p')
needed_ok() {
    # Exactly {libc++.so, libutils.z.so, libc.so}; an empty list or any extra
    # dependency (the p06 graphics closure, libace, ...) is a failure.
    printf '%s\n' "$1" | sed '/^$/d' | sort >"$tmp/needed.actual"
    printf 'libc.so\nlibc++.so\nlibutils.z.so\n' | sort >"$tmp/needed.want"
    cmp -s "$tmp/needed.actual" "$tmp/needed.want"
}
needed_ok "$needed" || {
    printf '%s\n' "$needed" | sed 's/^/  NEEDED /' >&2
    fail "libwm.z.so DT_NEEDED is not exactly libc++.so/libutils.z.so/libc.so"
}
if needed_ok "$needed
libace_compatible.z.so"; then
    fail "DT_NEEDED self-test accepted an extra dependency (the gate is not real)"
fi
printf '%s\n' "$needed" | sed 's/^/  NEEDED /'

echo "== export whitelist (load-time fail-closed, no Window::Create)"
exports=$(nm -D --defined-only "$wm_so" | awk '{print $NF}' | sed 's/@.*//' | sort -u)
# PM 2026-12-24 decision A: the facade calls Window::Create inside this same
# DSO (an internal, link-time binding), so NO Create overload is exported.
# Check the mangling prefix and the demangled name, so neither form slips by.
create_count=$(printf '%s\n' "$exports" | grep -c '^_ZN4OHOS5Rosen6Window6CreateE' || true)
[ "$create_count" -eq 0 ] \
    || fail "expected no exported Window::Create overload, found $create_count"
create_demangled=$(nm -DC --defined-only "$wm_so" | grep -c 'Window::Create' || true)
[ "$create_demangled" -eq 0 ] \
    || fail "the demangled dynamic table still exports Window::Create ($create_demangled)"
# The deliberate surface stays: the five WindowOption members (WindowOption
# alone cannot construct a Window) and the hapsim_wm_* facade.
for required in \
    '_ZN4OHOS5Rosen12WindowOptionC1Ev' \
    '_ZN4OHOS5Rosen12WindowOptionC2Ev' \
    '_ZN4OHOS5Rosen12WindowOption13SetWindowNameERKNSt3__h12basic_stringIcNS2_11char_traitsIcEENS2_9allocatorIcEEEE' \
    '_ZN4OHOS5Rosen12WindowOption13SetWindowTypeENS0_10WindowTypeE' \
    '_ZN4OHOS5Rosen12WindowOption13SetWindowModeENS0_10WindowModeE' \
    hapsim_wm_create hapsim_wm_show hapsim_wm_destroy hapsim_wm_version; do
    printf '%s\n' "$exports" | grep -qxF "$required" \
        || fail "required export $required is missing"
done
# Exactly those nine symbols, nothing else.
export_count=$(printf '%s\n' "$exports" | sed '/^$/d' | wc -l)
[ "$export_count" -eq 9 ] \
    || fail "expected exactly 9 exports (5 WindowOption + 4 hapsim_wm_*), found $export_count"
for unwanted in \
    '_ZN4OHOS5Rosen6Window6Create' \
    '_ZN4OHOS5Rosen6Window4FindERKNSt3__h12basic_string' \
    '_ZN4OHOS5Rosen6Window12GetTopWindow' \
    '_ZN4OHOS5Rosen22WindowSceneSessionImpl' \
    '_ZN4OHOS5Rosen10WindowImpl'; do
    if printf '%s\n' "$exports" | grep -qF "$unwanted"; then
        fail "the export whitelist leaked $unwanted"
    fi
done
# Every export must be one of the two deliberate families.
while IFS= read -r sym; do
    [ -n "$sym" ] || continue
    case "$sym" in
        _ZN4OHOS5Rosen12WindowOption*|hapsim_wm_*) ;;
        *) fail "unexpected exported symbol $sym" ;;
    esac
done <<EOF
$exports
EOF
printf '%s\n' "$exports" | sed 's/^/  export /'

echo "== local vtable baseline + image drift lock"
python3 -I "$root/native/wm/vtable_check.py" --obj "$wm_out/local_window.o" \
    >"$tmp/vtable.out" 2>"$tmp/vtable.err" \
    || { sed -n '1,20p' "$tmp/vtable.err" >&2; fail "the vtable baseline check failed"; }
grep -q 'P5-WM-VTABLE-LOCAL-OK entries=506 function_entries=503' "$tmp/vtable.err" \
    || fail "the local vtable baseline did not report 506 entries / 503 function entries"
grep -q 'P5-WM-VTABLE-ABI-DRIFT' "$tmp/vtable.err" \
    || fail "the ABI-drift line is missing (image/source compatibility must not be implied)"
grep -q 'HAPSIM-WM-VTABLE-OK local_function_entries=503 image_slots=692' "$tmp/vtable.out" \
    || fail "the vtable check did not print its OK marker"
grep 'P5-WM-VTABLE-' "$tmp/vtable.err" >&2

# Self-test: a tampered committed baseline must be red, or the check is a
# rubber stamp.
for mutation in \
    's/^image_window_scene_session_impl_main_group_slots=692/image_window_scene_session_impl_main_group_slots=691/' \
    's/^local_function_entries=503/local_function_entries=502/' \
    's/^image_set_privary_mode_slot=108/image_set_privary_mode_slot=88/'; do
    sed "$mutation" "$root/native/wm/surface/vtable_image_baseline.txt" >"$tmp/baseline.bad"
    if python3 -I "$root/native/wm/vtable_check.py" --obj "$wm_out/local_window.o" \
        --baseline "$tmp/baseline.bad" >/dev/null 2>&1; then
        fail "a tampered vtable baseline was accepted: $mutation"
    fi
done
echo "  vtable baseline mutation self-test: 3/3 rejected"

# ---------------------------------------------------------------------------
# Behaviour: the image loader, the real engine, the documented page.
# ---------------------------------------------------------------------------
ark_lib=$sysroot/system/lib64/platformsdk/libark_jsruntime.so
[ -f "$ark_lib" ] || { echo "p5d2: missing $ark_lib (image runtime)" >&2; exit 2; }
es2abc=${ES2ABC:-/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/ets-loader/bin/ark/build/bin/es2abc}
[ -x "$es2abc" ] || { echo "p5d2: missing es2abc at $es2abc (set ES2ABC)" >&2; exit 2; }

toolchain=$root/.work/toolchain
cargo_bin=${CARGO:-}
if [ -z "$cargo_bin" ]; then
    if command -v cargo >/dev/null 2>&1; then
        cargo_bin=cargo
    elif [ -x "$toolchain/cargo/bin/cargo" ]; then
        cargo_bin=$toolchain/cargo/bin/cargo
    else
        echo "p5d2: cargo not found" >&2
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

echo "== build CLI, engine and the documented page"
"$cargo_bin" build -q -p hapsim-cli
cli=$root/target/debug/hapsim
"$root/native/engine/build-ohos.sh" >/dev/null
engine=$root/native/engine/out/hapsim_engine_ohos
"$root/arkts/bootstrap/build.sh" "$sysroot/system/framework/hapsim-bootstrap.abc" >/dev/null
"$root/arkts/page/build.sh" "$sysroot/system/framework/hapsim-arkui.abc" >/dev/null
[ -f "$sysroot/system/framework/hapsim-arkui.abc" ] \
    || fail "arkts/page/build.sh produced no hapsim-arkui.abc"

# The documented runtime needs the dev-sysroot libffrt overlay (same as p5d1).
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

# Install the shim where P5-A injects it: $host/lib64/hapsim/shims/<arch>/.
# The engine loads the same SONAME from the LD_LIBRARY_PATH prefix, exactly as
# a launched run would; nothing here touches the p06 closure.
shim_prefix=$host_pack/lib64/hapsim/shims/x86_64
mkdir -p "$shim_prefix"
cp "$wm_so" "$shim_prefix/libwm.z.so"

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

run_engine_with() {
    # $1: library-path prefix ("" for none), $2: conf, $3: log
    libpath=$(libpath_of "$2")
    [ -z "$1" ] || libpath=$1:$libpath
    set +e
    LD_LIBRARY_PATH="$libpath" "$engine" "$2" \
        --bundle com.hapsim.bootstrap --module entry --headless >"$3" 2>&1
    code=$?
    set -e
}

run_engine() {
    run_engine_with "$shim_prefix" "$1" "$2"
}

run_engine_noshim() {
    run_engine_with "" "$1" "$2"
}

run_cli() {
    log=$1
    shift
    set +e
    "$cli" "$@" >"$log" 2>&1
    code=$?
    set -e
}

header_len() {
    off=$(LC_ALL=C grep -abo 'ENDHDR' "$1" | head -n 1 | cut -d: -f1)
    [ -n "$off" ] || fail "$1 has no ENDHDR header"
    echo $((off + 7))
}

pixel() {
    od -An -v -tu1 -j "$2" -N 4 "$1" | tr -s ' ' | sed 's/^ //; s/ $//'
}

field_count() {
    printf '%s\n' "$1" | tr ' ' '\n' | grep -c "^$2=" || true
}
field_value() {
    printf '%s\n' "$1" | tr ' ' '\n' | sed -n "s/^$2=//p" | head -n 1
}

# Exactly one WM event line of $1, and its fields must be $2.. verbatim.
wm_line() {
    log=$1
    tag=$2
    shift 2
    lines=$(grep "HAPSIM-WM-$tag " "$log" || true)
    count=$(printf '%s\n' "$lines" | grep -c 'HAPSIM-WM-' || true)
    [ "$count" -eq 1 ] || fail "$log: expected one HAPSIM-WM-$tag line, found $count"
    [ "$(field_count "$lines" appStarted)" -eq 1 ] \
        || fail "$log: WM-$tag line lacks exactly one appStarted: $lines"
    [ "$(field_value "$lines" appStarted)" = false ] \
        || fail "$log: WM-$tag line is not appStarted=false: $lines"
    printf '%s\n' "$lines"
}

# Order check: each needle must appear once, in the given order.
ordered() {
    log=$1
    shift
    prev=0
    for needle in "$@"; do
        n=$(grep -n "$needle" "$log" | head -n 1 | cut -d: -f1)
        [ -n "$n" ] || fail "$log: missing '$needle' (order check)"
        [ "$n" -gt "$prev" ] || fail "$log: '$needle' is out of order"
        prev=$n
    done
}

echo "== switch validation: --with-wm requires --frame-out (CLI and engine)"
run_cli "$tmp/cli-wm-alone.log" run com.hapsim.bootstrap --with-wm
[ "$code" -eq 2 ] || fail "--with-wm alone: expected exit 2, got $code"
grep -q -- '--with-wm requires --frame-out' "$tmp/cli-wm-alone.log" \
    || fail "the CLI did not name --frame-out as the requirement"

wm_conf=$(make_conf p5d2-wm --with-arkui --frame-out frame.rgba --with-wm)
grep -qE '^wm_on[[:space:]]+= 1$' "$wm_conf" || fail "wm_on conf key missing"
# Tampered conf: wm_on without frame_out must be an explicit engine error.
grep -v '^frame_' "$wm_conf" >"$tmp/wm-noframe.conf"
run_engine "$tmp/wm-noframe.conf" "$tmp/wm-noframe.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/wm-noframe.log"; fail "wm without frame_out: expected exit 2, got $code"; }
grep -q 'HAPSIM-WM-FAIL reason=wm-without-frame appStarted=false' "$tmp/wm-noframe.log" \
    || fail "wm without frame_out did not emit its typed event"
grep -q 'reason=wm-without-frame' "$tmp/wm-noframe.log" \
    || fail "wm-without-frame did not reach the engine status line"

echo "== switch off: the D1 conf and events are unchanged"
eq_d1=$(make_conf p5d2-eq --with-arkui --frame-out frame.rgba)
cp "$eq_d1" "$tmp/eq-d1.conf"
if grep -q '^wm_on' "$tmp/eq-d1.conf"; then
    fail "a run without --with-wm leaked wm_on"
fi
eq_wm=$(make_conf p5d2-eq --with-arkui --frame-out frame.rgba --with-wm)
grep -v '^wm_on' "$eq_wm" >"$tmp/eq-wm-minus.conf"
cmp -s "$tmp/eq-d1.conf" "$tmp/eq-wm-minus.conf" \
    || fail "--with-wm changed the conf by more than the wm_on key"
run_engine "$tmp/eq-d1.conf" "$tmp/eq-d1.log"
[ "$code" -eq 0 ] || { tail -20 "$tmp/eq-d1.log"; fail "D1 control run exited $code"; }
if grep -q 'HAPSIM-WM-' "$tmp/eq-d1.log"; then
    fail "a run without --with-wm emitted a WM event"
fi
grep -q 'HAPSIM-FRAME-SINK-CALL frame=1 nodes=2 types=Column>Text sink=file appStarted=false' \
    "$tmp/eq-d1.log" || fail "the D1 sink call changed"
grep -q 'HAPSIM-FRAME-WRITE ' "$tmp/eq-d1.log" || fail "the D1 frame write disappeared"
grep -q 'HAPSIM-ARKUI-PAGE-OK module=com.hapsim.Bootstrap entry=arkuiRender appStarted=false' \
    "$tmp/eq-d1.log" || fail "the D1 PAGE-OK line changed"
# The D1 path is deterministic and stays so.
cp "$tmp/data/run/p5d2-eq/frame.rgba" "$tmp/eq-d1.first"
sed 's/^frame_force.*/frame_force   = 1/' "$tmp/eq-d1.conf" >"$tmp/eq-d1-force.conf"
run_engine "$tmp/eq-d1-force.conf" "$tmp/eq-d1.log2"
[ "$code" -eq 0 ] || fail "the D1 control rerun exited $code"
cmp -s "$tmp/eq-d1.first" "$tmp/data/run/p5d2-eq/frame.rgba" \
    || fail "the D1 control run is not deterministic"

echo "== happy path: Create -> Show writes the frame -> Destroy"
run_engine "$wm_conf" "$tmp/wm.log"
[ "$code" -eq 0 ] || { tail -30 "$tmp/wm.log"; fail "wm engine exited $code"; }
wm_frame=$tmp/data/run/p5d2-wm/frame.rgba
[ -f "$wm_frame" ] || fail "Window::Show did not write the frame file"
[ "$(stat -c '%a' "$wm_frame")" = 600 ] || fail "the frame file is not mode 0600"

surface_line=$(wm_line "$tmp/wm.log" SURFACE)
case "$surface_line" in
    *'surface=none detail=rs-surface-not-provided'*) ;;
    *) fail "GetSurfaceNode did not return null by contract: $surface_line" ;;
esac
create_line=$(wm_line "$tmp/wm.log" CREATE)
case "$create_line" in
    *"instance=p5d2-wm window=hapsim-p5d2-wm surface=frame-sink"*) ;;
    *) fail "WM-CREATE fields are wrong: $create_line" ;;
esac
show_line=$(wm_line "$tmp/wm.log" SHOW)
case "$show_line" in
    *"instance=p5d2-wm window=hapsim-p5d2-wm frame="*) ;;
    *) fail "WM-SHOW fields are wrong: $show_line" ;;
esac
destroy_line=$(wm_line "$tmp/wm.log" DESTROY)
case "$destroy_line" in
    *"instance=p5d2-wm window=hapsim-p5d2-wm"*) ;;
    *) fail "WM-DESTROY fields are wrong: $destroy_line" ;;
esac
# The frame the window showed is the frame the engine wrote and the page drew.
sink_frame=$(grep 'HAPSIM-FRAME-SINK-CALL ' "$tmp/wm.log" \
    | sed -n 's/.* frame=\([0-9]*\) .*/\1/p' | head -n 1)
show_frame=$(field_value "$show_line" frame)
write_line=$(grep 'HAPSIM-FRAME-WRITE ' "$tmp/wm.log" || true)
[ -n "$write_line" ] || fail "the wm run wrote no HAPSIM-FRAME-WRITE"
write_frame=$(field_value "$write_line" frame)
[ "$show_frame" = "$sink_frame" ] || fail "WM-SHOW frame $show_frame != sink $sink_frame"
[ "$write_frame" = "$sink_frame" ] || fail "FRAME-WRITE frame $write_frame != sink $sink_frame"
wm_hash=$(field_value "$write_line" hash)
[ "$wm_hash" = "$(sha256sum "$wm_frame" | cut -d' ' -f1)" ] \
    || fail "FRAME-WRITE hash != sha256 of the file the window showed"
printf '%s\n' "$write_line" | grep -q "path=$wm_frame w=320 h=240 format=rgba8 frame=1 " \
    || fail "FRAME-WRITE fields are wrong: $write_line"
# Event order: surface probe -> create -> show -> frame write -> destroy ->
# PAGE-OK.  Destroy must happen after the write and before success.
ordered "$tmp/wm.log" \
    'HAPSIM-WM-SURFACE ' \
    'HAPSIM-WM-CREATE ' \
    'HAPSIM-WM-SHOW ' \
    'HAPSIM-FRAME-WRITE ' \
    'HAPSIM-WM-DESTROY ' \
    'HAPSIM-ARKUI-PAGE-OK '
if grep -q 'HAPSIM-WM-UNIMPL' "$tmp/wm.log"; then
    fail "an unimplemented Window method was called"
fi
if grep -q 'HAPSIM-WM-FAIL' "$tmp/wm.log"; then
    fail "the happy path emitted a WM failure: $(grep 'HAPSIM-WM-FAIL' "$tmp/wm.log" | head -n1)"
fi
# The WM path reuses the D1 sink; a WM failure must surface as HAPSIM-WM-FAIL,
# never as a D1 HAPSIM-FRAME-FAIL (runtime_shim contract).
frame_fail=$(grep -c 'HAPSIM-FRAME-FAIL' "$tmp/wm.log" || true)
[ "$frame_fail" -eq 0 ] \
    || fail "the WM happy path emitted HAPSIM-FRAME-FAIL ($frame_fail times)"

# Pixels: the same CPU raster the D1 gate proves, now reached through Show.
hdr=$(header_len "$wm_frame")
[ "$(pixel "$wm_frame" "$hdr")" = "255 255 255 255" ] \
    || fail "the shown frame top-left pixel is not opaque white"
[ "$(pixel "$wm_frame" $((hdr + (12 * 320 + 18) * 4)))" = "0 0 0 255" ] \
    || fail "the shown frame is missing the Text glyph ink"

# Determinism: Destroy cleans up, and a forced rerun reproduces the bytes.
cp "$wm_frame" "$tmp/wm.first"
sed 's/^frame_force.*/frame_force   = 1/' "$wm_conf" >"$tmp/wm-force.conf"
run_engine "$tmp/wm-force.conf" "$tmp/wm2.log"
[ "$code" -eq 0 ] || { tail -20 "$tmp/wm2.log"; fail "the forced wm rerun exited $code"; }
cmp -s "$tmp/wm.first" "$wm_frame" || fail "two wm runs produced different frame bytes"
wm_line "$tmp/wm2.log" DESTROY >/dev/null
frame_fail=$(grep -c 'HAPSIM-FRAME-FAIL' "$tmp/wm2.log" || true)
[ "$frame_fail" -eq 0 ] \
    || fail "the forced WM rerun emitted HAPSIM-FRAME-FAIL ($frame_fail times)"

echo "== typed failure: wm-create-failed (shim not on the library path)"
run_engine_noshim "$wm_conf" "$tmp/wm-nolib.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/wm-nolib.log"; fail "missing shim: expected exit 2, got $code"; }
grep -q 'HAPSIM-WM-FAIL reason=wm-create-failed detail=library-unavailable appStarted=false' \
    "$tmp/wm-nolib.log" || fail "the missing shim did not fail as wm-create-failed/library-unavailable"
grep -q 'reason=wm-create-failed' "$tmp/wm-nolib.log" \
    || fail "wm-create-failed did not reach the engine status line"
if grep -q 'HAPSIM-FRAME-WRITE\|HAPSIM-ARKUI-PAGE-OK' "$tmp/wm-nolib.log"; then
    fail "a missing shim still reported success (silent fallback to D1?)"
fi
# A wm-* failure stays typed as wm-*; it must not also print the D1
# HAPSIM-FRAME-FAIL.  (page_draw_list/raster failures happen before the wm
# fork and are outside this check.)
frame_fail=$(grep -c 'HAPSIM-FRAME-FAIL' "$tmp/wm-nolib.log" || true)
[ "$frame_fail" -eq 0 ] \
    || fail "the wm-create failure emitted HAPSIM-FRAME-FAIL ($frame_fail times)"

echo "== typed failure: wm-show-failed (the sink refuses an existing file)"
fail_frame=$tmp/data/run/p5d2-wmfail/frame.rgba
mkdir -p "$(dirname "$fail_frame")"
printf 'old\n' >"$fail_frame"
fail_conf=$(make_conf p5d2-wmfail --with-arkui --frame-out frame.rgba --with-wm)
run_engine "$fail_conf" "$tmp/wm-showfail.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/wm-showfail.log"; fail "existing frame: expected exit 2, got $code"; }
grep -q 'HAPSIM-WM-FAIL reason=wm-show-failed detail=exists appStarted=false' "$tmp/wm-showfail.log" \
    || fail "the refusing sink did not fail as wm-show-failed/detail=exists"
grep -q 'reason=wm-show-failed' "$tmp/wm-showfail.log" \
    || fail "wm-show-failed did not reach the engine status line"
[ "$(cat "$fail_frame")" = old ] || fail "the refused run changed the existing file"
if grep -q 'HAPSIM-FRAME-WRITE\|HAPSIM-ARKUI-PAGE-OK' "$tmp/wm-showfail.log"; then
    fail "a failed Show still reported success"
fi
# Same contract as wm-create-failed: the typed wm-show-failed line replaces,
# never accompanies, a D1 HAPSIM-FRAME-FAIL.
frame_fail=$(grep -c 'HAPSIM-FRAME-FAIL' "$tmp/wm-showfail.log" || true)
[ "$frame_fail" -eq 0 ] \
    || fail "the wm-show failure emitted HAPSIM-FRAME-FAIL ($frame_fail times)"
# A failed Show still destroys the window (no leak).
wm_line "$tmp/wm-showfail.log" DESTROY >/dev/null

echo "== typed failure: surface-unavailable (facade probe)"
probe_lib=$shim_prefix:$sysroot/system/lib64:$sysroot/system/lib64/chipset-pub-sdk:$sysroot/system/lib:$sysroot/system/lib64/ndk
set +e
LD_LIBRARY_PATH="$probe_lib" "$loader" "$wm_out/wm_probe" >"$tmp/probe.log" 2>&1
code=$?
set -e
[ "$code" -eq 0 ] || { cat "$tmp/probe.log" >&2; fail "wm_probe exited $code"; }
grep -q 'HAPSIM-WM-FAIL reason=surface-unavailable detail=sink-handle-missing appStarted=false' \
    "$tmp/probe.log" || fail "the probe did not reject a missing sink handle as surface-unavailable"
grep -q 'WM-PROBE-SURFACE-UNAVAILABLE ok=1' "$tmp/probe.log" \
    || fail "the surface-unavailable probe case failed"
grep -q 'WM-PROBE-CREATE-FAILED ok=1' "$tmp/probe.log" || fail "the create-failed probe case failed"
grep -q 'WM-PROBE-SHOW-DESTROY-OK sink_calls=1 frame=7' "$tmp/probe.log" \
    || fail "the probe's happy path did not call the sink exactly once"
grep -q 'WM-PROBE-SHOW-FAILED ok=1 detail=exists' "$tmp/probe.log" \
    || fail "the probe did not carry the sink failure detail"

# Export surface: dlopen works, the deliberate symbols are there, and the
# whole Window::Create family is unreachable through dlsym and .dynsym.
grep -q 'WM-PROBE-EXPORT-FACADE-OK symbols=4' "$tmp/probe.log" \
    || fail "the probe did not find the four hapsim_wm_* facade symbols"
grep -q 'WM-PROBE-EXPORT-WINDOWOPTION-OK symbols=5 ok=1' "$tmp/probe.log" \
    || fail "the probe did not find the five WindowOption members"
grep -q 'WM-PROBE-EXPORT-CREATE-ABSENT dlsym=0 dynsym_family=0' "$tmp/probe.log" \
    || fail "libwm.z.so still exposes a Window::Create overload (dlsym or .dynsym)"
if grep -q 'WM-PROBE-EXPORT-CREATE-PRESENT' "$tmp/probe.log"; then
    fail "the probe found an exported Window::Create overload"
fi

# Unimplemented overrides: real calls fail typed and print the event, so a
# Hide/Resize mutation to WM_OK turns this red.
grep -q 'HAPSIM-WM-UNIMPL method=Hide result=unsupported appStarted=false' "$tmp/probe.log" \
    || fail "Hide did not print HAPSIM-WM-UNIMPL"
grep -q 'HAPSIM-WM-UNIMPL method=Resize result=unsupported appStarted=false' "$tmp/probe.log" \
    || fail "Resize did not print HAPSIM-WM-UNIMPL"
grep -q 'WM-PROBE-UNIMPL-HIDE ok=1' "$tmp/probe.log" \
    || fail "Hide did not return WM_ERROR_DEVICE_NOT_SUPPORT"
grep -q 'WM-PROBE-UNIMPL-RESIZE ok=1' "$tmp/probe.log" \
    || fail "Resize did not return WM_ERROR_DEVICE_NOT_SUPPORT"

# Facade sanitization (defense in depth): a hostile instance/window name and
# a hostile sink detail must lose spaces/`=`/controls in the display form.
grep -q 'HAPSIM-WM-CREATE instance=bad_inst_evil window=win_name_x surface=frame-sink appStarted=false' \
    "$tmp/probe.log" || fail "the facade did not sanitize a hostile instance/window name"
grep -q 'HAPSIM-WM-FAIL reason=wm-show-failed detail=bad_detail_xy appStarted=false' \
    "$tmp/probe.log" || fail "the facade did not sanitize a hostile sink detail"
grep -q 'WM-PROBE-SANITIZE-CREATE-OK' "$tmp/probe.log" \
    || fail "the hostile-name create case did not run"
grep -q 'WM-PROBE-SANITIZE-DETAIL-OK raw_kept=1' "$tmp/probe.log" \
    || fail "the hostile-detail case did not keep the raw task value"
if grep -q 'HAPSIM-WM-CREATE instance=bad inst' "$tmp/probe.log"; then
    fail "a raw space survived sanitization in the CREATE event"
fi
if grep -q 'appStarted=true' "$tmp/probe.log"; then
    fail "a hostile value forged appStarted=true in the probe events"
fi
# The sanitized CREATE line still carries exactly one appStarted field.
hostile_line=$(grep 'HAPSIM-WM-CREATE instance=bad_inst_evil' "$tmp/probe.log")
[ "$(field_count "$hostile_line" appStarted)" -eq 1 ] \
    || fail "the sanitized CREATE line lacks exactly one appStarted field"
[ "$(field_value "$hostile_line" appStarted)" = false ] \
    || fail "the sanitized CREATE line is not appStarted=false"

grep -q 'WM-PROBE-OK' "$tmp/probe.log" || fail "wm_probe did not print its OK marker"

echo "== appStarted stays false on every wm path"
for log in "$tmp/wm.log" "$tmp/wm2.log" "$tmp/wm-noframe.log" "$tmp/wm-nolib.log" \
    "$tmp/wm-showfail.log" "$tmp/probe.log" "$tmp/eq-d1.log"; do
    if grep -q 'appStarted=true' "$log"; then
        fail "$log claims appStarted=true"
    fi
done

echo "P5D2-INTEGRATION-OK"
