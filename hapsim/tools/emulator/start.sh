#!/usr/bin/env bash
# Start the phone7 emulator from a copy of the deployed instance.
#
# Never touches the original instance: everything happens under
# $O4_WORK/deployed/<instance>. The process is left running in the background;
# use stop.sh when done. Not called by any gate.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=common.sh
. "$HERE/common.sh"
o4_defaults

usage() {
  cat <<'EOF'
Usage: start.sh [options]

Start the emulator from a copied instance and wait until the guest reports
"Guest OS Boot Completed". The default path is windowed through WSLg with
forced software Mesa; --headless is kept for evidence of the known failure.

Options:
  --headless           pass -noWindow (known to segfault on this WSL2 host
                       before the guest starts; kept for evidence)
  --gpu <mode>         llvmpipe (default, forced software Mesa), d3d12 (let
                       Mesa pick), or auto (inherit environment)
  --reset              delete the copied instance first (loses guest state)
  --boot-timeout <s>   seconds to wait for boot (default 300)
  --max-runtime <s>    hard cap on the emulator process (default 14400)
  -h, --help           show this help

Environment: O4_EMULATOR, O4_INSTANCE, O4_WORK, O4_DEPLOYED_ROOT,
O4_IMAGE_ROOT, O4_HDC, O4_BOOT_TIMEOUT, O4_MAX_RUNTIME, O4_GPU_MODE.

Exit codes: 0 booted and exactly one hdc target; 2 usage; 3 missing
tool/instance or no display; 4 already running; 5 boot timeout; 6 process
exited early; 7 hdc target count is not one.
EOF
}

HEADLESS=0
RESET=0
GPU_MODE="${O4_GPU_MODE:-llvmpipe}"
BOOT_TIMEOUT="${O4_BOOT_TIMEOUT:-300}"
MAX_RUNTIME="${O4_MAX_RUNTIME:-14400}"

while [ $# -gt 0 ]; do
  case "$1" in
    --headless) HEADLESS=1; shift ;;
    --gpu) GPU_MODE="${2:?--gpu needs a value}"; shift 2 ;;
    --reset) RESET=1; shift ;;
    --boot-timeout) BOOT_TIMEOUT="${2:?}"; shift 2 ;;
    --max-runtime) MAX_RUNTIME="${2:?}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done
case "$GPU_MODE" in llvmpipe|d3d12|auto) ;; *) echo "invalid --gpu: $GPU_MODE" >&2; exit 2 ;; esac

o4_require_tools
[ -d "$O4_DEPLOYED_ROOT/$O4_INSTANCE" ] || { o4_err "instance not found: $O4_DEPLOYED_ROOT/$O4_INSTANCE"; exit 3; }

pid="$(o4_running_pid)"
if [ -n "$pid" ]; then
  o4_err "instance $O4_INSTANCE is already running (pid $pid); stop it first"
  exit 4
fi

if [ "$HEADLESS" -eq 0 ]; then
  if [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
    o4_err "no DISPLAY/WAYLAND_DISPLAY: the windowed path needs WSLg/X11."
    o4_err "On a host without a display, use Windows/macOS DevEco or add a GPU-capable display."
    exit 3
  fi
fi

o4_prepare_instance "$RESET"
inst="$(o4_instance_dir)"
logdir="$(o4_log_dir)"
# Never let a previous run's boot marker satisfy this run's wait.
if [ -f "$logdir/Emulator.log" ]; then
  mv "$logdir" "$logdir.run-$(date +%Y%m%d-%H%M%S)"
  mkdir -p "$logdir"
fi
startlog="$logdir/../start.log"
mkdir -p "$logdir"

case "$GPU_MODE" in
  llvmpipe) export LIBGL_ALWAYS_SOFTWARE=1 MESA_LOADER_DRIVER_OVERRIDE=llvmpipe GALLIUM_DRIVER=llvmpipe ;;
  d3d12) export LIBGL_ALWAYS_SOFTWARE=0; unset MESA_LOADER_DRIVER_OVERRIDE GALLIUM_DRIVER || true ;;
  auto) : ;;
esac

args=(-start "$O4_INSTANCE" -instancePath "$O4_WORK/deployed" -imageRoot "$O4_IMAGE_ROOT")
if [ "$HEADLESS" -eq 1 ]; then
  args+=(-noWindow)
  export QT_QPA_PLATFORM=offscreen
  o4_err "warning: -noWindow is known to segfault in egl_choose_config on this WSL2 host"
fi

echo "starting: $O4_EMULATOR ${args[*]}" >&2
echo "logs: $logdir" >&2
elapsed=0
start_ts=$(date +%s)
pidfile="$(o4_pidfile)"
nohup timeout -k 10 "$MAX_RUNTIME" "$O4_EMULATOR" "${args[@]}" >"$startlog" 2>&1 &
proc=$!
# stop.sh finds the instance through this pid even when pgrep's
# `emulator/Emulator` pattern does not match O4_EMULATOR; the recorded pid is
# the `timeout` wrapper, which forwards the stop signals to the emulator.
# Record the instance and work tree too: o4_running_pid refuses a pidfile
# whose body does not match this invocation, so a stale/copied file cannot
# make another work tree's emulator look like this instance.
rm -f "$pidfile"
printf 'pid=%s\ninstance=%s\nwork=%s\n' "$proc" "$O4_INSTANCE" "$O4_WORK" >"$pidfile"

booted=0
while :; do
  if grep -q 'Guest OS Boot Completed' "$logdir/Emulator.log" 2>/dev/null; then
    booted=1
    break
  fi
  if ! kill -0 "$proc" 2>/dev/null; then
    echo "emulator exited before boot (rc=$(wait "$proc" 2>/dev/null || echo ?))" >&2
    echo "--- $startlog" >&2
    tail -20 "$startlog" >&2 || true
    echo "--- qemu.log tail" >&2
    tail -20 "$logdir/qemu.log" >&2 || true
    # The process is gone; do not leave a stale pid for stop.sh's fallback.
    rm -f "$pidfile"
    exit 6
  fi
  elapsed=$(( $(date +%s) - start_ts ))
  if [ "$elapsed" -ge "$BOOT_TIMEOUT" ]; then
    o4_err "boot timeout after ${elapsed}s; stopping the emulator"
    # Remove the pidfile only if the stop succeeded: a failed stop means the
    # instance may still be alive and the file is the only handle on it.
    if "$HERE/stop.sh" >/dev/null 2>&1; then
      rm -f "$pidfile"
    fi
    exit 5
  fi
  sleep 2
done

elapsed=$(( $(date +%s) - start_ts ))
echo "boot completed in ${elapsed}s"

# hdc registration can lag the boot marker by a few seconds.
target=""
waited=0
while [ "$waited" -lt 30 ]; do
  if target="$(o4_hdc_target)"; then
    break
  fi
  target=""
  sleep 2
  waited=$((waited + 2))
done
if [ -z "$target" ]; then
  o4_err "guest booted but hdc does not have exactly one target; stopping the emulator"
  # Same shape as the boot-timeout path: never leave a booted instance behind
  # when this run reports failure, but keep the pidfile if the stop failed.
  if "$HERE/stop.sh" >/dev/null 2>&1; then
    rm -f "$pidfile"
  fi
  exit 7
fi

gl="$(grep -m1 'gl renderer' "$logdir/qemu.log" 2>/dev/null || true)"
echo "hdc_target=$target"
echo "boot_seconds=$elapsed"
echo "gpu_mode=$GPU_MODE"
if [ -n "$gl" ]; then echo "gpu_evidence=$gl"; fi
exit 0
