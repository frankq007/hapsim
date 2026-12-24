#!/usr/bin/env bash
# Re-run the O5 vertical slices (P7-A two-frame + P7-B chain + P7-B fidelity).
#
#   repro.sh [WORK]                full P7-B route: two real recordings of the
#                                  six-step chain on phone7, then two
#                                  host-only replays and a byte comparison.
#                                  HAPSIM_O5_STEPS=short records the P7-A
#                                  two-frame script instead.
#   repro.sh --replay-only [WORK]  host-only: replay the committed
#                                  tests/fixtures/o5 twice, verify its
#                                  SHA256SUMS, compare both replays and the
#                                  replayed frames against the fixture.  No
#                                  device, no KVM.  This is what CI can run.
#   repro.sh --fidelity [WORK]     P7-B ②: two real recordings of the
#                                  Column/Text-only Fidelity page, two host D1
#                                  renders, byte comparisons and the
#                                  compare_frames.py report.
#
# The two device modes need DISPLAY/WAYLAND_DISPLAY, /dev/kvm, the DevEco
# command-line tools and a deployed phone7 instance; they rebuild/sign the HAP
# for the running guest UDID.  Missing prerequisites print
# HAPSIM-RECORD-SKIPPED and exit 2 — record has no automatic gate and a skip is
# never reported as success.  HAPSIM_EMU_READY_MS defaults to 120000 here: on
# this WSL2 host the first window after install can take far longer than the
# CLI's 15 s default.
#
# Recordings and replays are large, so they go under WORK (default
# /tmp/hapsim-o5-evidence); evidence-o5/comparison.txt and
# evidence-o5/fidelity/ in git are snapshots of one full run.
set -euo pipefail

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/../../../.." && pwd)
EMU="$REPO/tools/emulator"
CLT="${HAPSIM_CLT_ROOT:-/opt/command-line-tools}"
HDC="${HAPSIM_HDC:-$CLT/sdk/default/openharmony/toolchains/hdc}"
EMULATOR="${HAPSIM_EMULATOR:-$CLT/bin/Emulator}"
CLI="$REPO/target/debug/hapsim"
PROFILE="$REPO/config/profiles/phone.json"
FIXTURE="$REPO/tests/fixtures/o5"
COMPARE="$REPO/tools/o5/compare_frames.py"
BUNDLE=com.hapsim.p6complex
STEPS="${HAPSIM_O5_STEPS:-default}"

mode=full
case "${1:-}" in
  --replay-only) mode=replay; shift ;;
  --fidelity) mode=fidelity; shift ;;
esac
WORK="${1:-/tmp/hapsim-o5-evidence}"
# Build/sign into an app-local scratch directory.  The committed dist/ HAP is
# referenced by the P6 evidence (evidence/run1/run.json, dist/*.sha256); a repro
# run must never overwrite it in place.  The scratch directory has to stay
# under tools/apps because record refuses an entry HAP whose realpath is
# outside it (record-app-not-allowed); .work/ is gitignored at every level.
HAP_DIR="$HERE/../.work/dist"
HAP="$HAP_DIR/entry-default-signed.hap"

fail() { echo "o5-repro: $*" >&2; exit 1; }

if [ "$STEPS" = short ]; then
  FRAMES="frames/0001-01-home-initial.png frames/0002-02-home-tap.png"
  CANONS="uitree/0001-01-home-initial.canon.txt uitree/0002-02-home-tap.canon.txt"
elif [ "$STEPS" = default ]; then
  FRAMES="frames/0001-01-home-initial.png frames/0002-02-detail.png \
frames/0003-03-home-back.png frames/0004-04-settings.png \
frames/0005-05-settings-toggle.png frames/0006-06-settings-scrolled.png"
  CANONS="uitree/0001-01-home-initial.canon.txt uitree/0002-02-detail.canon.txt \
uitree/0003-03-home-back.canon.txt uitree/0004-04-settings.canon.txt \
uitree/0005-05-settings-toggle.canon.txt uitree/0006-06-settings-scrolled.canon.txt"
else
  fail "HAPSIM_O5_STEPS must be default or short (got '$STEPS')"
fi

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

require_device() {
  local missing=0 p
  for p in "$HDC" "$EMULATOR" "$CLT/bin/hvigorw" "$PROFILE" \
           "$REPO/tools/emulator/start.sh" "$REPO/arkts/page/build.sh" \
           "$COMPARE"; do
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
}

