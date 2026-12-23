#!/usr/bin/env bash
# Dump the real UITree over hdc with `uitest dumpLayout`.
#
# No silent fallback: if uitest is missing or the JSON is unreadable, fail.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=common.sh
. "$HERE/common.sh"
o4_defaults

usage() {
  cat <<'EOF'
Usage: dump.sh [options] <out.json>

Options:
  --bundle <name>   restrict to a bundle window (default $O4_BUNDLE)
  --merge           merge windows (uitest -m true); default does not merge
  -h, --help        show this help

Environment: O4_HDC, O4_BUNDLE.

Exit codes: 0 dumped; 2 usage; 3 tool missing; 6 no single hdc target; 7
uitest failed; 8 JSON invalid or transfer failed.
EOF
}

BUNDLE="${O4_BUNDLE}"
MERGE=0
OUT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --bundle) BUNDLE="${2:?}"; shift 2 ;;
    --merge) MERGE=1; shift ;;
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
guest="/data/local/tmp/o4-ui-$$.json"
merge_arg=false
[ "$MERGE" -eq 1 ] && merge_arg=true

set +e
out="$(o4_hdc "$target" shell "uitest dumpLayout -p $guest -b $BUNDLE -m $merge_arg" 2>&1)"
rc=$?
set -e
printf '%s\n' "$out"
if [ "$rc" -ne 0 ] || ! printf '%s' "$out" | grep -q 'DumpLayout saved to'; then
  o4_err "uitest dumpLayout failed (rc=$rc)"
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
if ! python3 -I -c 'import json,sys; json.load(open(sys.argv[1]))' "$OUT" >/dev/null 2>&1; then
  o4_err "dumped file is not valid JSON: $OUT"
  exit 8
fi
o4_hdc "$target" shell "rm -f $guest" >/dev/null 2>&1 || true
echo "uitree=$OUT size=$(stat -c %s "$OUT") sha256=$(o4_sha256 "$OUT")"
