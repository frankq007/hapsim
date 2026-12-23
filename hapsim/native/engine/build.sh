#!/bin/sh
# Build the host engine: config check + instance tree + param seeding.
# The runtime-loading build is build-ohos.sh.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
cc=${CC:-cc}
out=${OUT:-$here/out}

mkdir -p "$out"
"$cc" -std=c11 -O2 -Wall -Wextra -Werror -DHAPSIM_NO_RUNTIME \
    -I"$here" -o "$out/hapsim_engine" "$here/conf.c" "$here/launcher.c" \
    "$here/event_sanitize.c"
echo "built $out/hapsim_engine"
