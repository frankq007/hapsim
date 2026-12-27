#!/bin/sh
# Build the P8-E kit mock abc from the committed ArkTS sources.
#
#   build.sh [OUT [BUNDLE [MODULE]]] [--no-verify]
#
#     OUT     default: .work/sysroot/system/framework/hapsim-p8-mocks.abc
#     BUNDLE  default: com.hapsim.p6complex  (the committed complex HAP's bundle)
#     MODULE  default: entry                 (module.json's module name)
#
# The output is a *merged* abc with two module records:
#
#   <bundle>/<module>/ets/mocks/mockhilog
#   <bundle>/<module>/ets/mocks/mockrouter
#
# es2abc consumes the filesInfo line format
#   <source path>;<record name>;esm;<sourcePath>;<package name>
# through an @file argument under --merge-abc.  The record name is written
# with slashes; the compiler stores it dot-separated, and the runtime's ohm
# URL @bundle:<bundle>/<module>/ets/mocks/<name> normalizes to the same key.
# The output is deterministic and path-independent: only the absolute input
# path changes between checkouts, and that is not part of the abc (the
# recorded source name is the relative sourcePath field).
#
# Reproducibility: arkts/mocks/mockkits.sha256 is the committed sha256 of each
# canonical build, keyed by <bundle>/<module> (the record names, and therefore
# the abc bytes, embed the bundle and module).  Every build that is not
# --no-verify rebuilds the abc and refuses to continue when that key's sha
# does not match or the key is absent, so the gate never trusts a stale or
# hand-made abc.  The abc itself is a build artifact and is never committed.
# --no-verify exists only for the mutation drills, which deliberately change a
# mock.
#
# Sidecar format (one canonical build per line, keys unique):
#
#   <sha256>  <bundle>/<module>
#
# The first release (P8-E) carried a single unkeyed line; P8-F made the key
# explicit so the components bundle (com.hapsim.p6components/entry) is
# sha-checked by exactly the same mechanism as the complex bundle.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH= cd -- "$here/../.." && pwd)
es2abc=${ES2ABC:-/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/ets-loader/bin/ark/build/bin/es2abc}
api=${HAPSIM_API:-26}

out=$root/.work/sysroot/system/framework/hapsim-p8-mocks.abc
bundle=com.hapsim.p6complex
module=entry
verify=1
positional=0
for arg in "$@"; do
    case "$arg" in
        --no-verify) verify=0 ;;
        *)
            positional=$((positional + 1))
            case $positional in
                1) out=$arg ;;
                2) bundle=$arg ;;
                3) module=$arg ;;
                *) echo "build-mocks: too many arguments" >&2; exit 2 ;;
            esac
            ;;
    esac
done

[ -x "$es2abc" ] || {
    echo "build-mocks: es2abc not found at $es2abc (set ES2ABC)" >&2
    exit 2
}
for src in mockhilog mockrouter; do
    [ -f "$here/$src.ts" ] || {
        echo "build-mocks: source not found: $here/$src.ts" >&2
        exit 2
    }
done

mkdir -p "$(dirname "$out")"
tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-mocks.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
# Absolute input path (es2abc reads it) but a relative recorded source name,
# so the abc bytes do not depend on where the repo is checked out.
{
    printf '%s;%s/%s/ets/mocks/mockhilog;esm;mocks/mockhilog.ts;mockpkg\n' \
        "$here/mockhilog.ts" "$bundle" "$module"
    printf '%s;%s/%s/ets/mocks/mockrouter;esm;mocks/mockrouter.ts;mockpkg\n' \
        "$here/mockrouter.ts" "$bundle" "$module"
} >"$tmp/filesInfo.txt"
# The @file form is what makes es2abc read the filesInfo list instead of
# parsing it as source.
"$es2abc" --merge-abc --target-api-version "$api" --output "$out" \
    "@$tmp/filesInfo.txt" >/dev/null

head -c 5 "$out" | grep -q PANDA || {
    echo "build-mocks: output is not a panda abc: $out" >&2
    exit 1
}

if [ "$verify" = 1 ]; then
    sidecar=$here/mockkits.sha256
    [ -f "$sidecar" ] || {
        echo "build-mocks: sidecar not found: $sidecar" >&2
        echo "  the canonical build's sha256 must be committed next to it" >&2
        exit 1
    }
    want=$(awk -v key="$bundle/$module" 'NF >= 2 && $2 == key { print $1; exit }' \
        "$sidecar")
    if [ -z "$want" ]; then
        echo "build-mocks: no sha256 sidecar entry for $bundle/$module" >&2
        echo "  add '<sha256>  $bundle/$module' to $sidecar" >&2
        exit 1
    fi
    got=$(sha256sum "$out" | awk '{ print $1 }')
    if [ "$want" != "$got" ]; then
        echo "build-mocks: sha256 mismatch (mock-abc-drift) for $bundle/$module" >&2
        echo "  expected $want" >&2
        echo "  observed $got" >&2
        echo "  rebuild the canonical mock abc and update arkts/mocks/mockkits.sha256" >&2
        exit 1
    fi
    echo "build-mocks: sha256 ok $got key=$bundle/$module"
fi
echo "built $out"
