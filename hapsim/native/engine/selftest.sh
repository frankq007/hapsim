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

# --check prints the merged parameter table without touching the instance, so
# precedence is observable even though the engine no longer writes persist.
expect_ok "$tmp/live.conf" --check
grep -qx 'HAPSIM-ENGINE-PARAM const.product.devicetype=phone' "$out/log.txt" \
    || fail "--check did not apply param_file"
grep -qx 'HAPSIM-ENGINE-PARAM const.hapsim=1' "$out/log.txt" \
    || fail "conf param did not override param_file in --check"
grep -qx 'HAPSIM-ENGINE-PARAM const.hapsim.instance=selftest' "$out/log.txt" \
    || fail "--check did not apply the conf params"
grep -q 'HAPSIM-ENGINE-CONFIG-OK .* merged=[1-9]' "$out/log.txt" \
    || fail "--check did not report the merged param count"
echo "ok: --check merged parameter table"

# The host build is a stub: it creates the instance but starts nothing, so it
# must exit 2 and label the run as a failed start (never READY).  Pre-create an
# empty .lock: the probe may leave one behind, and the engine must still be
# able to acquire, truncate and write its pid into it.
mkdir -p "$tmp/run/selftest"
: >"$tmp/run/selftest/.lock"
set +e
"$engine" "$tmp/live.conf" --bundle com.example --headless >"$out/log.txt" 2>&1
live_code=$?
set -e
if [ "$live_code" -ne 2 ]; then
    cat "$out/log.txt" >&2
    fail "stub live run: expected exit 2, got $live_code"
else
    grep -q 'HAPSIM-ENGINE-START-FAILED instance=selftest .*runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub' \
        "$out/log.txt" || fail "no stub START-FAILED marker"
    if grep -q 'HAPSIM-ENGINE-READY' "$out/log.txt"; then
        fail "the stub start path emitted READY"
    fi
    dir=$tmp/run/selftest
    for sub in data/param data/app data/bundles cache files storage/emulated/0 mnt/expand \
               data/storage/el1/bundle data/storage/el2/base; do
        [ -d "$dir/$sub" ] || fail "missing instance dir $sub"
    done
    [ -L "$dir/sdcard" ] || fail "sdcard is not a symlink"
    [ "$(readlink "$dir/sdcard")" = "$dir/storage/emulated/0" ] \
        || fail "sdcard target is not absolute: $(readlink "$dir/sdcard")"
    [ ! -L "$dir/storage/emulated/0" ] || fail "storage/emulated/0 is itself a symlink"
    [ -d "$dir/storage/emulated/0" ] || fail "storage/emulated/0 is not a directory"
    [ -S "$dir/control.sock" ] || fail "control.sock is not a socket"
    # The engine acquired the lock over the pre-existing empty file and wrote
    # its pid.  The sandbox is user-private.
    [ -s "$dir/.lock" ] || fail "engine did not write its pid into the lock"
    [ "$(stat -c %a "$dir")" = 700 ] || fail "instance dir is not 0700"
    [ "$(stat -c %a "$tmp/run")" = 700 ] || fail "run/ is not 0700"
    [ "$(stat -c %a "$tmp")" = 700 ] || fail "data root is not 0700"
    [ "$(stat -c %a "$dir/.lock")" = 600 ] || fail ".lock is not 0600"
    [ "$(stat -c %a "$dir/control.sock")" = 600 ] || fail "control.sock is not 0600"
    # persist.para is user state: the merged/derived set is not written back.
    [ ! -e "$dir/data/param/persist.para" ] || fail "fresh run wrote persist.para"
    echo "ok: instance tree and param seeding"
fi

# User values in persist.para are the highest layer and must survive a run.
user_persist=$(printf 'hapsim.userKey=user\nconst.product.devicetype=watch\nconst.product.model=Persisted Model')
printf '%s\n' "$user_persist" >"$tmp/run/selftest/data/param/persist.para"

# --check must show persist.para winning over both the conf param and
# param_file, and must not write anything back.
expect_ok "$tmp/live.conf" --check
grep -qx 'HAPSIM-ENGINE-PARAM hapsim.userKey=user' "$out/log.txt" \
    || fail "persist.para user key was not applied in --check"
grep -qx 'HAPSIM-ENGINE-PARAM const.product.devicetype=watch' "$out/log.txt" \
    || fail "persist.para did not win over param_file in --check"
grep -qx 'HAPSIM-ENGINE-PARAM const.product.model=Persisted Model' "$out/log.txt" \
    || fail "persist.para did not win over the conf model in --check"

set +e
"$engine" "$tmp/live.conf" --bundle com.example --headless >"$out/log.txt" 2>&1
persist_code=$?
set -e
if [ "$persist_code" -ne 2 ]; then
    cat "$out/log.txt" >&2
    fail "persist run: expected exit 2, got $persist_code"
fi
grep -qx 'engine: param hapsim.userKey=user' "$out/log.txt" \
    || fail "persist.para user key was not applied"
grep -qx 'engine: param const.product.devicetype=watch' "$out/log.txt" \
    || fail "persist.para did not win over param_file"
grep -qx 'engine: param const.product.model=Persisted Model' "$out/log.txt" \
    || fail "persist.para did not win over the conf model"
[ "$(cat "$tmp/run/selftest/data/param/persist.para")" = "$user_persist" ] \
    || fail "the engine rewrote persist.para"
