#!/bin/sh
# P5-D1 acceptance: the software frame sink writes a real CPU-rendered frame.
#
# P5-D0 proved page -> node tree -> host sink call.  D1 replaces that log sink
# with pixels: the page returns a compact draw list (it cannot touch the
# filesystem: the ArkTS runtime has no fs), the runtime shim extracts it, and
# native/framesink rasterizes it on the CPU and writes one file.
#
# Proves:
#   1. switch-off is byte-identical to D0: no frame conf keys, no
#      HAPSIM-FRAME-* line, the same facade/tree/sink/PAGE-OK events; and
#      --frame-out without --with-arkui is a CLI error, never ignored;
#   2. the frame file is written: RGBA8 + plaintext header, exact size,
#      deterministic (two runs cmp identical), HAPSIM-FRAME-WRITE frame number
#      equals HAPSIM-FRAME-SINK-CALL, hash == sha256sum of the file;
#   3. pixels: background is opaque white, the Text region contains the
#      (black) 'h' glyph at the documented Column layout origin;
#   4. PAM and PNG formats work; PNG is structurally a PNG;
#   5. security: existing file refused unless --force, --force overwrites,
#      path escape (.., absolute, symlink) rejected, size upper bound enforced;
#   6. four typed failures, each exit 2 with no PAGE-OK and no FRAME-WRITE:
#      frame-size-invalid, frame-sink-open-failed, raster-failed,
#      png-encode-failed;
#   7. every line stays appStarted=false.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

sysroot=${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}
loader=$sysroot/system/lib/ld-musl-x86_64.so.1
ark_lib=$sysroot/system/lib64/platformsdk/libark_jsruntime.so
[ -f "$loader" ] || { echo "p5d1: missing $loader (extract the image sysroot first)" >&2; exit 2; }
[ -f "$ark_lib" ] || { echo "p5d1: missing $ark_lib (image runtime)" >&2; exit 2; }

es2abc=${ES2ABC:-/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/ets-loader/bin/ark/build/bin/es2abc}
[ -x "$es2abc" ] || { echo "p5d1: missing es2abc at $es2abc (set ES2ABC)" >&2; exit 2; }

toolchain=$root/.work/toolchain
cargo_bin=${CARGO:-}
if [ -z "$cargo_bin" ]; then
    if command -v cargo >/dev/null 2>&1; then
        cargo_bin=cargo
    elif [ -x "$toolchain/cargo/bin/cargo" ]; then
        cargo_bin=$toolchain/cargo/bin/cargo
    else
        echo "p5d1: cargo not found" >&2
        exit 2
    fi
fi
case "$cargo_bin" in
    "$toolchain"/*)
        RUSTUP_HOME=${RUSTUP_HOME:-$toolchain/rustup}
        CARGO_HOME=${CARGO_HOME:-$toolchain/cargo}
        export RUSTUP_HOME CARGO_HOME
        ;;
esac

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p5d1.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

echo "== build"
"$cargo_bin" build -q -p hapsim-cli
cli=$root/target/debug/hapsim
"$root/native/engine/build-ohos.sh" >/dev/null
engine=$root/native/engine/out/hapsim_engine_ohos
"$root/arkts/bootstrap/build.sh" "$sysroot/system/framework/hapsim-bootstrap.abc" >/dev/null
"$root/arkts/page/build.sh" "$sysroot/system/framework/hapsim-arkui.abc" >/dev/null
arkui_abc=$sysroot/system/framework/hapsim-arkui.abc
[ -f "$arkui_abc" ] || fail "arkts/page/build.sh produced no $arkui_abc"

# The documented runtime needs the dev-sysroot libffrt overlay(s) from p5d0.
host_pack=$sysroot/system
if [ ! -e "$host_pack/lib64/libffrt.so" ] && [ -e "$host_pack/lib64/ndk/libffrt.so" ]; then
    host_pack=$tmp/host
    mkdir -p "$host_pack/lib64"
    for entry in "$sysroot/system"/*; do
        name=${entry##*/}
        [ "$name" = lib64 ] || ln -s "$entry" "$host_pack/$name"
    done
    for entry in "$sysroot/system/lib64"/*; do
        ln -s "$entry" "$host_pack/lib64/${entry##*/}"
    done
    ln -s "$sysroot/system/lib64/ndk/libffrt.so" "$host_pack/lib64/libffrt.so"
fi

make_conf() {
    instance=$1
    shift
    "$cli" run com.hapsim.bootstrap --config-only --profile phone \
        --host "$host_pack" --sysroot "$sysroot" \
        --data-root "$tmp/data" --instance "$instance" "$@" >"$tmp/$instance.conf.txt" \
        || fail "--config-only ($instance) failed"
    sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/$instance.conf.txt"
}

