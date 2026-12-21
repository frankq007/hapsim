#!/usr/bin/env bash
# Build the P0 ArkTS host against the runtime extracted from an emulator image.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"

SDK="${OHOS_SDK:-/opt/command-line-tools/sdk/default/openharmony/native}"
CLANG="$SDK/llvm/bin/x86_64-unknown-linux-ohos-clang"
SYSROOT="${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}"
IMAGES="${HAPSIM_IMAGES:-$HOME/.Huawei/Emulator/deployed/phone7}"
LOADER="$SYSROOT/system/lib/ld-musl-x86_64.so.1"

if [[ ! -x "$CLANG" ]]; then
  echo "error: OHOS clang not found at $CLANG" >&2
  exit 2
fi

if [[ ! -f "$LOADER" ]]; then
  echo "sysroot not found, extracting from $IMAGES ..." >&2
  mkdir -p "$SYSROOT"
  python3 -I "$root/tools/image/extract_sysroot.py" extract \
    --images "$IMAGES" --out "$SYSROOT" \
    --closure /system/lib64/platformsdk/libark_jsruntime.so
fi

out="$here/out"
mkdir -p "$out"

# Bake the image's musl loader in as the interpreter.  The loader itself is
# static-pie, so the host kernel can exec it directly.
for src in arkvm_host hap_host; do
  "$CLANG" -O2 -Wall -Wextra \
    -Wl,--dynamic-linker="$LOADER" \
    "$here/$src.c" -o "$out/$src" -ldl
  echo "built $out/$src"
  echo "  interpreter: $(readelf -l "$out/$src" 2>/dev/null | sed -n 's/.*interpreter: \(.*\)\]/\1/p')"
done
