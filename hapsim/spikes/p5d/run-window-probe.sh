#!/usr/bin/env bash
# P5-D spike: drive the image's window client without the WMS SA.
#   ./run-window-probe.sh
# Builds window_probe.c with the OHOS clang, then runs it with the P5 shims
# first on LD_LIBRARY_PATH (same injection model as hapsim-launch).
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
SDK="${OHOS_SDK:-/opt/command-line-tools/sdk/default/openharmony/native}"
CLANG="$SDK/llvm/bin/x86_64-unknown-linux-ohos-clang"
SYSROOT="${HAPSIM_P06_SYSROOT:-$root/.work/sysroot-p06}"
LOADER="${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}/system/lib/ld-musl-x86_64.so.1"
SHIMS="${HAPSIM_SHIM_DIR:-$root/native/shims/out/x86_64}"
WM="$SYSROOT/system/lib64/libwm.z.so"

[[ -x "$CLANG" ]] || { echo "missing OHOS clang: $CLANG" >&2; exit 2; }
[[ -f "$LOADER" ]] || { echo "missing image loader: $LOADER" >&2; exit 2; }
[[ -f "$WM" ]] || { echo "missing $WM (extract the P0.6 closure first)" >&2; exit 2; }
[[ -f "$SHIMS/libsamgr_proxy.z.so" ]] || { echo "missing shims in $SHIMS (run native/shims/build.sh)" >&2; exit 2; }

mkdir -p "$here/out"
"$CLANG" -O2 -Wall -Wl,--dynamic-linker="$LOADER" -Wl,--export-dynamic \
    "$here/window_probe.c" -o "$here/out/window_probe" -ldl

lp="$SHIMS:$SYSROOT/system/lib:$SYSROOT/system/lib64"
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
HAPSIM_WM_LIB="$WM" LD_LIBRARY_PATH="$lp" \
    HAPSIM_SHIM_MODE=prepend HAPSIM_SHIM_DIR="$SHIMS" \
    "$here/out/window_probe" 2>&1 | tee "$here/out/window-probe.log"
rc=${PIPESTATUS[0]}
set -e
echo "window_probe exit=$rc"
exit 0