libpath_of() {
    sed -n 's/^env *= *LD_LIBRARY_PATH=//p' "$1" | head -n 1 \
        | sed "s|\${H}|$host_pack|g; s|\${SYSROOT}|$sysroot|g"
}

run_engine() {
    conf=$1
    log=$2
    libpath=$(libpath_of "$conf")
    set +e
    LD_LIBRARY_PATH="$libpath" "$engine" "$conf" \
        --bundle com.hapsim.bootstrap --module entry --headless >"$log" 2>&1
    code=$?
    set -e
}

run_cli() {
    log=$1
    shift
    set +e
    "$cli" "$@" >"$log" 2>&1
    code=$?
    set -e
}

# Header length of a frame file: byte offset of ENDHDR plus its 7 bytes.
header_len() {
    off=$(LC_ALL=C grep -abo 'ENDHDR' "$1" | head -n 1 | cut -d: -f1)
    [ -n "$off" ] || fail "$1 has no ENDHDR header"
    echo $((off + 7))
}

# One pixel as "r g b a".
pixel() {
    od -An -v -tu1 -j "$2" -N 4 "$1" | tr -s ' ' | sed 's/^ //; s/ $//'
}

# Event lines are space-separated fields.  The frame path is sanitized, so it
# contains no spaces; a first-match consumer must therefore see exactly one
# hash=/appStarted= field.
field_count() {
    printf '%s\n' "$1" | tr ' ' '\n' | grep -c "^$2=" || true
}
field_value() {
    printf '%s\n' "$1" | tr ' ' '\n' | sed -n "s/^$2=//p" | head -n 1
}
event_path() {
    printf '%s\n' "$1" | sed -n 's/^HAPSIM-FRAME-WRITE path=\([^ ]*\) .*/\1/p'
}
frame_out_of() {
    sed -n 's/^frame_out[[:space:]]*=[[:space:]]*//p' "$1"
}
# A FRAME-WRITE line must carry exactly one appStarted (false) and one hash
# (the real file SHA-256), and a path= segment with no whitespace, control
# characters or "=" that could be read as another field.
check_frame_write() {
    line=$1
    file=$2
    label=$3
    [ -n "$line" ] || fail "$label: no HAPSIM-FRAME-WRITE line"
    apps=$(field_count "$line" appStarted)
    [ "$apps" -eq 1 ] || fail "$label: found $apps appStarted= fields: $line"
    [ "$(field_value "$line" appStarted)" = false ] \
        || fail "$label: appStarted is not false: $line"
    hashes=$(field_count "$line" hash)
    [ "$hashes" -eq 1 ] || fail "$label: found $hashes hash= fields: $line"
    hash=$(field_value "$line" hash)
    printf '%s' "$hash" | grep -qE '^[0-9a-f]{64}$' \
        || fail "$label: hash is not 64 lowercase hex: $line"
    # sha256sum prefixes the digest with "\" when the name has an escape; the
    # injected/control paths exercise that, so strip it before comparing.
    [ "$hash" = "$(sha256sum "$file" | cut -d' ' -f1 | sed 's/^\\//')" ] \
        || fail "$label: event hash $hash != file sha256"
    pseg=$(event_path "$line")
    [ -n "$pseg" ] || fail "$label: no path= segment: $line"
    if printf '%s' "$pseg" | LC_ALL=C grep -q '[[:space:][:cntrl:]=]'; then
        fail "$label: path= was not sanitized: $pseg"
    fi
    if printf '%s' "$line" | LC_ALL=C grep -q '[[:cntrl:]]'; then
        fail "$label: event line contains a control character"
    fi
    printf '%s\n' "$line" | grep -q ' appStarted=false$' \
        || fail "$label: line does not end in appStarted=false: $line"
}

echo "== switch off: conf and output are D0"
plain_conf=$(make_conf p5d1-plain --with-arkui)
if grep -qE '^frame_(out|size|format|force)' "$plain_conf"; then
    fail "a run without --frame-out leaked a frame conf key"
fi
run_engine "$plain_conf" "$tmp/plain.log"
[ "$code" -eq 0 ] || { tail -20 "$tmp/plain.log"; fail "plainengine exited $code"; }
grep -q 'HAPSIM-ARKUI-FACADE-OK globals=ViewPU,Column,Text sink=log scope=simulated appStarted=false' \
    "$tmp/plain.log" || fail "the D0 facade line changed"