if grep -q '^const.hapsim.instance=' "$tmp/run/selftest/data/param/persist.para"; then
    fail "derived const.hapsim.instance leaked into persist.para"
fi
[ "$(stat -c %a "$tmp/run/selftest/data/param/persist.para")" = 600 ] \
    || fail "persist.para is not 0600"
echo "ok: persist.para is user state and wins"

# A live lock must refuse the second engine.  The lock is an flock, so hold
# it from another process for the duration of the engine run.
touch "$tmp/run/selftest/.lock"
mkdir -p "$tmp/run/selftest/data/app/live-marker"
touch "$tmp/run/selftest/data/app/live-marker/keep"
set +e
flock "$tmp/run/selftest/.lock" "$engine" "$tmp/live.conf" --fresh >"$out/log.txt" 2>&1
code=$?
set -e
if [ "$code" -eq 2 ] && grep -q 'already running' "$out/log.txt"; then
    echo "ok: live lock is refused"
else
    fail "live lock: expected exit 2 with 'already running', got $code"
fi
# --fresh must not delete anything until the engine owns the lock.
[ -e "$tmp/run/selftest/data/app/live-marker/keep" ] \
    || fail "--fresh deleted data of a live instance"
[ "$(cat "$tmp/run/selftest/data/param/persist.para")" = "$user_persist" ] \
    || fail "--fresh corrupted persist.para"

# Optional-symbol warning: build the runtime host engine (no
# HAPSIM_NO_RUNTIME) and a stub ArkVM that exports only the two required
# symbols.  Execute returns void, so without HasPendingException the engine
# cannot see an uncaught bootstrap exception: it still exits 0 and prints
# READY.  That silent success is the documented degradation, but it must be
# visible on stderr and must never leak into the stdout event stream.
cc=${CC:-cc}
rt_engine=$out/hapsim_engine_runtime
"$cc" -std=c11 -O2 -Wall -Wextra -Werror -I"$here" \
    -o "$rt_engine" "$here/conf.c" "$here/launcher.c" -ldl || fail "runtime host engine build"
stub_dir=$tmp/host/lib64/platformsdk
mkdir -p "$stub_dir" "$tmp/sysroot/system/framework"
cat >"$tmp/stub_runtime.c" <<'EOF'
/* Minimal ArkVM stand-in: CreateJSVM + Execute only.  Everything else is
 * deliberately absent so the launcher has to degrade and warn. */
static int dummy_vm;
void *stub_create(const void *option);
void *stub_create(const void *option)
    __asm__("_ZN5panda6JSNApi10CreateJSVMERKNS_13RuntimeOptionE");
void *stub_create(const void *option)
{
    (void)option;
    return &dummy_vm;
}
void stub_exec(void *vm, const unsigned char *buf, int size, const void *filename,
               const void *entry, int needUpdate, void *data);
void stub_exec(void *vm, const unsigned char *buf, int size, const void *filename,
               const void *entry, int needUpdate, void *data)
    __asm__("_ZN5panda6JSNApi7ExecuteEPNS_10ecmascript6EcmaVMEPKhiRKNSt3__h12basic_stringIcNS6_11char_traitsIcEENS6_9allocatorIcEEEESE_bPv");
void stub_exec(void *vm, const unsigned char *buf, int size, const void *filename,
               const void *entry, int needUpdate, void *data)
{
    (void)vm;
    (void)buf;
    (void)size;
    (void)filename;
    (void)entry;
    (void)needUpdate;
    (void)data;
}
EOF
"$cc" -std=c11 -O2 -Wall -Wextra -Werror -shared -fPIC \
    -o "$stub_dir/libark_jsruntime.so" "$tmp/stub_runtime.c" || fail "stub runtime build"
# A panda abc: only the magic and a plausible size matter to the preflight.
printf 'PANDA-stub-bootstrap-payload\n' >"$tmp/sysroot/system/framework/hapsim-bootstrap.abc"

set +e
"$rt_engine" "$tmp/live.conf" --bundle com.example --headless \
    >"$out/warn-stdout.txt" 2>"$out/warn-stderr.txt"
warn_code=$?
set -e
# This is the degradation's premise: a bootstrap that could have thrown still
# reports success.  The test pins it so a future fix (making pending required)
# has to update the documented expectation deliberately.
[ "$warn_code" -eq 0 ] || fail "symbol-warning run: expected exit 0, got $warn_code"
grep -q 'HAPSIM-ENGINE-READY ' "$out/warn-stdout.txt" \
    || fail "symbol-warning run: no READY marker"
grep -qx 'HAPSIM-WARN bootstrap-symbol-missing symbol=pending bootstrap-exception-undetectable' \
    "$out/warn-stderr.txt" || fail "pending warning missing or wrong"
for sym in enable print_ex clear_ex destroy; do
    grep -q "^HAPSIM-WARN bootstrap-symbol-missing symbol=$sym " "$out/warn-stderr.txt" \
        || fail "warning for missing optional symbol $sym"
done
if grep -q 'HAPSIM-WARN' "$out/warn-stdout.txt"; then
    fail "symbol warning leaked into the stdout event stream"
fi
echo "ok: missing optional symbols warn on stderr without failing the run"

[ "$status" -eq 0 ] && echo "HAPSIM-ENGINE-SELFTEST-OK"
exit "$status"
