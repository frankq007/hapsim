#!/usr/bin/env bash
# P6-1B complex app end-to-end: build+sign, `hapsim run --via-emulator`,
# real hdc/uitest interaction, per-step screenshot/UITree evidence, twice.
#
# This is evidence tooling, not a gate: it needs a display, /dev/kvm and the
# DevEco command-line tools. It starts the emulator from a copy of the deployed
# phone7 instance, stops it on exit, and proves the original instance was not
# written. Every HAP is rebuilt and re-signed for the guest UDID first.
#
# Evidence (committed): evidence/run1|run2/<step>/{screenshot.png,uitree.json,
# uitree-canon.txt}, evidence/run1|run2/hilog.txt, SHA256SUMS, consistency.txt.
#
# Environment overrides:
#   HAPSIM_CLT_ROOT   command-line-tools root (default /opt/command-line-tools)
#   HAPSIM_HDC        hdc binary
#   HAPSIM_EMULATOR   emulator binary
#   HAPSIM_P6_KEEP=1  keep the temporary work directory
set -euo pipefail

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/../../.." && pwd)
EMU="$REPO/tools/emulator"
CLT="${HAPSIM_CLT_ROOT:-/opt/command-line-tools}"
HDC="${HAPSIM_HDC:-$CLT/sdk/default/openharmony/toolchains/hdc}"
EMULATOR="${HAPSIM_EMULATOR:-$CLT/bin/Emulator}"
HVIGORW="$CLT/bin/hvigorw"
NODE="$CLT/tool/node/bin/node"

BUNDLE=com.hapsim.p6complex
ABILITY=EntryAbility
INSTANCE=phone7
HAP="$HERE/dist/entry-default-signed.hap"
PROFILE="$REPO/config/profiles/phone.json"
EVID="$HERE/evidence"
CLI="$REPO/target/debug/hapsim"

err() { printf 'p6-e2e: %s\n' "$*" >&2; }
fail() { err "FAIL: $*"; exit 1; }

for p in "$HDC" "$EMULATOR" "$HVIGORW" "$NODE" "$REPO/tools/emulator/start.sh" "$PROFILE"; do
  [ -e "$p" ] || fail "missing prerequisite: $p"
done
[ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] || fail "no DISPLAY/WAYLAND_DISPLAY (windowed emulator required)"
[ -r /dev/kvm ] || fail "/dev/kvm is not readable"

export O4_HDC="$HDC" O4_BUNDLE="$BUNDLE" O4_INSTANCE="$INSTANCE" O4_EMULATOR="$EMULATOR"
# shellcheck source=../../emulator/common.sh
. "$EMU/common.sh"
o4_defaults

if [ -n "$(o4_running_pid)" ]; then
  fail "instance $INSTANCE is already running; stop it first (this script owns the lifecycle)"
fi

WORK=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p6-e2e.XXXXXX")
started=0
cleanup() {
  if [ "$started" -eq 1 ]; then
    "$EMU/stop.sh" >/dev/null 2>&1 || true
  fi
  if [ "${HAPSIM_P6_KEEP:-0}" = "1" ]; then
    err "kept work dir $WORK"
  else
    rm -rf "$WORK"
  fi
}
trap 'cleanup' EXIT
trap 'cleanup; exit 130' INT
trap 'cleanup; exit 143' TERM HUP

jget() {
  python3 -I -c '
import json, sys
value = json.load(open(sys.argv[1]))
for key in sys.argv[2].split("."):
    value = value[key]
if value is True:
    print("true")
elif value is False:
    print("false")
elif value is None:
    print("null")
else:
    print(value)
' "$1" "$2"
}

