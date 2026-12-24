#!/usr/bin/env bash
# Shared helpers for the P5-D4-O4 emulator scripts.
#
# Sourced, never executed. Every helper is fail-closed: ambiguous state is an
# error, not a default. Nothing here is called by a gate.

o4_err() { printf 'o4: %s\n' "$*" >&2; }

o4_defaults() {
  O4_CLT_ROOT="${O4_CLT_ROOT:-/opt/command-line-tools}"
  O4_EMULATOR="${O4_EMULATOR:-$O4_CLT_ROOT/bin/Emulator}"
  O4_HDC="${O4_HDC:-$O4_CLT_ROOT/sdk/default/openharmony/toolchains/hdc}"
  O4_INSTANCE="${O4_INSTANCE:-phone7}"
  O4_WORK="${O4_WORK:-/tmp/o4}"
  O4_DEPLOYED_ROOT="${O4_DEPLOYED_ROOT:-$HOME/.Huawei/Emulator/deployed}"
  O4_IMAGE_ROOT="${O4_IMAGE_ROOT:-$HOME/Library/Huawei/Sdk}"
  O4_BUNDLE="${O4_BUNDLE:-com.hapsim.o4demo}"
  O4_ABILITY="${O4_ABILITY:-EntryAbility}"
  O4_MODULE="${O4_MODULE:-entry}"
  O4_HAP="${O4_HAP:-}"
  O4_EVIDENCE_DIR="${O4_EVIDENCE_DIR:-$O4_WORK/evidence}"
  O4_HDC_TIMEOUT="${O4_HDC_TIMEOUT:-120}"
}

o4_require_tools() {
  local p
  for p in "$O4_EMULATOR" "$O4_HDC"; do
    [ -x "$p" ] || { o4_err "not executable: $p"; return 3; }
  done
}

# Print the single connected hdc target. Fails with rc 6 when there are zero
# or more than one: the caller must never guess a device.
o4_hdc_target() {
  local out
  out="$("$O4_HDC" list targets 2>&1)" || { o4_err "hdc list targets failed: $out"; return 5; }
  local -a targets=()
  local line
  while IFS= read -r line; do
    line="${line%$'\r'}"
    [ -z "$line" ] && continue
    case "$line" in
      \[Empty\]*) continue ;;
      \[*\]*) continue ;;
    esac
    targets+=("$line")
  done <<<"$out"
  if [ "${#targets[@]}" -eq 0 ]; then
    o4_err "hdc has no connected target (raw: $(printf '%s ' "$out"))"
    return 6
  fi
  if [ "${#targets[@]}" -gt 1 ]; then
    o4_err "hdc has ${#targets[@]} targets; refusing to guess: ${targets[*]}"
    return 6
  fi
  printf '%s\n' "${targets[0]}"
}

# Run an hdc command against the single target.
o4_hdc() {
  local target="$1"; shift
  "$O4_HDC" -t "$target" "$@"
}

o4_sha256() { sha256sum "$1" | awk '{print $1}'; }

o4_log_dir() { printf '%s/deployed/%s/Log\n' "$O4_WORK" "$O4_INSTANCE"; }
o4_instance_dir() { printf '%s/deployed/%s\n' "$O4_WORK" "$O4_INSTANCE"; }

# Copy the deployed instance into the work tree (never mutate the original)
# and retarget its config.ini at the copy. Reuses an existing copy unless
# --reset was given by the caller.
o4_prepare_instance() {
  local reset="$1"
  local src="$O4_DEPLOYED_ROOT/$O4_INSTANCE"
  local dst_root="$O4_WORK/deployed"
  local dst="$dst_root/$O4_INSTANCE"
  if [ ! -d "$src" ]; then
    o4_err "source instance not found: $src"
    return 3
  fi
  if [ "$reset" -eq 1 ] && [ -d "$dst" ]; then
    rm -rf "$dst"
  fi
  mkdir -p "$dst_root"
  if [ ! -d "$dst" ]; then
    echo "copying instance $src -> $dst" >&2
    cp -a "$src" "$dst"
    # The emulator resolves -instancePath as the *parent* of the instance
    # directory; keep config.ini internally consistent with the copy.
    if [ -f "$dst/config.ini" ]; then
      sed -i "s#^instancePath=.*\$#instancePath=$dst#" "$dst/config.ini"
    fi
    # Old logs would make boot detection ambiguous; keep them as a record.
    if [ -d "$dst/Log" ]; then
      mv "$dst/Log" "$dst/Log.prior"
    fi
  fi
  mkdir -p "$dst/Log"
}

# start.sh records the background job it launched here (the `nohup timeout -k
# 10 ... Emulator -start ...` wrapper; with the default 272 B
# bin/Emulator wrapper the same pid execs emulator/Emulator, so argv[0] ends up
# naming the real binary).  The file is keyed by O4_WORK/O4_INSTANCE (its path)
# and repeats both in its body, so a pidfile copied from another work tree is
# not trusted: the argv criterion below alone would widen identity to "same
# instance name anywhere on the host".
o4_pidfile() { printf '%s/deployed/%s/emulator.pid' "$O4_WORK" "$O4_INSTANCE"; }

# Read /proc/<pid>/cmdline as one space-separated string.  Failure to read
# (hidepid, non-Linux, process gone) is an error: callers must fail closed and
# never treat an unreadable cmdline as this instance.
o4_pid_cmdline() {
  local pid="$1" raw
  raw="$(tr '\0' ' ' <"/proc/$pid/cmdline" 2>/dev/null)" || return 1
  [ -n "$raw" ] || return 1
  printf '%s' "$raw"
}

