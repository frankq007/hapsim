#!/usr/bin/env bash
# Run a HAP (directory or .hap zip) on the image's ArkTS runtime.
#   ./run-hap.sh <hap-dir|app.hap> [hap_host options]
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=env.sh
source "$here/env.sh"

if [[ $# -lt 1 ]]; then
  echo "usage: $0 <hap-dir|app.hap> [hap_host options]" >&2
  exit 2
fi

target="$1"
shift
if [[ -f "$target" && "$target" == *.hap ]]; then
  tmp="$(mktemp -d "${TMPDIR:-/tmp}/hapsim-hap.XXXXXX")"
  trap 'rm -rf "$tmp"' EXIT
  unzip -q "$target" -d "$tmp"
  target="$tmp"
fi

hapsim_exec "$here/out/hap_host" "$target" "$@"
