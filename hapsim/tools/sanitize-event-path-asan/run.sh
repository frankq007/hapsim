#!/bin/sh
# Memory-safety check for native/runtime-shim/runtime_shim.c's
# sanitize_event_path, independent of the acceptance gates.
#
# The three functions under test are extracted from the source by symbol
# (awk brace matching), never copied.  A fixed harness then calls them with
# exact-size malloc buffers (ASAN watches the edge) for cap=0..8 and cap=80.
# Exit 0 means ASAN/UBSan saw no out-of-bounds write and the cap rules held.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
src=$root/native/runtime-shim/runtime_shim.c
[ -f "$src" ] || { echo "missing $src" >&2; exit 2; }

cc=${CC:-}
if [ -z "$cc" ]; then
    for cand in gcc cc clang; do
        if command -v "$cand" >/dev/null 2>&1; then
            cc=$cand
            break
        fi
    done
fi
[ -n "$cc" ] || { echo "no C compiler found (set CC)" >&2; exit 2; }

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-sanitize-asan.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# Print one function starting at its signature line and ending at the closing
# brace in column 1's depth.  Braces inside these three functions appear only
# as real block delimiters.
extract() {
    awk -v sig="$1" '
        index($0, sig) == 1 { capture = 1 }
        capture {
            print
            for (i = 1; i <= length($0); i++) {
                c = substr($0, i, 1)
                if (c == "{") depth++
                else if (c == "}") depth--
            }
            if (depth > 0) opened = 1
            if (opened && depth == 0) exit
        }
    ' "$src"
}

{
    grep -m1 '^#define EVENT_PATH_MAX ' "$src" \
        || { echo "missing EVENT_PATH_MAX in $src" >&2; exit 1; }
    extract 'static size_t utf8_next('
    extract 'static int event_path_safe('
    extract 'static void sanitize_event_path('
} >"$tmp/extracted.c"

for sig in 'static size_t utf8_next(' 'static int event_path_safe(' \
    'static void sanitize_event_path('; do
    grep -qF "$sig" "$tmp/extracted.c" \
        || { echo "symbol extraction failed: $sig" >&2; exit 1; }
done

printf "#include <stddef.h>\n#include <stdint.h>\n#include <stdio.h>\n#include <stdlib.h>\n#include <string.h>\n" >"$tmp/test.c"
cat "$tmp/extracted.c" "$here/harness.c" >>"$tmp/test.c"
echo "sanitize-event-path-asan: cc=$cc src=$src"
# shellcheck disable=SC2086
"$cc" -g -O1 -fsanitize=address,undefined -fno-omit-frame-pointer \
    -o "$tmp/test" "$tmp/test.c"
ASAN_OPTIONS=detect_leaks=0:abort_on_error=1 "$tmp/test"
