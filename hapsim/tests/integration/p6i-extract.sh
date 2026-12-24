#!/usr/bin/env bash
# P6-I tool hard gate: extract_sysroot.py must fail closed on a 0-entry extract.
#
# Before this gate, `extract` printed `extracted 0 entries` and exited 0, so a
# caller that pointed --images at a deploy directory holding only qcow2
# overlays (no raw system.img) saw a false success and an empty sysroot.  The
# 0-entry case below walks the same path as a real extraction (build index ->
# resolve --closure -> select entries -> extract); only the selection is empty.
#
# A second 0-entry case uses a non-empty image whose --closure root does not
# exist, proving the guard counts selected entries rather than index entries.
# The positive case builds a tiny ext2 image with mke2fs, writes one file with
# debugfs, and extracts it: non-empty extraction must still exit 0.  The
# missing --include case pins the other, pre-existing error path (exit 1,
# `error: not found: ...`) so this change does not widen it.
#
# No emulator, no network, no image package.  e2fsprogs is required because the
# tool itself requires debugfs; mke2fs makes the positive fixture.
set -eu
set -o pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

fail() {
    echo "p6i-extract: $*" >&2
    exit 1
}

tool=$root/tools/image/extract_sysroot.py
[ -f "$tool" ] || fail "missing $tool"

python_bin=${PYTHON:-}
if [ -z "$python_bin" ]; then
    if command -v python3 >/dev/null 2>&1; then
        python_bin=python3
    else
        echo "p6i-extract: python3 not found (required to run the tool)" >&2
        exit 2
    fi
fi
for need in debugfs mke2fs; do
    # A gate that cannot run is a failure, never a silent skip.
    command -v "$need" >/dev/null 2>&1 ||
        { echo "p6i-extract: $need not found (e2fsprogs required)" >&2; exit 2; }
done

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p6i-extract.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# A deploy-style directory: qcow2 overlay only, no raw system.img.
deploy=$tmp/deploy
mkdir -p "$deploy"
: >"$deploy/disk.qcow2"

# A one-file ext2 image, used for the non-empty-index cases.
mkdir -p "$tmp/img"
printf 'hapsim-extract-gate\n' >"$tmp/hello.txt"
img=$tmp/img/system.img
truncate -s 8M "$img"
mke2fs -q -t ext2 -F "$img" >/dev/null 2>&1 ||
    fail "mke2fs could not create the positive fixture"
debugfs -w -R "write $tmp/hello.txt /hello.txt" "$img" >/dev/null 2>&1 ||
    fail "debugfs could not write the positive fixture"

# 1. Zero selected entries -> exit 2 + reason=extract-empty, nothing written.
mkdir -p "$tmp/empty-out"
set +e
empty_out=$("$python_bin" -I "$tool" extract \
    --images "$deploy" --out "$tmp/empty-out" \
    --closure /system/lib64/platformsdk/libruntime.z.so 2>"$tmp/empty.err")
empty_rc=$?
set -e
[ "$empty_rc" -eq 2 ] ||
    fail "0-entry extract expected rc=2, got $empty_rc (stdout: $empty_out)"
grep -qF 'reason=extract-empty' "$tmp/empty.err" ||
    fail "0-entry extract stderr lacks reason=extract-empty: $(cat "$tmp/empty.err")"
case "$empty_out" in
    *"extracted"*) fail "0-entry extract printed a success line: $empty_out" ;;
esac
[ -z "$(ls -A "$tmp/empty-out")" ] ||
    fail "0-entry extract wrote files: $(ls -A "$tmp/empty-out")"

# 1b. Same failure when the index is non-empty but the selection resolves to
#     nothing: the guard is on the extracted count, not on index emptiness.
mkdir -p "$tmp/miss-out"
set +e
miss_out=$("$python_bin" -I "$tool" extract \
    --images "$tmp/img" --out "$tmp/miss-out" \
    --closure /system/lib64/does-not-exist.so 2>"$tmp/miss.err")
miss_rc=$?
set -e
[ "$miss_rc" -eq 2 ] ||
    fail "empty selection from non-empty image expected rc=2, got $miss_rc"
grep -qF 'reason=extract-empty' "$tmp/miss.err" ||
    fail "empty selection stderr lacks reason=extract-empty: $(cat "$tmp/miss.err")"
[ -z "$(ls -A "$tmp/miss-out")" ] ||
    fail "empty selection wrote files: $(ls -A "$tmp/miss-out")"

# 2. Existing missing-include error path is unchanged: exit 1 + `error: not found`.
set +e
inc_out=$("$python_bin" -I "$tool" extract \
    --images "$deploy" --out "$tmp/inc-out" \
    --include /system/bin/does-not-exist 2>"$tmp/inc.err")
inc_rc=$?
set -e
[ "$inc_rc" -eq 1 ] || fail "missing --include expected rc=1, got $inc_rc"
grep -qx 'error: not found: /system/bin/does-not-exist' "$tmp/inc.err" ||
    fail "missing --include message changed: $(cat "$tmp/inc.err")"
[ -z "$inc_out" ] || fail "missing --include printed to stdout: $inc_out"

# 3. Non-empty extraction still succeeds.
set +e
pos_out=$("$python_bin" -I "$tool" extract \
    --images "$tmp/img" --out "$tmp/pos-out" --include /hello.txt 2>"$tmp/pos.err")
pos_rc=$?
set -e
[ "$pos_rc" -eq 0 ] ||
    fail "1-entry extract expected rc=0, got $pos_rc: $(cat "$tmp/pos.err")"
case "$pos_out" in
    "extracted 1 entries -> "*) ;;
    *) fail "1-entry extract success line changed: $pos_out" ;;
esac
cmp -s "$tmp/hello.txt" "$tmp/pos-out/hello.txt" ||
    fail "extracted file content differs from the fixture"

echo "HAPSIM-EXTRACT-GATE-OK empty-rc=2 reason=extract-empty" \
    "nonempty-index-rc=2 include-missing-rc=1 positive-rc=0"
