#!/usr/bin/env bash
# Verify the emulator images (and optionally the extracted sysroot) against
# spikes/p0/runtime-manifest.json.  Hashing system.img is I/O heavy, so this
# is an explicit gate; env.sh only does the cheap extracted-library check.
#
#   ./verify-runtime.sh [--images DIR] [--sysroot DIR]
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
images="${HAPSIM_IMAGES:-$HOME/.Huawei/Emulator/deployed/phone7}"
sysroot="${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --images) images="$2"; shift 2 ;;
    --sysroot) sysroot="$2"; shift 2 ;;
    *) echo "usage: $0 [--images DIR] [--sysroot DIR]" >&2; exit 2 ;;
  esac
done

args=(--manifest "$here/runtime-manifest.json" --images "$images")
if [[ -d "$sysroot" ]]; then
  args+=(--sysroot "$sysroot")
else
  echo "note: sysroot not extracted at $sysroot; checking images only" >&2
fi

python3 -I "$root/tools/image/extract_sysroot.py" verify "${args[@]}"
