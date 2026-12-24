#!/usr/bin/env bash
# P7-B ③ stop identity, hard gate.
#
# Host-only: no emulator, no KVM, no network and no real hdc device.  Every
# process the pidfiles point at is started by this script and registered with
# assert_pid_is_own; PID 1 and any pre-existing host pid are refused.  Fake
# O4_EMULATOR/O4_HDC make o4_require_tools happy.
#
# Guard: the pidfile fallback in o4_running_pid trusts a pid only when
#   * the pidfile body names this O4_INSTANCE and O4_WORK,
#   * the pid is live,
#   * /proc/<pid>/cmdline (whole-string, space-delimited tokens) carries
#     `-start <instance>` and `-instancePath <O4_WORK>/deployed`.
# Otherwise it is "not running": the stale pidfile is removed and no signal is
# sent.  This stops a stale/copied pidfile from making stop.sh kill an
# unrelated process, and from making start.sh lie "already running".
#
# Injection: `kill` is exported as a shell function before common.sh is
# sourced; it records (signal, pid) and is the dependency o4_kill_pid calls.
# A PATH-front `kill` executable is a second recorder; bash resolves functions
# and builtins before PATH, so it is expected not to run and the gate prints
# which one fired.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

EMU="$root/tools/emulator"
COMMON="$EMU/common.sh"
[ -f "$COMMON" ] || {
    echo "FAIL: missing $COMMON" >&2
    exit 1
}

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

# Every pid used below must be one this gate started (or a child of one it
# started, verified before recording).  This makes a hard-coded host pid such
# as PID 1 impossible to use as a fixture.
OWN_PIDS=""
record_own_pid() {
    local pid="$1"
    case "$pid" in
        '' | *[!0-9]*) fail "record_own_pid: not a pid: '$pid'" ;;
    esac
    OWN_PIDS="$OWN_PIDS $pid"
}
assert_pid_is_own() {
    local pid="$1" p
    case "$pid" in
        '' | *[!0-9]*) fail "assert_pid_is_own: not a pid: '$pid'" ;;
    esac
    for p in $OWN_PIDS; do
        [ "$p" = "$pid" ] && return 0
    done
    fail "assert_pid_is_own: pid $pid was not started by this gate"
}

# Clear the caller's O4_* switches, then export the fixed fixture values so
# o4_defaults cannot fall back to a real CLI or another work tree.
unset O4_CLT_ROOT O4_EMULATOR O4_HDC O4_INSTANCE O4_WORK O4_DEPLOYED_ROOT \
    O4_IMAGE_ROOT O4_BUNDLE O4_ABILITY O4_MODULE O4_HAP O4_EVIDENCE_DIR \
    O4_HDC_TIMEOUT O4_STOP_TIMEOUT O4_BOOT_TIMEOUT O4_MAX_RUNTIME O4_GPU_MODE \
    FAKE_STOP_KILL_PIDFILE FAKE_PIDFILE FAKE_START_HOLD

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p7b-stop-id.XXXXXX")
work="$tmp/work"
deployed="$tmp/deployed"
# Unique per run: the pgrep main path matches `emulator/Emulator -start
# <instance>` anywhere on the host, so a concurrent test using the default
# phone7 would otherwise be picked up before this gate's own fixtures.  The
# identity shape under test is instance-name independent.
inst="p7bident-$$-${RANDOM}"
pidfile="$work/deployed/$inst/emulator.pid"
mkdir -p "$work/deployed/$inst" "$deployed/$inst" "$tmp/bin"
printf 'instancePath=%s\n' "$work/deployed/$inst" >"$deployed/$inst/config.ini"

cleanup() {
    local p
    for p in $OWN_PIDS; do
        kill -TERM "$p" 2>/dev/null || true
    done
    for p in $OWN_PIDS; do
        kill -KILL "$p" 2>/dev/null || true
    done
    rm -rf "$tmp"
}
trap 'cleanup' EXIT
trap 'cleanup; exit 130' INT
trap 'cleanup; exit 143' TERM HUP

