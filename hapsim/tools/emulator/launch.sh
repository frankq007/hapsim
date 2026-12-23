#!/usr/bin/env bash
# Start or force-stop the O4 demo ability on the single hdc target.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=common.sh
. "$HERE/common.sh"
o4_defaults

usage() {
  cat <<'EOF'
Usage: launch.sh [options]

Options:
  --stop          force-stop the bundle instead of starting it
  -h, --help      show this help

Environment: O4_BUNDLE, O4_ABILITY, O4_HDC.

Exit codes: 0 ok; 2 usage; 3 missing tool; 6 no single hdc target; 7 command
reported a failure.
EOF
}

STOP=0
while [ $# -gt 0 ]; do
  case "$1" in
    --stop) STOP=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done
o4_require_tools
target="$(o4_hdc_target)" || exit 6

if [ "$STOP" -eq 1 ]; then
  set +e
  out="$(o4_hdc "$target" shell aa force-stop "$O4_BUNDLE" 2>&1)"
  rc=$?
  set -e
  printf '%s\n' "$out"
  if [ "$rc" -ne 0 ] || ! printf '%s' "$out" | grep -qiE 'force stop (ability|process) successfully'; then
    o4_err "force-stop failed (rc=$rc)"
    exit 7
  fi
  echo "stopped bundle=$O4_BUNDLE"
  exit 0
fi

set +e
out="$(o4_hdc "$target" shell aa start -a "$O4_ABILITY" -b "$O4_BUNDLE" 2>&1)"
rc=$?
set -e
printf '%s\n' "$out"
if [ "$rc" -ne 0 ] || ! printf '%s' "$out" | grep -qi 'start ability successfully'; then
  o4_err "start failed (rc=$rc)"
  exit 7
fi
echo "started bundle=$O4_BUNDLE ability=$O4_ABILITY"
