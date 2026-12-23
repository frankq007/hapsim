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
clangxx=$sdk/llvm/bin/x86_64-unknown-linux-ohos-clang++
sysroot=${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}
loader=$sysroot/system/lib/ld-musl-x86_64.so.1
arch=${HAPSIM_SHIM_ARCH:-x86_64}
out=${OUT:-$here/out}/$arch
# P5-C local proxy: compiled against the source headers only for the ABI
# declarations (IRemoteBroker/RefBase/sptr).  No libc++ type is odr-used, so
# the object has no std::__n1 references; the shim is linked with -nostdlib++
# and the few libc++/libutils symbols it needs resolve from the image's
# already-loaded copy.
ohos_src=${OHOS_SRC:-/home/frankq/openharmony}

if [ "$arch" != "x86_64" ]; then
    echo "build-shims: only x86_64 is supported by this spike (got '$arch')" >&2
    echo "  the image ABI and the SDK clang are x86_64; other arches need their own toolchain" >&2
    exit 2
fi
if [ ! -x "$clang" ]; then
    echo "build-shims: OHOS clang not found at $clang" >&2
    exit 2
fi
if [ ! -x "$clangxx" ]; then
    echo "build-shims: OHOS clang++ not found at $clangxx" >&2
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

# ABI headers for local_sa.cpp.  A missing tree is a hard error: compiling the
# C++ TU against guessed declarations would be worse than not building it.
inc_sam="$ohos_src/foundation/systemabilitymgr/samgr/interfaces/innerkits/samgr_proxy/include"
inc_ipc="$ohos_src/foundation/communication/ipc/interfaces/innerkits/ipc_core/include"
inc_cutils="$ohos_src/commonlibrary/c_utils/base/include"
for d in "$inc_sam" "$inc_ipc" "$inc_cutils"; do
    if [ ! -d "$d" ]; then
        echo "build-shims: missing OHOS header dir $d (set OHOS_SRC)" >&2
        exit 2
    fi
done

# P5-C local_sa derives real RefBase (the framework's sptr code adjusts to it),
# so the ipc shim calls libutils' RefBase out-of-line entries.  Make libutils an
# explicit DT_NEEDED, exactly like the real libipc_single: the probe scenarios
# dlopen the shim with RTLD_NOW without having loaded a runtime, and an
# unresolved RefBase symbol there would fail the load instead of reaching the
# shim.  libutils is present in every image layer the shims run against.
utils_libdir=$sysroot/system/lib64/chipset-pub-sdk
if [ ! -f "$utils_libdir/libutils.z.so" ]; then
    echo "build-shims: libutils.z.so not found under $utils_libdir" >&2
    exit 2
fi

"$clang" -O2 -Wall -Wextra -Werror -fPIC -shared -I"$here" \
    -Wl,-soname,libsamgr_proxy.z.so \
    -Wl,--version-script="$here/surface/samgr_proxy.map" \
    -o "$out/libsamgr_proxy.z.so" \
    "$here/generated/samgr_proxy_stubs.S" "$common" "$here/samgr_proxy.c" -ldl

# The C++ TU is compiled separately so -nostdlib++ applies only to the final
# C++-driven link; the C objects are compiled by the C driver (clang++ would
# otherwise try to parse .c as C++).
"$clangxx" -O2 -Wall -Wextra -Werror -fPIC -std=c++17 -fno-exceptions -fno-rtti \
    -I"$here" -I"$inc_sam" -I"$inc_ipc" -I"$inc_cutils" \
    -c -o "$out/local_sa.o" "$here/local_sa.cpp"

ipc_cflags="-O2 -Wall -Wextra -Werror -fPIC -I$here -pthread"
"$clang" $ipc_cflags -c -o "$out/ipc_shim_common.o" "$common"
"$clang" $ipc_cflags -c -o "$out/ipc_semantics.o" "$semantics"
"$clang" $ipc_cflags -c -o "$out/ipc_single.o" "$here/ipc_single.c"
"$clang" $ipc_cflags -c -o "$out/ipc_single_stubs.o" "$here/generated/ipc_single_stubs.S"

"$clangxx" -O2 -Wall -Wextra -Werror -fPIC -shared -nostdlib++ -I"$here" -pthread \
    -Wl,-soname,libipc_single.z.so \
    -Wl,--version-script="$here/surface/ipc_single.map" \
    -o "$out/libipc_single.z.so" \
    "$out/ipc_single_stubs.o" "$out/ipc_shim_common.o" "$out/ipc_semantics.o" \
    "$out/ipc_single.o" "$out/local_sa.o" \
    -Wl,--no-as-needed -L"$utils_libdir" -l:libutils.z.so -ldl

"$clang" -O2 -Wall -Wextra -Werror -I"$here" -Wl,--dynamic-linker="$loader" \
    -o "$out/p5_probe" "$here/probe/p5_probe.c" -ldl

"$clang" -O2 -Wall -Wextra -Werror -I"$here" -Wl,--dynamic-linker="$loader" \
    -o "$out/resolve_probe" "$here/probe/resolve_probe.c" -ldl

"$clang" -O2 -Wall -Wextra -Werror -I"$here" -Wl,--dynamic-linker="$loader" \
    -o "$out/p5b_probe" "$here/probe/p5b_probe.c" -ldl

"$clang" -O2 -Wall -Wextra -Werror -I"$here" -Wl,--dynamic-linker="$loader" \
    -o "$out/p5c_probe" "$here/probe/p5c_probe.c" -ldl

{
    echo "arch=$arch"
    for file in libsamgr_proxy.z.so libipc_single.z.so; do
        soname=$(readelf -d "$out/$file" 2>/dev/null | sed -n 's/.*(SONAME).*\[\(.*\)\]/\1/p')
        echo "shim=$file soname=$soname"
    done
} >"$out/manifest.txt"

echo "built shims and probes in $out"
cat "$out/manifest.txt"
