#!/usr/bin/env bash
# Render the P7-B fidelity page with the host D1 engine.
#
#   d1_frame.sh --out FILE [--size WxH] [--source PAGE.js]
#
# Builds the Column/Text-only facade page (default
# tools/apps/complex/fidelity/page.js) into the arkui abc, writes a throwaway
# instance launcher.conf with --with-arkui --frame-out, points
# arkui_page_abc at that abc, and runs native/engine/out/hapsim_engine_ohos.
# The real ACE side of the comparison is recorded separately with
#   hapsim record --steps none --ability FidelityAbility ...
# (see README.md in this directory).
#
# Prerequisites (built by tests/integration/p5d1.sh once, or by hand):
#   .work/sysroot/system/lib/ld-musl-x86_64.so.1
#   .work/sysroot/system/lib64/platformsdk/libark_jsruntime.so
#   native/engine/out/hapsim_engine_ohos
#   target/debug/hapsim
# Missing prerequisites exit 2; nothing is faked.  Not a gate, not in run-all.
set -euo pipefail

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/../../../.." && pwd)
SYSROOT=${HAPSIM_IMAGE_SYSROOT:-$REPO/.work/sysroot}
ENGINE=$REPO/native/engine/out/hapsim_engine_ohos
CLI=$REPO/target/debug/hapsim
SOURCE=$HERE/../fidelity/page.js
SIZE=418x920
OUT=

usage() {
  sed -n '2,25p' "$0" | sed 's/^# \{0,1\}//'
}

fail() { echo "d1_frame: $*" >&2; exit 1; }

while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT=${2:?--out needs a file}; shift 2 ;;
    --size) SIZE=${2:?--size needs WxH}; shift 2 ;;
    --source) SOURCE=${2:?--source needs a file}; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) fail "unknown argument: $1" ;;
  esac
done
[ -n "$OUT" ] || { usage >&2; exit 2; }
case "$SIZE" in
  [1-9][0-9]*x[1-9][0-9]*) ;;
  *) fail "--size must be WxH with positive integers" ;;
esac
[ -f "$SOURCE" ] || fail "missing page source: $SOURCE"
[ -f "$SYSROOT/system/lib/ld-musl-x86_64.so.1" ] || fail "missing sysroot loader under $SYSROOT"
[ -f "$SYSROOT/system/lib64/platformsdk/libark_jsruntime.so" ] || fail "missing image libark_jsruntime.so"
[ -x "$ENGINE" ] || fail "missing $ENGINE (build native/engine)"
[ -x "$CLI" ] || fail "missing $CLI (cargo build -p hapsim-cli)"

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-d1-frame.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# 1. Facade page abc (bootstrap.js merged with the fidelity page).
abc=$tmp/fidelity.abc
HAPSIM_PAGE_SOURCE=$SOURCE "$REPO/arkts/page/build.sh" "$abc" >/dev/null \
  || fail "arkts/page/build.sh failed"

# 2. Host pack overlay: the same libffrt arrangement p5d1.sh needs.
host_pack=$tmp/host
mkdir -p "$host_pack/lib64"
for entry in "$SYSROOT"/system/*; do
  name=${entry##*/}
  [ "$name" = lib64 ] || ln -s "$entry" "$host_pack/$name"
done
for entry in "$SYSROOT"/system/lib64/*; do
  ln -s "$entry" "$host_pack/lib64/${entry##*/}"
done
if [ ! -e "$host_pack/lib64/libffrt.so" ] && [ -e "$host_pack/lib64/ndk/libffrt.so" ]; then
  ln -s "$host_pack/lib64/ndk/libffrt.so" "$host_pack/lib64/libffrt.so"
fi

# 3. launcher.conf, then point the page keys at our abc (config-only is the
#    supported way to produce a complete, consistent conf).
mkdir -p "$tmp/data"
"$CLI" run com.hapsim.bootstrap --config-only --profile phone \
  --host "$host_pack" --sysroot "$SYSROOT" --data-root "$tmp/data" \
  --instance p7b-fidelity --with-arkui --frame-out frame.png \
  --frame-size "$SIZE" --frame-format png >/dev/null \
  || fail "--config-only failed"
conf=$tmp/data/run/p7b-fidelity/launcher.conf
[ -f "$conf" ] || fail "missing generated $conf"
sed -i -e "s|^arkui_page_abc.*|arkui_page_abc = $abc|" \
       -e "s|^arkui_page_exports.*|arkui_page_exports = $abc.exports|" "$conf"
libpath=$(sed -n 's/^env *= *LD_LIBRARY_PATH=//p' "$conf" | head -n 1 \
  | sed "s|\${H}|$host_pack|g; s|\${SYSROOT}|$SYSROOT|g")

# 4. Run the engine; the D1 sink writes the frame inside the instance.
set +e
LD_LIBRARY_PATH="$libpath" "$ENGINE" "$conf" \
  --bundle com.hapsim.bootstrap --module entry --headless >"$tmp/engine.log" 2>&1
rc=$?
set -e
grep -q 'HAPSIM-ARKUI-PAGE-OK' "$tmp/engine.log" \
  || { sed -n '1,40p' "$tmp/engine.log" >&2; fail "engine did not report PAGE-OK (rc=$rc)"; }
grep -q 'HAPSIM-FRAME-WRITE' "$tmp/engine.log" \
  || { sed -n '1,40p' "$tmp/engine.log" >&2; fail "engine did not write a frame (rc=$rc)"; }
src=$tmp/data/run/p7b-fidelity/frame.png
[ -f "$src" ] || fail "missing $src"

mkdir -p "$(dirname -- "$OUT")"
cp "$src" "$OUT"
chmod 0600 "$OUT"
grep 'HAPSIM-FRAME-WRITE' "$tmp/engine.log" | sed 's/^/d1_frame: /'
echo "d1_frame: frame=$OUT sha256=$(sha256sum "$OUT" | cut -d' ' -f1)"
