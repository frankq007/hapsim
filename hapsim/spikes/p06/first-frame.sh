#!/usr/bin/env bash
# Build and run the P0.6 first-frame probe: image ArkUI/Rosen recording canvas
# -> DrawCmdList -> CPU Skia surface -> PNG.  No RenderService, no GPU.
#
#   ./first-frame.sh [out.png]
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
SDK="${OHOS_SDK:-/opt/command-line-tools/sdk/default/openharmony/native}"
CLANG="$SDK/llvm/bin/x86_64-unknown-linux-ohos-clang"
IMAGES="${HAPSIM_IMAGES:-$HOME/.Huawei/Emulator/deployed/phone7}"
SYSROOT="${HAPSIM_P06_SYSROOT:-$root/.work/sysroot-p06}"
LOADER="$root/.work/sysroot/system/lib/ld-musl-x86_64.so.1"
REL="/system/lib64/platformsdk/libace_compatible.z.so"
out="${1:-$here/out/first-frame.png}"

[[ -x "$CLANG" ]] || { echo "error: OHOS clang not found: $CLANG" >&2; exit 2; }
[[ -f "$LOADER" ]] || { echo "error: P0 sysroot/loader missing: $LOADER" >&2; exit 2; }

FONT="/system/fonts/HarmonyOS_Sans.ttf"
if [[ ! -f "$SYSROOT$REL" || ! -f "$SYSROOT$FONT" ]]; then
  python3 -I "$root/tools/image/extract_sysroot.py" extract \
    --images "$IMAGES" --out "$SYSROOT" --closure "$REL" \
    --include "$FONT" >/dev/null
fi

mkdir -p "$here/out"

# --export-dynamic lets the dlopen'd image libraries resolve the emulator
# hardware-model hooks from the executable instead of needing a preload.
"$CLANG" -O2 -Wall -Wl,--dynamic-linker="$LOADER" -Wl,--export-dynamic \
  "$here/first-frame.c" -o "$here/out/first-frame" -ldl

# Device namespace order, restricted to extracted dirs.  hapsim shims (if any)
# come first; currently none are needed for the CPU path.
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

mkdir -p "$(dirname "$out")"
set +e
HAPSIM_FONT="$SYSROOT$FONT" LD_LIBRARY_PATH="$lp" \
  "$here/out/first-frame" "$out"
rc=$?
set -e
echo "exit=$rc"
exit "$rc"
