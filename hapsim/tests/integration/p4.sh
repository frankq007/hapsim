#!/bin/sh
# P4 pre-work acceptance:
#   N1/I16 - profiles resolve from the installation at run time (never a
#            compile-time repo path), and missing/corrupt data is a non-zero
#            error instead of a green empty list;
#   D7     - --verify-signature is explicitly rejected (HAPSIM-UNIMPL),
#            never accepted as a no-op.
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
cd "$root"

toolchain=$root/.work/toolchain
cargo_bin=${CARGO:-}
if [ -z "$cargo_bin" ]; then
    if command -v cargo >/dev/null 2>&1; then
        cargo_bin=cargo
    elif [ -x "$toolchain/cargo/bin/cargo" ]; then
        cargo_bin=$toolchain/cargo/bin/cargo
    elif [ -x "$HOME/.cargo/bin/cargo" ]; then
        cargo_bin=$HOME/.cargo/bin/cargo
    else
        echo "p4: cargo not found; install Rust or set CARGO" >&2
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

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

echo "== build"
"$cargo_bin" build -q -p hapsim-cli
cli="$root/target/debug/hapsim"
[ -x "$cli" ] || fail "missing $cli"
profiles_src="$root/config/profiles"
[ -d "$profiles_src" ] || fail "missing $profiles_src"

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p4.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
# Every run below happens outside the checkout, with a clean profile env, so
# a surviving compile-time repo path cannot rescue the assertion.
outside=$tmp/outside
mkdir -p "$outside" "$tmp/home2"
cd "$outside"