start_device() {
  export O4_DEPLOYED_ROOT="${O4_DEPLOYED_ROOT:-/tmp/o4m/deployed}"
  export O4_WORK="${O4_WORK:-/tmp/o4m}"
  export O4_HDC="$HDC" O4_EMULATOR="$EMULATOR" O4_INSTANCE=phone7
  export HAPSIM_EMU_READY_MS="${HAPSIM_EMU_READY_MS:-120000}"
  mkdir -p "$WORK"
  started=0
  cleanup() { [ "$started" = 1 ] && "$EMU/stop.sh" >/dev/null 2>&1 || true; }
  trap cleanup EXIT

  "$EMU/start.sh" >"$WORK/start.log" 2>&1 \
    || { tail -20 "$WORK/start.log" >&2; fail "emulator did not start"; }
  started=1
  UDID=$("$HDC" shell bm get -u | tr -d '\r' | grep -E '^[0-9A-Fa-f]{32,}$')
  [ -n "$UDID" ] || fail "no guest UDID"
  "$HERE/../build.sh" --device-id "$UDID" --out "$HAP_DIR" >"$WORK/build.log" 2>&1 \
    || { tail -20 "$WORK/build.log" >&2; fail "build/sign failed"; }
  [ -f "$HAP" ] || fail "build did not produce $HAP"
}

assert_chain() {
  local run=$1
  grep -q '^p6_home_title|Text|P6 COMPLEX HOME$' "$run/uitree/0001-01-home-initial.canon.txt" \
    || fail "step 01 is not the home page"
  grep -q '^p6_home_count|Text|P6-COUNT: 0$' "$run/uitree/0001-01-home-initial.canon.txt" \
    || fail "step 01 count is not 0"
  grep -q '^p6_detail_item|Text|P6-DETAIL-ITEM: alpha$' "$run/uitree/0002-02-detail.canon.txt" \
    || fail "step 02 did not open Detail for alpha"
  grep -q '^p6_home_count|Text|P6-COUNT: 0$' "$run/uitree/0003-03-home-back.canon.txt" \
    || fail "step 03 did not return to the untouched home page"
  grep -q '^p6_settings_state|Text|P6-SETTINGS-STATE: off$' "$run/uitree/0004-04-settings.canon.txt" \
    || fail "step 04 toggle is not off"
  grep -q '^p6_settings_state|Text|P6-SETTINGS-STATE: on$' "$run/uitree/0005-05-settings-toggle.canon.txt" \
    || fail "step 05 toggle did not flip on"
  grep -q '^p6_settings_tail|Text|P6-SETTINGS-TAIL$' "$run/uitree/0006-06-settings-scrolled.canon.txt" \
    || fail "step 06 cannot see the settings tail"
}

