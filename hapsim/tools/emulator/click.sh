#!/usr/bin/env bash
# Click a demo node by its inspector id, using the real UITree bounds.
#
# The centre is derived from a fresh `uitest dumpLayout`, never hard-coded, so
# a layout change cannot silently click the wrong place.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=common.sh
. "$HERE/common.sh"
o4_defaults

usage() {
  cat <<'EOF'
Usage: click.sh [options] [ID]

Options:
  --bundle <name>   restrict the dump to a bundle window (default $O4_BUNDLE)
  --uitree <file>   reuse an existing dump instead of dumping again
  --delay <s>       seconds to wait after the click (default 2)
  -h, --help        show this help

ID defaults to o4_button. The node must exist in the dump and have parseable
bounds; ambiguous or missing geometry is an error, never a guess.

Exit codes: 0 clicked; 2 usage; 3 tool missing; 6 no single hdc target; 8 dump
or geometry failed; 9 the click command failed.
EOF
}

BUNDLE="${O4_BUNDLE}"
TREE=""
DELAY=2
ID=""
while [ $# -gt 0 ]; do
  case "$1" in
    --bundle) BUNDLE="${2:?}"; shift 2 ;;
    --uitree) TREE="${2:?}"; shift 2 ;;
    --delay) DELAY="${2:?}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    -*) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
    *) ID="$1"; shift ;;
  esac
done
ID="${ID:-o4_button}"
o4_require_tools
target="$(o4_hdc_target)" || exit 6

tmp=""
if [ -z "$TREE" ]; then
  tmp="$(mktemp -d "${TMPDIR:-/tmp}/o4-click.XXXXXX")"
  TREE="$tmp/uitree.json"
  "$HERE/dump.sh" --bundle "$BUNDLE" "$TREE" >/dev/null || exit 8
fi

set +e
center="$(python3 -I "$HERE/verify_uitree.py" "$TREE" --center "$ID" 2>&1)"
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
  o4_err "cannot derive centre for $ID: $center"
  [ -n "$tmp" ] && rm -rf "$tmp"
  exit 8
fi
# Exactly two integers, or fail closed.
read -r x y <<<"$center"
case "${x:-}${y:-}" in
  *[!0-9]*|"") o4_err "bad centre for $ID: $center"; [ -n "$tmp" ] && rm -rf "$tmp"; exit 8 ;;
esac

set +e
out="$(o4_hdc "$target" shell "uitest uiInput click $x $y" 2>&1)"
rc=$?
set -e
[ -n "$tmp" ] && rm -rf "$tmp"
if [ "$rc" -ne 0 ]; then
  o4_err "uiInput click failed (rc=$rc): $out"
  exit 9
fi
sleep "$DELAY"
echo "click_ok id=$ID center=$x,$y delay=${DELAY}s"