grep -q 'HAPSIM-FRAME-SINK-CALL frame=1 nodes=2 types=Column>Text sink=log appStarted=false' \
    "$tmp/plain.log" || fail "the D0 frame-sink call changed"
grep -q 'HAPSIM-ARKUI-PAGE-OK module=com.hapsim.Bootstrap entry=arkuiRender appStarted=false' \
    "$tmp/plain.log" || fail "the D0 PAGE-OK line changed"
if grep -q 'HAPSIM-FRAME-WRITE\|HAPSIM-FRAME-FAIL' "$tmp/plain.log"; then
    fail "a run without --frame-out emitted a frame line"
fi

echo "== switch validation: --frame-out without --with-arkui is an error"
run_cli "$tmp/cli-noarkui.log" run com.hapsim.bootstrap --frame-out f.rgba
[ "$code" -eq 2 ] || fail "--frame-out without --with-arkui: expected exit 2, got $code"
grep -q -- '--frame-out requires --with-arkui' "$tmp/cli-noarkui.log" \
    || fail "the CLI did not name --with-arkui as the requirement"
run_cli "$tmp/cli-size.log" run com.hapsim.bootstrap --with-arkui --frame-size 320x240
[ "$code" -eq 2 ] || fail "--frame-size without --frame-out: expected exit 2, got $code"
run_cli "$tmp/cli-force.log" run com.hapsim.bootstrap --with-arkui --frame-force
[ "$code" -eq 2 ] || fail "--frame-force without --frame-out: expected exit 2, got $code"

echo "== RGBA output: file, header, size, hash, pixels, determinism"
rgba_conf=$(make_conf p5d1-rgba --with-arkui --frame-out frame.rgba --frame-size 320x240)
grep -qE "^frame_out[[:space:]]+= $tmp/data/run/p5d1-rgba/frame.rgba$" "$rgba_conf" \
    || fail "frame_out was not resolved into the instance directory"
grep -qE '^frame_size[[:space:]]+= 320x240$' "$rgba_conf" || fail "frame_size conf key missing"
grep -qE '^frame_format[[:space:]]+= rgba$' "$rgba_conf" || fail "frame_format conf key missing"
grep -qE '^frame_force[[:space:]]+= 0$' "$rgba_conf" || fail "frame_force conf key missing"

run_engine "$rgba_conf" "$tmp/rgba.log"
[ "$code" -eq 0 ] || { tail -30 "$tmp/rgba.log"; fail "rgba engine exited $code"; }
rgba=$tmp/data/run/p5d1-rgba/frame.rgba
[ -f "$rgba" ] || fail "no frame file was written"
grep -q 'HAPSIM-FRAME-SINK-CALL frame=1 nodes=2 types=Column>Text sink=file appStarted=false' \
    "$tmp/rgba.log" || fail "the frame-mode sink call is not sink=file frame=1"
grep -q 'HAPSIM-ARKUI-PAGE-OK module=com.hapsim.Bootstrap entry=arkuiRender appStarted=false' \
    "$tmp/rgba.log" || fail "a written frame did not reach PAGE-OK"
write_line=$(grep 'HAPSIM-FRAME-WRITE ' "$tmp/rgba.log" || true)
[ -n "$write_line" ] || fail "no HAPSIM-FRAME-WRITE line"
printf '%s\n' "$write_line" | grep -q "path=$rgba w=320 h=240 format=rgba8 frame=1 " \
    || fail "FRAME-WRITE fields are wrong: $write_line"
printf '%s\n' "$write_line" | grep -q 'appStarted=false' \
    || fail "FRAME-WRITE does not stay appStarted=false"
hash=$(printf '%s\n' "$write_line" | sed -n 's/.* hash=\([0-9a-f]\{64\}\).*/\1/p')
[ -n "$hash" ] || fail "FRAME-WRITE has no 64-hex hash: $write_line"
printf '%s' "$hash" | grep -qE '^[0-9a-f]{64}$' || fail "hash is not lowercase hex"
actual=$(sha256sum "$rgba" | cut -d' ' -f1)
[ "$hash" = "$actual" ] || fail "FRAME-WRITE hash $hash != file sha256 $actual"
# The frame number must equal the sink call's frame number.
sink_frame=$(grep 'HAPSIM-FRAME-SINK-CALL ' "$tmp/rgba.log" \
    | sed -n 's/.* frame=\([0-9]*\) .*/\1/p' | head -n 1)
printf '%s\n' "$write_line" | grep -q " frame=$sink_frame " \
    || fail "FRAME-WRITE frame != sink frame $sink_frame"