# Fake toolchain.  The emulator fixture keeps its own argv (no exec) so
# /proc/<pid>/cmdline shows the script plus -start/value, as the real
# `timeout ... Emulator -start ...` wrapper does.
cat >"$tmp/emulator" <<'FAKE'
#!/bin/sh
case "${1:-}" in
  -stop)
    if [ "${FAKE_STOP_KILL_PIDFILE:-0}" = 1 ] && [ -n "${FAKE_PIDFILE:-}" ]; then
      pid=$(sed -n 's/^pid=//p' "$FAKE_PIDFILE" 2>/dev/null | head -n1)
      [ -n "$pid" ] && kill -TERM "$pid" 2>/dev/null
    fi
    exit 0
    ;;
esac
if [ "${FAKE_START_HOLD:-0}" = 1 ]; then
  while :; do sleep 1; done
fi
exit 1
FAKE
cat >"$tmp/hdc" <<'FAKE'
#!/bin/sh
echo "[Empty]"
FAKE
cat >"$tmp/bin/kill" <<'FAKE'
#!/bin/sh
printf '%s\n' "$*" >>"${PATH_KILL_LOG:-/dev/null}"
exit 1
FAKE
chmod 755 "$tmp/emulator" "$tmp/hdc" "$tmp/bin/kill"

export O4_WORK="$work" O4_INSTANCE="$inst" O4_EMULATOR="$tmp/emulator" \
    O4_HDC="$tmp/hdc" O4_DEPLOYED_ROOT="$deployed" O4_CLT_ROOT="$tmp/clt" \
    O4_IMAGE_ROOT="$tmp/images" O4_BUNDLE=com.hapsim.o4demo \
    O4_ABILITY=EntryAbility O4_MODULE=entry O4_HAP= \
    O4_EVIDENCE_DIR="$tmp/evidence" O4_HDC_TIMEOUT=1 O4_STOP_TIMEOUT=1
export PATH_KILL_LOG="$tmp/path-kill.log"
: >"$PATH_KILL_LOG"
export PATH="$tmp/bin:$PATH"

write_pidfile() {
    local pid="$1" iname="${2:-$inst}" w="${3:-$work}"
    mkdir -p "$(dirname "$pidfile")"
    printf 'pid=%s\ninstance=%s\nwork=%s\n' "$pid" "$iname" "$w" >"$pidfile"
}

# Wait until the fixture's /proc cmdline shows the expected token.  The sh
# wrapper stays alive (while/sleep loop) but exec can lag the fork, so do not
# race the identity check.
wait_cmdline_contains() {
    local pid="$1" needle="$2" i=0 cmd
    while [ "$i" -lt 100 ]; do
        cmd=$(tr '\0' ' ' <"/proc/$pid/cmdline" 2>/dev/null || true)
        case "$cmd" in
            *"$needle"*) return 0 ;;
        esac
        sleep 0.05
        i=$((i + 1))
    done
    fail "fixture pid $pid never showed '$needle' in argv"
}

# probe_running_pid <killlog> <eperm 0|1> [decoy 0|1]
# Source common.sh in a subshell with the recording kill function.  With
# decoy=1 the cmdline reader fails but still emits a matching string, which
# must be rejected on the read failure alone (hidepid/non-Linux fail closed).
probe_running_pid() {
    local killlog="$1" eperm="$2" decoy="${3:-0}"
    : >"$killlog"
    (
        export KILLLOG="$killlog" KILL_EPERM="$eperm"
        kill() {
            printf '%s\n' "$*" >>"$KILLLOG"
            if [ "${1:-}" = "-0" ] && [ "$KILL_EPERM" = 1 ]; then
                return 1
            fi
            builtin kill "$@"
        }
        export -f kill
        # shellcheck source=../../tools/emulator/common.sh
        . "$COMMON"
        o4_defaults
        if [ "$decoy" = 1 ]; then
            o4_pid_cmdline() {
                printf ' -start %s -instancePath %s/deployed ' "$O4_INSTANCE" "$O4_WORK"
                return 1
            }
        fi
        o4_running_pid
    )
}

# run_stop_injected <killlog> <eperm> <timeout> <out> <err>
run_stop_injected() {
    _run_injected "$1" "$2" "$3" "$4" "$5" "$EMU/stop.sh"
}

# _run_injected <killlog> <eperm> <timeout> <out> <err> <cmd...>
_run_injected() {
    local killlog="$1" eperm="$2" timeout="$3" out="$4" err="$5"
    shift 5
    local rc=0
    : >"$killlog"
    (
        export KILLLOG="$killlog" KILL_EPERM="$eperm" O4_STOP_TIMEOUT="$timeout"
        kill() {
            printf '%s\n' "$*" >>"$KILLLOG"
            if [ "${1:-}" = "-0" ] && [ "$KILL_EPERM" = 1 ]; then
                return 1
            fi
            builtin kill "$@"
        }
        export -f kill
        "$@"
    ) >"$out" 2>"$err" || rc=$?
    return "$rc"
}

