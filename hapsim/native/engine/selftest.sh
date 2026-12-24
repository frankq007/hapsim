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
# The CLI creates a missing data root 0700; the fixture mirrors that.  The
# engine no longer tightens a pre-existing data root/run.
chmod 700 "$tmp"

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

# P4 resolves the entry keys for real: an empty value is a config error too,
# with the same exit 2 / config-error as a missing key.
sed 's/^main_module.*/main_module   =/' "$here/tests/launcher.conf" \
    >"$tmp/empty-main-module.conf"
expect_fail "$tmp/empty-main-module.conf" --check
grep -q 'main_module: must not be empty' "$out/log.txt" \
    || fail "empty main_module message"
sed 's/^main_function.*/main_function =/' "$here/tests/launcher.conf" \
    >"$tmp/empty-main-function.conf"
expect_fail "$tmp/empty-main-function.conf" --check
grep -q 'main_function: must not be empty' "$out/log.txt" \
    || fail "empty main_function message"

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
# The CLI creates run/ 0700; the engine must not be what makes it private.
chmod 700 "$tmp/run"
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

# An existing data root and run/ keep their modes: only directories the engine
# creates are 0700.  (The CLI owns the dedicated-data-root contract; a user's
# chosen mode on a dedicated layout must survive a run.)
chmod 750 "$tmp" "$tmp/run"
set +e
"$engine" "$tmp/live.conf" --bundle com.example --headless >"$out/log.txt" 2>&1
set -e
[ "$(stat -c %a "$tmp")" = 750 ] || fail "engine chmodded an existing data root"
[ "$(stat -c %a "$tmp/run")" = 750 ] || fail "engine chmodded an existing run/"
chmod 700 "$tmp" "$tmp/run"
echo "ok: existing data root/run modes are preserved"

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

# Optional-symbol paths: build the runtime host engine (no
# HAPSIM_NO_RUNTIME) and stub ArkVMs.  The default stub exports only the two
# required symbols; a second build also exports HasPendingException so the
# healthy path stays verified.
cc=${CC:-cc}
rt_engine=$out/hapsim_engine_runtime
"$cc" -std=c11 -O2 -Wall -Wextra -Werror -I"$here" -I"$here/../framesink" \
    -o "$rt_engine" "$here/conf.c" "$here/launcher.c" \
    "$here/event_sanitize.c" \
    "$here/../runtime-shim/runtime_shim.c" \
    "$here/../framesink/framesink.c" "$here/../framesink/sha256.c" \
    -ldl || fail "runtime host engine build"
stub_dir=$tmp/host/lib64/platformsdk
mkdir -p "$stub_dir" "$tmp/sysroot/system/framework"
"$cc" -std=c11 -O2 -Wall -Wextra -Werror -shared -fPIC \
    -o "$stub_dir/libark_jsruntime.so" "$here/tests/stub_runtime.c" \
    || fail "stub runtime build"
# A panda abc: only the magic and a plausible size matter to the preflight.
printf 'PANDA-stub-bootstrap-payload\n' >"$tmp/sysroot/system/framework/hapsim-bootstrap.abc"

# Run the runtime engine with a real fd 3 status channel (a FIFO plus a
# background reader).  Sets run_code and the run_stdout/run_stderr/run_status
# paths, so the fd 3 terminal state is assertable like the CLI sees it.
run_runtime() {
    prefix=$1
    shift
    fifo=$out/$prefix.pipe
    rm -f "$fifo" "$out/$prefix.status"
    mkfifo "$fifo"
    cat "$fifo" >"$out/$prefix.status" &
    reader=$!
    set +e
    "$rt_engine" "$@" >"$out/$prefix.stdout" 2>"$out/$prefix.stderr" 3>"$fifo"
    run_code=$?
    set -e
    wait "$reader" || true
    rm -f "$fifo"
    run_stdout=$out/$prefix.stdout
    run_stderr=$out/$prefix.stderr
    run_status=$out/$prefix.status
}

# Missing pending means the engine cannot prove the bootstrap succeeded: it
# must degrade explicitly (exit 0 is only "the process ended normally"), never
# print BOOTSTRAP-OK, and never write reason=ok.
run_runtime warn "$tmp/live.conf" --bundle com.example --headless
[ "$run_code" -eq 0 ] || fail "symbol-warning run: expected exit 0, got $run_code"
grep -q '^status runtime=arkvm appStarted=false bootstrapOnly=true reason=bootstrap-unverified$' \
    "$run_status" || fail "symbol-warning run: fd 3 did not report reason=bootstrap-unverified"
