#!/usr/bin/env bash
# Run an .abc with the image's ArkTS runtime.
#   ./run.sh file.abc [entry]
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=env.sh
source "$here/env.sh"

hapsim_exec "$here/out/arkvm_host" "$@"