# No signal may reach an untrusted pid: only the `-0` existence probe is
# allowed in the not-running path.
no_signal_calls() {
    local log="$1" label="$2" line
    [ -f "$log" ] || fail "$label: kill log missing"
    while IFS= read -r line; do
        [ -z "$line" ] && continue
        case "$line" in
            "-0 "*) ;;
            *) fail "$label: a signal was sent to a rejected pid: '$line'" ;;
        esac
    done <"$log"
}

echo "== A: unrelated live pid (tail) must be untrusted and survive" >&2
tail -f /dev/null &
A_PID=$!
record_own_pid "$A_PID"
assert_pid_is_own "$A_PID"
sleep 0.1
write_pidfile "$A_PID"
got="$(probe_running_pid "$tmp/kill-A" 0)"
[ -z "$got" ] || fail "A: o4_running_pid returned '$got' for unrelated pid $A_PID"
[ ! -e "$pidfile" ] || fail "A: stale pidfile was not removed"
no_signal_calls "$tmp/kill-A" A
write_pidfile "$A_PID"
A_RC=0
run_stop_injected "$tmp/kill-A-stop" 0 1 "$tmp/out-A" "$tmp/err-A" || A_RC=$?
[ "$A_RC" -eq 0 ] || fail "A: stop.sh expected rc=0, got $A_RC"
if ! kill -0 "$A_PID" 2>/dev/null; then
    fail "A: unrelated process $A_PID was killed by stop.sh"
fi
grep -q "instance $inst is not running" "$tmp/out-A" ||
    fail "A: stop.sh did not take the not-running branch"
if grep -q "stopping instance" "$tmp/out-A"; then
    fail "A: stop.sh tried to stop an unrelated pid"
fi
[ ! -e "$pidfile" ] || fail "A: stop.sh did not remove the stale pidfile"
no_signal_calls "$tmp/kill-A-stop" A-stop
kill -0 "$A_PID" 2>/dev/null || fail "A: unrelated process $A_PID was killed"

echo "== 1: kill -0 returning EPERM must not become trust" >&2
tail -f /dev/null &
ONE_PID=$!
record_own_pid "$ONE_PID"
assert_pid_is_own "$ONE_PID"
sleep 0.1
write_pidfile "$ONE_PID"
got="$(probe_running_pid "$tmp/kill-1" 1)"
[ -z "$got" ] || fail "1: EPERM pid was trusted (returned '$got')"
[ ! -e "$pidfile" ] || fail "1: stale pidfile was not removed"
grep -Fxq -- "-0 $ONE_PID" "$tmp/kill-1" || fail "1: expected one kill -0 probe"
no_signal_calls "$tmp/kill-1" 1
write_pidfile "$ONE_PID"
ONE_RC=0
run_stop_injected "$tmp/kill-1-stop" 1 1 "$tmp/out-1" "$tmp/err-1" || ONE_RC=$?
[ "$ONE_RC" -eq 0 ] || fail "1: stop.sh expected rc=0, got $ONE_RC"
if ! kill -0 "$ONE_PID" 2>/dev/null; then
    fail "1: EPERM-target process $ONE_PID was killed by stop.sh"
fi
grep -q "instance $inst is not running" "$tmp/out-1" ||
    fail "1: stop.sh did not treat the EPERM pid as not running"
if grep -q "stopping instance" "$tmp/out-1"; then
    fail "1: stop.sh tried to stop the EPERM pid"
fi
[ ! -e "$pidfile" ] || fail "1: stop.sh did not remove the EPERM pidfile"
no_signal_calls "$tmp/kill-1-stop" 1-stop
kill -0 "$ONE_PID" 2>/dev/null || fail "1: EPERM-target process $ONE_PID was killed"