if grep -q 'reason=ok' "$run_status"; then
    fail "symbol-warning run: fd 3 reported reason=ok without HasPendingException"
fi
grep -q 'HAPSIM-ENGINE-READY ' "$run_stdout" \
    || fail "symbol-warning run: no READY marker"
if grep -q 'HAPSIM-BOOTSTRAP-OK' "$run_stdout"; then
    fail "symbol-warning run: claimed BOOTSTRAP-OK without an exception check"
fi
# Every missing optional symbol has one fixed consequence string.  Match each
# whole line: a prefix match would stay green if the engine stopped naming the
# right degradation (e.g. symbol=destroy vm-not-destroyed -> vm-leak), which is
# exactly the silent-narrowing this warning exists to prevent.  stdout must
# stay free of HAPSIM-WARN (checked below): events are machine-readable.
while IFS='|' read -r sym consequence; do
    [ -n "$sym" ] || continue
    grep -qx "HAPSIM-WARN bootstrap-symbol-missing symbol=$sym $consequence" \
        "$run_stderr" \
        || fail "warning for missing optional symbol $sym (want '$consequence')"
done <<'EOF'
pending|bootstrap-exception-undetectable
enable|uncaught-handler-unregistered
print_ex|exception-details-unavailable
clear_ex|exception-not-cleared
destroy|vm-not-destroyed
EOF
if grep -q 'HAPSIM-WARN' "$run_stdout"; then
    fail "symbol warning leaked into the stdout event stream"
fi
echo "ok: missing pending degrades to bootstrap-unverified, never ok"

# Healthy control: with HasPendingException exported and Execute returning
# true, the verified path must still report ok + BOOTSTRAP-OK.  This pins that
# the degradation did not swallow a genuinely verified bootstrap.
ok_stub_dir=$tmp/host-ok/lib64/platformsdk
mkdir -p "$ok_stub_dir"
"$cc" -std=c11 -O2 -Wall -Wextra -Werror -shared -fPIC -DHAPSIM_STUB_HAS_PENDING \
    -o "$ok_stub_dir/libark_jsruntime.so" "$here/tests/stub_runtime.c" \
    || fail "pending stub runtime build"
sed "s|$tmp/host|$tmp/host-ok|g" "$tmp/live.conf" >"$tmp/live-ok.conf"
trace=$tmp/trace.txt
HAPSIM_STUB_TRACE_FILE=$trace run_runtime ok "$tmp/live-ok.conf" --bundle com.example --headless
[ "$run_code" -eq 0 ] || fail "healthy run: expected exit 0, got $run_code"
grep -qx 'status runtime=arkvm appStarted=false bootstrapOnly=true reason=ok' \
    "$run_status" || fail "healthy run: fd 3 did not report reason=ok"
grep -q 'HAPSIM-BOOTSTRAP-OK instance=selftest' "$run_stdout" \
    || fail "healthy run: no BOOTSTRAP-OK marker"
if grep -q 'symbol=pending' "$run_stderr"; then
    fail "healthy run: warned about pending even though it is exported"
fi

# P4 entry contract: the fake VM records main_module/main_function and the
# Bootstrap argv one element per line.  No want: `--` is the last element and
# a missing --module keeps its slot as an empty string (element count stays
# exact; nothing is dropped or joined).
grep -qx "$(printf 'module\t@bundle:com/hapsim/Bootstrap')" "$trace" \
    || fail "entry trace: main_module did not become @bundle:com/hapsim/Bootstrap"
grep -qx "$(printf 'function\tmain')" "$trace" \
    || fail "entry trace: main_function was not main"
grep -qx "$(printf 'argc\t1')" "$trace" || fail "entry trace: main got more than one argument"
grep -qx "$(printf 'isnew\t0')" "$trace" \
    || fail "entry trace: FunctionRef::Call isNew was not false"
for arg in callargv0 callself callthis; do
    grep -qx "$(printf '%s\tmatch' "$arg")" "$trace" \
        || fail "entry trace: FunctionRef::Call $arg was not the stub's object/array"
done
[ "$(awk -F'\t' '$1 == "argv" { n++ } END { print n + 0 }' "$trace")" -eq 7 ] \
    || fail "entry trace: argv array does not hold 7 elements"
