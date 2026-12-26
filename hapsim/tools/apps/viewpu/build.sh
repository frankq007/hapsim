#!/usr/bin/env bash
# Build the P8-D ViewPU semantics fixture HAP (unsigned).
#
# The fixture is committed exactly like tools/apps/complex: ArTS source plus a
# reproducible build script, and the P8-D gate runs only the committed HAP
# artifact (dist/entry-default-unsigned.hap), never a hand-authored stand-in.
# Host execution (hapsim run --entry-ohm) needs no signature, so this script
# stops after hvigor's unsigned package step.
#
# Usage:
#   ./build.sh            build + copy dist/entry-default-unsigned.hap (+.sha256)
#   ./build.sh --no-build reuse entry/build/.../entry-default-unsigned.hap
#
# Environment overrides:
#   O4_CLT_ROOT      command-line-tools root      (default /opt/command-line-tools)
#   O4_SDK_HOME      SDK root                     (default $O4_CLT_ROOT/sdk)
#   O4_NODE_HOME     bundled node                 (default $O4_CLT_ROOT/tool/node)
#   O4_BUILD_MODE    hvigor buildMode             (default debug)
#
# Provenance of the committed artifact: run this script on the SDK above; the
# only source inputs are this directory's AppScope/entry trees.  The gate
# verifies the committed .hap against its .sha256 sidecar.
set -euo pipefail

APP_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT_DIR="$APP_DIR/dist"
DO_BUILD=1
BUILD_MODE="${O4_BUILD_MODE:-debug}"

while [ $# -gt 0 ]; do
  case "$1" in
    --no-build) DO_BUILD=0; shift ;;
    -h|--help) sed -n '2,22p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

O4_CLT_ROOT="${O4_CLT_ROOT:-/opt/command-line-tools}"
O4_SDK_HOME="${O4_SDK_HOME:-$O4_CLT_ROOT/sdk}"
O4_NODE_HOME="${O4_NODE_HOME:-$O4_CLT_ROOT/tool/node}"
HVIGORW="$O4_CLT_ROOT/bin/hvigorw"

for p in "$HVIGORW" "$O4_SDK_HOME" "$O4_NODE_HOME"; do
  [ -e "$p" ] || { echo "missing required path: $p" >&2; exit 3; }
done

mkdir -p "$OUT_DIR"
LOG="$OUT_DIR/build.log"

if [ "$DO_BUILD" -eq 1 ]; then
  echo "== hvigor assembleHap (mode=$BUILD_MODE)"
  (
    export DEVECO_SDK_HOME="$O4_SDK_HOME"
    export DEVECO_NODE_HOME="$O4_NODE_HOME"
    cd "$APP_DIR"
    "$HVIGORW" assembleHap --mode module -p product=default \
      -p "buildMode=$BUILD_MODE" --no-daemon
  ) 2>&1 | tee "$LOG"
  rc=${PIPESTATUS[0]}
  [ "$rc" -eq 0 ] || { echo "hvigor failed rc=$rc (log: $LOG)" >&2; exit 3; }
fi

UNSIGNED="$APP_DIR/entry/build/default/outputs/default/entry-default-unsigned.hap"
[ -f "$UNSIGNED" ] || { echo "unsigned HAP not found: $UNSIGNED" >&2; exit 3; }

cp "$UNSIGNED" "$OUT_DIR/entry-default-unsigned.hap"
sha=$(sha256sum "$OUT_DIR/entry-default-unsigned.hap" | awk '{print $1}')
size=$(stat -c %s "$OUT_DIR/entry-default-unsigned.hap")
printf '%s  %s\n' "$sha" "entry-default-unsigned.hap" \
  > "$OUT_DIR/entry-default-unsigned.hap.sha256"
echo "unsigned HAP: $OUT_DIR/entry-default-unsigned.hap ($size bytes)"
echo "sha256: $sha"