hdr=$(header_len "$rgba")
grep -aq '^HAPSIMFRAME 1$' "$rgba" || fail "rgba header magic is wrong"
grep -aq '^format=rgba8$' "$rgba" || fail "rgba header has no format=rgba8"
grep -aq '^width=320$' "$rgba" || fail "rgba header has no width=320"
grep -aq '^height=240$' "$rgba" || fail "rgba header has no height=240"
grep -aq '^stride=1280$' "$rgba" || fail "rgba header has no stride=1280"
size=$(wc -c <"$rgba")
[ "$size" -eq $((hdr + 320 * 240 * 4)) ] \
    || fail "rgba size $size != header $hdr + 320*240*4"
stat -c '%a' "$rgba" | grep -qx 600 || fail "frame file is not mode 0600"

# Pixels: opaque white background at both corners, black 'h' glyph pixel.
bg0=$(pixel "$rgba" "$hdr")
[ "$bg0" = "255 255 255 255" ] || fail "top-left pixel is '$bg0', want opaque white"
bgc=$(pixel "$rgba" $((hdr + (239 * 320 + 319) * 4)))
[ "$bgc" = "255 255 255 255" ] || fail "bottom-right pixel is '$bgc', want opaque white"
# Layout rule: Column padding 8, spacing 4, Text 16 px at (8,8); 8x8 font at
# scale 2.  'h' row 2 is 0xe0 (columns 5..7), so pixel (18,12) is ink.
ink=$(pixel "$rgba" $((hdr + (12 * 320 + 18) * 4)))
[ "$ink" = "0 0 0 255" ] || fail "Text glyph pixel (18,12) is '$ink', want black"
# And the Text region as a whole has ink, while the header band has none.
region_zeros=$(i=8; while [ "$i" -lt 24 ]; do
    od -An -v -tu1 -j $((hdr + (i * 320 + 8) * 4)) -N $((80 * 4)) "$rgba"
    i=$((i + 1))
done | tr ' ' '\n' | grep -c '^0$' || true)
[ "${region_zeros:-0}" -gt 0 ] || fail "the Text region has no black pixels"
top_zeros=$(od -An -v -tu1 -j "$hdr" -N $((8 * 320 * 4)) "$rgba" \
    | tr ' ' '\n' | grep -c '^0$' || true)
[ "${top_zeros:-0}" -eq 0 ] || fail "the top band has ink before the Text origin"

# Determinism: a second run with --force must reproduce the same bytes.
cp "$rgba" "$tmp/rgba.first"
sed 's/^frame_force.*/frame_force   = 1/' "$rgba_conf" >"$tmp/rgba-force.conf"
run_engine "$tmp/rgba-force.conf" "$tmp/rgba2.log"
[ "$code" -eq 0 ] || { tail -20 "$tmp/rgba2.log"; fail "forced rerun exited $code"; }
cmp -s "$tmp/rgba.first" "$rgba" || fail "two runs produced different frame bytes"

echo "== PAM and PNG formats"
pam_conf=$(make_conf p5d1-pam --with-arkui --frame-out frame.pam \
    --frame-size 64x48 --frame-format pam)
run_engine "$pam_conf" "$tmp/pam.log"
[ "$code" -eq 0 ] || { tail -20 "$tmp/pam.log"; fail "pam engine exited $code"; }
pam=$tmp/data/run/p5d1-pam/frame.pam
grep -q 'format=pam frame=1 ' "$tmp/pam.log" || fail "PAM FRAME-WRITE format is wrong"
pam_hdr=$(header_len "$pam")
head -c 2 "$pam" | grep -q 'P7' || fail "PAM magic is not P7"
grep -aq '^WIDTH 64$' "$pam" || fail "PAM header has no WIDTH 64"
[ "$(wc -c <"$pam")" -eq $((pam_hdr + 64 * 48 * 4)) ] || fail "PAM size is wrong"
pam_hash=$(grep 'HAPSIM-FRAME-WRITE ' "$tmp/pam.log" | sed -n 's/.* hash=\([0-9a-f]*\).*/\1/p')
[ "$pam_hash" = "$(sha256sum "$pam" | cut -d' ' -f1)" ] || fail "PAM hash mismatch"

png_conf=$(make_conf p5d1-png --with-arkui --frame-out frame.png \
    --frame-size 64x48 --frame-format png)