trace_argv=$(awk -F'\t' '$1 == "argv" { print $2 }' "$trace")
expected_argv=$(printf '%s\n' com.example --instance selftest --module '' --headless --)
[ "$trace_argv" = "$expected_argv" ] || {
    printf '%s\n' "$trace_argv" >&2
    fail "entry trace: argv elements/order differ from the contract"
}
echo "ok: entry/argv trace (no want, trailing --, empty module slot)"
unset HAPSIM_STUB_EXEC_RC

# Execute's real return value is bool.  A false return with HasPendingException
# present means the bootstrap failed even without a pending JS exception, and
# must not be reported as ok.
HAPSIM_STUB_EXEC_RC=0
export HAPSIM_STUB_EXEC_RC
run_runtime execfail "$tmp/live-ok.conf" --bundle com.example --headless
unset HAPSIM_STUB_EXEC_RC
[ "$run_code" -eq 1 ] || fail "Execute-failure run: expected exit 1, got $run_code"
grep -qx 'status runtime=arkvm appStarted=false bootstrapOnly=true reason=bootstrap-failed' \
    "$run_status" || fail "Execute-failure run: fd 3 did not report bootstrap-failed"
grep -q 'engine: Execute reported failure ' "$run_stderr" \
    || fail "Execute-failure run: no diagnostic on stderr"
if grep -q 'HAPSIM-BOOTSTRAP-OK' "$run_stdout"; then
    fail "Execute-failure run: claimed BOOTSTRAP-OK after Execute returned false"
fi
echo "ok: healthy pending path stays verified; Execute=false fails"

# P5-D experimental etsstdlib switch, default off: the healthy run above must
# not mention etsstdlib at all.
if grep -q 'ETSSTDLIB' "$run_stderr"; then
    fail "etsstdlib switch leaked into the default path"
fi

# On, with a 1.1-version header: handed to JSNApi::Execute, then bootstrap.
ets_ok=$tmp/ets-ok.abc
printf 'PANDA\000\000\000\001\000\000\000\030\000\000\000' >"$ets_ok"
sed "/^classpath_abc/a etsstdlib_abc = $ets_ok" "$tmp/live-ok.conf" >"$tmp/ets-ok.conf"
HAPSIM_STUB_TRACE_FILE=$trace run_runtime etsok "$tmp/ets-ok.conf" --bundle com.example --headless
[ "$run_code" -eq 0 ] || fail "etsstdlib-ok run: expected exit 0, got $run_code"
grep -qx "HAPSIM-ETSSTDLIB-OK path=$ets_ok" "$run_stderr" \
    || fail "etsstdlib-ok run: no OK marker"
grep -qx 'status runtime=arkvm appStarted=false bootstrapOnly=true reason=ok' \
    "$run_status" || fail "etsstdlib-ok run: bootstrap did not stay verified"
grep -q 'HAPSIM-BOOTSTRAP-OK instance=selftest' "$run_stdout" \
    || fail "etsstdlib-ok run: bootstrap did not run after the stdlib"

# Same switch with a path containing a space and "=": the event line must show
# the sanitized display form (space/"=" -> "_"), so it is exactly one line with
# one fixed `path=` field, never a forged field (e.g. appStarted=true) or a
# second physical line.  This is the end-to-end counterpart of the shims'
# sanitize_test (which drives hapsim_sanitize_event_path directly).
ets_sp="$tmp/fake x appStarted=true.abc"
printf 'PANDA\000\000\000\001\000\000\000\030\000\000\000' >"$ets_sp"
sed "/^classpath_abc/a etsstdlib_abc = $ets_sp" "$tmp/live-ok.conf" >"$tmp/ets-space.conf"
HAPSIM_STUB_TRACE_FILE=$trace run_runtime etssp "$tmp/ets-space.conf" --bundle com.example --headless
[ "$run_code" -eq 0 ] || fail "etsstdlib-space run: expected exit 0, got $run_code"
grep -qx "HAPSIM-ETSSTDLIB-OK path=$tmp/fake_x_appStarted_true.abc" "$run_stderr" \
    || fail "etsstdlib-space run: path was not sanitized into one fixed-field line"
