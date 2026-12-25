#!/usr/bin/env bash
# Re-run the O5 evidence for tools/apps/components (the second multi-step app).
#
#   repro.sh [WORK]                full route: build+sign the HAP for the
#                                  running guest UDID, then two unattended
#                                  recordings of dist/o5-steps.txt on phone7
#                                  and two host-only replays, with byte
#                                  comparisons.
#   repro.sh --replay-only [WORK]  host-only branch.  This app commits no O5
#                                  fixture (recordings are large), so the
#                                  branch says so and exits 2 instead of
#                                  pretending to replay something.
#
# The device mode needs DISPLAY/WAYLAND_DISPLAY, /dev/kvm, the DevEco
# command-line tools and a deployed phone7 instance.  Missing prerequisites
# print HAPSIM-RECORD-SKIPPED and exit 2 — record has no automatic gate and a
# skip is never reported as success.  HAPSIM_EMU_READY_MS defaults to 120000
# here: on this WSL2 host the first window after install can take far longer
# than the CLI's 15 s default.
#
# Recordings and replays are large, so they go under WORK (default
# /tmp/o5-components); evidence-o5/{comparison.txt,unattended.txt} in git are
# snapshots of one full run.
set -euo pipefail

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
APP=$(CDPATH= cd -- "$HERE/.." && pwd)
REPO=$(CDPATH= cd -- "$APP/../../.." && pwd)
EMU="$REPO/tools/emulator"
CLT="${HAPSIM_CLT_ROOT:-/opt/command-line-tools}"
HDC="${HAPSIM_HDC:-$CLT/sdk/default/openharmony/toolchains/hdc}"
EMULATOR="${HAPSIM_EMULATOR:-$CLT/bin/Emulator}"
CLI="$REPO/target/debug/hapsim"
PROFILE="$REPO/config/profiles/phone.json"
BUNDLE=com.hapsim.p6components
STEPS="$APP/dist/o5-steps.txt"

# The build/sign step writes into app-local scratch; the committed dist/ HAP
# is a snapshot and a repro run must not overwrite it in place.  The scratch
# directory has to stay under tools/apps because record refuses an entry HAP
# whose realpath is outside it (record-app-not-allowed); .work/ is gitignored.
HAP_DIR="$APP/.work/dist"
HAP="$HAP_DIR/entry-default-signed.hap"

FRAMES="frames/0001-01-home-initial.png frames/0002-02-detail.png \
frames/0003-03-home-back.png frames/0004-04-home-scrolled.png"
CANONS="uitree/0001-01-home-initial.canon.txt uitree/0002-02-detail.canon.txt \
uitree/0003-03-home-back.canon.txt uitree/0004-04-home-scrolled.canon.txt"

mode=full
case "${1:-}" in
  --replay-only) mode=replay; shift ;;
esac
WORK="${1:-/tmp/o5-components}"

fail() { echo "o5-components-repro: $*" >&2; exit 1; }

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
  echo "o5-components-repro: no committed O5 fixture for $BUNDLE;" >&2
  echo "this app stores only sha anchors and text in evidence-o5/ (frames are" >&2
  echo "large and not committed). Use the full mode, which records on a device" >&2
  echo "and replays the fresh recordings: $0 [WORK]" >&2
  exit 2
}

require_device() {
  local missing=0 p
  for p in "$HDC" "$EMULATOR" "$CLT/bin/hvigorw" "$PROFILE" \
           "$REPO/tools/emulator/start.sh" "$REPO/tools/emulator/stop.sh" \
           "$STEPS"; do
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
    echo "o5-components-repro: recording needs a real emulator; see README section 6" >&2
    exit 2
  fi
}

build_for_guest() {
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
  local udid
  udid=$("$HDC" shell bm get -u | tr -d '\r' | grep -E '^[0-9A-Fa-f]{32,}$')
  [ -n "$udid" ] || fail "no guest UDID"
  "$APP/build.sh" --device-id "$udid" --out "$HAP_DIR" >"$WORK/build.log" 2>&1 \
    || { tail -20 "$WORK/build.log" >&2; fail "build/sign failed"; }
  [ -f "$HAP" ] || fail "build did not produce $HAP"
  # Leave no device running: the recordings themselves are --unattended.
  "$EMU/stop.sh" >/dev/null 2>&1 || true
  started=0
}