run_engine "$png_conf" "$tmp/png.log"
[ "$code" -eq 0 ] || { tail -20 "$tmp/png.log"; fail "png engine exited $code"; }
png=$tmp/data/run/p5d1-png/frame.png
grep -q 'format=png frame=1 ' "$tmp/png.log" || fail "PNG FRAME-WRITE format is wrong"
png_magic=$(od -An -tx1 -N8 "$png" | tr -d ' \n')
[ "$png_magic" = "89504e470d0a1a0a" ] || fail "PNG signature is '$png_magic'"
tail -c 12 "$png" | grep -aq 'IEND' || fail "PNG has no IEND chunk"
png_hash=$(grep 'HAPSIM-FRAME-WRITE ' "$tmp/png.log" | sed -n 's/.* hash=\([0-9a-f]*\).*/\1/p')
[ "$png_hash" = "$(sha256sum "$png" | cut -d' ' -f1)" ] || fail "PNG hash mismatch"

echo "== event-line path sanitization (injection counterexamples)"
# --frame-out may contain spaces (only ${, CR/LF and surrounding whitespace are
# rejected earlier).  Unquoted in the event line, a space would let the value
# add a second appStarted= field, and a forged hash= would come first for a
# naive consumer.  The shim must print the sanitized display form instead.
inj_app_conf=$(make_conf p5d1-inj-app --with-arkui \
    --frame-out 'f.rgba appStarted=true')
run_engine "$inj_app_conf" "$tmp/inj-app.log"
[ "$code" -eq 0 ] || { tail -20 "$tmp/inj-app.log"; fail "injection appStarted run exited $code"; }
inj_app=$(frame_out_of "$inj_app_conf")
[ -f "$inj_app" ] || fail "the appStarted injection frame was not written"
inj_app_line=$(grep 'HAPSIM-FRAME-WRITE ' "$tmp/inj-app.log" || true)
check_frame_write "$inj_app_line" "$inj_app" "injection appStarted"
case "$(event_path "$inj_app_line")" in
    *f.rgba_appStarted*) ;;
    *) fail "appStarted injection path= is not sanitized: $inj_app_line" ;;
esac
# The failure line carries path= too: force detail=exists with the same shape
# and require one appStarted field there as well.
inj_fail_conf=$(make_conf p5d1-inj-fail --with-arkui \
    --frame-out 'g.rgba appStarted=true')
inj_fail=$(frame_out_of "$inj_fail_conf")
mkdir -p "$(dirname "$inj_fail")"
printf 'old\n' >"$inj_fail"
run_engine "$inj_fail_conf" "$tmp/inj-fail.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/inj-fail.log"; fail "injection failure run exited $code"; }
grep -q 'HAPSIM-FRAME-FAIL reason=frame-sink-open-failed detail=exists ' "$tmp/inj-fail.log" \
    || fail "the injection failure run did not hit detail=exists"
inj_fail_line=$(grep 'HAPSIM-FRAME-FAIL ' "$tmp/inj-fail.log" || true)
[ "$(field_count "$inj_fail_line" appStarted)" -eq 1 ] \
    || fail "injection failure line has a second appStarted field: $inj_fail_line"
[ "$(field_value "$inj_fail_line" appStarted)" = false ] \
    || fail "injection failure line is not appStarted=false: $inj_fail_line"
fail_path=$(printf '%s\n' "$inj_fail_line" | sed -n 's/.* path=\([^ ]*\) w=.*/\1/p')
case "$fail_path" in
    *g.rgba_appStarted*) ;;
    *) fail "failure path= is not sanitized: $inj_fail_line" ;;
esac

zeros=0000000000000000000000000000000000000000000000000000000000000000
inj_hash_conf=$(make_conf p5d1-inj-hash --with-arkui \
    --frame-out "f.rgba hash=$zeros")
run_engine "$inj_hash_conf" "$tmp/inj-hash.log"
[ "$code" -eq 0 ] || { tail -20 "$tmp/inj-hash.log"; fail "injection hash run exited $code"; }
inj_hash=$(frame_out_of "$inj_hash_conf")
[ -f "$inj_hash" ] || fail "the hash injection frame was not written"
inj_hash_line=$(grep 'HAPSIM-FRAME-WRITE ' "$tmp/inj-hash.log" || true)
check_frame_write "$inj_hash_line" "$inj_hash" "injection hash"
case "$(event_path "$inj_hash_line")" in
    *f.rgba_hash_*) ;;
    *) fail "hash injection path= is not sanitized: $inj_hash_line" ;;
esac
case "$(event_path "$inj_hash_line")" in
    *"$zeros"*) fail "hash injection leaked 64 zeros through path=: $inj_hash_line" ;;
esac