# The raw conf value is echoed by launcher's `engine: etsstdlib_abc` diagnostic
# (line-safe but space-preserving by design); only the machine-readable
# HAPSIM- event line must never carry it raw.
if grep -Eq '^HAPSIM-.*fake x appStarted=true' "$run_stderr"; then
    fail "etsstdlib-space run: raw space/\"=\" path leaked into a HAPSIM- event line"
fi
# The fixture's own name tries to forge `appStarted=true`; the sanitizer turns
# the space and "=" into "_", so this literal must only appear if an event line
# emitted the raw conf path (or another field genuinely forged it).
if grep -Eq '^HAPSIM-.*appStarted=true' "$run_stderr"; then
    fail "etsstdlib-space run: path forged an appStarted field"
fi
[ "$(grep -c '^HAPSIM-ETSSTDLIB' "$run_stderr")" -eq 1 ] \
    || fail "etsstdlib-space run: expected exactly one ETSSTDLIB line"

# Each FAIL branch uses the same space/"=" path shape and pins the whole
# HAPSIM-ETSSTDLIB-FAIL line: a revert of that branch's `path_display` to the
# raw `path` turns exactly that line red (the OK-site mutation is covered
# above).  The sanitized display form is the asserted value; the raw value is
# what the branch must never print.
ets_missing="$tmp/m x=a.abc"   # never created
sed "/^classpath_abc/a etsstdlib_abc = $ets_missing" "$tmp/live-ok.conf" >"$tmp/ets-missing.conf"
run_runtime etsmissing "$tmp/ets-missing.conf" --bundle com.example --headless
[ "$run_code" -eq 2 ] || fail "etsstdlib-missing run: expected exit 2, got $run_code"
grep -qx "HAPSIM-ETSSTDLIB-FAIL reason=missing path=$tmp/m_x_a.abc" "$run_stderr" \
    || fail "etsstdlib-missing run: path was not sanitized into one fixed-field line"

ets_short="$tmp/short x=a.abc"
printf 'SHORT' >"$ets_short"   # < 16 bytes: not a panda file
sed "/^classpath_abc/a etsstdlib_abc = $ets_short" "$tmp/live-ok.conf" >"$tmp/ets-short.conf"
run_runtime etsshort "$tmp/ets-short.conf" --bundle com.example --headless
[ "$run_code" -eq 2 ] || fail "etsstdlib-short run: expected exit 2, got $run_code"
grep -qx "HAPSIM-ETSSTDLIB-FAIL reason=not-panda path=$tmp/short_x_a.abc" "$run_stderr" \
    || fail "etsstdlib-short run: path was not sanitized into one fixed-field line"

# 16-byte header (magic + 1.1-era prefix) whose 4-byte version field is
# 0x00010000: high bits set, so it is refused like the image's static 1.2.
ets_old="$tmp/old 1.2=x.abc"
printf 'PANDA\000\000\000\001\000\000\000\000\000\001\000' >"$ets_old"
sed "/^classpath_abc/a etsstdlib_abc = $ets_old" "$tmp/live-ok.conf" >"$tmp/ets-old.conf"
run_runtime etsold "$tmp/ets-old.conf" --bundle com.example --headless
[ "$run_code" -eq 2 ] || fail "etsstdlib-old run: expected exit 2, got $run_code"
grep -qx "HAPSIM-ETSSTDLIB-FAIL reason=incompatible-version format=0x00010000 runtime=1.1 path=$tmp/old_1.2_x.abc" \
    "$run_stderr" || fail "etsstdlib-old run: path was not sanitized into one fixed-field line"

# A valid 1.1 header, but Execute reports false via the stub's fault hook: the
# branch must fail closed and print the sanitized path.
ets_exec="$tmp/exec x=a.abc"
printf 'PANDA\000\000\000\001\000\000\000\030\000\000\000' >"$ets_exec"
sed "/^classpath_abc/a etsstdlib_abc = $ets_exec" "$tmp/live-ok.conf" >"$tmp/ets-exec.conf"
HAPSIM_STUB_EXEC_RC=0 run_runtime etsexec "$tmp/ets-exec.conf" --bundle com.example --headless
[ "$run_code" -eq 2 ] || fail "etsstdlib-exec run: expected exit 2, got $run_code"
grep -qx "HAPSIM-ETSSTDLIB-FAIL reason=execute-failed path=$tmp/exec_x_a.abc" "$run_stderr" \
    || fail "etsstdlib-exec run: path was not sanitized into one fixed-field line"