echo "== 2: a reused live pid whose argv lacks -start must be untrusted" >&2
sleep 600 &
TWO_PID=$!
record_own_pid "$TWO_PID"
assert_pid_is_own "$TWO_PID"
sleep 0.1
write_pidfile "$TWO_PID"
got="$(probe_running_pid "$tmp/kill-2" 0)"
[ -z "$got" ] || fail "2: reused pid was trusted (returned '$got')"
[ ! -e "$pidfile" ] || fail "2: stale pidfile was not removed"
no_signal_calls "$tmp/kill-2" 2
write_pidfile "$TWO_PID"
TWO_RC=0
run_stop_injected "$tmp/kill-2-stop" 0 1 "$tmp/out-2" "$tmp/err-2" || TWO_RC=$?
[ "$TWO_RC" -eq 0 ] || fail "2: stop.sh expected rc=0, got $TWO_RC"
if ! kill -0 "$TWO_PID" 2>/dev/null; then
    fail "2: unrelated live process $TWO_PID was killed by stop.sh"
fi
grep -q "instance $inst is not running" "$tmp/out-2" ||
    fail "2: stop.sh did not take the not-running branch"
no_signal_calls "$tmp/kill-2-stop" 2-stop
kill -0 "$TWO_PID" 2>/dev/null || fail "2: unrelated live process $TWO_PID was killed"

echo "== B: dead pid and non-numeric pid are empty" >&2
sleep 0.05 &
DEAD_PID=$!
record_own_pid "$DEAD_PID"
wait "$DEAD_PID" 2>/dev/null || true
assert_pid_is_own "$DEAD_PID"
write_pidfile "$DEAD_PID"
got="$(probe_running_pid "$tmp/kill-B-dead" 0)"
[ -z "$got" ] || fail "B: dead pid was trusted (returned '$got')"
[ ! -e "$pidfile" ] || fail "B: dead-pid pidfile was not removed"
write_pidfile "not-a-pid"
got="$(probe_running_pid "$tmp/kill-B-text" 0)"
[ -z "$got" ] || fail "B: non-numeric pid was trusted (returned '$got')"
[ ! -e "$pidfile" ] || fail "B: non-numeric pidfile was not removed"

echo "== G: argv has -instancePath but no -start pair" >&2
sh -c 'while :; do sleep 1; done' sh -instancePath "$work/deployed" &
G_PID=$!
record_own_pid "$G_PID"
assert_pid_is_own "$G_PID"
wait_cmdline_contains "$G_PID" "-instancePath $work/deployed"
write_pidfile "$G_PID"
got="$(probe_running_pid "$tmp/kill-G" 0)"
[ -z "$got" ] || fail "G: argv without -start was trusted (returned '$got')"
[ ! -e "$pidfile" ] || fail "G: stale pidfile was not removed"
kill -0 "$G_PID" 2>/dev/null || fail "G: fixture process $G_PID was killed"

echo "== H: argv has -start but no matching -instancePath" >&2
sh -c 'while :; do sleep 1; done' sh -start "$inst" &
H_PID=$!
record_own_pid "$H_PID"
assert_pid_is_own "$H_PID"
wait_cmdline_contains "$H_PID" "-start $inst"
write_pidfile "$H_PID"
got="$(probe_running_pid "$tmp/kill-H" 0)"
[ -z "$got" ] || fail "H: argv without -instancePath was trusted (returned '$got')"
[ ! -e "$pidfile" ] || fail "H: stale pidfile was not removed"
kill -0 "$H_PID" 2>/dev/null || fail "H: fixture process $H_PID was killed"

echo "== E: pidfile body must name this work tree and instance" >&2
sh -c 'while :; do sleep 1; done' sh -start "$inst" -instancePath "$work/deployed" &
E_PID=$!
record_own_pid "$E_PID"
assert_pid_is_own "$E_PID"
wait_cmdline_contains "$E_PID" "-start $inst"
wait_cmdline_contains "$E_PID" "-instancePath $work/deployed"
write_pidfile "$E_PID" "$inst" "$tmp/other-work"
got="$(probe_running_pid "$tmp/kill-E-work" 0)"
[ -z "$got" ] || fail "E: a pidfile naming another O4_WORK was trusted (returned '$got')"
[ ! -e "$pidfile" ] || fail "E: cross-work pidfile was not removed"
write_pidfile "$E_PID" "other-instance" "$work"
got="$(probe_running_pid "$tmp/kill-E-inst" 0)"
[ -z "$got" ] || fail "E: a pidfile naming another instance was trusted (returned '$got')"
[ ! -e "$pidfile" ] || fail "E: cross-instance pidfile was not removed"
kill -0 "$E_PID" 2>/dev/null || fail "E: fixture process $E_PID was killed"

