#!/bin/sh
# Build the P5-A/P5-B same-SONAME shims and the three OHOS probes.
#
# Requires the HarmonyOS SDK clang and the image loader (the probes are OHOS
# musl binaries).  The host (HAPSIM_NO_RUNTIME) engine never loads these: it
# has no runtime and no dlopen path, so this script deliberately does not
# pretend to produce a glibc variant.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH= cd -- "$here/../.." && pwd)
sdk=${OHOS_SDK:-/opt/command-line-tools/sdk/default/openharmony/native}
clang=$sdk/llvm/bin/x86_64-unknown-linux-ohos-clang
sysroot=${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}
loader=$sysroot/system/lib/ld-musl-x86_64.so.1
arch=${HAPSIM_SHIM_ARCH:-x86_64}
out=${OUT:-$here/out}/$arch

if [ "$arch" != "x86_64" ]; then
    echo "build-shims: only x86_64 is supported by this spike (got '$arch')" >&2
    echo "  the image ABI and the SDK clang are x86_64; other arches need their own toolchain" >&2
    exit 2
fi
if [ ! -x "$clang" ]; then
    echo "build-shims: OHOS clang not found at $clang" >&2
    exit 2
fi
if [ ! -f "$loader" ]; then
    echo "build-shims: image loader not found at $loader" >&2
    echo "  extract the sysroot first (see docs/RUNTIME-FROM-IMAGE.md)" >&2
    exit 2
fi

mkdir -p "$out"
common="$here/shim_common.c"
semantics="$here/semantics.c"

"$clang" -O2 -Wall -Wextra -Werror -fPIC -shared -I"$here" \
    -Wl,-soname,libsamgr_proxy.z.so \
    -Wl,--version-script="$here/surface/samgr_proxy.map" \
    -o "$out/libsamgr_proxy.z.so" \
    "$here/generated/samgr_proxy_stubs.S" "$common" "$here/samgr_proxy.c" -ldl

"$clang" -O2 -Wall -Wextra -Werror -fPIC -shared -I"$here" -pthread \
    -Wl,-soname,libipc_single.z.so \
    -Wl,--version-script="$here/surface/ipc_single.map" \
    -o "$out/libipc_single.z.so" \
    "$here/generated/ipc_single_stubs.S" "$common" "$semantics" "$here/ipc_single.c" -ldl

"$clang" -O2 -Wall -Wextra -Werror -I"$here" -Wl,--dynamic-linker="$loader" \
    -o "$out/p5_probe" "$here/probe/p5_probe.c" -ldl

"$clang" -O2 -Wall -Wextra -Werror -I"$here" -Wl,--dynamic-linker="$loader" \
    -o "$out/resolve_probe" "$here/probe/resolve_probe.c" -ldl

"$clang" -O2 -Wall -Wextra -Werror -I"$here" -Wl,--dynamic-linker="$loader" \
    -o "$out/p5b_probe" "$here/probe/p5b_probe.c" -ldl

{
    echo "arch=$arch"
    for file in libsamgr_proxy.z.so libipc_single.z.so; do
        soname=$(readelf -d "$out/$file" 2>/dev/null | sed -n 's/.*(SONAME).*\[\(.*\)\]/\1/p')
        echo "shim=$file soname=$soname"
    done
} >"$out/manifest.txt"

echo "built shims and probes in $out"
cat "$out/manifest.txt"
