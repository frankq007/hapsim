#!/bin/sh
# P8-E option-B spike: build the probe, the mock @ohos package and the
# facade preload shell.  Inputs are the committed complex HAP (read-only,
# sha-verified) and the image 1.1 runtime sysroot.  Nothing here modifies the
# HAP or its source; all outputs go to $P8E_WORK (default /tmp/hapsim-p8e-spike).
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH= cd -- "$here/../.." && pwd)
sdk=${OHOS_SDK:-/opt/command-line-tools/sdk/default/openharmony/native}
sysroot=${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}
es2abc=${ES2ABC:-/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/ets-loader/bin/ark/build/bin/es2abc}
clangxx=$sdk/llvm/bin/x86_64-unknown-linux-ohos-clang++
work=${P8E_WORK:-/tmp/hapsim-p8e-spike}
hap=$root/tools/apps/complex/dist/entry-default-signed.hap
hap_sha=70e2f28cc4f121bc97846856cc9da4e46cb54dede1bbcf91a5e7eb253de5e937
libark=$sysroot/system/lib64/platformsdk/libark_jsruntime.so
loader=$sysroot/system/lib/ld-musl-x86_64.so.1
libcxx=$sysroot/system/lib64/libc++.so

[ -x "$es2abc" ] || { echo "build: es2abc missing: $es2abc" >&2; exit 2; }
[ -x "$clangxx" ] || { echo "build: clang++ missing: $clangxx" >&2; exit 2; }
[ -f "$libark" ] && [ -f "$loader" ] && [ -f "$libcxx" ] || {
    echo "build: image sysroot incomplete at $sysroot" >&2; exit 2; }
[ -f "$hap" ] || { echo "build: committed HAP missing: $hap" >&2; exit 2; }

got_sha=$(sha256sum "$hap" | awk '{print $1}')
if [ "$got_sha" != "$hap_sha" ]; then
    echo "build: HAP sha mismatch got=$got_sha want=$hap_sha" >&2
    exit 1
fi

mkdir -p "$work/app" "$work/broot/entry/ets" "$work/cxxh"

# 1. Extract the app modules.abc from the committed HAP (read-only input).
unzip -p "$hap" ets/modules.abc >"$work/app/modules.abc"
head -c 5 "$work/app/modules.abc" | grep -q PANDA || {
    echo "build: extracted app abc is not panda" >&2; exit 1; }

# 2. libc++ headers with the image's ABI namespace (__h).  The SDK ships the
#    same libc++ 15 headers with a different config-site namespace; copy and
#    patch only that one line so std::string/std::map/std::function match the
#    runtime's libc++.so.
cp -rT "$sdk/llvm/include/libcxx-ohos/include/c++/v1" "$work/cxxh/v1"
sed -i 's/#define _LIBCPP_ABI_NAMESPACE __n1/#define _LIBCPP_ABI_NAMESPACE __h/' \
    "$work/cxxh/v1/__config_site"
grep -q '_LIBCPP_ABI_NAMESPACE __h' "$work/cxxh/v1/__config_site" || {
    echo "build: failed to patch libc++ ABI namespace" >&2; exit 1; }

# 3. Build the probe.  -rdynamic exports the probe's open/fopen/access/stat
#    interposition so the dlopen'd runtime binds to it (integration proof).
"$clangxx" -std=c++17 -nostdinc++ -isystem "$work/cxxh/v1" -O2 \
    "$here/probe.cpp" -o "$work/probe" -rdynamic \
    -Wl,--dynamic-linker="$loader" -L"$sysroot/system/lib64" -l:libc++.so -ldl

# 4. Build one mock module package containing both records.  es2abc's
#    filesInfo form is how the app's own modules.abc is produced; the record
#    field is the bare slash path the runtime asks for (no &...& wrapper).
cat >"$work/filesInfo.txt" <<EOF
$here/mocks/mockhilog.ts;com.hapsim.p6complex/entry/ets/mocks/mockhilog;esm;mocks/mockhilog.ts;mockpkg
$here/mocks/mockrouter.ts;com.hapsim.p6complex/entry/ets/mocks/mockrouter;esm;mocks/mockrouter.ts;mockpkg
EOF
"$es2abc" "@$work/filesInfo.txt" --merge-abc --output "$work/mockboth.abc"
cp "$work/mockboth.abc" "$work/broot/entry/ets/modules.abc"
strings -a "$work/mockboth.abc" | grep -q 'com.hapsim.p6complex/entry/ets/mocks/mockhilog' || {
    echo "build: mock hilog record missing" >&2; exit 1; }
strings -a "$work/mockboth.abc" | grep -q 'com.hapsim.p6complex/entry/ets/mocks/mockrouter' || {
    echo "build: mock router record missing" >&2; exit 1; }

# 5. Build facade preload shells: the single facade plus a drive that invokes
#    the real compiled onClick of one node through the facade's public return.
#    One shell per node id so each run exercises exactly one handler.
for target in p6_item_0:p8-item p6_home_tap:p8-tap; do
    node=${target%%:*}
    tag=${target##*:}
    src="$work/shell-$tag.js"
    sed "s/__P8E_TARGET__/$node/" "$here/shells/click-drive.js" >"$src"
    ES2ABC="$es2abc" "$root/arkts/p8/build.sh" "$work/$tag-preload.abc" "$src" \
        >/dev/null
done

echo "built: $work/probe $work/mockboth.abc $work/p8-item-preload.abc $work/p8-tap-preload.abc"
echo "app abc: $work/app/modules.abc  hap_sha=$got_sha"
