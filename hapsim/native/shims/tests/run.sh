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
#
# ipc_single.c is linked in as well: it is portable C apart from the mangled
# export names, so the host test can call the hand-written Broker/Append wrappers
# and pin their *wiring* (record only on a successful real Register, remove on
# Unregister, false on a failed local merge).  The fake libraries below stand in
# for the real libipc_single.z.so / libutils.z.so and are reached through the
# same resolver + LD_LIBRARY_PATH path the shim uses on the image.
"$cc" -std=c11 -O2 -Wall -Wextra -Werror -Wno-format-truncation -pthread \
    -I"$shims" \
    -o "$out/semantics_test" "$shims/semantics.c" "$shims/shim_common.c" \
    "$shims/ipc_single.c" "$here/semantics_test.c" -ldl

fake=$out/fake-lib
mkdir -p "$fake"
"$cc" -std=c11 -O2 -Wall -Wextra -Werror -fPIC -shared \
    -Wl,-soname,libipc_single.z.so -o "$fake/libipc_single.z.so" "$here/fake_ipc.c"
"$cc" -std=c11 -O2 -Wall -Wextra -Werror -fPIC -shared \
    -Wl,-soname,libutils.z.so -o "$fake/libutils.z.so" "$here/fake_utils.c"

LD_LIBRARY_PATH="$fake" "$out/semantics_test"

# The runtime shim's ETSSTDLIB path line goes through the shared event
# sanitizer (native/engine/event_sanitize.c).  This host test drives that
# helper directly (the standalone shim needs the OHOS runtime); the real
# end-to-end ETSSTDLIB line is covered by native/engine/selftest.sh, which
# compiles the actual runtime_shim.c into the host engine.  Pin here that
# space/"="/CR/LF cannot forge a field or a line.
"$cc" -std=c11 -O2 -Wall -Wextra -Werror \
    -I"$shims/../engine" \
    -o "$out/sanitize_test" "$shims/../engine/event_sanitize.c" \
    "$here/sanitize_test.c"
"$out/sanitize_test"
