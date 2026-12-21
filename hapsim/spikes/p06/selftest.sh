#!/usr/bin/env bash
# P0.6 acceptance: build the probe, rasterize the frame with the image's
# ArkUI/Rosen/Skia stack, and verify the PNG contents.
#   ./selftest.sh
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
out="$here/out/first-frame.png"

"$here/first-frame.sh" "$out"
python3 -I "$here/check-frame.py" "$out"