echo "== F: an unreadable /proc cmdline must fail closed even with a decoy" >&2
write_pidfile "$E_PID"
got="$(probe_running_pid "$tmp/kill-F" 0 1)"
[ -z "$got" ] || fail "F: a failed /proc read was treated as a match (returned '$got')"
[ ! -e "$pidfile" ] || fail "F: pidfile was not removed when /proc was unreadable"
no_signal_calls "$tmp/kill-F" F
kill -0 "$E_PID" 2>/dev/null || fail "F: fixture process $E_PID was killed"

echo "== C: matching stand-in is found and stop reaches it through o4_kill_pid" >&2
sh -c 'while :; do sleep 1; done' sh -start "$inst" -instancePath "$work/deployed" &
C_PID=$!
record_own_pid "$C_PID"
assert_pid_is_own "$C_PID"
wait_cmdline_contains "$C_PID" "-start $inst"
wait_cmdline_contains "$C_PID" "-instancePath $work/deployed"
write_pidfile "$C_PID"
got="$(probe_running_pid "$tmp/kill-C" 0)"
[ "$got" = "$C_PID" ] || fail "C: expected pid $C_PID, got '$got'"
no_signal_calls "$tmp/kill-C" C-probe
C_RC=0
run_stop_injected "$tmp/kill-C-stop" 0 1 "$tmp/out-C" "$tmp/err-C" || C_RC=$?
[ "$C_RC" -eq 0 ] || fail "C: stop.sh expected rc=0, got $C_RC"
grep -q "stopping instance $inst (pid $C_PID)" "$tmp/out-C" ||
    fail "C: stop.sh did not report pid $C_PID"
grep -q "Emulator -stop rc=0" "$tmp/out-C" || fail "C: official -stop was not tried"
grep -q "stopped after " "$tmp/out-C" || fail "C: stop.sh did not report a stop"
grep -Fxq -- "-TERM $C_PID" "$tmp/kill-C-stop" ||
    fail "C: o4_kill_pid was not called with (-TERM, $C_PID)"
if kill -0 "$C_PID" 2>/dev/null; then
    fail "C: stand-in $C_PID survived the stop"
fi
[ ! -e "$pidfile" ] || fail "C: stop.sh left the pidfile behind"

echo "== C2: fake -stop kills the stand-in (pidfile handle)" >&2
sh -c 'while :; do sleep 1; done' sh -start "$inst" -instancePath "$work/deployed" &
C2_PID=$!
record_own_pid "$C2_PID"
assert_pid_is_own "$C2_PID"
wait_cmdline_contains "$C2_PID" "-start $inst"
wait_cmdline_contains "$C2_PID" "-instancePath $work/deployed"
write_pidfile "$C2_PID"
export FAKE_STOP_KILL_PIDFILE=1 FAKE_PIDFILE="$pidfile"
C2_RC=0
"$EMU/stop.sh" >"$tmp/out-C2" 2>"$tmp/err-C2" || C2_RC=$?
unset FAKE_STOP_KILL_PIDFILE FAKE_PIDFILE
[ "$C2_RC" -eq 0 ] || fail "C2: stop.sh expected rc=0, got $C2_RC"
grep -q "stopping instance $inst (pid $C2_PID)" "$tmp/out-C2" ||
    fail "C2: stop.sh did not report pid $C2_PID"
grep -q "Emulator -stop rc=0" "$tmp/out-C2" || fail "C2: official -stop was not tried"
if kill -0 "$C2_PID" 2>/dev/null; then
    fail "C2: stand-in $C2_PID survived the official -stop"
fi
[ ! -e "$pidfile" ] || fail "C2: stop.sh left the pidfile behind"

echo "== D: start.sh must not report already-running for an unrelated pidfile" >&2
tail -f /dev/null &
D_PID=$!
record_own_pid "$D_PID"
write_pidfile "$D_PID"
D_RC=0
env FAKE_START_HOLD=0 "$EMU/start.sh" --headless --boot-timeout 5 \
    >"$tmp/out-D" 2>"$tmp/err-D" || D_RC=$?
[ "$D_RC" -ne 4 ] || fail "D: start.sh exited 4 on an unrelated pid"
if grep -q "already running" "$tmp/out-D" "$tmp/err-D"; then
    fail "D: start.sh printed already-running for an unrelated pid"
