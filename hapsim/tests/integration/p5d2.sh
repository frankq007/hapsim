#!/bin/sh
# P5-D2 acceptance: local libwm.z.so (route A) behind the D1 frame sink.
#
# Route A was chosen by the owner from spikes/p5d/README.md §10.  The local
# library implements exactly one Window::Create overload plus the WindowOption
# members the local facade calls; everything else is hidden by the version
# script, so an image consumer fails at load time instead of binding to a
# half-object.  The caller is our own facade, built from the same headers:
# no image-prebuilt ACE/AbilityRuntime compatibility is promised (the image
# and source vtables differ, see the ABI-DRIFT line below).
#
# This script is the hard gate for the build side (commits 1-3):
#   * main sysroot only: DT_NEEDED is exactly libc++.so/libutils.z.so/libc.so
#   * export whitelist: exactly one Window::Create overload, no other Window
#     entries, plus the HAPSIM facade symbols
#   * local vtable baseline (506 entries / 503 function entries) and the
#     committed image baseline (WindowSceneSessionImpl main group 692,
#     SetPrivacyMode 108 vs source 88)
# Behaviour (Create/Show/Destroy, frame write, typed failures) is exercised
# below as the batch lands.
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

echo "== export whitelist (load-time fail-closed)"
exports=$(nm -D --defined-only "$wm_so" | awk '{print $NF}' | sed 's/@.*//' | sort -u)
create_count=$(printf '%s\n' "$exports" | grep -c '^_ZN4OHOS5Rosen6Window6Create' || true)
[ "$create_count" -eq 1 ] \
    || fail "expected exactly one exported Window::Create overload, found $create_count"
printf '%s\n' "$exports" | grep -qxF \
    '_ZN4OHOS5Rosen6Window6CreateERKNSt3__h12basic_stringIcNS2_11char_traitsIcEENS2_9allocatorIcEEEERNS_4sptrINS0_12WindowOptionEEERKNS2_10shared_ptrINS_14AbilityRuntime7ContextEEERNS0_7WMErrorERKNSF_INS0_11RSUIContextEEE' \
    || fail "the 5-argument Window::Create overload is not exported"
for unwanted in \
    '_ZN4OHOS5Rosen6Window4FindERKNSt3__h12basic_string' \
    '_ZN4OHOS5Rosen6Window12GetTopWindow' \
    '_ZN4OHOS5Rosen22WindowSceneSessionImpl' \
    '_ZN4OHOS5Rosen10WindowImpl'; do
    if printf '%s\n' "$exports" | grep -qF "$unwanted"; then
        fail "the export whitelist leaked $unwanted"
    fi
done
# Every export must be one of the three deliberate families.
while IFS= read -r sym; do
    [ -n "$sym" ] || continue
    case "$sym" in
        _ZN4OHOS5Rosen6Window6Create*|_ZN4OHOS5Rosen12WindowOption*|hapsim_wm_*) ;;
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

echo "P5D2-INTEGRATION-OK"
