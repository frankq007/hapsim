#!/bin/sh
# Build the P8-B entry facade script abc.
#
#   build.sh [OUT]
#     OUT   default: .work/sysroot/system/framework/hapsim-p8-facade.abc
#
# This is a *script*, not a module: es2abc runs without --module, and the
# entry host executes it with JSNApi::Execute on the same 1.1 VM before the
# committed HAP's modules.abc record.  The default path uses no facade: the
# file is only ever consumed by tools/p8/entry_host when the entry gate
# passes --hapsim-p8-facade.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH= cd -- "$here/../.." && pwd)
es2abc=${ES2ABC:-/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/ets-loader/bin/ark/build/bin/es2abc}
out=${1:-$root/.work/sysroot/system/framework/hapsim-p8-facade.abc}
api=${HAPSIM_API:-26}

[ -x "$es2abc" ] || {
    echo "p8-facade: es2abc not found at $es2abc (set ES2ABC)" >&2
    exit 2
}
mkdir -p "$(dirname "$out")"
"$es2abc" --target-api-version "$api" --output "$out" "$here/facade.js" >/dev/null

head -c 5 "$out" | grep -q PANDA || {
    echo "p8-facade: output is not a panda abc: $out" >&2
    exit 1
}
echo "built $out"