fi
[ "$D_RC" -eq 6 ] || fail "D: fake start expected exit 6, got $D_RC"
[ ! -e "$pidfile" ] || fail "D: start.sh left a pidfile after exit 6"
kill -0 "$D_PID" 2>/dev/null || fail "D: unrelated process $D_PID was killed"

echo "== S: recorder TERM keeps the pidfile; stop.sh still reaches the wrapper" >&2
rm -f "$pidfile"
env FAKE_START_HOLD=1 "$EMU/start.sh" --headless --boot-timeout 30 --max-runtime 30 \
    >"$tmp/out-S" 2>"$tmp/err-S" &
S_START_PID=$!
record_own_pid "$S_START_PID"
i=0
while [ ! -s "$pidfile" ] && [ "$i" -lt 100 ]; do
    sleep 0.1
    i=$((i + 1))
done
[ -s "$pidfile" ] || fail "S: start.sh did not write a pidfile"
S_WRAP_PID=$(sed -n 's/^pid=//p' "$pidfile" | head -n1)
[ -n "$S_WRAP_PID" ] || fail "S: pidfile has no pid"
S_PPID=$(awk '{print $4}' "/proc/$S_WRAP_PID/stat" 2>/dev/null || true)
[ "$S_PPID" = "$S_START_PID" ] ||
    fail "S: wrapper $S_WRAP_PID is not a child of our start.sh $S_START_PID"
record_own_pid "$S_WRAP_PID"
wait_cmdline_contains "$S_WRAP_PID" "-start $inst"
wait_cmdline_contains "$S_WRAP_PID" "-instancePath $work/deployed"
S_EMU_PID=$(pgrep -P "$S_WRAP_PID" 2>/dev/null | head -n1 || true)
if [ -n "$S_EMU_PID" ]; then
    record_own_pid "$S_EMU_PID"
fi
kill -TERM "$S_START_PID"
S_RC=0
wait "$S_START_PID" 2>/dev/null || S_RC=$?
[ "$S_RC" -ne 0 ] || fail "S: start.sh did not die on SIGTERM"
[ -s "$pidfile" ] || fail "S: SIGTERM deleted the pidfile (the stop handle)"
kill -0 "$S_WRAP_PID" 2>/dev/null || fail "S: wrapper died together with start.sh"
export FAKE_STOP_KILL_PIDFILE=1 FAKE_PIDFILE="$pidfile"
S_STOP_RC=0
"$EMU/stop.sh" >"$tmp/out-S-stop" 2>"$tmp/err-S-stop" || S_STOP_RC=$?
unset FAKE_STOP_KILL_PIDFILE FAKE_PIDFILE
[ "$S_STOP_RC" -eq 0 ] || fail "S: stop.sh expected rc=0, got $S_STOP_RC"
grep -q "stopping instance $inst (pid $S_WRAP_PID)" "$tmp/out-S-stop" ||
    fail "S: stop.sh did not find the wrapper $S_WRAP_PID through the pidfile"
grep -q "Emulator -stop rc=0" "$tmp/out-S-stop" || fail "S: official -stop was not tried"
if kill -0 "$S_WRAP_PID" 2>/dev/null; then
    fail "S: wrapper $S_WRAP_PID survived stop.sh"
fi
[ ! -e "$pidfile" ] || fail "S: stop.sh left the pidfile behind"
if [ -n "$S_EMU_PID" ]; then
    j=0
    while kill -0 "$S_EMU_PID" 2>/dev/null && [ "$j" -lt 20 ]; do
        sleep 0.1
        j=$((j + 1))
    done
    if kill -0 "$S_EMU_PID" 2>/dev/null; then
        fail "S: emulator child $S_EMU_PID survived the wrapper stop"
    fi
fi

if [ -s "$PATH_KILL_LOG" ]; then
    echo "P7B-STOP-IDENTITY: PATH kill executable WAS invoked: $(cat "$PATH_KILL_LOG")" >&2
else
    echo "P7B-STOP-IDENTITY: PATH kill executable not invoked (bash function/builtin wins); helper dependency recorded instead" >&2
fi

echo "HAPSIM-P7B-STOP-IDENTITY-OK cases=A,1,2,B,G,H,E,F,C,C2,D,S"