# On, with the image's static 1.2 header (0x07000100): refused before
# libpandafile runs, so the engine reports it instead of aborting.
ets_12=$tmp/ets-1.2.abc
printf 'PANDA\000\000\000\001\000\000\000\000\001\000\007' >"$ets_12"
sed "/^classpath_abc/a etsstdlib_abc = $ets_12" "$tmp/live-ok.conf" >"$tmp/ets-1.2.conf"
run_runtime ets12 "$tmp/ets-1.2.conf" --bundle com.example --headless
[ "$run_code" -eq 2 ] || fail "etsstdlib-1.2 run: expected exit 2, got $run_code"
grep -qx "HAPSIM-ETSSTDLIB-FAIL reason=incompatible-version format=0x07000100 runtime=1.1 path=$ets_12" \
    "$run_stderr" || fail "etsstdlib-1.2 run: wrong rejection diagnostic"
grep -qx 'status runtime=arkvm appStarted=false bootstrapOnly=false reason=etsstdlib-unloadable' \
    "$run_status" || fail "etsstdlib-1.2 run: fd 3 did not report etsstdlib-unloadable"
if grep -q 'HAPSIM-BOOTSTRAP-OK' "$run_stdout"; then
    fail "etsstdlib-1.2 run: bootstrap ran despite the unloadable stdlib"
fi
echo "ok: etsstdlib switch is off by default and fails closed when enabled"

# Multiple want triples and an ability: order and element content are a
# verbatim replay of the engine argv, no reordering.
HAPSIM_STUB_TRACE_FILE=$trace run_runtime want3 "$tmp/live-ok.conf" \
    --bundle com.example --module entry --ability Main --headless \
    --ps k1 v1 --pi k2 42 --pb k3 true --psn k4 a,b --pp k5 '{"x":1}'
[ "$run_code" -eq 0 ] || fail "want replay: expected exit 0, got $run_code"
grep -qx "$(printf 'argc\t1')" "$trace" || fail "want replay: main got more than one argument"
grep -qx "$(printf 'isnew\t0')" "$trace" \
    || fail "want replay: FunctionRef::Call isNew was not false"
for arg in callargv0 callself callthis; do
    grep -qx "$(printf '%s\tmatch' "$arg")" "$trace" \
        || fail "want replay: FunctionRef::Call $arg was not the stub's object/array"
done
[ "$(awk -F'\t' '$1 == "argv" { n++ } END { print n + 0 }' "$trace")" -eq 24 ] \
    || fail "want replay: argv array does not hold 24 elements"
trace_argv=$(awk -F'\t' '$1 == "argv" { print $2 }' "$trace")
expected_argv=$(printf '%s\n' com.example --instance selftest --module entry \
    --ability Main --headless -- \
    --ps k1 v1 --pi k2 42 --pb k3 true --psn k4 a,b --pp k5 '{"x":1}')
[ "$trace_argv" = "$expected_argv" ] || {
    printf '%s\n' "$trace_argv" >&2
    fail "want replay: argv elements/order differ from the contract"
}
echo "ok: want triples replay in order (ability/headless/-- preserved)"

# The entry keys are parsed, not copied: changing them changes what the
# runtime asks the VM to instantiate and call.
sed -e 's/^main_module.*/main_module   = com.hapsim.Other/' \
    -e 's/^main_function.*/main_function = boot/' \
    "$tmp/live-ok.conf" >"$tmp/entry-other.conf"
HAPSIM_STUB_TRACE_FILE=$trace run_runtime entryother "$tmp/entry-other.conf" \
    --bundle com.example --headless
[ "$run_code" -eq 0 ] || fail "entry-other: expected exit 0, got $run_code"
grep -qx "$(printf 'module\t@bundle:com/hapsim/Other')" "$trace" \
    || fail "entry-other: main_module was ignored"
grep -qx "$(printf 'function\tboot')" "$trace" \
    || fail "entry-other: main_function was ignored"
echo "ok: main_module/main_function drive the entry lookup"

