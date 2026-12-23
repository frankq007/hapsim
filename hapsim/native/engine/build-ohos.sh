#!/bin/sh
# Build the image-runtime engine: same launcher plus ArkVM bootstrap loading.
# Requires the extracted emulator sysroot (default .work/sysroot).
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH= cd -- "$here/../.." && pwd)
sdk=${OHOS_SDK:-/opt/command-line-tools/sdk/default/openharmony/native}
clang=$sdk/llvm/bin/x86_64-unknown-linux-ohos-clang
sysroot=${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}
loader=$sysroot/system/lib/ld-musl-x86_64.so.1
out=${OUT:-$here/out}

if [ ! -x "$clang" ]; then
    echo "build-ohos: OHOS clang not found at $clang" >&2
    exit 2
fi
if [ ! -f "$loader" ]; then
    echo "build-ohos: sysroot not found at $sysroot" >&2
    echo "  extract it first: tools/image/extract_sysroot.py extract --images ... --out $sysroot" >&2
    exit 2
fi

mkdir -p "$out"
"$clang" -O2 -Wall -Wextra -Werror -I"$here" \
    -I"$root/native/framesink" \
    -Wl,--dynamic-linker="$loader" \
    -o "$out/hapsim_engine_ohos" "$here/conf.c" "$here/launcher.c" \
    "$here/event_sanitize.c" \
    "$root/native/framesink/framesink.c" "$root/native/framesink/sha256.c" \
    "$root/native/runtime-shim/runtime_shim.c" -ldl
echo "built $out/hapsim_engine_ohos"
echo "  interpreter: $(readelf -l "$out/hapsim_engine_ohos" 2>/dev/null | sed -n 's/.*interpreter: \(.*\)\]/\1/p')"
