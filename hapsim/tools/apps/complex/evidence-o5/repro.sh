#!/usr/bin/env bash
# Re-run the P7-A O5 vertical slice.
#
#   repro.sh [WORK]                full route: two real recordings of
#                                  tools/apps/complex on phone7, then two
#                                  host-only replays and a byte comparison.
#                                  Needs DISPLAY/WAYLAND_DISPLAY, /dev/kvm, the
#                                  DevEco command-line tools and a deployed
#                                  phone7 instance.  Missing prerequisites
#                                  print HAPSIM-RECORD-SKIPPED and exit 2 —
#                                  record has no automatic gate and a skip is
#                                  never reported as success.
#   repro.sh --replay-only [WORK]  host-only: replay the committed
#                                  tests/fixtures/o5 twice, verify its
#                                  SHA256SUMS, compare both replays and the
#                                  replayed frames against the fixture.  No
#                                  device, no KVM.  This is what CI can run.
#
# Recordings and replays are large, so they go under WORK (default
# /tmp/hapsim-o5-evidence); evidence-o5/comparison.txt in git is a snapshot of
# one full run.
set -euo pipefail

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/../../../.." && pwd)
EMU="$REPO/tools/emulator"
CLT="${HAPSIM_CLT_ROOT:-/opt/command-line-tools}"
HDC="${HAPSIM_HDC:-$CLT/sdk/default/openharmony/toolchains/hdc}"
EMULATOR="${HAPSIM_EMULATOR:-$CLT/bin/Emulator}"
CLI="$REPO/target/debug/hapsim"
HAP="$HERE/../dist/entry-default-signed.hap"
PROFILE="$REPO/config/profiles/phone.json"
FIXTURE="$REPO/tests/fixtures/o5"
BUNDLE=com.hapsim.p6complex

mode=full
if [ "${1:-}" = "--replay-only" ]; then
  mode=replay
  shift
fi
WORK="${1:-/tmp/hapsim-o5-evidence}"

fail() { echo "o5-repro: $*" >&2; exit 1; }

ensure_cli() {
  [ -x "$CLI" ] && return 0
  local toolchain="$REPO/.work/toolchain" cargo_bin=""
  if command -v cargo >/dev/null 2>&1; then
    cargo_bin=cargo
  elif [ -x "$toolchain/cargo/bin/cargo" ]; then
    cargo_bin=$toolchain/cargo/bin/cargo
    export RUSTUP_HOME="${RUSTUP_HOME:-$toolchain/rustup}"
    export CARGO_HOME="${CARGO_HOME:-$toolchain/cargo}"
  elif [ -x "$HOME/.cargo/bin/cargo" ]; then
    cargo_bin=$HOME/.cargo/bin/cargo
  fi
  [ -n "$cargo_bin" ] || fail "missing $CLI and no cargo to build it"
  "$cargo_bin" build -q -p hapsim-cli || fail "cargo build -p hapsim-cli failed"
  [ -x "$CLI" ] || fail "missing $CLI after build"
}

replay_only() {
  [ -f "$FIXTURE/manifest.json" ] || fail "missing fixture at $FIXTURE"
  mkdir -p "$WORK"
  rm -rf "$WORK/replay-out1" "$WORK/replay-out2"
  for n in 1 2; do
    "$CLI" replay --bundle "$BUNDLE" --manifest "$FIXTURE/manifest.json" \
      --out "$WORK/replay-out$n" >"$WORK/replay-out$n.json" 2>"$WORK/replay-out$n.err" \
      || fail "replay out$n failed"
  done

  # The committed fixture itself must still verify (manifest included).
  ( cd "$FIXTURE" && sha256sum -c SHA256SUMS >/dev/null ) \
    || fail "fixture SHA256SUMS does not verify"

  # Two replays are one materialization: byte-identical trees.
  diff -r "$WORK/replay-out1" "$WORK/replay-out2" >/dev/null \
    || fail "the two replays differ"
  ( cd "$WORK/replay-out1" && sha256sum -c SHA256SUMS >/dev/null ) \
    || fail "replay out1 SHA256SUMS does not verify"

  # The replayed PNGs equal the recorded fixture frames.
  for f in frames/0001-01-home-initial.png frames/0002-02-home-tap.png \
           uitree/0001-01-home-initial.canon.txt uitree/0002-02-home-tap.canon.txt; do
    cmp "$WORK/replay-out1/$f" "$FIXTURE/$f" || fail "replayed $f differs from the fixture"
  done
  grep -q 'P6-COUNT: 0' "$WORK/replay-out1/uitree/0001-01-home-initial.canon.txt" \
    || fail "initial count is not 0"
  grep -q 'P6-COUNT: 1' "$WORK/replay-out1/uitree/0002-02-home-tap.canon.txt" \
    || fail "post-click count is not 1"

  echo "HAPSIM-O5-REPLAY-OK work=$WORK manifest_sha256=$(sha256sum "$FIXTURE/manifest.json" | cut -d' ' -f1)"
}

