#!/bin/sh
# Build the P5-D2 local window shim (same SONAME libwm.z.so) and its probe.
#
# This is not part of native/shims/build.sh: that script must keep working on
# machines that only have the samgr/ipc/cutils headers.  The window build
# additionally needs the OHOS window/ability/graphic source headers under
# OHOS_SRC, so it lives here and is invoked by tests/integration/p5d2.sh.
#
# Output goes to native/shims/out/<arch>/ so it follows the P5-A packaging
# and LD_LIBRARY_PATH injection conventions.  The link uses the MAIN image
# sysroot only: DT_NEEDED must be exactly libc++.so, libutils.z.so and libc.so
# (p5d2.sh asserts it).  Never the P0.6 closure.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH= cd -- "$here/../.." && pwd)
sdk=${OHOS_SDK:-/opt/command-line-tools/sdk/default/openharmony/native}
clang=$sdk/llvm/bin/x86_64-unknown-linux-ohos-clang
clangxx=$sdk/llvm/bin/x86_64-unknown-linux-ohos-clang++
sysroot=${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}
ohos_src=${OHOS_SRC:-/home/frankq/openharmony}
arch=${HAPSIM_SHIM_ARCH:-x86_64}
out=${OUT:-$root/native/shims/out}/$arch

if [ "$arch" != "x86_64" ]; then
    echo "build-wm: only x86_64 is supported (got '$arch')" >&2
    exit 2
fi
for tool in "$clang" "$clangxx"; do
    if [ ! -x "$tool" ]; then
        echo "build-wm: OHOS clang not found at $tool" >&2
        exit 2
    fi
done
if [ ! -f "$sysroot/system/lib/ld-musl-x86_64.so.1" ]; then
    echo "build-wm: image loader not found under $sysroot (extract the sysroot first)" >&2
    exit 2
fi
libcxx_dir=$sysroot/system/lib64
utils_dir=$sysroot/system/lib64/chipset-pub-sdk
if [ ! -f "$libcxx_dir/libc++.so" ] || [ ! -f "$utils_dir/libutils.z.so" ]; then
    echo "build-wm: main sysroot is missing libc++.so/libutils.z.so" >&2
    echo "  everything in this build must stay on the main sysroot (no p06)" >&2
    exit 2
fi

# Header set for window.h/window_option.h/context.h.  A missing directory is a
# hard error: guessing declarations would defeat the same-header ABI contract.
src_incs="\
$ohos_src/foundation/window/window_manager/interfaces/innerkits/wm
$ohos_src/foundation/window/window_manager/interfaces/innerkits/dm
$ohos_src/foundation/window/window_manager/interfaces/innerkits
$ohos_src/foundation/window/window_manager/interfaces/kits
$ohos_src/foundation/window/window_manager/utils/include
$ohos_src/foundation/window/window_manager/wm/include
$ohos_src/foundation/window/window_manager/dm/include
$ohos_src/foundation/ability/ability_runtime/interfaces/inner_api/ability_manager/include
$ohos_src/foundation/ability/ability_runtime/interfaces/kits/native/appkit/ability_runtime/context
$ohos_src/foundation/ability/ability_base/interfaces/inner_api/base/include
$ohos_src/foundation/ability/ability_base/interfaces/kits/native/configuration/include
$ohos_src/foundation/ability/ability_base/interfaces/kits/native/want/include
$ohos_src/foundation/ability/ability_base/interfaces/kits/native/uri/include
$ohos_src/foundation/bundlemanager/bundle_framework/interfaces/inner_api/appexecfwk_base/include
$ohos_src/base/global/resource_management/interfaces/inner_api/include
$ohos_src/foundation/graphic/graphic_2d/utils
$ohos_src/commonlibrary/c_utils/base/include
$ohos_src/foundation/communication/ipc/interfaces/innerkits/ipc_core/include
$ohos_src/third_party/bounds_checking_function/include
$ohos_src/third_party/json/include"
for dir in $src_incs; do
    if [ ! -d "$dir" ]; then
        echo "build-wm: missing OHOS source header dir $dir (set OHOS_SRC)" >&2
        exit 2
    fi
done

# The shadow __config_site only changes _LIBCPP_ABI_NAMESPACE to __h; it must be
# the first -I so it wins over the SDK's __n1 copy.  Everything else is stock.
cxxflags="-O2 -Wall -Wextra -Werror -Wno-unused-parameter -fPIC -std=c++17 -fno-exceptions -fno-rtti
 -Wno-c++11-narrowing -I$here/shadow -I$here -I$root/native/framesink"
for dir in $src_incs; do
    cxxflags="$cxxflags -I$dir"
done

mkdir -p "$out"
rm -f "$out"/*.o

for src in local_window.cpp context_stub.cpp facade.cpp; do
    case "$src" in
        context_stub.cpp|facade.cpp) [ -f "$here/$src" ] || continue ;;
    esac
    # shellcheck disable=SC2086
    "$clangxx" $cxxflags -c -o "$out/${src%.cpp}.o" "$here/$src"
done

# event_sanitize.c is the same shared implementation the launcher and runtime
# shim use; linking the one source into this DSO keeps a single sanitizer.
# shellcheck disable=SC2086
"$clang" -O2 -Wall -Wextra -Werror -fPIC -fvisibility=hidden \
    -I"$root/native/engine" \
    -c -o "$out/event_sanitize.o" "$root/native/engine/event_sanitize.c"

objs="$out/local_window.o $out/event_sanitize.o"
[ -f "$out/context_stub.o" ] && objs="$objs $out/context_stub.o"
[ -f "$out/facade.o" ] && objs="$objs $out/facade.o"

# shellcheck disable=SC2086
"$clangxx" -O2 -Wall -Wextra -Werror -fPIC -shared -nostdlib++ \
    -Wl,-soname,libwm.z.so -Wl,--version-script="$here/surface/wm.map" \
    -o "$out/libwm.z.so" $objs \
    -Wl,--no-as-needed -L"$libcxx_dir" -L"$utils_dir" \
    -l:libc++.so -l:libutils.z.so

if [ -f "$here/probe/wm_probe.c" ]; then
    # The probe is C++ (compiled with -x c++): besides the dlopen contract it
    # calls the overridden-but-unimplemented Window methods directly, so it
    # links local_window.o and needs the same header set as the DSO.
    # shellcheck disable=SC2086
    "$clangxx" $cxxflags -x c++ -o "$out/wm_probe" \
        "$here/probe/wm_probe.c" -x none "$out/local_window.o" \
        -Wl,--dynamic-linker="$sysroot/system/lib/ld-musl-x86_64.so.1" \
        -L"$libcxx_dir" -L"$utils_dir" -l:libc++.so -l:libutils.z.so -ldl
fi

echo "built $out/libwm.z.so"
