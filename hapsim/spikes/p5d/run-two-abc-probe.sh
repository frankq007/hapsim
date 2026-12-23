#!/usr/bin/env bash
# P5-D spike: prove the image 1.1 ArkTS runtime executes one abc per EcmaVM.
#   ./spikes/p5d/run-two-abc-probe.sh [secure|buffer|frombuffer|ohm|script]
#
# Builds two tiny module abcs with es2abc, compiles two_abc_probe.c with the
# OHOS clang against the image loader, and runs the first execute followed by
# the second.  The second must be rejected (ok=false + pending exception).
#
# Dependencies (none of it is repo-committed tooling):
#   - image sysroot at $HAPSIM_IMAGE_SYSROOT or .work/sysroot,
#     with system/lib/ld-musl-x86_64.so.1 and
#     system/lib64/platformsdk/libark_jsruntime.so
#   - OHOS clang from $OHOS_SDK (default: the command-line-tools SDK)
#   - es2abc (same SDK)
# Not part of any gate; rerun by hand.  Output: spikes/p5d/out/two-abc.log.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
SDK="${OHOS_SDK:-/opt/command-line-tools/sdk/default/openharmony/native}"
CLANG="$SDK/llvm/bin/x86_64-unknown-linux-ohos-clang"
ES2ABC="${ES2ABC:-/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/ets-loader/bin/ark/build/bin/es2abc}"
SYSROOT="${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}"
LOADER="$SYSROOT/system/lib/ld-musl-x86_64.so.1"
ARK="$SYSROOT/system/lib64/platformsdk/libark_jsruntime.so"
MODE="${1:-secure}"

[[ -x "$CLANG" ]] || { echo "missing OHOS clang: $CLANG" >&2; exit 2; }
[[ -x "$ES2ABC" ]] || { echo "missing es2abc: $ES2ABC" >&2; exit 2; }
[[ -f "$LOADER" ]] || { echo "missing image loader: $LOADER" >&2; exit 2; }
[[ -f "$ARK" ]] || { echo "missing image runtime: $ARK" >&2; exit 2; }

out="$here/out"
mkdir -p "$out"
printf 'export function main() {}\n' >"$out/one.js"
printf 'export function render() {}\n' >"$out/two.js"
"$ES2ABC" --module --merge-abc --target-api-version "${HAPSIM_API:-26}" \
    --record-name com/hapsim/One --output "$out/one.abc" "$out/one.js" >/dev/null
"$ES2ABC" --module --merge-abc --target-api-version "${HAPSIM_API:-26}" \
    --record-name com/hapsim/Two --output "$out/two.abc" "$out/two.js" >/dev/null

"$CLANG" -O2 -Wall -Wl,--dynamic-linker="$LOADER" -Wl,--export-dynamic \
    "$here/two_abc_probe.c" -o "$out/two_abc_probe" -ldl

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

log="$out/two-abc.log"
set +e
LD_LIBRARY_PATH="$lp" timeout -k 5 60 \
    "$out/two_abc_probe" "$ARK" \
    "$out/one.abc" '@bundle:com/hapsim/One' main \
    "$out/two.abc" '@bundle:com/hapsim/Two' render "$MODE" 2>&1 | tee "$log"
rc=${PIPESTATUS[0]}
set -e
if [[ $rc -eq 0 ]] && grep -q 'TWO-ABC-OK first-executed second-rejected' "$log"; then
    echo "two_abc_probe exit=0 (second execute rejected)"
else
    echo "two_abc_probe exit=$rc (expected TWO-ABC-OK)" >&2
    exit 1
fi
