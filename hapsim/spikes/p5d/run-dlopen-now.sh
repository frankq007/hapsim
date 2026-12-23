#!/usr/bin/env bash
# P5-D spike: RTLD_NOW load of the image ArkUI + AbilityRuntime stack.
#   ./run-dlopen-now.sh
# Uses the P0.6 sysroot (libace closure), the P5 shims first on
# LD_LIBRARY_PATH, and the emulator host hooks exported by the probe.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
SDK="${OHOS_SDK:-/opt/command-line-tools/sdk/default/openharmony/native}"
CLANG="$SDK/llvm/bin/x86_64-unknown-linux-ohos-clang"
SYSROOT="${HAPSIM_P06_SYSROOT:-$root/.work/sysroot-p06}"
LOADER="${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}/system/lib/ld-musl-x86_64.so.1"
SHIMS="${HAPSIM_SHIM_DIR:-$root/native/shims/out/x86_64}"

[[ -x "$CLANG" ]] || { echo "missing OHOS clang: $CLANG" >&2; exit 2; }
[[ -f "$SYSROOT/system/lib64/platformsdk/libace_compatible.z.so" ]] \
    || { echo "missing libace in $SYSROOT (extract the P0.6 closure)" >&2; exit 2; }
[[ -f "$SHIMS/libsamgr_proxy.z.so" ]] \
    || { echo "missing shims in $SHIMS (run native/shims/build.sh)" >&2; exit 2; }

mkdir -p "$here/out"
"$CLANG" -O2 -Wall -Wl,--dynamic-linker="$LOADER" -Wl,--export-dynamic \
    "$here/dlopen_now.c" -o "$here/out/dlopen_now" -ldl
"$CLANG" -O2 -Wall -shared -fPIC "$here/sampler.c" \
    -o "$here/out/libsampler.so" -ldl -lpthread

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

# Bound the probe: the eager binding of the runtime/ACE closure is expected to
# either fail fast (missing symbol) or not finish (see out/dlopen-now.log).
# `timeout` must parent the probe directly so the signal reaches it; running it
# through this shell leaves the spawned probe alive after a timeout.
libs=("$@")
if [[ ${#libs[@]} -eq 0 ]]; then
  libs=("$SYSROOT/system/lib64/platformsdk/libruntime.z.so" \
        "$SYSROOT/system/lib64/platformsdk/libace_compatible.z.so")
fi

log="${HAPSIM_DLOPEN_LOG:-$here/out/dlopen-now.log}"
# Mirror hapsim-launch: the shim only knows to skip its own directory when
# HAPSIM_SHIM_DIR is set, otherwise hapsim_shim_real_open treats the shim's own
# file as the "real" library and re-enters the shim.
set +e
LD_LIBRARY_PATH="$lp" HAPSIM_SHIM_MODE=prepend HAPSIM_SHIM_DIR="$SHIMS" \
    timeout -k 5 "${HAPSIM_DLOPEN_TIMEOUT:-60}" \
    "$here/out/dlopen_now" "${libs[@]}" 2>"$log"
rc=$?
set -e
grep -E 'DLOPEN-NOW-(OK|FAIL)' "$log" | tail -10 || true
if [[ $rc -eq 124 ]]; then
  echo "dlopen_now TIMEOUT: dlopen did not finish in ${HAPSIM_DLOPEN_TIMEOUT:-60}s"
fi
echo "dlopen_now exit=$rc"
exit 0