full() {
  local missing=0 p
  for p in "$HDC" "$EMULATOR" "$CLT/bin/hvigorw" "$PROFILE" \
           "$REPO/tools/emulator/start.sh" "$HAP"; do
    if [ ! -e "$p" ]; then
      echo "HAPSIM-RECORD-SKIPPED reason=missing-prerequisite path=$p" >&2
      missing=1
    fi
  done
  if [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
    echo "HAPSIM-RECORD-SKIPPED reason=no-display" >&2
    missing=1
  fi
  if [ ! -r /dev/kvm ]; then
    echo "HAPSIM-RECORD-SKIPPED reason=no-kvm" >&2
    missing=1
  fi
  if [ "$missing" = 1 ]; then
    echo "o5-repro: recording needs a real emulator; see README section 2" >&2
    exit 2
  fi

  export O4_DEPLOYED_ROOT="${O4_DEPLOYED_ROOT:-/tmp/o4m/deployed}"
  export O4_WORK="${O4_WORK:-/tmp/o4m}"
  export O4_HDC="$HDC" O4_EMULATOR="$EMULATOR" O4_INSTANCE=phone7

  mkdir -p "$WORK"
  started=0
  cleanup() { [ "$started" = 1 ] && "$EMU/stop.sh" >/dev/null 2>&1 || true; }
  trap cleanup EXIT

  "$EMU/start.sh" >"$WORK/start.log" 2>&1 \
    || { tail -20 "$WORK/start.log" >&2; fail "emulator did not start"; }
  started=1
  UDID=$("$HDC" shell bm get -u | grep -E '^[0-9A-Fa-f]{32,}$')
  [ -n "$UDID" ] || fail "no guest UDID"
  "$HERE/../build.sh" --device-id "$UDID" >"$WORK/build.log" 2>&1 \
    || { tail -20 "$WORK/build.log" >&2; fail "build/sign failed"; }

  for n in 1 2; do
    rm -rf "$WORK/run$n" "$WORK/out$n"
    "$CLI" record --via-emulator --out "$WORK/run$n" --hap "$HAP" --bundle "$BUNDLE" \
      --hdc "$HDC" --hilog-tag HAPSIM_P6 --profile "$PROFILE" --json \
      >"$WORK/run$n.json" 2>"$WORK/run$n.err" || fail "record run$n failed"
  done

  # Replay must not need the device: stop it first.
  "$EMU/stop.sh" >/dev/null 2>&1 || true
  started=0
  for n in 1 2; do
    "$CLI" replay --bundle "$BUNDLE" --manifest "$WORK/run$n/manifest.json" \
      --out "$WORK/out$n" >"$WORK/out$n.json" 2>"$WORK/out$n.err" || fail "replay out$n failed"
  done

  cmp "$WORK/run1/manifest.json" "$WORK/run2/manifest.json" || fail "manifests differ between runs"
  for f in frames/0001-01-home-initial.png frames/0002-02-home-tap.png \
           uitree/0001-01-home-initial.canon.txt uitree/0002-02-home-tap.canon.txt \
           input/events.json; do
    cmp "$WORK/run1/$f" "$WORK/run2/$f" || fail "recording asset differs: $f"
  done
  diff -r "$WORK/out1" "$WORK/out2" >/dev/null || fail "replays differ"
  cmp "$WORK/out1/frames/0001-01-home-initial.png" "$WORK/run1/frames/0001-01-home-initial.png" ||
    fail "replayed PNG is not byte-identical to the recording"

  grep -q 'P6-COUNT: 0' "$WORK/run1/uitree/0001-01-home-initial.canon.txt" || fail "initial count is not 0"
  grep -q 'P6-COUNT: 1' "$WORK/run1/uitree/0002-02-home-tap.canon.txt" || fail "post-click count is not 1"

  {
    echo "# O5 two-run record + host replay ($(date -u +%Y-%m-%dT%H:%M:%SZ))"
    echo "# host: $(uname -sr), HAP sha256 $(sha256sum "$HAP" | cut -d' ' -f1)"
    echo
    echo "## byte-identical across the two recordings (sha256 side A / side B, cmp rc)"
    for f in manifest.json frames/0001-01-home-initial.png frames/0002-02-home-tap.png \
             uitree/0001-01-home-initial.canon.txt uitree/0002-02-home-tap.canon.txt \
             input/events.json; do
      a=$(sha256sum "$WORK/run1/$f" | cut -d' ' -f1)
      b=$(sha256sum "$WORK/run2/$f" | cut -d' ' -f1)
      rc=0; cmp -s "$WORK/run1/$f" "$WORK/run2/$f" || rc=$?
      printf '%s  %s  sha_b=%s  cmp_rc=%d\n' "$a" "$f" "$b" "$rc"
    done
    echo
    echo "## host replay (emulator stopped); out1 replays run1, out2 replays run2"
    for f in replay.json SHA256SUMS frames/0001-01-home-initial.png frames/0002-02-home-tap.png \
             uitree/0001-01-home-initial.canon.txt uitree/0002-02-home-tap.canon.txt; do
      a=$(sha256sum "$WORK/out1/$f" | cut -d' ' -f1)
      b=$(sha256sum "$WORK/out2/$f" | cut -d' ' -f1)
      rc=0; cmp -s "$WORK/out1/$f" "$WORK/out2/$f" || rc=$?
      printf '%s  %s  sha_b=%s  cmp_rc=%d\n' "$a" "$f" "$b" "$rc"
    done
    echo
    echo "## exempt assets (may differ; both sides listed)"
    for f in uitree/0001-01-home-initial.json uitree/0002-02-home-tap.json \
             logs/0001-01-home-initial.hilog.txt logs/0002-02-home-tap.hilog.txt \
             record-info.json; do
      a=$(sha256sum "$WORK/run1/$f" | cut -d' ' -f1)
      b=$(sha256sum "$WORK/run2/$f" | cut -d' ' -f1)
      rc=0; cmp -s "$WORK/run1/$f" "$WORK/run2/$f" || rc=$?
      printf '%s  %s  sha_b=%s  cmp_rc=%d\n' "$a" "$f" "$b" "$rc"
    done
  } >"$WORK/comparison.txt"

  echo "HAPSIM-O5-REPRO-OK work=$WORK manifest_sha256=$(sha256sum "$WORK/run1/manifest.json" | cut -d' ' -f1)"
}

ensure_cli
if [ "$mode" = replay ]; then
  replay_only
else
  full
fi
