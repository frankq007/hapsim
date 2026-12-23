#!/usr/bin/env bash
# Capture a real guest screenshot over hdc.
#
# Uses snapshot_display (present at /bin/snapshot_display on this image).
# No silent fallback: if the tool is missing or the transfer is short, fail.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=common.sh
. "$HERE/common.sh"
o4_defaults

usage() {
  cat <<'EOF'
Usage: screenshot.sh [options] <out.png>

Options:
  --display <id>   display id for snapshot_display (default 0)
  -h, --help       show this help

Environment: O4_HDC.

Exit codes: 0 captured; 2 usage; 3 tool missing; 6 no single hdc target; 7
guest command failed; 8 transfer/size check failed.
EOF
}

DISPLAY_ID="${O4_DISPLAY_ID:-0}"
OUT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --display) DISPLAY_ID="${2:?}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    -*) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
    *) OUT="$1"; shift ;;
  esac
done
[ -n "$OUT" ] || { o4_err "missing output path"; usage >&2; exit 2; }
o4_require_tools
target="$(o4_hdc_target)" || exit 6

outdir="$(dirname "$OUT")"
mkdir -p "$outdir"
guest="/data/local/tmp/o4-shot-$$.png"
set +e
out="$(o4_hdc "$target" shell "snapshot_display -i $DISPLAY_ID -f $guest -t png" 2>&1)"
rc=$?
set -e
printf '%s\n' "$out"
if [ "$rc" -ne 0 ] || ! printf '%s' "$out" | grep -qi 'success: snapshot display'; then
  o4_err "snapshot_display failed (rc=$rc)"
  exit 7
fi

set +e
recv="$(o4_hdc "$target" file recv "$guest" "$OUT" 2>&1)"
rc=$?
set -e
printf '%s\n' "$recv"
if [ "$rc" -ne 0 ] || [ ! -s "$OUT" ]; then
  o4_err "file recv failed (rc=$rc)"
  exit 8
fi
if [ "$(head -c 8 "$OUT" | od -An -tx1 | tr -d ' \n')" != "89504e470d0a1a0a" ]; then
  o4_err "received file is not a PNG: $OUT"
  exit 8
fi
o4_hdc "$target" shell "rm -f $guest" >/dev/null 2>&1 || true
echo "screenshot=$OUT size=$(stat -c %s "$OUT") sha256=$(o4_sha256 "$OUT")"