record_original() {
  local orig="$O4_DEPLOYED_ROOT/$INSTANCE"
  local f
  for f in config.ini hardware-qemu.ini huawei-settings.cfg; do
    [ -f "$orig/$f" ] && sha256sum "$orig/$f"
  done
  for f in "$orig"/*.qcow2; do
    [ -e "$f" ] || continue
    stat -c '%Y %s %n' "$f"
  done
}

hdc_shell() { "$HDC" -t "$DEVICE" shell "$*"; }

capture_step() {
  local dir="$1"
  mkdir -p "$dir"
  "$EMU/screenshot.sh" "$dir/screenshot.png" >/dev/null
  "$EMU/dump.sh" --bundle "$BUNDLE" "$dir/uitree.json" >/dev/null
  python3 -I "$HERE/verify_p6.py" "$dir/uitree.json" --canon > "$dir/uitree-canon.txt"
}

click_id() {
  local tree="$1" id="$2" center x y
  center=$(python3 -I "$HERE/verify_p6.py" "$tree" --center "$id")
  read -r x y <<<"$center"
  case "${x:-}${y:-}" in
    *[!0-9]*|"") fail "bad centre for $id: $center" ;;
  esac
  hdc_shell "uitest uiInput click $x $y" >/dev/null
  sleep 2
}

png_size() {
  python3 -I - "$1" <<'PY'
import struct, sys
data = open(sys.argv[1], "rb").read()
width, height = struct.unpack(">II", data[16:24])
print(width, height)
PY
}

assert_run_json() {
  local json="$1" stderr_file="$2"
  [ "$(jget "$json" schemaVersion)" = 1 ] || fail "schemaVersion"
  [ "$(jget "$json" viaEmulator)" = true ] || fail "viaEmulator"
  [ "$(jget "$json" appStarted)" = true ] || fail "appStarted"
  [ "$(jget "$json" exitCode)" = 0 ] || fail "exitCode"
  [ "$(jget "$json" bundle)" = "$BUNDLE" ] || fail "bundle"
  # The run is invoked without --ability: the entry ability must be discovered
  # from module.json5's mainElement.
  [ "$(jget "$json" ability)" = "$ABILITY" ] || fail "ability was not discovered as $ABILITY"
  [ "$(jget "$json" hapSha256)" = "$(sha256sum "$HAP" | cut -d' ' -f1)" ] || fail "hapSha256"
  [ "$(jget "$json" hilogTag)" = HAPSIM_P6 ] || fail "hilogTag is not HAPSIM_P6"
  local hilog_lines
  hilog_lines=$(jget "$json" hilogLines)
  [ "$hilog_lines" -gt 0 ] || fail "product hilog capture is empty (hilogLines=$hilog_lines)"
  local name path
  for name in screenshot uitree hilog; do
    path=$(jget "$json" "evidence.$name.path")
    [ -f "$path" ] || fail "missing $name evidence at $path"
    [ "$(stat -c '%a' "$path")" = 600 ] || fail "$name evidence is not 0600"
    [ "$(jget "$json" "evidence.$name.sha256")" = "$(sha256sum "$path" | cut -d' ' -f1)" ] \
      || fail "$name sha256 mismatch"
  done
  [ "$(stat -c '%a' "$(jget "$json" evidenceDir)")" = 700 ] || fail "evidence dir is not 0700"
  [ "$(od -An -tx1 -N8 "$(jget "$json" evidence.screenshot.path)" | tr -d ' \n')" = 89504e470d0a1a0a ] \
    || fail "screenshot is not a PNG"
  grep -q 'P6 COMPLEX HOME' "$(jget "$json" evidence.uitree.path)" \
    || fail "hapsim UITree does not contain the home title"
  grep -q "$BUNDLE" "$stderr_file" || fail "stderr does not name the bundle"
  local prev=0 needle n
  for needle in 'HAPSIM-EMU-START ' 'HAPSIM-EMU-INSTALL ok ' 'HAPSIM-EMU-LAUNCH ok ' 'HAPSIM-EMU-COLLECT ok '; do
    n=$(grep -n "$needle" "$stderr_file" | head -n 1 | cut -d: -f1)
    [ -n "$n" ] || fail "stderr missing '$needle'"
    [ "$n" -gt "$prev" ] || fail "stderr '$needle' out of order"
    prev=$n
  done
  grep -q 'HAPSIM-EMU-FAIL' "$stderr_file" && fail "run emitted HAPSIM-EMU-FAIL" || true
}

# ---------------------------------------------------------------------------
# toolchain versions (recorded as evidence)
# ---------------------------------------------------------------------------
echo "== record environment"
mkdir -p "$EVID/environment"
record_original > "$WORK/original-before.txt"
cp "$WORK/original-before.txt" "$EVID/environment/original-before.txt"
{
  echo "== HarmonyOS Emulator"
  "$EMULATOR" --version 2>&1 | head -1
  echo "== hdc"
  "$HDC" version 2>&1 | head -1
  echo "== command-line-tools"
  sed -n '2p;3p' "$CLT/version.txt" 2>/dev/null || true
  echo "== hvigorw"
  "$HVIGORW" --version 2>&1 | tail -1
  echo "== node"
  "$NODE" --version 2>&1
  echo "== system image"
  find "$HOME/Library/Huawei/Sdk/system-image" -maxdepth 3 -name info.json 2>/dev/null \
    | sort | while read -r f; do printf '%s: ' "$f"; tr -d '\n ' < "$f"; echo; done
} > "$EVID/environment/versions.txt"

# ---------------------------------------------------------------------------
# emulator up -> UDID -> build+sign
# ---------------------------------------------------------------------------
echo "== start emulator ($INSTANCE)"
"$EMU/start.sh" > "$WORK/start.log" 2>&1 || { tail -30 "$WORK/start.log" >&2; fail "start.sh failed"; }
started=1
cat "$WORK/start.log" > "$EVID/environment/start.log"
DEVICE=$(o4_hdc_target) || fail "no single hdc target"
echo "device=$DEVICE"

UDID=$(hdc_shell "bm get -u" | tr -d '\r' | grep -E '^[0-9A-Fa-f]{32,}$' | head -1)
[ -n "$UDID" ] || fail "cannot read the guest UDID (hdc shell bm get -u)"
echo "udid=$UDID"

echo "== build + sign HAP"
"$HERE/build.sh" --device-id "$UDID" > "$WORK/build.log" 2>&1 \
  || { tail -30 "$WORK/build.log" >&2; fail "build.sh failed"; }
tail -4 "$WORK/build.log" >&2
[ -f "$HAP" ] || fail "signed HAP missing: $HAP"
HAP_SHA=$(sha256sum "$HAP" | cut -d' ' -f1)
HAP_SIZE=$(stat -c %s "$HAP")
[ "$HAP_SIZE" -le $((5 * 1024 * 1024)) ] || fail "signed HAP is ${HAP_SIZE} bytes (>5 MB); do not commit dist/"
{
  echo "hap=$HAP"
  echo "sha256=$HAP_SHA"
  echo "size=$HAP_SIZE"
  echo "bundle=$BUNDLE"
  echo "ability=$ABILITY"
  echo "udid=$UDID"
} > "$EVID/environment/hap.txt"
echo "hap sha256=$HAP_SHA size=$HAP_SIZE"

echo "== build CLI"
toolchain="$REPO/.work/toolchain"
if [ -x "$toolchain/cargo/bin/cargo" ]; then
  RUSTUP_HOME="${RUSTUP_HOME:-$toolchain/rustup}" CARGO_HOME="${CARGO_HOME:-$toolchain/cargo}" \
    "$toolchain/cargo/bin/cargo" build -q -p hapsim-cli
else
  command -v cargo >/dev/null 2>&1 || fail "cargo not found"
  cargo build -q -p hapsim-cli
fi
[ -x "$CLI" ] || fail "missing CLI: $CLI"

# ---------------------------------------------------------------------------
# one full run
# ---------------------------------------------------------------------------
run_once() {
  local n="$1"
  local run_dir="$EVID/run$n"
  local data="$WORK/data-run$n"
  rm -rf "$run_dir" "$data"
  mkdir -p "$run_dir"

  echo "== run $n: hapsim run --via-emulator (no --ability)"
  set +e
  "$CLI" run "$BUNDLE" --hap "$HAP" --via-emulator --hdc "$HDC" \
    --hilog-tag HAPSIM_P6 \
    --data-root "$data" --instance p6 --profile "$PROFILE" \
    > "$run_dir/run.json" 2> "$run_dir/run.stderr"
  local rc=$?
  set -e
  [ "$rc" -eq 0 ] || { cat "$run_dir/run.stderr" >&2; cat "$run_dir/run.json" >&2; fail "run $n exited $rc"; }
  assert_run_json "$run_dir/run.json" "$run_dir/run.stderr"
  # Keep the product path's own three artifacts next to the record.
  mkdir -p "$run_dir/hapsim"
  cp "$(jget "$run_dir/run.json" evidence.screenshot.path)" "$run_dir/hapsim/screenshot.png"
  cp "$(jget "$run_dir/run.json" evidence.uitree.path)" "$run_dir/hapsim/uitree.json"
  cp "$(jget "$run_dir/run.json" evidence.hilog.path)" "$run_dir/hapsim/hilog.txt"
  # The product path now captures the app's own tag, so the startup marker must
  # already be there; the early/late snapshots below stay as the interaction
  # and log-ring-rotation backstop.
  grep -q 'HAPSIM_P6_ABILITY_CREATE' "$run_dir/hapsim/hilog.txt" \
    || fail "product hilog.txt lacks HAPSIM_P6_ABILITY_CREATE"

  # Early hilog snapshot: startup + the 1s async marker. A late snapshot alone
  # can lose them because the guest log buffer rotates.
  local early="$WORK/hilog-run$n-early.txt" late="$WORK/hilog-run$n-late.txt"
  hdc_shell "hilog -x -T HAPSIM_P6" > "$early" 2>&1 || true
  grep -q 'HAPSIM_P6_ASYNC_DONE' "$early" || fail "early hilog has no ASYNC_DONE marker"

  echo "== run $n: step 01 home-initial"
  capture_step "$run_dir/01-home-initial"
  local T="$run_dir/01-home-initial/uitree.json"
  python3 -I "$HERE/verify_p6.py" "$T" \
    --has p6_home_title --has p6_home_locale --has p6_home_image \
    --assert-eq 'p6_home_title=P6 COMPLEX HOME' \
    --assert-eq 'p6_home_async=P6-ASYNC: done' \
    --assert-eq 'p6_home_count=P6-COUNT: 0' \
    --assert-eq 'p6_item_0=OPEN alpha' \
    --assert-eq 'p6_item_4=OPEN echo'
  local loc
  loc=$(python3 -I "$HERE/verify_p6.py" "$T" --text p6_home_locale)
  case "$loc" in
    "Hapsim base locale"|"Hapsim 简体中文"|"Hapsim English (en_US)") ;;
    *) fail "unexpected locale value: $loc" ;;
  esac
  echo "locale=$loc"
  read -r ix0 iy0 ix1 iy1 < <(python3 -I "$HERE/verify_p6.py" "$T" --bounds p6_home_image)
  python3 -I "$EMU/png_sample.py" "$run_dir/01-home-initial/screenshot.png" \
    --sample "badge:$(( (ix0 + ix1) / 2 )),$(( (iy0 + iy1) / 2 ))" \
    --expect badge=1E88E5 --tolerance 4 > "$run_dir/01-home-initial/pixel-check.txt"
  cat "$run_dir/01-home-initial/pixel-check.txt"

  echo "== run $n: step 02 home-tap (counter @State)"
  click_id "$T" p6_home_tap
  capture_step "$run_dir/02-home-tap"
  T="$run_dir/02-home-tap/uitree.json"
  python3 -I "$HERE/verify_p6.py" "$T" \
    --assert-eq 'p6_home_count=P6-COUNT: 1' \
    --assert-eq 'p6_home_tap=TAP (1)'

  echo "== run $n: step 03 detail (router.pushUrl, params)"
  click_id "$T" p6_item_0
  capture_step "$run_dir/03-detail"
  T="$run_dir/03-detail/uitree.json"
  python3 -I "$HERE/verify_p6.py" "$T" \
    --has p6_detail_back \
    --assert-eq 'p6_detail_title=P6 DETAIL' \
    --assert-eq 'p6_detail_item=P6-DETAIL-ITEM: alpha' \
    --assert-eq 'p6_detail_field=P6-DETAIL-FIELD: region=east'

  echo "== run $n: step 04 home-return (router.back)"
  click_id "$T" p6_detail_back
  capture_step "$run_dir/04-home-return"
  T="$run_dir/04-home-return/uitree.json"
  python3 -I "$HERE/verify_p6.py" "$T" \
    --assert-eq 'p6_home_title=P6 COMPLEX HOME' \
    --assert-eq 'p6_home_count=P6-COUNT: 1'

  echo "== run $n: step 05 settings (router.pushUrl)"
  click_id "$T" p6_home_settings
  capture_step "$run_dir/05-settings"
  T="$run_dir/05-settings/uitree.json"
  python3 -I "$HERE/verify_p6.py" "$T" \
    --has p6_settings_toggle \
    --assert-eq 'p6_settings_title=P6 SETTINGS' \
    --assert-eq 'p6_settings_state=P6-SETTINGS-STATE: off'

  echo "== run $n: step 06 settings-toggle (switch @State)"
  click_id "$T" p6_settings_toggle
  capture_step "$run_dir/06-settings-toggle"
  T="$run_dir/06-settings-toggle/uitree.json"
  python3 -I "$HERE/verify_p6.py" "$T" \
    --assert-eq 'p6_settings_state=P6-SETTINGS-STATE: on'

  echo "== run $n: step 07 settings-scrolled (uitest uiInput swipe)"
  read -r SW SH < <(png_size "$run_dir/06-settings-toggle/screenshot.png")
  local attempt tail_seen=0
  for attempt in 1 2 3 4 5 6 7 8; do
    hdc_shell "uitest uiInput swipe $((SW / 2)) $((SH * 78 / 100)) $((SW / 2)) $((SH * 30 / 100)) 400" >/dev/null
    sleep 1
    "$EMU/dump.sh" --bundle "$BUNDLE" "$WORK/scroll-probe.json" >/dev/null
    if python3 -I "$HERE/verify_p6.py" "$WORK/scroll-probe.json" --has p6_settings_tail >/dev/null 2>&1; then
      tail_seen=1
      break
    fi
  done
  [ "$tail_seen" -eq 1 ] || fail "settings tail never appeared after $attempt swipes"
  # Two extra swipes clamp the list at its bottom so the visible set (and thus
  # the canonical UITree) is the same in both runs.
  hdc_shell "uitest uiInput swipe $((SW / 2)) $((SH * 78 / 100)) $((SW / 2)) $((SH * 30 / 100)) 400" >/dev/null
  sleep 0.5
  hdc_shell "uitest uiInput swipe $((SW / 2)) $((SH * 78 / 100)) $((SW / 2)) $((SH * 30 / 100)) 400" >/dev/null
  sleep 1
  capture_step "$run_dir/07-settings-scrolled"
  T="$run_dir/07-settings-scrolled/uitree.json"
  python3 -I "$HERE/verify_p6.py" "$T" \
    --has p6_settings_tail \
    --assert-eq 'p6_settings_tail=P6-SETTINGS-TAIL' \
    --assert-eq 'p6_settings_state=P6-SETTINGS-STATE: on'

  # Late hilog snapshot (interaction markers) + the early one.
  hdc_shell "hilog -x -T HAPSIM_P6" > "$late" 2>&1 || true
  {
    echo "# early capture (startup + async)"
    grep 'HAPSIM_P6' "$early" || true
    echo "# late capture (interactions)"
    grep 'HAPSIM_P6' "$late" || true
  } > "$run_dir/hilog.txt"
  local marker
  for marker in HAPSIM_P6_ABILITY_CREATE HAPSIM_P6_CONTENT_LOADED HAPSIM_P6_HOME_APPEAR \
    HAPSIM_P6_ASYNC_DONE HAPSIM_P6_TAP HAPSIM_P6_NAV_DETAIL HAPSIM_P6_DETAIL_APPEAR \
    HAPSIM_P6_BACK_DETAIL HAPSIM_P6_NAV_SETTINGS HAPSIM_P6_SETTINGS_APPEAR HAPSIM_P6_TOGGLE; do
    grep -q "$marker" "$run_dir/hilog.txt" || fail "hilog.txt missing $marker"
  done

  # Per-run checksums.
  ( cd "$run_dir" && find . -type f ! -name SHA256SUMS -print0 \
      | sort -z | xargs -0 sha256sum > SHA256SUMS )

  echo "== run $n: exit app"
  hdc_shell "aa force-stop $BUNDLE" >/dev/null 2>&1 || true
  sleep 2
}

run_once 1
run_once 2

# ---------------------------------------------------------------------------
# two-run canonical UITree consistency
# ---------------------------------------------------------------------------
echo "== compare run1 vs run2 canonical UITree"
STEPS="01-home-initial 02-home-tap 03-detail 04-home-return 05-settings 06-settings-toggle 07-settings-scrolled"
{
  echo "# canonical UITree per step (id|type|text; bounds/clock excluded)"
  echo "# steps: $STEPS"
} > "$EVID/consistency.txt"
for step in $STEPS; do
  if cmp -s "$EVID/run1/$step/uitree-canon.txt" "$EVID/run2/$step/uitree-canon.txt"; then
    echo "OK   $step identical" >> "$EVID/consistency.txt"
  else
    diff -u "$EVID/run1/$step/uitree-canon.txt" "$EVID/run2/$step/uitree-canon.txt" \
      >> "$EVID/consistency.txt" 2>&1 || true
    fail "step $step canonical UITree differs between runs"
  fi
done
cat "$EVID/consistency.txt"

# ---------------------------------------------------------------------------
# emulator down -> prove the original instance was untouched
# ---------------------------------------------------------------------------
echo "== stop emulator"
"$EMU/stop.sh" >/dev/null
started=0
record_original > "$WORK/original-after.txt"
cp "$WORK/original-after.txt" "$EVID/environment/original-after.txt"
if ! cmp -s "$WORK/original-before.txt" "$WORK/original-after.txt"; then
  diff -u "$WORK/original-before.txt" "$WORK/original-after.txt" >&2 || true
  fail "the original deployed instance changed"
fi

# Top-level evidence checksums (step dirs carry their own).
( cd "$EVID" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS )
( cd "$HERE/dist" && sha256sum entry-default-signed.hap > entry-default-signed.hap.sha256 )

echo "P6-1B-E2E-OK runs=2 hap_sha256=$HAP_SHA hap_size=$HAP_SIZE two_run_uitree=identical"
