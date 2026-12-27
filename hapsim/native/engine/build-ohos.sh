#!/bin/sh
# Build the image-runtime engine: same launcher plus ArkVM bootstrap loading.
# Requires the extracted emulator sysroot (default .work/sysroot).
#
# The engine links one C++ translation unit, native/runtime-shim/kit_mocks.cpp,
# because JSNApi::SetMockModuleList takes a real std::map<std::string,
# std::string> and SetBundleName a real std::string.  The image runtime's
# libc++ uses the ABI namespace std::__h, while the SDK headers default to
# std::__n1, so the build compiles that TU against a patched copy of the SDK
# libc++ headers (only __config_site's _LIBCPP_ABI_NAMESPACE changes) and
# links the image's own libc++.so from the sysroot.  Nothing else in the
# engine is C++.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH= cd -- "$here/../.." && pwd)
sdk=${OHOS_SDK:-/opt/command-line-tools/sdk/default/openharmony/native}
clang=$sdk/llvm/bin/x86_64-unknown-linux-ohos-clang
clangxx=$sdk/llvm/bin/x86_64-unknown-linux-ohos-clang++
libcxx_src=$sdk/llvm/include/libcxx-ohos/include/c++/v1
sysroot=${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}
loader=$sysroot/system/lib/ld-musl-x86_64.so.1
out=${OUT:-$here/out}

if [ ! -x "$clang" ]; then
    echo "build-ohos: OHOS clang not found at $clang" >&2
    exit 2
fi
if [ ! -x "$clangxx" ]; then
    echo "build-ohos: OHOS clang++ not found at $clangxx" >&2
    exit 2
fi
if [ ! -f "$loader" ]; then
    echo "build-ohos: sysroot not found at $sysroot" >&2
    echo "  extract it first: tools/image/extract_sysroot.py extract --images ... --out $sysroot" >&2
    exit 2
fi
if [ ! -f "$sysroot/system/lib64/libc++.so" ]; then
    echo "build-ohos: image libc++.so not found under $sysroot/system/lib64" >&2
    exit 2
fi
if [ ! -f "$libcxx_src/__config_site" ]; then
    echo "build-ohos: SDK libc++ headers not found at $libcxx_src" >&2
    exit 2
fi

mkdir -p "$out"
# Patched libc++ headers for the image ABI namespace.  Rebuilt every time:
# the copy is small, and a cached tree could silently outlive an SDK change.
cxxh=$out/cxx-__h
rm -rf "$cxxh"
cp -R "$libcxx_src" "$cxxh"
sed -i 's/^#define _LIBCPP_ABI_NAMESPACE __n1$/#define _LIBCPP_ABI_NAMESPACE __h/' \
    "$cxxh/__config_site"
grep -q '^#define _LIBCPP_ABI_NAMESPACE __h$' "$cxxh/__config_site" || {
    echo "build-ohos: cannot patch the libc++ ABI namespace" >&2
    exit 1
}
"$clangxx" -O2 -Wall -Wextra -Werror -fno-rtti -nostdinc++ \
    -isystem "$cxxh" -c "$root/native/runtime-shim/kit_mocks.cpp" \
    -o "$out/kit_mocks.o"

"$clang" -O2 -Wall -Wextra -Werror -I"$here" \
    -I"$root/native/framesink" \
    -Wl,--dynamic-linker="$loader" \
    -o "$out/hapsim_engine_ohos" "$here/conf.c" "$here/launcher.c" \
    "$here/event_sanitize.c" \
    "$root/native/framesink/framesink.c" "$root/native/framesink/sha256.c" \
    "$root/native/runtime-shim/runtime_shim.c" "$out/kit_mocks.o" \
    -L"$sysroot/system/lib64" -l:libc++.so -ldl
echo "built $out/hapsim_engine_ohos"
echo "  interpreter: $(readelf -l "$out/hapsim_engine_ohos" 2>/dev/null | sed -n 's/.*interpreter: \(.*\)\]/\1/p')"
