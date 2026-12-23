#!/usr/bin/env bash
# Collect one evidence set from the running demo app: UITree, screenshot,
# hilog snippet, verification results and SHA-256 sums.
#
# Not called by any gate.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=common.sh
. "$HERE/common.sh"
o4_defaults

usage() {
  cat <<'EOF'
Usage: collect.sh [options]

Options:
  --out <dir>        evidence directory (default $O4_EVIDENCE_DIR)
  --state <s>        assert UITree state: initial or clicked
  --skip-screenshot  do not capture a PNG
  --skip-hilog       do not capture a hilog snippet
  --allow-empty-hilog  accept a hilog snippet without HAPSIM_O4 lines
  -h, --help         show this help

The pixel check samples the o4_swatch rectangle and a background point derived
from the UITree bounds, so it does not hard-code device coordinates.

Exit codes: 0 evidence + checks passed; 2 usage; 6 no single hdc target; 7/8
from dump.sh/screenshot.sh; 9 verification failed.
EOF
}

OUT="${O4_EVIDENCE_DIR}"
STATE=""
SKIP_SHOT=0
SKIP_HILOG=0
ALLOW_EMPTY=0
while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT="${2:?}"; shift 2 ;;
    --state) STATE="${2:?}"; shift 2 ;;
    --skip-screenshot) SKIP_SHOT=1; shift ;;
    --skip-hilog) SKIP_HILOG=1; shift ;;
    --allow-empty-hilog) ALLOW_EMPTY=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done
case "$STATE" in ""|initial|clicked) ;; *) echo "invalid --state: $STATE" >&2; exit 2 ;; esac
o4_require_tools
target="$(o4_hdc_target)" || exit 6

mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
UITREE="$OUT/uitree.json"
SHOT="$OUT/screenshot.png"
HILOG="$OUT/hilog.txt"

O4_HDC="$O4_HDC" "$HERE/dump.sh" --bundle "$O4_BUNDLE" "$UITREE"
if [ "$SKIP_SHOT" -eq 0 ]; then
  O4_HDC="$O4_HDC" "$HERE/screenshot.sh" "$SHOT"
fi
if [ "$SKIP_HILOG" -eq 0 ]; then
  set +e
  o4_hdc "$target" shell "hilog -x -T HAPSIM_O4" > "$HILOG" 2>&1
  rc=$?
  set -e
  if [ "$rc" -ne 0 ] || [ ! -s "$HILOG" ]; then
    o4_err "hilog capture failed (rc=$rc)"
    exit 7
  fi
  if [ "$ALLOW_EMPTY" -eq 0 ] && ! grep -q 'HAPSIM_O4' "$HILOG"; then
    o4_err "hilog has no HAPSIM_O4 lines; launch the app first"
    exit 7
  fi
fi

python3 -I "$HERE/verify_uitree.py" "$UITREE" --canon > "$OUT/uitree-canon.txt"
if [ -n "$STATE" ]; then
  python3 -I "$HERE/verify_uitree.py" "$UITREE" --canon --state "$STATE" >> "$OUT/uitree-canon.txt"
fi

if [ -f "$SHOT" ]; then
  read -r sx0 sy0 sx1 sy1 < <(python3 -I "$HERE/verify_uitree.py" "$UITREE" --bounds o4_swatch)
  read -r cx cy < <(python3 -I "$HERE/verify_uitree.py" "$UITREE" --center o4_swatch)
  # A point in the Column's left padding, vertically inside the swatch band.
  bx=$(( sx0 / 2 ))
  by=$cy
  python3 -I "$HERE/png_sample.py" "$SHOT" \
    --sample "swatch:$cx,$cy" --sample "bg:$bx,$by" \
    --rect "swatchmean:$sx0,$sy0,$sx1,$sy1" \
    --expect swatch=FF3366 --expect bg=F2F4F8 --expect swatchmean=FF3366 \
    --tolerance 2 > "$OUT/pixel-check.txt"
  cat "$OUT/pixel-check.txt"
fi

(
  cd "$OUT"
  : > SHA256SUMS
  for f in uitree.json uitree-canon.txt screenshot.png hilog.txt pixel-check.txt; do
    [ -f "$f" ] && sha256sum "$f" >> SHA256SUMS
  done
)
echo "evidence_dir=$OUT"
cat "$OUT/SHA256SUMS"
