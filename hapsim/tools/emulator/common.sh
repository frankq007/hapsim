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
# 10 ... Emulator -start ...` wrapper, whose child is the real emulator).
o4_pidfile() { printf '%s/deployed/%s/emulator.pid' "$O4_WORK" "$O4_INSTANCE"; }

# Print the running emulator PID for this instance, if any.
#
# pgrep matches the shipped path component `emulator/Emulator`; when
# O4_EMULATOR points somewhere else (the default is $O4_CLT_ROOT/bin/Emulator)
# or the runtime hides cmdlines, it sees nothing.  The pidfile start.sh writes
# is the fallback, so stop.sh still reaches the instance the recorder started
# even though the emulator is a grandchild of the start script rather than a
# direct child the recorder could kill.
o4_running_pid() {
  local pid file
  pid="$(pgrep -f "emulator/Emulator -start $O4_INSTANCE( |$)" 2>/dev/null | head -n1 || true)"
  if [ -z "$pid" ]; then
    file="$(o4_pidfile)"
    if [ -f "$file" ]; then
      pid="$(cat "$file" 2>/dev/null || true)"
      case "$pid" in
        '' | *[!0-9]*) pid="" ;;
      esac
      if [ -n "$pid" ] && ! kill -0 "$pid" 2>/dev/null; then
        pid=""
      fi
    fi
  fi
  printf '%s\n' "$pid"
}
