#!/usr/bin/env bash
# Stop the phone7 emulator started by start.sh.
#
# Tries the official `Emulator -stop` first, then waits for the process to
# exit, escalating to SIGTERM/SIGKILL only if needed. Not called by any gate.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=common.sh
. "$HERE/common.sh"
o4_defaults

usage() {
  cat <<'EOF'
Usage: stop.sh [options]

Stop the running emulator instance.

Options:
  --timeout <s>   seconds to wait for a clean exit (default 60)
  -h, --help      show this help

Exit codes: 0 stopped or already stopped; 2 usage; 5 had to SIGKILL.
EOF
}

TIMEOUT="${O4_STOP_TIMEOUT:-60}"
while [ $# -gt 0 ]; do
  case "$1" in
    --timeout) TIMEOUT="${2:?}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done

o4_require_tools
pid="$(o4_running_pid)"
if [ -z "$pid" ]; then
  echo "instance $O4_INSTANCE is not running"
  rm -f "$(o4_pidfile)"
  exit 0
fi

echo "stopping instance $O4_INSTANCE (pid $pid)"
set +e
"$O4_EMULATOR" -stop "$O4_INSTANCE" 2>&1
stop_rc=$?
set -e
echo "Emulator -stop rc=$stop_rc"

waited=0
while kill -0 "$pid" 2>/dev/null; do
  if [ "$waited" -ge "$TIMEOUT" ]; then
    o4_err "still alive after ${TIMEOUT}s; sending SIGTERM"
    kill -TERM "$pid" 2>/dev/null || true
    sleep 5
    if kill -0 "$pid" 2>/dev/null; then
      o4_err "still alive after SIGTERM; sending SIGKILL"
      kill -KILL "$pid" 2>/dev/null || true
      sleep 1
      o4_err "forced kill used"
      rm -f "$(o4_pidfile)"
      exit 5
    fi
    break
  fi
  sleep 1
  waited=$((waited + 1))
done
rm -f "$(o4_pidfile)"
echo "stopped after ${waited}s"
exit 0