full() {
  require_device
  start_device
  for n in 1 2; do
    rm -rf "$WORK/run$n" "$WORK/out$n"
    "$CLI" record --via-emulator --out "$WORK/run$n" --hap "$HAP" --bundle "$BUNDLE" \
      --steps "$STEPS" --hdc "$HDC" --hilog-tag HAPSIM_P6 --profile "$PROFILE" --json \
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
  for f in $FRAMES $CANONS input/events.json; do
    cmp "$WORK/run1/$f" "$WORK/run2/$f" || fail "recording asset differs: $f"
  done
  diff -r "$WORK/out1" "$WORK/out2" >/dev/null || fail "replays differ"
  for f in $FRAMES; do
    cmp "$WORK/out1/$f" "$WORK/run1/$f" ||
      fail "replayed $f is not byte-identical to the recording"
  done

  if [ "$STEPS" = short ]; then
    grep -q 'P6-COUNT: 0' "$WORK/run1/uitree/0001-01-home-initial.canon.txt" || fail "initial count is not 0"
    grep -q 'P6-COUNT: 1' "$WORK/run1/uitree/0002-02-home-tap.canon.txt" || fail "post-click count is not 1"
  else
    assert_chain "$WORK/run1"
  fi

  {
    echo "# O5 two-run record + host replay ($(date -u +%Y-%m-%dT%H:%M:%SZ))"
    echo "# host: $(uname -sr), HAP sha256 $(sha256sum "$HAP" | cut -d' ' -f1)"
    echo "# steps: $STEPS"
    echo
    echo "## byte-identical across the two recordings (sha256 side A / side B, cmp rc)"
    for f in manifest.json $FRAMES $CANONS input/events.json; do
      a=$(sha256sum "$WORK/run1/$f" | cut -d' ' -f1)
      b=$(sha256sum "$WORK/run2/$f" | cut -d' ' -f1)
      rc=0; cmp -s "$WORK/run1/$f" "$WORK/run2/$f" || rc=$?
      printf '%s  %s  sha_b=%s  cmp_rc=%d\n' "$a" "$f" "$b" "$rc"
    done
    echo
    echo "## host replay (emulator stopped); out1 replays run1, out2 replays run2"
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

fidelity() {
  require_device
  start_device
  for n in 1 2; do
    rm -rf "$WORK/fidelity-ace$n"
    "$CLI" record --via-emulator --out "$WORK/fidelity-ace$n" --hap "$HAP" \
      --bundle "$BUNDLE" --ability FidelityAbility --steps none \
      --hdc "$HDC" --hilog-tag HAPSIM_P6 --profile "$PROFILE" --json \
      >"$WORK/fidelity-ace$n.json" 2>"$WORK/fidelity-ace$n.err" \
      || fail "fidelity record $n failed"
  done
  "$EMU/stop.sh" >/dev/null 2>&1 || true
  started=0

  # Fidelity.ets carries inspector ids, so its canonical tree is no longer
  # empty and the first two-dump comparison becomes meaningful (it used to
  # compare two empty trees).  That is discrimination, not waiting:
  # treePolls=2 means the first round converged with no extra sleep (the
  # count itself only lands in the non-committed record-info.json).  Prove the
  # frame is the loaded page rather than the start window before comparing
  # pixels.
  grep -q 'HAPSIM_P6_FIDELITY_LOADED' \
    "$WORK/fidelity-ace1/logs/0001-01-initial.hilog.txt" \
    || fail "fidelity recording did not log HAPSIM_P6_FIDELITY_LOADED"

  cmp "$WORK/fidelity-ace1/manifest.json" "$WORK/fidelity-ace2/manifest.json" \
    || fail "fidelity manifests differ between recordings"
  cmp "$WORK/fidelity-ace1/frames/0001-01-initial.png" \
      "$WORK/fidelity-ace2/frames/0001-01-initial.png" \
    || fail "the two real-ACE fidelity frames differ"

  "$HERE/d1_frame.sh" --out "$WORK/fidelity-d1-1.png" --size 418x920 >/dev/null \
    || fail "D1 render 1 failed"
  "$HERE/d1_frame.sh" --out "$WORK/fidelity-d1-2.png" --size 418x920 >/dev/null \
    || fail "D1 render 2 failed"
  cmp "$WORK/fidelity-d1-1.png" "$WORK/fidelity-d1-2.png" \
    || fail "the two D1 frames differ"

  rm -rf "$WORK/fidelity-compare" "$WORK/fidelity/ace" "$WORK/fidelity/d1"
  mkdir -p "$WORK/fidelity/ace" "$WORK/fidelity/d1"
  cp "$WORK/fidelity-ace1/frames/0001-01-initial.png" "$WORK/fidelity/ace/0001-fidelity.png"
  cp "$WORK/fidelity-d1-1.png" "$WORK/fidelity/d1/0001-fidelity.png"
  python3 -I "$COMPARE" --ace "$WORK/fidelity/ace" --d1 "$WORK/fidelity/d1" \
    --out "$WORK/fidelity-compare" \
    --ace-label "phone7 real ACE, record --steps none --ability FidelityAbility (frame not committed; see evidence-o5/README.md)" \
    --d1-label "host D1 engine, evidence-o5/d1_frame.sh --size 418x920 (frame not committed)" \
    --note "same page (tools/apps/complex pages/Fidelity + fidelity/page.js), same 418x920 normalized app window" \
    >/dev/null || fail "compare_frames.py failed"

  echo "HAPSIM-O5-FIDELITY-OK work=$WORK report=$WORK/fidelity-compare/report.md"
  echo "ace_frame_sha256=$(sha256sum "$WORK/fidelity/ace/0001-fidelity.png" | cut -d' ' -f1)"
  echo "d1_frame_sha256=$(sha256sum "$WORK/fidelity/d1/0001-fidelity.png" | cut -d' ' -f1)"
}

ensure_cli
if [ "$mode" = replay ]; then
  replay_only
elif [ "$mode" = fidelity ]; then
  fidelity
else
  full
fi