# Missing module/export and a non-callable export are the same contract:
# bootstrap-entry-missing, exit 2, bootstrapOnly=false, never READY/OK.
for fault in entry_missing entry_not_function; do
    if [ "$fault" = entry_missing ]; then
        HAPSIM_STUB_ENTRY_MISSING=1 HAPSIM_STUB_TRACE_FILE=$trace \
            run_runtime "$fault" "$tmp/live-ok.conf" --bundle com.example --headless
    else
        HAPSIM_STUB_ENTRY_NOT_FUNCTION=1 HAPSIM_STUB_TRACE_FILE=$trace \
            run_runtime "$fault" "$tmp/live-ok.conf" --bundle com.example --headless
    fi
    [ "$run_code" -eq 2 ] || fail "$fault: expected exit 2, got $run_code"
    grep -qx 'status runtime=arkvm appStarted=false bootstrapOnly=false reason=bootstrap-entry-missing' \
        "$run_status" || fail "$fault: wrong fd 3 status"
    if grep -q 'HAPSIM-ENGINE-READY\|HAPSIM-BOOTSTRAP-OK' "$run_stdout"; then
        fail "$fault: a missing entry was reported as success"
    fi
    if grep -q 'reason=ok' "$run_status"; then
        fail "$fault: fd 3 claimed ok"
    fi
    grep -q 'reason=bootstrap-entry-missing' "$run_stdout" \
        || fail "$fault: no START-FAILED event"
done
echo "ok: entry-missing (module or non-function export) is honest"

# Module top-level throw: Execute reports false, a pending exception exists,
# and the named export is no longer resolvable.  Through the public symbols
# this is indistinguishable from a missing record, so the shim's documented
# priority maps it to entry-missing (exit 2, bootstrapOnly=false) — not to
# bootstrap-failed, which requires the export to stay resolvable.  This test
# pins that priority so the docs and README cannot drift back.
HAPSIM_STUB_MODULE_THROW=1 HAPSIM_STUB_TRACE_FILE=$trace \
    run_runtime modthrow "$tmp/live-ok.conf" --bundle com.example --headless
[ "$run_code" -eq 2 ] || fail "module throw: expected exit 2, got $run_code"
grep -qx 'status runtime=arkvm appStarted=false bootstrapOnly=false reason=bootstrap-entry-missing' \
    "$run_status" || fail "module throw: wrong fd 3 status"
if grep -q 'HAPSIM-ENGINE-READY\|HAPSIM-BOOTSTRAP-OK' "$run_stdout"; then
    fail "module throw: an unresolvable entry was reported as success"
fi
if grep -q "$(printf 'argc\t')" "$trace"; then
    fail "module throw: main was called even though the export was unresolved"
fi
echo "ok: module eval failure maps to entry-missing (indistinguishable from missing record)"

# main() raising an uncaught exception: bootstrap-failed, exit 1, and
# bootstrapOnly=true because the entry was actually called.
HAPSIM_STUB_MAIN_THROW=1 HAPSIM_STUB_TRACE_FILE=$trace \
    run_runtime mainthrow "$tmp/live-ok.conf" --bundle com.example --headless
[ "$run_code" -eq 1 ] || fail "main throw: expected exit 1, got $run_code"
grep -qx 'status runtime=arkvm appStarted=false bootstrapOnly=true reason=bootstrap-failed' \
    "$run_status" || fail "main throw: wrong fd 3 status"
if grep -q 'HAPSIM-BOOTSTRAP-OK' "$run_stdout"; then
    fail "main throw: claimed BOOTSTRAP-OK"
fi
grep -q 'engine: uncaught exception ' "$run_stderr" \
    || fail "main throw: no diagnostic on stderr"
grep -qx "$(printf 'argc\t1')" "$trace" \
    && [ "$(awk -F'\t' '$1 == "argv" { n++ } END { print n + 0 }' "$trace")" -eq 7 ] \
    || fail "main throw: main was not reached with the argv array"
echo "ok: main() exception maps to bootstrap-failed exit 1"

# --fresh: not atomic, but never silently half-deleted.  Each subtree is
# reported on the fd 3 status line; a subtree counts as deleted only when it
# is verifiably gone, and any failure refuses to start the bootstrap.
instance=$tmp/run/selftest
mkdir -p "$instance/data/app/fresh-marker" "$instance/data/bundles" \
    "$instance/data/storage/el1/bundle"
touch "$instance/data/app/fresh-marker/keep" \
    "$instance/data/bundles/installed.hap" \
    "$instance/data/storage/el1/bundle/keep"
