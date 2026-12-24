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
stop_wait_rc=0
# o4_stop_instance tries `Emulator -stop`, then escalates through
# o4_kill_pid.  It only ever runs on a pid identity-checked by
# o4_running_pid, so a pidfile pointing at an unrelated process is not
# signalled here.
o4_stop_instance "$pid" "$TIMEOUT" || stop_wait_rc=$?
rm -f "$(o4_pidfile)"
exit "$stop_wait_rc"
