#!/bin/sh
# P8-E option-B spike: run the three positive cases and one negative control
# against the image 1.1 runtime.  Requires build.sh to have run first (it is
# invoked here if the probe is absent).  Prints PASS/FAIL per case and exits
# nonzero if any expected marker is missing.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH= cd -- "$here/../.." && pwd)
sysroot=${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}
work=${P8E_WORK:-/tmp/hapsim-p8e-spike}
loader=$sysroot/system/lib/ld-musl-x86_64.so.1
libark=$sysroot/system/lib64/platformsdk/libark_jsruntime.so

libpath=$sysroot/system/lib64
for d in system/lib64/chipset-pub-sdk system/lib64/platformsdk \
         system/lib64/chipset-sdk-sp system/lib64/ndk system/lib; do
    libpath=$libpath:$sysroot/$d
done

if [ ! -x "$work/probe" ] || [ ! -f "$work/p8-item-preload.abc" ]; then
    sh "$here/build.sh"
fi

mkdir -p "$work/logs"
bundle=com.hapsim.p6complex
index_ohm='@bundle:&entry/src/main/ets/pages/Index&'
detail_ohm='@bundle:&entry/src/main/ets/pages/Detail&'
mock_hilog="@bundle:$bundle/entry/ets/mocks/mockhilog"
mock_router="@bundle:$bundle/entry/ets/mocks/mockrouter"
broot=$work/broot

fails=0
# run_case NAME BUNDLE_ROOT -- args...
#   BUNDLE_ROOT empty means P8E_BUNDLE_ROOT is not set (negative control).
run_case() {
    name=$1; br=$2; shift 3
    log=$work/logs/$name.log
    if [ -n "$br" ]; then
        P8E_BUNDLE_ROOT="$br" LD_LIBRARY_PATH="$libpath" \
            "$loader" "$work/probe" "$libark" "$work/app/modules.abc" "$@" \
            >"$log" 2>&1 || true
    else
        env -u P8E_BUNDLE_ROOT LD_LIBRARY_PATH="$libpath" \
            "$loader" "$work/probe" "$libark" "$work/app/modules.abc" "$@" \
            >"$log" 2>&1 || true
    fi
    echo "  log: $log"
}

require() { # case marker...
    name=$1; shift
    for m in "$@"; do
        if grep -qF -- "$m" "$work/logs/$name.log"; then
            echo "  ok  $name: $m"
        else
            echo "  NOT $name: $m"; fails=$((fails+1))
        fi
    done
}
forbid() {
    name=$1; shift
    for m in "$@"; do
        if grep -qF -- "$m" "$work/logs/$name.log"; then
            echo "  BAD $name: unexpected $m"; fails=$((fails+1))
        else
            echo "  ok  $name: absent $m"
        fi
    done
}

echo "== positive: click p6_item_0 (hilog + router imports resolve)"
run_case click "$broot" -- "$index_ohm" - \
    --bundle-name "$bundle" \
    --mock @ohos:hilog "$mock_hilog" \
    --mock @ohos:router "$mock_router" \
    --preload "$work/p8-item-preload.abc"
require click \
    "P8E-PROBE-EXEC ok=1 pending=0 record=$index_ohm" \
    "add file: /data/storage/el1/bundle/entry/ets/modules.abc" \
    "P8E-DRIVE targetId=p6_item_0" \
    "P8E-MOCK-HILOG info HAPSIM_P6 HAPSIM_P6_NAV_DETAIL" \
    "P8E-MOCK-ROUTER pushUrl pages/Detail" \
    "P8E-DRIVE click-returned"

echo "== positive: click p6_home_tap (real state mutation 0 -> 1)"
run_case tap "$broot" -- "$index_ohm" - \
    --bundle-name "$bundle" \
    --mock @ohos:hilog "$mock_hilog" \
    --mock @ohos:router "$mock_router" \
    --preload "$work/p8-tap-preload.abc"
require tap \
    "P8E-PROBE-EXEC ok=1 pending=0 record=$index_ohm" \
    "P8E-DRIVE targetId=p6_home_tap" \
    "P8E-MOCK-HILOG info HAPSIM_P6 HAPSIM_P6_TAP" \
    "P6-COUNT: 1" \
    "P8E-DRIVE click-returned"

echo "== positive: push then execute the sibling Detail record"
run_case nav "$broot" -- "$index_ohm" - \
    --bundle-name "$bundle" \
    --mock @ohos:hilog "$mock_hilog" \
    --mock @ohos:router "$mock_router" \
    --preload "$work/p8-item-preload.abc" \
    --exec-buffer --second "$detail_ohm"
require nav \
    "P8E-MOCK-ROUTER pushUrl pages/Detail" \
    "P8E-PROBE-SECOND ohm=$detail_ohm ok=1 pending=0" \
    "P6 DETAIL" \
    "P8E-PROBE-EXEC ok=1 pending=0"

echo "== negative control: same record/click with no mock registration"
run_case negative "" -- "$index_ohm" - --preload "$work/p8-item-preload.abc"
require negative \
    "P8E-DRIVE targetId=p6_item_0" \
    "Throw error: Cannot read property info of undefined" \
    "P8E-DRIVE click-threw name=TypeError"
forbid negative "P8E-MOCK-HILOG" "P8E-MOCK-ROUTER"

echo "== candidate: SetHostResolveBufferTracker is not consulted on this path"
run_case tracker "" -- "$index_ohm" - --tracker \
    --preload "$work/p8-item-preload.abc"
require tracker \
    "P8E-PROBE-TRACKER-INSTALLED" \
    "P8E-PROBE-EXEC ok=1 pending=0"
forbid tracker "P8E-TRACKER-CALL" "P8E-MOCK-HILOG"

echo
if [ "$fails" -ne 0 ]; then
    echo "P8-E-SPIKE FAIL ($fails marker(s))"
    exit 1
fi
echo "P8-E-SPIKE ALL PASS"