# ESC/TAB in the requested name: conf escaping renders ESC as a literal
# "\x1b" (the engine never sees a raw one), but TAB, DEL, C1 and U+2028 do
# reach the sink, so the event line must show none of them.  Both files are
# still written.
ctrl_name=$(printf 'a\033[31mB.rgba')
ctrl_conf=$(make_conf p5d1-inj-ctrl --with-arkui --frame-out "$ctrl_name")
run_engine "$ctrl_conf" "$tmp/inj-ctrl.log"
[ "$code" -eq 0 ] || { tail -20 "$tmp/inj-ctrl.log"; fail "ESC/TAB path run exited $code"; }
ctrl_file=$(frame_out_of "$ctrl_conf")
[ -f "$ctrl_file" ] || fail "the ESC/TAB path frame was not written"
ctrl_line=$(grep 'HAPSIM-FRAME-WRITE ' "$tmp/inj-ctrl.log" || true)
check_frame_write "$ctrl_line" "$ctrl_file" "ESC/TAB path"
case "$(event_path "$ctrl_line")" in
    *a_x1b_31mB.rgba) ;;
    *) fail "ESC/TAB path= is not sanitized: $ctrl_line" ;;
esac

raw_name=$(printf 'a\tb\177c\302\235d\342\200\250e.rgba')
raw_conf=$(make_conf p5d1-inj-raw --with-arkui --frame-out "$raw_name")
run_engine "$raw_conf" "$tmp/inj-raw.log"
[ "$code" -eq 0 ] || { tail -20 "$tmp/inj-raw.log"; fail "raw control path run exited $code"; }
raw_file=$(frame_out_of "$raw_conf")
[ -f "$raw_file" ] || fail "the raw control path frame was not written"
raw_line=$(grep 'HAPSIM-FRAME-WRITE ' "$tmp/inj-raw.log" || true)
check_frame_write "$raw_line" "$raw_file" "raw control path"
case "$(event_path "$raw_line")" in
    *abcde.rgba) ;;
    *) fail "raw control path= is not sanitized: $raw_line" ;;
esac

echo "== security: existing file, --force, path escape, size bound"
# Existing file is refused by default and left untouched.
exist_conf=$(make_conf p5d1-exist --with-arkui --frame-out frame.rgba)
exist_file=$tmp/data/run/p5d1-exist/frame.rgba
mkdir -p "$(dirname "$exist_file")"
printf 'old\n' >"$exist_file"
run_engine "$exist_conf" "$tmp/exist.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/exist.log"; fail "existing file: expected exit 2, got $code"; }
grep -q 'HAPSIM-FRAME-FAIL reason=frame-sink-open-failed detail=exists ' "$tmp/exist.log" \
    || fail "existing file did not fail as frame-sink-open-failed detail=exists"
[ "$(cat "$exist_file")" = "old" ] || fail "the refused run changed the existing file"
if grep -q 'HAPSIM-FRAME-WRITE\|HAPSIM-ARKUI-PAGE-OK' "$tmp/exit.log" 2>/dev/null; then
    fail "a refused existing file still reported success"
fi
# --force overwrites it.
sed 's/^frame_force.*/frame_force   = 1/' "$exist_conf" >"$tmp/exist-force.conf"
run_engine "$tmp/exist-force.conf" "$tmp/exist-force.log"
[ "$code" -eq 0 ] || { tail -20 "$tmp/exist-force.log"; fail "--frame-force exited $code"; }
[ "$(head -c 12 "$exist_file")" = "HAPSIMFRAME " ] || fail "--frame-force did not overwrite"

# Relative '..' escape is rejected at runtime (realpath containment).
esc_conf=$(make_conf p5d1-esc --with-arkui --frame-out ../escape.rgba)
run_engine "$esc_conf" "$tmp/esc.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/esc.log"; fail ".. escape: expected exit 2, got $code"; }
grep -q 'HAPSIM-FRAME-FAIL reason=frame-sink-open-failed detail=parent-escape ' "$tmp/esc.log" \
    || fail ".. escape did not fail as frame-sink-open-failed detail=parent-escape"

# Absolute path outside the instance is rejected.
abs_conf=$(make_conf p5d1-abs --with-arkui --frame-out "$tmp/abs-escape.rgba")
run_engine "$abs_conf" "$tmp/abs.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/abs.log"; fail "absolute escape: expected exit 2, got $code"; }
grep -q 'HAPSIM-FRAME-FAIL reason=frame-sink-open-failed detail=outside-instance ' "$tmp/abs.log" \
    || fail "absolute escape did not fail as detail=outside-instance"
if [ -e "$tmp/abs-escape.rgba" ]; then fail "the absolute escape wrote its file"; fi