persist_before=$(cat "$instance/data/param/persist.para")
run_runtime freshok "$tmp/live-ok.conf" --bundle com.example --headless --fresh
[ "$run_code" -eq 0 ] || {
    cat "$run_stderr" >&2
    fail "fresh success: expected exit 0, got $run_code"
}
grep -qx 'status runtime=arkvm appStarted=false bootstrapOnly=true reason=ok' \
    "$run_status" || {
    cat "$run_status" >&2
    fail "fresh success: unexpected fd 3 status"
}
[ ! -e "$instance/data/app/fresh-marker" ] || fail "fresh kept data/app content"
[ ! -e "$instance/data/storage/el1/bundle/keep" ] \
    || fail "fresh kept data/storage content"
[ -e "$instance/data/bundles/installed.hap" ] \
    || fail "fresh deleted data/bundles"
[ "$(cat "$instance/data/param/persist.para")" = "$persist_before" ] \
    || fail "fresh corrupted persist.para"
for sub in data/app data/storage/el1/bundle data/storage/el2/base cache; do
    [ -d "$instance/$sub" ] || fail "fresh did not recreate $sub"
done
echo "ok: fresh success clears the three subtrees and keeps bundles/persist"

# Make `cache` undeletable for the current user: its children cannot be
# unlinked and the directory itself cannot be removed.  The engine must delete
# data/app and data/storage, report cache as remaining (a partial delete is
# still remaining), exit 2 with reason=fresh-partial, and start nothing.
if [ "$(id -u)" -eq 0 ]; then
    echo "SKIPPED: fresh partial delete (root ignores directory mode bits)" >&2
else
    mkdir -p "$instance/cache/partial/sub"
    touch "$instance/cache/partial/sub/keep"
    chmod 0555 "$instance/cache"
    run_runtime freshpartial "$tmp/live-ok.conf" --bundle com.example \
        --headless --fresh
    chmod 0755 "$instance/cache"
    if [ "$run_code" -ne 2 ]; then
        cat "$run_stderr" >&2
        fail "fresh partial: expected exit 2, got $run_code"
    fi
    grep -qx 'status runtime=none appStarted=false bootstrapOnly=false reason=fresh-partial freshDeleted=data/app,data/storage freshRemaining=cache freshDetail=cache:permission-denied' \
        "$run_status" || {
        cat "$run_status" >&2
        fail "fresh partial: fd 3 did not report both lists"
    }
    if grep -q 'HAPSIM-ENGINE-READY\|HAPSIM-BOOTSTRAP-OK' "$run_stdout"; then
        fail "fresh partial: the bootstrap ran despite a failed reset"
    fi
    grep -q 'reason=fresh-partial' "$run_stdout" \
        || fail "fresh partial: no START-FAILED event"
    if grep -q 'reason=ok' "$run_status"; then
        fail "fresh partial: fd 3 still claimed ok"
    fi
    # The criterion is the filesystem: cache lost content (partial delete) but
    # is not gone, so it must not appear in deleted.
    [ ! -e "$instance/cache/partial/sub/keep" ] \
        || fail "fresh partial: the writable child was not removed"
    [ -d "$instance/cache/partial" ] \
        || fail "fresh partial: cache was fully deleted despite the mode"
    [ ! -e "$instance/data/app" ] || fail "fresh partial: data/app survived"
    [ ! -e "$instance/data/storage" ] || fail "fresh partial: data/storage survived"
    [ -e "$instance/data/bundles/installed.hap" ] \
        || fail "fresh partial: unrelated data/bundles was deleted"
    [ "$(cat "$instance/data/param/persist.para")" = "$persist_before" ] \
        || fail "fresh partial: unrelated persist.para was touched"
    # Retry after fixing the permissions: the leftover subtree is cleared.
    run_runtime freshretry "$tmp/live-ok.conf" --bundle com.example \
        --headless --fresh
    [ "$run_code" -eq 0 ] || {
        cat "$run_stderr" >&2
        fail "fresh retry: expected exit 0, got $run_code"
    }
    grep -qx 'status runtime=arkvm appStarted=false bootstrapOnly=true reason=ok' \
        "$run_status" || fail "fresh retry: unexpected fd 3 status"
    [ -z "$(ls -A "$instance/cache")" ] || fail "fresh retry: cache not cleared"
    [ "$(stat -c %a "$instance/cache")" = 700 ] \
        || fail "fresh retry: recreated cache is not 0700"
    echo "ok: fresh partial delete is reported and retry clears the rest"
fi

[ "$status" -eq 0 ] && echo "HAPSIM-ENGINE-SELFTEST-OK"
exit "$status"
