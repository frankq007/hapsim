#!/bin/sh
# Compile arkts/bootstrap/bootstrap.js into the sysroot's framework dir.
#   build.sh [OUT]     default: .work/sysroot/system/framework/hapsim-bootstrap.abc
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH= cd -- "$here/../.." && pwd)
es2abc=${ES2ABC:-/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/ets-loader/bin/ark/build/bin/es2abc}
out=${1:-$root/.work/sysroot/system/framework/hapsim-bootstrap.abc}

if [ ! -x "$es2abc" ]; then
    echo "bootstrap: es2abc not found at $es2abc (set ES2ABC)" >&2
    exit 2
fi

mkdir -p "$(dirname "$out")"
"$es2abc" --output "$out" "$here/bootstrap.js" >/dev/null
echo "built $out"
