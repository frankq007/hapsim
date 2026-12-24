#!/bin/sh
# P7-B ③: unattended `record` skip semantics, hard gate.
#
# Pure host test: a fake `hdc` passed with --hdc reports an empty target list,
# and DISPLAY/WAYLAND_DISPLAY are unset, so `probe_environment` takes the
# missing-display branch.  No emulator, no KVM, no network; runs in seconds.
#
# This is the machine guard for the `2,0` exit pair in
# tools/reason-exits.tsv: tools/docs-token-check.py only statically extracts
# `O5Error::*` codes, so `record_skipped`'s inline exit choice is invisible to
# it.  The other four skip reasons and the probe order are unit-tested in
# `o5record::tests::probe_environment_reports_each_reason_in_the_documented_order`;
# `record_skipped` is their single exit, so this display branch guards the pair
# for all five.  Locked here:
#   * default: rc=2 and stderr is exactly one
#     `HAPSIM-O5-SKIPPED reason=missing-display` line, no DONE/OK/uninstall
#     event, no output directory;
#   * stdout is still one `hapsim-o5-record` document with skipped=true,
#     skipReason=missing-display and exitCode=2 (L1);
#   * HAPSIM_ALLOW_EMU_SKIP=1: same stderr line, rc=0, exitCode=0, still no
#     output directory.
#
# It is wired into run-all.sh as a hard gate.  The gate needs the tree it runs
# from to resolve a checkout root (an ancestor with Cargo.toml and
# config/profiles); a shallow snapshot or an installed tree has no such
# anchor, so `dev_repo_root` is None and the run reds as
# `HAPSIM-O5-SKIPPED reason=missing-emulator` (the missing-display branch is
# never reached).  That is an environment difference, not a product
# regression.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

toolchain=$root/.work/toolchain
cargo_bin=${CARGO:-}
if [ -z "$cargo_bin" ]; then
    if command -v cargo >/dev/null 2>&1; then
        cargo_bin=cargo
    elif [ -x "$toolchain/cargo/bin/cargo" ]; then
        cargo_bin=$toolchain/cargo/bin/cargo
    else
        echo "p7b-unattended: cargo not found" >&2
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

echo "== build CLI"
"$cargo_bin" build -q -p hapsim-cli
cli_bin="$root/target/debug/hapsim"
[ -x "$cli_bin" ] || fail "missing $cli_bin"
hap="$root/tests/hap/good-both.hap"
[ -f "$hap" ] || fail "missing $hap"

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p7b-unattended.XXXXXX")
cleanup() {
    rm -rf "$tmp"
}
trap 'cleanup' EXIT
trap 'cleanup; exit 130' INT
trap 'cleanup; exit 143' TERM HUP

fake="$tmp/hdc"
cat >"$fake" <<'FAKE'
#!/bin/sh
# `hdc list targets` only: no device is attached.
echo "[Empty]"
FAKE
chmod 755 "$fake"

skip_line='HAPSIM-O5-SKIPPED reason=missing-display'

# Empty deployed root: the display probe fires first, but an explicit value
# keeps a caller's O4_* environment from changing which branch is taken.  HOME
# is unset too, so the CLI's default emulator_dir is empty; every case passes
# --hdc explicitly, which is why hdc resolution never falls back to it.
mkdir -p "$tmp/empty-root"

# run_case <label> <want-rc> [env assignment...]
run_case() {
    label=$1
    want_rc=$2
    shift 2
    out="$tmp/out-$label"
    stdout="$tmp/stdout-$label"
    stderr="$tmp/stderr-$label"
    set +e
    env -u DISPLAY -u WAYLAND_DISPLAY -u HAPSIM_ALLOW_EMU_SKIP \
        -u O4_EMULATOR -u O4_HDC -u O4_DEPLOYED_ROOT -u O4_INSTANCE \
        -u O4_CLT_ROOT -u HOME O4_DEPLOYED_ROOT="$tmp/empty-root" "$@" \
        "$cli_bin" record --via-emulator --unattended \
        --hdc "$fake" --hap "$hap" --out "$out" >"$stdout" 2>"$stderr"
    rc=$?
    set -e
    [ "$rc" -eq "$want_rc" ] || {
        sed -n '1,20p' "$stderr" >&2
        fail "$label: expected rc=$want_rc, got rc=$rc"
    }
    # Exactly one stderr line, byte-for-byte the documented skip.
    [ "$(wc -l <"$stderr")" -eq 1 ] || {
        sed -n '1,20p' "$stderr" >&2
        fail "$label: expected exactly one stderr line"
    }
    [ "$(cat "$stderr")" = "$skip_line" ] || {
        sed -n '1,20p' "$stderr" >&2
        fail "$label: unexpected skip line"
    }
    # A skip is not a pass: no DONE/OK and no cleanup event.  The byte-for-byte
    # equality above already forbids every other line, so this is not a second
    # independent check; no grep is needed to make the property hold.
    [ ! -e "$out" ] || fail "$label: a skip must not create the output directory"
    # stdout still carries the record document, with the skip fields (L1).
    grep -q '"kind": "hapsim-o5-record"' "$stdout" || fail "$label: stdout is not a record document"
    grep -q '"skipped": true' "$stdout" || fail "$label: stdout lacks skipped=true"
    grep -q '"skipReason": "missing-display"' "$stdout" || fail "$label: stdout lacks skipReason"
    grep -q "\"exitCode\": $want_rc" "$stdout" || fail "$label: stdout exitCode != $want_rc"
}

# Default: the skip is exit 2, even if a caller exported ALLOW (unset above).
run_case default 2

# The shared soft-gate switch turns the same skip into exit 0.
run_case allow 0 HAPSIM_ALLOW_EMU_SKIP=1

echo "HAPSIM-P7B-UNATTENDED-OK skip-rc=2 allow-rc=0 reason=missing-display"
