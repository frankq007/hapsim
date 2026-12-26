#!/bin/sh
# Build the P8-B entry host against the extracted image sysroot.
#
#   build-entry-host.sh [OUT]
#     OUT   default: native/engine/out/entry_host (gitignored)
#
# The host is linked with the image loader (ld-musl-x86_64.so.1) exactly like
# native/engine/build-ohos.sh; the gate runs it with the launcher.conf library
# path so libark_jsruntime.so and its image dependencies resolve.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH= cd -- "$here/../.." && pwd)
sdk=${OHOS_SDK:-/opt/command-line-tools/sdk/default/openharmony/native}
clang=$sdk/llvm/bin/x86_64-unknown-linux-ohos-clang
sysroot=${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}
loader=$sysroot/system/lib/ld-musl-x86_64.so.1
out=${OUT:-$root/native/engine/out/entry_host}

[ -x "$clang" ] || {
    echo "build-entry-host: OHOS clang not found at $clang (set OHOS_SDK)" >&2
    exit 2
}
[ -f "$loader" ] || {
    echo "build-entry-host: sysroot loader not found at $loader" >&2
    echo "  extract it first (tools/image/extract_sysroot.py)" >&2
    exit 2
}

mkdir -p "$(dirname "$out")"
"$clang" -O2 -Wall -Wextra -Werror -rdynamic \
    -Wl,--dynamic-linker="$loader" \
    -o "$out" "$here/entry_host.c" -ldl
echo "built $out"