# A symlink inside the instance pointing out is followed by realpath and
# rejected: containment is realpath-based, not string-prefix.
link_conf=$(make_conf p5d1-link --with-arkui --frame-out linkdir/x.rgba)
mkdir -p "$tmp/outside"
ln -s "$tmp/outside" "$tmp/data/run/p5d1-link/linkdir"
run_engine "$link_conf" "$tmp/link.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/link.log"; fail "symlink escape: expected exit 2, got $code"; }
grep -q 'HAPSIM-FRAME-FAIL reason=frame-sink-open-failed detail=outside-instance ' "$tmp/link.log" \
    || fail "symlink escape did not fail as detail=outside-instance"
if [ -e "$tmp/outside/x.rgba" ]; then fail "the symlink escape wrote outside the instance"; fi

# Size bounds: CLI rejects >4096 per side and >2097152 total pixels.
run_cli "$tmp/cli-dim.log" run com.hapsim.bootstrap --with-arkui \
    --frame-out f.rgba --frame-size 5000x100
[ "$code" -eq 2 ] || fail "5000x100: expected exit 2, got $code"
grep -q 'frame-size-invalid' "$tmp/cli-dim.log" || fail "5000x100 is not frame-size-invalid"
run_cli "$tmp/cli-pix.log" run com.hapsim.bootstrap --with-arkui \
    --frame-out f.rgba --frame-size 4096x4096
[ "$code" -eq 2 ] || fail "4096x4096: expected exit 2, got $code"
grep -q 'frame-size-invalid' "$tmp/cli-pix.log" || fail "4096x4096 is not frame-size-invalid"

echo "== typed failure: frame-size-invalid (engine conf)"
# The CLI never writes an invalid size, so hand-edit the conf to prove the
# launcher re-validates (conf is the engine's only input).
size_conf=$(make_conf p5d1-badsize --with-arkui --frame-out frame.rgba)
sed 's/^frame_size.*/frame_size    = 5000x100/' "$size_conf" >"$tmp/badsize.conf"
run_engine "$tmp/badsize.conf" "$tmp/badsize.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/badsize.log"; fail "frame-size-invalid: expected exit 2, got $code"; }
grep -q 'HAPSIM-FRAME-FAIL reason=frame-size-invalid size=5000x100 appStarted=false' "$tmp/badsize.log" \
    || fail "frame-size-invalid did not emit its typed event"
grep -q 'reason=frame-size-invalid' "$tmp/badsize.log" \
    || fail "frame-size-invalid did not reach the engine status line"
if grep -q 'HAPSIM-FRAME-WRITE\|HAPSIM-ARKUI-PAGE-OK' "$tmp/badsize.log"; then
    fail "frame-size-invalid still reported success"
fi

echo "== event-line sanitization: frame_size echo (size=)"
# A hand-edited conf can put " appStarted=true" in frame_size.  parse_frame_size
# rejects it, and the FRAME-FAIL line must echo the sanitized display value:
# exactly one appStarted field, false, and no forged 5000x100-style secret.
size_inj_conf=$(make_conf p5d1-sizeinj --with-arkui --frame-out frame.rgba)
sed 's/^frame_size.*/frame_size    = 64x48 appStarted=true/' \
    "$size_inj_conf" >"$tmp/size-inj.conf"
run_engine "$tmp/size-inj.conf" "$tmp/size-inj.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/size-inj.log"; fail "size injection: expected exit 2, got $code"; }
size_line=$(grep 'HAPSIM-FRAME-FAIL ' "$tmp/size-inj.log" | head -n 1 || true)
[ -n "$size_line" ] || fail "size injection: no HAPSIM-FRAME-FAIL line"
[ "$(field_count "$size_line" appStarted)" -eq 1 ] \
    || fail "size injection: found $(field_count "$size_line" appStarted) appStarted= fields: $size_line"
[ "$(field_value "$size_line" appStarted)" = false ] \
    || fail "size injection: appStarted is not false: $size_line"
[ "$(field_count "$size_line" size)" -eq 1 ] \
    || fail "size injection: expected exactly one size= field: $size_line"
[ "$(field_value "$size_line" size)" = 64x48_appStarted_true ] \
    || fail "size injection: size= is not sanitized: $size_line"
# The raw value is still named by the stderr diagnostic; no event line may
# carry a forged field.
if grep -q '^HAPSIM-.*appStarted=true' "$tmp/size-inj.log"; then
    fail "size injection: a raw appStarted=true reached an event line"
fi

echo "== typed failure: frame_out without the ArkUI page (engine conf)"
grep -v '^arkui_page_' "$rgba_conf" >"$tmp/noarkui.conf"
run_engine "$tmp/noarkui.conf" "$tmp/noarkui.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/noarkui.log"; fail "frame without arkui: expected exit 2, got $code"; }
grep -q 'reason=config-error' "$tmp/noarkui.log" \
    || fail "frame_out without arkui_page_abc is not config-error"

