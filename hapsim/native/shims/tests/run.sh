#!/bin/sh
# Host unit test for the portable P5-B semantics core (no image / OHOS SDK).
#
# The same semantics.c is linked into both real shims; this test pins the
# logic that must not depend on the OHOS runtime: handle generations, ref
# ownership, fd dup ownership, bounds/stale/double-release, the broker index,
# local SA dispatch error codes, deterministic identity and the trace filter.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
shims=$(CDPATH= cd -- "$here/.." && pwd)
out=${OUT:-$shims/out/host-tests}
cc=${CC:-cc}

mkdir -p "$out"
# -Wno-format-truncation: glibc sees PATH_MAX-sized buffers feeding a smaller
# field in shim_common.c; the shims themselves build against musl, where this
# diagnostic does not fire.  It is unrelated to the semantics under test.
"$cc" -std=c11 -O2 -Wall -Wextra -Werror -Wno-format-truncation -pthread \
    -I"$shims" \
    -o "$out/semantics_test" "$shims/semantics.c" "$shims/shim_common.c" \
    "$here/semantics_test.c" -ldl

"$out/semantics_test"