# Copy the profiles into a pack's documented layout:
#   <HAPSIM_HOME>/packs/<version>/hapsim/lib/hapsim/config/profiles
install_pack() {
    home=$1
    pack=$home/packs/0.1.0/hapsim
    mkdir -p "$pack/lib/hapsim/config/profiles"
    cp "$profiles_src"/*.json "$pack/lib/hapsim/config/profiles/"
}

# A binary copied away from the checkout, with a complete pack in HAPSIM_HOME.
installed="$tmp/installed"
mkdir -p "$installed/bin" "$installed/home"
cp "$cli" "$installed/bin/hapsim"
install_pack "$installed/home"

echo "== installed layout: profiles --names"
names=$(env -u HAPSIM_PROFILES HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$installed/bin/hapsim" profiles --names)
for profile in phone phone-small foldable tablet tv wear car 2in1; do
    printf '%s\n' "$names" | grep -qx "$profile" \
        || fail "installed layout: profiles --names is missing '$profile'"
done

echo "== installed layout: profiles --json"
env -u HAPSIM_PROFILES HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$installed/bin/hapsim" profiles --json >"$tmp/profiles.json" \
    || fail "profiles --json failed in the installed layout"
grep -q '"schemaVersion": 1' "$tmp/profiles.json" || fail "installed --json has no schemaVersion"
grep -q '"densityDpi"' "$tmp/profiles.json" || fail "installed --json has no profile data"
count=$(grep -c '"deviceType"' "$tmp/profiles.json" || true)
[ "$count" -eq 8 ] || fail "installed --json returned $count profiles, expected 8"

# Executable-relative layout: <pack>/lib/hapsim/tools/hapsim next to
# <pack>/lib/hapsim/config/profiles, with no usable HAPSIM_HOME.
relative="$tmp/relative"
mkdir -p "$relative/pack/lib/hapsim/tools" "$relative/pack/lib/hapsim/config/profiles" \
    "$relative/empty-home"
cp "$cli" "$relative/pack/lib/hapsim/tools/hapsim"
cp "$profiles_src"/*.json "$relative/pack/lib/hapsim/config/profiles/"
echo "== executable-relative pack layout"
rel_names=$(env -u HAPSIM_PROFILES HAPSIM_HOME="$relative/empty-home" HOME="$tmp/home2" \
    "$relative/pack/lib/hapsim/tools/hapsim" profiles --names)
printf '%s\n' "$rel_names" | grep -qx phone \
    || fail "executable-relative layout did not find the pack profiles"
# Missing packs: non-zero, explicit reason, never an empty rc=0 list.
echo "== missing packs (plain)"
missing="$tmp/missing"
mkdir -p "$missing/bin" "$missing/empty-home"
cp "$cli" "$missing/bin/hapsim"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$missing/empty-home" HOME="$tmp/home2" \
    "$missing/bin/hapsim" profiles --names >"$tmp/missing.out" 2>"$tmp/missing.err"
missing_code=$?
set -e
[ "$missing_code" -eq 2 ] || fail "missing packs: expected exit 2, got $missing_code"
if [ -s "$tmp/missing.out" ]; then
    fail "missing packs: stdout must be empty, got: $(cat "$tmp/missing.out")"
fi
grep -q 'no device profiles found' "$tmp/missing.err" \
    || fail "missing packs: no explicit reason on stderr"
grep -q 'hapsim: profiles: ' "$tmp/missing.err" \
    || fail "missing packs: stderr is not a hapsim profiles error"

echo "== missing packs (--json)"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$missing/empty-home" HOME="$tmp/home2" \
    "$missing/bin/hapsim" profiles --names --json >"$tmp/missing.json" 2>"$tmp/missing-json.err"
missing_json_code=$?
set -e
[ "$missing_json_code" -eq 2 ] || fail "missing packs --json: expected exit 2, got $missing_json_code"
grep -q '"code": "profiles-missing"' "$tmp/missing.json" \
    || fail "missing packs --json: code is not profiles-missing"
grep -q '"error"' "$tmp/missing.json" || fail "missing packs --json: no error object"
if grep -q '"names"' "$tmp/missing.json"; then
    fail "missing packs --json: emitted a names list"
fi

# The bare collection form must fail the same way (this is the rc=0 empty
# green path the review found).
echo "== missing packs (profiles --json)"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$missing/empty-home" HOME="$tmp/home2" \
    "$missing/bin/hapsim" profiles --json >"$tmp/missing-bare.json" 2>/dev/null
missing_bare_code=$?
set -e
[ "$missing_bare_code" -eq 2 ] || fail "missing packs bare --json: expected exit 2, got $missing_bare_code"
grep -q '"code": "profiles-missing"' "$tmp/missing-bare.json" \
    || fail "missing packs bare --json: code is not profiles-missing"

# Directory exists but has no profiles: still missing data, still non-zero.
echo "== empty profile directory"
emptyhome="$tmp/empty"
mkdir -p "$emptyhome/packs/0.1.0/hapsim/lib/hapsim/config/profiles"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$emptyhome" HOME="$tmp/home2" \
    "$missing/bin/hapsim" profiles --names >"$tmp/empty.out" 2>"$tmp/empty.err"
empty_code=$?
set -e
[ "$empty_code" -eq 2 ] || fail "empty profile dir: expected exit 2, got $empty_code"
grep -q 'no device profiles found' "$tmp/empty.err" || fail "empty profile dir: no explicit reason"

# Directory exists but content is invalid: unreadable, not silently skipped.
echo "== corrupt profile content"
corrupt="$tmp/corrupt"
mkdir -p "$corrupt/packs/0.1.0/hapsim/lib/hapsim/config/profiles"
cp "$profiles_src"/phone.json "$corrupt/packs/0.1.0/hapsim/lib/hapsim/config/profiles/"
printf '{' >"$corrupt/packs/0.1.0/hapsim/lib/hapsim/config/profiles/broken.json"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$corrupt" HOME="$tmp/home2" \
    "$missing/bin/hapsim" profiles --names --json >"$tmp/corrupt.json" 2>/dev/null
corrupt_code=$?
set -e
[ "$corrupt_code" -eq 2 ] || fail "corrupt profile: expected exit 2, got $corrupt_code"
grep -q '"code": "profiles-unreadable"' "$tmp/corrupt.json" \
    || fail "corrupt profile: code is not profiles-unreadable"
grep -q 'broken.json' "$tmp/corrupt.json" || fail "corrupt profile: error does not name the file"

# D7: --verify-signature is rejected, alone and combined with valid options.
echo "== D7 --verify-signature"
bundle=com.example.app
set +e
"$cli" run "$bundle" --verify-signature >"$tmp/sig.out" 2>"$tmp/sig.err"
sig_code=$?
set -e
[ "$sig_code" -eq 2 ] || fail "--verify-signature: expected exit 2, got $sig_code"
grep -q 'HAPSIM-UNIMPL hap-signature' "$tmp/sig.err" \
    || fail "--verify-signature: no HAPSIM-UNIMPL hap-signature line"
set +e
"$cli" run "$bundle" --verify-signature --profile phone --dry-run --headless \
    --timeout 1 --json >"$tmp/sig.json" 2>"$tmp/sig-json.err"
sig_json_code=$?
set -e
[ "$sig_json_code" -eq 2 ] || fail "--verify-signature --json: expected exit 2, got $sig_json_code"
grep -q '"code": "unsupported"' "$tmp/sig.json" \
    || fail "--verify-signature --json: code is not unsupported"
grep -q 'HAPSIM-UNIMPL hap-signature' "$tmp/sig.json" \
    || fail "--verify-signature --json: message has no HAPSIM-UNIMPL hap-signature"

# Without the flag the same command is not rejected by the signature path.
echo "== D7 without --verify-signature"
host=$tmp/host
sysroot=$tmp/sysroot
data=$tmp/data
mkdir -p "$host" "$sysroot/system/etc/param" "$sysroot/etc"
set +e
"$cli" run "$bundle" --profile phone --dry-run --headless --timeout 1 \
    --data-root "$data" --host "$host" --sysroot "$sysroot" >"$tmp/nosig.out" 2>&1
nosig_code=$?
set -e
[ "$nosig_code" -eq 0 ] || { cat "$tmp/nosig.out"; fail "without --verify-signature: expected exit 0, got $nosig_code"; }
if grep -q 'HAPSIM-UNIMPL hap-signature' "$tmp/nosig.out"; then
    fail "without --verify-signature: signature rejection leaked into a normal run"
fi

echo "HAPSIM-P4-PREWORK-OK"
