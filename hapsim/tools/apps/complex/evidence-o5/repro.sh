#!/usr/bin/env bash
# Re-run the P7-A O5 vertical slice: two real recordings of tools/apps/complex
# on phone7, then two host-only replays, and a byte-comparison of the
# deterministic assets.  Writes everything (frames are large) under
# $1, default /tmp/hapsim-o5-evidence; evidence-o5/comparison.txt in git is a
# snapshot of one such run.
#
# Requirements: DISPLAY/WAYLAND_DISPLAY, /dev/kvm, the DevEco command-line
# tools, and a deployed phone7 instance.  O4_DEPLOYED_ROOT defaults to
# /tmp/o4m/deployed; O4_WORK defaults to /tmp/o4m.  Not called by any gate.
set -euo pipefail

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/../../.." && pwd)
EMU="$REPO/tools/emulator"
CLT="${HAPSIM_CLT_ROOT:-/opt/command-line-tools}"
HDC="${HAPSIM_HDC:-$CLT/sdk/default/openharmony/toolchains/hdc}"
EMULATOR="${HAPSIM_EMULATOR:-$CLT/bin/Emulator}"
CLI="$REPO/target/debug/hapsim"
HAP="$HERE/dist/entry-default-signed.hap"
PROFILE="$REPO/config/profiles/phone.json"
BUNDLE=com.hapsim.p6complex
WORK="${1:-/tmp/hapsim-o5-evidence}"

export O4_DEPLOYED_ROOT="${O4_DEPLOYED_ROOT:-/tmp/o4m/deployed}"
export O4_WORK="${O4_WORK:-/tmp/o4m}"
export O4_HDC="$HDC" O4_EMULATOR="$EMULATOR" O4_INSTANCE=phone7

fail() { echo "o5-repro: $*" >&2; exit 1; }
for p in "$HDC" "$EMULATOR" "$CLT/bin/hvigorw" "$PROFILE" "$REPO/tools/emulator/start.sh" "$CLI"; do
  [ -e "$p" ] || fail "missing prerequisite: $p"
done
[ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] || fail "no DISPLAY/WAYLAND_DISPLAY"
[ -r /dev/kvm ] || fail "/dev/kvm is not readable"

mkdir -p "$WORK"
started=0
cleanup() { [ "$started" = 1 ] && "$EMU/stop.sh" >/dev/null 2>&1 || true; }
trap cleanup EXIT

"$EMU/start.sh" >"$WORK/start.log" 2>&1 || { tail -20 "$WORK/start.log" >&2; fail "emulator did not start"; }
started=1
UDID=$("$HDC" shell bm get -u | grep -E '^[0-9A-Fa-f]{32,}$')
[ -n "$UDID" ] || fail "no guest UDID"
"$HERE/build.sh" --device-id "$UDID" >"$WORK/build.log" 2>&1 || { tail -20 "$WORK/build.log" >&2; fail "build/sign failed"; }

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
  echo "## byte-identical across the two recordings"
  for f in manifest.json frames/0001-01-home-initial.png frames/0002-02-home-tap.png \
           uitree/0001-01-home-initial.canon.txt uitree/0002-02-home-tap.canon.txt \
           input/events.json; do
    printf '%s  %s  cmp=identical\n' "$(sha256sum "$WORK/run1/$f" | cut -d' ' -f1)" "$f"
  done
  echo
  echo "## host replay (emulator stopped)"
  for f in replay.json SHA256SUMS frames/0001-01-home-initial.png frames/0002-02-home-tap.png \
           uitree/0001-01-home-initial.canon.txt uitree/0002-02-home-tap.canon.txt; do
    printf '%s  %s  cmp=identical\n' "$(sha256sum "$WORK/out1/$f" | cut -d' ' -f1)" "$f"
  done
  echo
  echo "## exempt assets (may differ)"
  sha256sum "$WORK/run1"/uitree/*.json "$WORK/run2"/uitree/*.json \
            "$WORK/run1"/logs/* "$WORK/run2"/logs/* \
            "$WORK/run1/record-info.json" "$WORK/run2/record-info.json"
} >"$WORK/comparison.txt"

echo "HAPSIM-O5-REPRO-OK work=$WORK manifest_sha256=$(sha256sum "$WORK/run1/manifest.json" | cut -d' ' -f1)"