assert_chain() {
  local run=$1
  grep -q '^cmp_home_title|Text|P6 COMPONENTS HOME$' "$run/uitree/0001-01-home-initial.canon.txt" \
    || fail "step 01 is not the components home page"
  grep -q '^cmp_cell_0|Text|CMP-CELL-0$' "$run/uitree/0001-01-home-initial.canon.txt" \
    || fail "step 01 cannot see the first grid cell"
  grep -q '^cmp_detail_title|Text|CMP DETAIL$' "$run/uitree/0002-02-detail.canon.txt" \
    || fail "step 02 did not open the detail page"
  grep -q '^cmp_slide_0|Text|CMP-SLIDE-ONE$' "$run/uitree/0002-02-detail.canon.txt" \
    || fail "step 02 cannot see the first swiper slide"
  grep -q '^cmp_home_open|Button|OPEN DETAIL$' "$run/uitree/0003-03-home-back.canon.txt" \
    || fail "step 03 did not return to the home page"
  grep -q '^cmp_cell_59|Text|CMP-CELL-59$' "$run/uitree/0004-04-home-scrolled.canon.txt" \
    || fail "step 04 cannot see the last grid cell after the swipe"
}

full() {
  require_device
  build_for_guest
  export HAPSIM_EMU_READY_MS="${HAPSIM_EMU_READY_MS:-120000}"
  for n in 1 2; do
    rm -rf "$WORK/run$n" "$WORK/out$n"
    "$CLI" record --via-emulator --unattended --out "$WORK/run$n" --hap "$HAP" \
      --bundle "$BUNDLE" --steps-file "$STEPS" --hdc "$HDC" \
      --hilog-tag HAPSIM_CMP --profile "$PROFILE" --max-runtime 900 --json \
      >"$WORK/run$n.json" 2>"$WORK/run$n.err" || fail "record run$n failed"
  done

  for n in 1 2; do
    "$CLI" replay --bundle "$BUNDLE" --manifest "$WORK/run$n/manifest.json" \
      --out "$WORK/out$n" >"$WORK/out$n.json" 2>"$WORK/out$n.err" || fail "replay out$n failed"
  done

  cmp "$WORK/run1/manifest.json" "$WORK/run2/manifest.json" || fail "manifests differ between runs"
  for f in $FRAMES $CANONS input/events.json; do
    cmp "$WORK/run1/$f" "$WORK/run2/$f" || fail "recording asset differs: $f"
  done
  diff -r "$WORK/out1" "$WORK/out2" >/dev/null || fail "replays differ"
  for f in $FRAMES; do
    cmp "$WORK/out1/$f" "$WORK/run1/$f" ||
      fail "replayed $f is not byte-identical to the recording"
  done

  assert_chain "$WORK/run1"
  assert_chain "$WORK/run2"

  {
    echo "# O5 two-run unattended record + host replay, tools/apps/components ($(date -u +%Y-%m-%dT%H:%M:%SZ))"
    echo "# host: $(uname -sr), HAP sha256 $(sha256sum "$HAP" | cut -d' ' -f1)"
    echo "# steps: tools/apps/components/dist/o5-steps.txt"
    echo
    echo "## byte-identical across the two recordings (sha256 side A / side B, cmp rc)"
    for f in manifest.json $FRAMES $CANONS input/events.json; do
      a=$(sha256sum "$WORK/run1/$f" | cut -d' ' -f1)
      b=$(sha256sum "$WORK/run2/$f" | cut -d' ' -f1)
      rc=0; cmp -s "$WORK/run1/$f" "$WORK/run2/$f" || rc=$?
      printf '%s  %s  sha_b=%s  cmp_rc=%d\n' "$a" "$f" "$b" "$rc"
    done
    echo
    echo "## host replay (no device); out1 replays run1, out2 replays run2"
    for f in replay.json SHA256SUMS $FRAMES $CANONS; do
      a=$(sha256sum "$WORK/out1/$f" | cut -d' ' -f1)
      b=$(sha256sum "$WORK/out2/$f" | cut -d' ' -f1)
      rc=0; cmp -s "$WORK/out1/$f" "$WORK/out2/$f" || rc=$?
      printf '%s  %s  sha_b=%s  cmp_rc=%d\n' "$a" "$f" "$b" "$rc"
    done
    echo
    echo "## replay PNG == recording PNG (out1 vs run1)"
    for f in $FRAMES; do
      a=$(sha256sum "$WORK/out1/$f" | cut -d' ' -f1)
      b=$(sha256sum "$WORK/run1/$f" | cut -d' ' -f1)
      rc=0; cmp -s "$WORK/out1/$f" "$WORK/run1/$f" || rc=$?
      printf '%s  %s  sha_b=%s  cmp_rc=%d\n' "$a" "$f" "$b" "$rc"
    done
    echo
    echo "## exempt assets (may differ; both sides listed)"
    exempt=$(cd "$WORK/run1" && ls uitree/*.json logs/*.hilog.txt record-info.json 2>/dev/null || true)
    [ -n "$exempt" ] || exempt="(none)"
    for f in $exempt; do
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
