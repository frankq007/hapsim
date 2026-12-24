#!/usr/bin/env bash
# Manual self-test for tools/o5/compare_frames.py (NOT part of run-all).
#
# This tool is a fidelity measurement, not a gate, so it is deliberately
# outside run-all.  These four checks keep the measurement honest:
#
#   1. the same frame compared with itself is 0 diff pixels (0.0%);
#   2. the committed fixture's 0001 vs 0002 is 194 diff pixels (190 significant);
#   3. a diff canvas built from two individually-legal frames that is itself
#      over the 2,097,152-pixel cap is refused with exit 2;
#   4. a symlinked input is refused with exit 2.
#
# Run it by hand after changing the tool:  tools/o5/self-test.sh
set -euo pipefail

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/../.." && pwd)
TOOL="$HERE/compare_frames.py"
FIXTURE="$REPO/tests/fixtures/o5/frames"

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-o5-compare-selftest.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

fail() { echo "o5-compare-selftest: $*" >&2; exit 1; }

[ -f "$TOOL" ] || fail "missing $TOOL"
[ -f "$FIXTURE/0001-01-home-initial.png" ] || fail "missing fixture 0001"
[ -f "$FIXTURE/0002-02-home-tap.png" ] || fail "missing fixture 0002"

# 1. Same frame on both sides: zero differences.
mkdir -p "$tmp/same/ace" "$tmp/same/d1"
cp "$FIXTURE/0001-01-home-initial.png" "$tmp/same/ace/0001.png"
cp "$FIXTURE/0001-01-home-initial.png" "$tmp/same/d1/0001.png"
python3 -I "$TOOL" --ace "$tmp/same/ace" --d1 "$tmp/same/d1" \
  --out "$tmp/same/out" >/dev/null 2>"$tmp/same/err" \
  || { cat "$tmp/same/err" >&2; fail "same-frame comparison failed"; }
python3 -I - "$tmp/same/out/report.json" <<'PY' || fail "same-frame report is not 0 diff"
import json, sys
frame = json.load(open(sys.argv[1]))["frames"][0]
assert frame["common"]["diffPixels"] == 0, frame["common"]
assert frame["whole"]["diffPixels"] == 0, frame["whole"]
PY

# 2. The committed fixture's two frames differ by exactly 194 pixels.
mkdir -p "$tmp/pair/ace" "$tmp/pair/d1"
cp "$FIXTURE/0001-01-home-initial.png" "$tmp/pair/ace/0001.png"
cp "$FIXTURE/0002-02-home-tap.png" "$tmp/pair/d1/0001.png"
python3 -I "$TOOL" --ace "$tmp/pair/ace" --d1 "$tmp/pair/d1" \
  --out "$tmp/pair/out" >/dev/null 2>"$tmp/pair/err" \
  || { cat "$tmp/pair/err" >&2; fail "fixture-pair comparison failed"; }
python3 -I - "$tmp/pair/out/report.json" <<'PY' || fail "fixture pair is not 194/190"
import json, sys
frame = json.load(open(sys.argv[1]))["frames"][0]
assert frame["common"]["diffPixels"] == 194, frame["common"]
assert frame["common"]["significantPixels"] == 190, frame["common"]
PY

# 3. Two legal inputs (4096x512 and 1x4096) combine into a 4096x4096 canvas,
#    which is over the pixel cap and must be refused before allocation.
mkdir -p "$tmp/canvas/ace" "$tmp/canvas/d1"
python3 -I - "$tmp/canvas/ace/0001.png" "$tmp/canvas/d1/0001.png" <<'PY'
import binascii, struct, sys, zlib

def png(path, width, height, rgba):
    row = bytes(rgba) * width
    raw = bytearray()
    for _ in range(height):
        raw.append(0)
        raw.extend(row)

    def chunk(ctype, body):
        return (
            struct.pack(">I", len(body))
            + ctype
            + body
            + struct.pack(">I", binascii.crc32(ctype + body) & 0xFFFFFFFF)
        )

    data = (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + chunk(b"IEND", b"")
    )
    with open(path, "wb") as fh:
        fh.write(data)

png(sys.argv[1], 4096, 512, (1, 2, 3, 255))
png(sys.argv[2], 1, 4096, (4, 5, 6, 255))
PY
set +e
python3 -I "$TOOL" --ace "$tmp/canvas/ace" --d1 "$tmp/canvas/d1" \
  --out "$tmp/canvas/out" >"$tmp/canvas/out.txt" 2>"$tmp/canvas/err"
rc=$?
set -e
[ "$rc" -eq 2 ] || fail "oversized canvas rc=$rc (want 2)"
grep -q 'exceeds the 2097152-pixel cap' "$tmp/canvas/err" \
  || { cat "$tmp/canvas/err" >&2; fail "oversized canvas did not name the pixel cap"; }

# 4. A symlinked input is refused.
mkdir -p "$tmp/link/ace" "$tmp/link/d1"
cp "$FIXTURE/0001-01-home-initial.png" "$tmp/link/ace/real.png"
ln -s real.png "$tmp/link/ace/0001.png"
cp "$FIXTURE/0001-01-home-initial.png" "$tmp/link/d1/0001.png"
set +e
python3 -I "$TOOL" --ace "$tmp/link/ace" --d1 "$tmp/link/d1" \
  --out "$tmp/link/out" >/dev/null 2>"$tmp/link/err"
rc=$?
set -e
[ "$rc" -eq 2 ] || fail "symlink input rc=$rc (want 2)"
grep -q 'refusing symlink' "$tmp/link/err" \
  || { cat "$tmp/link/err" >&2; fail "symlink input was not named"; }

echo "HAPSIM-O5-COMPARE-SELFTEST-OK same=0 fixture=194/190 canvas=rc2 symlink=rc2"