# True when <pid>'s argv names this exact instance.  The real process is the
# `timeout ... <Emulator> -start <instance> -instancePath <O4_WORK>/deployed`
# wrapper, so `-start` and the instance are two independent argv elements.
# Match the whole cmdline string with space-delimited tokens (the same shape
# pgrep sees), not per-element equality.  The second check binds the pid to
# this work tree, not just to an instance name that another O4_WORK could use.
o4_pid_identity_ok() {
  local pid="$1" cmdline
  cmdline="$(o4_pid_cmdline "$pid")" || return 1
  case " $cmdline " in
    *" -start $O4_INSTANCE "*) ;;
    *) return 1 ;;
  esac
  case " $cmdline " in
    *" -instancePath $O4_WORK/deployed "*) ;;
    *) return 1 ;;
  esac
  return 0
}

# The single place the O4 scripts signal a process.  stop.sh/o4_stop_instance
# use this helper; tests inject `kill` to record (signal, pid) without sending
# a real signal to anything but their own fixtures.
o4_kill_pid() {
  local sig="$1" pid="$2"
  kill -"$sig" "$pid" 2>/dev/null
}

# Existence check.  A foreign process (kill -0 returns EPERM) still exists, so
# /proc is the oracle when the signal probe cannot answer.  PIDs 0/1 are never
# ours and are refused before any signal is attempted.
o4_pid_is_alive() {
  local pid="$1"
  case "$pid" in
    '' | *[!0-9]*) return 1 ;;
  esac
  [ "$pid" -gt 1 ] || return 1
  if o4_kill_pid 0 "$pid"; then
    return 0
  fi
  [ -d "/proc/$pid" ]
}

# Print the pid recorded in the pidfile only when every identity check passes;
# otherwise print nothing.  The pidfile must be well formed, name the current
# O4_INSTANCE and O4_WORK, point at a live pid, and that pid's argv must carry
# `-start <instance>` and `-instancePath <O4_WORK>/deployed`.
o4_pidfile_pid() {
  local file pid="" inst="" work="" line
  file="$(o4_pidfile)"
  [ -f "$file" ] || return 1
  while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in
      pid=*) pid="${line#pid=}" ;;
      instance=*) inst="${line#instance=}" ;;
      work=*) work="${line#work=}" ;;
    esac
  done <"$file"
  case "$pid" in
    '' | *[!0-9]*) return 1 ;;
  esac
  [ "$inst" = "$O4_INSTANCE" ] || return 1
  [ "$work" = "$O4_WORK" ] || return 1
  o4_pid_is_alive "$pid" || return 1
  o4_pid_identity_ok "$pid" || return 1
  printf '%s\n' "$pid"
}

# Print the running emulator PID for this instance, if any.
#
# pgrep matches the shipped path component `emulator/Emulator`.  The default
# `$O4_CLT_ROOT/bin/Emulator` is a 272 B bash wrapper that execs
# `emulator/Emulator` (same pid, argv[0] becomes the real path), so a default
# install is visible to pgrep.  The pidfile start.sh writes is the fallback for
# a custom `--emulator-start`/`O4_EMULATOR` whose path does not contain
# `emulator/Emulator` (or a runtime that hides cmdlines); it is also what lets
# stop.sh reach the instance the recorder started even though the emulator is
# a grandchild of the start script rather than a direct child the recorder
# could kill.  The fallback is identity-checked: an unrelated live pid, a dead
# pid, a pidfile from another work tree, or an unreadable /proc/cmdline is
# "not running" (and the stale file is removed), never "this instance".
o4_running_pid() {
  local pid file
  pid="$(pgrep -f "emulator/Emulator -start $O4_INSTANCE( |$)" 2>/dev/null | head -n1 || true)"
  if [ -z "$pid" ]; then
    file="$(o4_pidfile)"
    if [ -f "$file" ]; then
      pid="$(o4_pidfile_pid || true)"
      if [ -z "$pid" ]; then
        rm -f "$file"
      fi
    fi
  fi
  printf '%s\n' "$pid"
}

# Stop <pid>, which must already have passed o4_running_pid's identity checks.
# Try the official `Emulator -stop` first, then wait up to <timeout> seconds,
# escalating through o4_kill_pid.  Returns 5 only when SIGKILL was needed.
# Output is byte-identical to the pre-helper stop.sh lines.
o4_stop_instance() {
  local pid="$1" timeout="$2" waited=0 stop_rc=0
  "$O4_EMULATOR" -stop "$O4_INSTANCE" 2>&1 || stop_rc=$?
  echo "Emulator -stop rc=$stop_rc"
  while o4_pid_is_alive "$pid"; do
    if [ "$waited" -ge "$timeout" ]; then
      o4_err "still alive after ${timeout}s; sending SIGTERM"
      o4_kill_pid TERM "$pid" || true
      sleep 5
      if o4_pid_is_alive "$pid"; then
        o4_err "still alive after SIGTERM; sending SIGKILL"
        o4_kill_pid KILL "$pid" || true
        sleep 1
        o4_err "forced kill used"
        return 5
      fi
      break
    fi
    sleep 1
    waited=$((waited + 1))
  done
  echo "stopped after ${waited}s"
  return 0
}
