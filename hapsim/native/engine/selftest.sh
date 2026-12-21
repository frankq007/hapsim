#!/bin/sh
# Engine self-test: config check, instance tree, param seeding, lock, errors.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
out=$here/out
engine=$out/hapsim_engine
tmp=$out/selftest
status=0

"$here/build.sh" >/dev/null
rm -rf "$tmp"
mkdir -p "$tmp"

fail() {
    echo "FAIL: $*" >&2
    status=1
}
expect_ok() {
    if ! "$engine" "$@" >"$out/log.txt" 2>&1; then
        cat "$out/log.txt" >&2
        fail "$*: expected success"
        return
    fi
    grep -q 'HAPSIM-ENGINE-CONFIG-OK' "$out/log.txt" || fail "$*: missing OK marker"
    echo "ok: $*"
}
expect_fail() {
    set +e
    "$engine" "$@" >"$out/log.txt" 2>&1
    code=$?
    set -e
    if [ "$code" -eq 0 ]; then
        fail "$*: expected a failure"
        return
    fi
    [ "$code" -eq 2 ] || fail "$*: expected exit 2, got $code"
    echo "ok: $*"
}

expect_ok "$here/tests/launcher.conf" --check
grep -q 'engine: ability_lib /opt/hapsim/host/lib64/platformsdk/libruntime.z.so:/opt/hapsim/host/lib64/platformsdk/libabilityms.z.so' "$out/log.txt" \
    || fail "ability_lib continuation was not joined"

grep -v '^main_function' "$here/tests/launcher.conf" >"$tmp/missing.conf"
expect_fail "$tmp/missing.conf" --check
grep -q "missing required key 'main_function'" "$out/log.txt" || fail "missing key message"

sed 's|${H}|${NOPE}|' "$here/tests/launcher.conf" >"$tmp/unknown-var.conf"
expect_fail "$tmp/unknown-var.conf" --check
grep -q "unknown variable 'NOPE'" "$out/log.txt" || fail "unknown variable message"

# Instance tree + params: point the fixture at the selftest scratch area.
sed -e "s|/tmp/hapsim-run|$tmp/run|" \
    -e "s|/opt/hapsim/sysroot|$tmp/sysroot|" \
    -e "s|/opt/hapsim/host|$tmp/host|" \
    "$here/tests/launcher.conf" >"$tmp/live.conf"
mkdir -p "$tmp/sysroot/system/etc/param"
printf 'const.product.devicetype=phone\nconst.hapsim=0\n' \
    >"$tmp/sysroot/system/etc/param/system.para"

if ! "$engine" "$tmp/live.conf" --bundle com.example --headless >"$out/log.txt" 2>&1; then
    cat "$out/log.txt" >&2
    fail "live run failed"
else
    grep -q 'HAPSIM-ENGINE-READY instance=selftest' "$out/log.txt" || fail "no READY marker"
    dir=$tmp/run/selftest
    for sub in data/param data/app data/bundles cache files storage/emulated/0 mnt/expand; do
        [ -d "$dir/$sub" ] || fail "missing instance dir $sub"
    done
    [ -L "$dir/sdcard" ] || fail "sdcard is not a symlink"
    [ -S "$dir/control.sock" ] || fail "control.sock is not a socket"
    grep -qx 'const.hapsim=1' "$dir/data/param/persist.para" || fail "conf param did not override param_file"
    grep -qx 'const.product.devicetype=phone' "$dir/data/param/persist.para" || fail "param_file was not seeded"
    echo "ok: instance tree and param seeding"
fi

# A live lock must refuse the second engine.  The lock is an flock, so hold
# it from another process for the duration of the engine run.
touch "$tmp/run/selftest/.lock"
set +e
flock "$tmp/run/selftest/.lock" "$engine" "$tmp/live.conf" >"$out/log.txt" 2>&1
code=$?
set -e
if [ "$code" -eq 2 ] && grep -q 'already running' "$out/log.txt"; then
    echo "ok: live lock is refused"
else
    fail "live lock: expected exit 2 with 'already running', got $code"
fi

[ "$status" -eq 0 ] && echo "HAPSIM-ENGINE-SELFTEST-OK"
exit "$status"
