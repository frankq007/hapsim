#!/usr/bin/env bash
# P0.6 feasibility spike: dlopen a device runtime library under the image's
# musl loader with its full DT_NEEDED closure.
#
#   ./spike.sh libruntime   # libability* / appkit / samgr-ipc
#   ./spike.sh arkui        # libace_compatible + render/window closure
#
# The closure is extracted into .work/sysroot-p06 (not the P0 sysroot).
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
SDK="${OHOS_SDK:-/opt/command-line-tools/sdk/default/openharmony/native}"
CLANG="$SDK/llvm/bin/x86_64-unknown-linux-ohos-clang"
IMAGES="${HAPSIM_IMAGES:-$HOME/.Huawei/Emulator/deployed/phone7}"
SYSROOT="${HAPSIM_P06_SYSROOT:-$root/.work/sysroot-p06}"
LOADER="$root/.work/sysroot/system/lib/ld-musl-x86_64.so.1"

case "${1:-}" in
  libruntime)
    rel="/system/lib64/platformsdk/libruntime.z.so"
    sym="_Z16InitSyscapModuleP10napi_env__"
    ;;
  arkui)
    rel="/system/lib64/platformsdk/libace_compatible.z.so"
    sym="_ZN4OHOS3Ace10BadgeModel11GetInstanceEv"
    ;;
  *) echo "usage: $0 libruntime|arkui" >&2; exit 2 ;;
esac

[[ -x "$CLANG" ]] || { echo "error: OHOS clang not found: $CLANG" >&2; exit 2; }
[[ -f "$LOADER" ]] || { echo "error: P0 sysroot/loader missing: $LOADER" >&2; exit 2; }

if [[ ! -f "$SYSROOT$rel" ]]; then
  python3 -I "$root/tools/image/extract_sysroot.py" extract \
    --images "$IMAGES" --out "$SYSROOT" --closure "$rel"
fi

mkdir -p "$here/out"

"$CLANG" -O2 -Wall -Wl,--dynamic-linker="$LOADER" \
  "$here/dlopen-probe.c" -o "$here/out/dlopen-probe" -ldl

# libarktarget_options resolves GetHardwareModel/GetProductModel from the
# emulator host; supply them so ArkUI's constructors do not dereference NULL.
"$CLANG" -O2 -Wall -fPIC -shared "$here/hostshim.c" -o "$here/out/hostshim.so"

# Same order as the device namespace, restricted to extracted dirs.
lp="$SYSROOT/system/lib:$SYSROOT/system/lib64"
for d in system/lib64/chipset-pub-sdk system/lib64/chipset-sdk \
         system/lib64/platformsdk system/lib64/priv-platformsdk \
         system/lib64/priv-module system/lib64/module \
         system/lib64/module/data system/lib64/module/multimedia \
         system/lib64/module/security system/lib64/llndk \
         system/lib64/chipset-sdk-sp system/lib64/ndk \
         vendor/lib64 vendor/lib64/chipsetsdk vendor/lib64/chipset-sdk \
         vendor/lib64/chipset-sdk-sp sys_prod/lib64; do
  [[ -d "$SYSROOT/$d" ]] && lp="$lp:$SYSROOT/$d"
done

set +e
LD_PRELOAD="$here/out/hostshim.so" LD_LIBRARY_PATH="$lp" \
  "$here/out/dlopen-probe" "$SYSROOT$rel" "$sym" 2>/dev/null
rc=$?
set -e
echo "exit=$rc"
exit "$rc"