echo "== typed failure: raster-failed (page returns a mismatched draw list)"
# A real page abc, but its entry returns a draw list whose size is not the
# requested frame size: the sink must reject it rather than trust the page.
cat >"$tmp/baddraw.js" <<'JS'
export function arkuiBadDraw() {
    return {
        code: 0, n: 1, frame: 9,
        draw: "HAPSIMDRAW 1\nframe=9\nsize=63x47\nbg=ffffffff\n"
    };
}
JS
"$root/arkts/page/build.sh" "$tmp/bad.abc" "$tmp/baddraw.js" >/dev/null \
    || fail "failed to build the bad-draw page abc"
sed -e "s|^arkui_page_abc.*|arkui_page_abc = $tmp/bad.abc|" \
    -e "s|^arkui_page_exports.*|arkui_page_exports = $tmp/bad.abc.exports|" \
    -e 's|^arkui_page_entry.*|arkui_page_entry = arkuiBadDraw|' \
    "$rgba_conf" >"$tmp/baddraw.conf"
rm -f "$tmp/data/run/p5d1-rgba/frame.rgba"
run_engine "$tmp/baddraw.conf" "$tmp/baddraw.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/baddraw.log"; fail "raster-failed: expected exit 2, got $code"; }
grep -q 'HAPSIM-FRAME-FAIL reason=raster-failed detail=size-mismatch ' "$tmp/baddraw.log" \
    || fail "a mismatched draw list did not fail as raster-failed detail=size-mismatch"
if grep -q 'HAPSIM-FRAME-WRITE\|HAPSIM-ARKUI-PAGE-OK' "$tmp/baddraw.log"; then
    fail "a mismatched draw list still reported success"
fi

echo "== typed failure: png-encode-failed"
# 2048x1024 is within the pixel bound but its PNG exceeds the 2 MiB encode
# cap; the failure happens before any file is opened.
big_conf=$(make_conf p5d1-bigpng --with-arkui --frame-out big.png \
    --frame-size 2048x1024 --frame-format png)
run_engine "$big_conf" "$tmp/bigpng.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/bigpng.log"; fail "png-encode-failed: expected exit 2, got $code"; }
grep -q 'HAPSIM-FRAME-FAIL reason=png-encode-failed ' "$tmp/bigpng.log" \
    || fail "oversized PNG did not fail as png-encode-failed"
grep -q 'reason=png-encode-failed' "$tmp/bigpng.log" \
    || fail "png-encode-failed did not reach the engine status line"
if [ -e "$tmp/data/run/p5d1-bigpng/big.png" ]; then fail "a failed PNG encode still wrote a file"; fi
if grep -q 'HAPSIM-FRAME-WRITE\|HAPSIM-ARKUI-PAGE-OK' "$tmp/bigpng.log"; then
    fail "a failed PNG encode still reported success"
fi
# Boundary of the final-file cap: 128x4088 gives raw_len 2,097,144 (under 2
# MiB) but the framed PNG is 2,097,372 bytes (over 2 MiB).  The cap must be
# checked on the file, not the stored-deflate payload.
edge_conf=$(make_conf p5d1-pngedge --with-arkui --frame-out edge.png \
    --frame-size 128x4088 --frame-format png)
run_engine "$edge_conf" "$tmp/pngedge.log"
[ "$code" -eq 2 ] || { tail -20 "$tmp/pngedge.log"; fail "png edge: expected exit 2, got $code"; }
grep -q 'reason=png-encode-failed' "$tmp/pngedge.log" \
    || fail "a final PNG over 2 MiB did not fail as png-encode-failed"
if [ -e "$tmp/data/run/p5d1-pngedge/edge.png" ]; then
    fail "a final PNG over 2 MiB still wrote a file"
fi

echo "== appStarted stays false on every path"
for log in "$tmp/plain.log" "$tmp/rgba.log" "$tmp/pam.log" "$tmp/png.log" \
    "$tmp/inj-app.log" "$tmp/inj-fail.log" "$tmp/inj-hash.log" "$tmp/inj-ctrl.log" \
    "$tmp/inj-raw.log" \
    "$tmp/exist.log" "$tmp/esc.log" "$tmp/abs.log" "$tmp/link.log" \
    "$tmp/badsize.log" "$tmp/baddraw.log" "$tmp/bigpng.log" \
    "$tmp/pngedge.log"; do
    if grep -q 'appStarted=true' "$log"; then
        fail "$log claims appStarted=true"
    fi
done

echo "P5D1-INTEGRATION-OK"
