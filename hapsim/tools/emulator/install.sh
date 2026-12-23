#!/usr/bin/env bash
# Install a signed HAP on the single connected hdc target.
#
# Fail-closed: refuses to run unless hdc reports exactly one target, and turns
# hdc's "rc=0 but msg:error" results into a non-zero exit. Not called by any
# gate.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=common.sh
. "$HERE/common.sh"
o4_defaults

usage() {
  cat <<'EOF'
Usage: install.sh [options] <hap>

Install (or reinstall with -r) a signed HAP.

Options:
  --no-replace    install without -r
  -h, --help      show this help

Environment: O4_HDC, O4_HDC_TIMEOUT.

Exit codes: 0 installed; 2 usage; 3 missing file/tool; 6 no single hdc target;
7 guest reported an install failure.
EOF
}

REPLACE=1
HAP="${O4_HAP:-}"
while [ $# -gt 0 ]; do
  case "$1" in
    --no-replace) REPLACE=0; shift ;;
    -h|--help) usage; exit 0 ;;
    -*) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
    *) HAP="$1"; shift ;;
  esac
done
[ -n "$HAP" ] || { o4_err "missing HAP argument"; usage >&2; exit 2; }
[ -f "$HAP" ] || { o4_err "HAP not found: $HAP"; exit 3; }
o4_require_tools

target="$(o4_hdc_target)" || exit 6
flags=()
[ "$REPLACE" -eq 1 ] && flags+=(-r)

echo "installing $(basename "$HAP") on $target" >&2
set +e
out="$(o4_hdc "$target" install "${flags[@]}" "$HAP" 2>&1)"
rc=$?
set -e
printf '%s\n' "$out"
if [ "$rc" -ne 0 ] || ! printf '%s' "$out" | grep -qi 'install bundle successfully'; then
  o4_err "install failed (hdc rc=$rc)"
  exit 7
fi
echo "install_ok target=$target hap=$(basename "$HAP") sha256=$(o4_sha256 "$HAP")"
