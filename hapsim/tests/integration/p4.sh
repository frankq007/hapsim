#!/bin/sh
# P4 pre-work acceptance:
#   N1/I16 - profiles resolve from the installation at run time (never a
#            compile-time repo path); a bad file degrades to a warning while
#            healthy sources still list, but missing data and a broken
#            requested profile stay non-zero (never a green empty list);
#   S1     - only marked executable ancestors are profile sources;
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
    "$relative/pack/host" "$relative/pack/sysroot" "$relative/empty-home"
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

# A source with a bad file degrades to a warning: healthy profiles still list,
# rc stays 0, and the warning is visible on stderr and in `--json`.
echo "== degraded source (healthy pack + bad lower-priority file)"
degraded="$tmp/degraded"
install_pack "$degraded"
mkdir -p "$degraded/profiles"
printf '{' >"$degraded/profiles/broken.json"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$degraded" HOME="$tmp/home2" \
    "$missing/bin/hapsim" profiles --names --json \
    >"$tmp/degraded.json" 2>"$tmp/degraded.err"
degraded_code=$?
set -e
[ "$degraded_code" -eq 0 ] || { cat "$tmp/degraded.err"; fail "degraded source: expected exit 0, got $degraded_code"; }
degraded_count=$(grep -o '"phone"' "$tmp/degraded.json" | wc -l | tr -d ' ')
[ "$degraded_count" -ge 1 ] || fail "degraded source: names are missing the healthy pack profiles"
grep -q '"warnings": \[' "$tmp/degraded.json" || fail "degraded source: no warnings array"
grep -q '"file": "broken.json"' "$tmp/degraded.json" \
    || fail "degraded source: warning does not name broken.json"
grep -q 'HAPSIM-WARN profile-source-unreadable ' "$tmp/degraded.err" \
    || fail "degraded source: no profile-source-unreadable warning on stderr"
grep -q "dir=$degraded/profiles " "$tmp/degraded.err" \
    || fail "degraded source: warning does not carry the source dir"
[ -s "$tmp/degraded.json" ] || fail "degraded source: no JSON document"
# The full list form must degrade the same way (and still print 8 profiles).
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$degraded" HOME="$tmp/home2" \
    "$missing/bin/hapsim" profiles --json >"$tmp/degraded-full.json" 2>"$tmp/degraded-full.err"
degraded_full_code=$?
set -e
[ "$degraded_full_code" -eq 0 ] || fail "degraded full list: expected exit 0, got $degraded_full_code"
degraded_full_count=$(grep -c '"deviceType"' "$tmp/degraded-full.json" || true)
[ "$degraded_full_count" -eq 8 ] \
    || fail "degraded full list returned $degraded_full_count profiles, expected 8"
grep -q '"warnings": \[' "$tmp/degraded-full.json" \
    || fail "degraded full list: no warnings array"

# A source whose only content is invalid still cannot pretend to be empty.
echo "== corrupt profile content (no healthy source)"
corrupt="$tmp/corrupt"
install_pack "$corrupt"
rm -f "$corrupt"/packs/0.1.0/hapsim/lib/hapsim/config/profiles/*.json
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

# The profile that is actually requested is never silently taken from a lower
# priority source when its highest-priority file is broken.
echo "== requested profile is broken at higher priority"
badhigh="$tmp/badhigh"
mkdir -p "$badhigh"
printf '{' >"$badhigh/phone.json"
set +e
env HAPSIM_PROFILES="$badhigh" HAPSIM_HOME="$degraded" HOME="$tmp/home2" \
    "$missing/bin/hapsim" profiles phone --json >"$tmp/badneed.json" 2>"$tmp/badneed.err"
badneed_code=$?
set -e
[ "$badneed_code" -eq 2 ] || fail "bad requested profile: expected exit 2, got $badneed_code"
grep -q '"code": "profile"' "$tmp/badneed.json" \
    || fail "bad requested profile: code is not profile"
grep -q 'phone.json' "$tmp/badneed.json" \
    || fail "bad requested profile: error does not name the broken file"
grep -q '^hapsim: ' "$tmp/badneed.err" \
    || fail "bad requested profile: human error missing from stderr"
# Listing in the same environment degrades instead (the healthy pack remains).
set +e
env HAPSIM_PROFILES="$badhigh" HAPSIM_HOME="$degraded" HOME="$tmp/home2" \
    "$missing/bin/hapsim" profiles --names --json >"$tmp/badlist.json" 2>"$tmp/badlist.err"
badlist_code=$?
set -e
[ "$badlist_code" -eq 0 ] || fail "bad source listing: expected exit 0, got $badlist_code"
grep -q '"phone"' "$tmp/badlist.json" || fail "bad source listing: healthy phone was hidden"
grep -q '"warnings": \[' "$tmp/badlist.json" || fail "bad source listing: no warnings array"
grep -q 'HAPSIM-WARN profile-source-unreadable ' "$tmp/badlist.err" \
    || fail "bad source listing: no warning on stderr"

# S1: a planted profile tree without the checkout/pack markers is refused, so
# a copied binary cannot be hijacked through its ancestor directories.
echo "== unmarked ancestor cannot hijack the profile"
hijack="$tmp/hijack"
mkdir -p "$hijack/bin" "$hijack/config/profiles" "$tmp/hijack-data"
cp "$cli" "$hijack/bin/hapsim"
sed 's/"model": "hapsim Phone"/"model": "ATTACKER-WINS"/' \
    "$profiles_src/phone.json" >"$hijack/config/profiles/phone.json"
mkdir -p "$tmp/hijack-host" "$tmp/hijack-sysroot"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$hijack/bin/hapsim" run com.example.app --config-only --headless \
    --instance hijack --data-root "$tmp/hijack-data" \
    --host "$tmp/hijack-host" --sysroot "$tmp/hijack-sysroot" \
    >"$tmp/hijack.out" 2>"$tmp/hijack.err"
hijack_code=$?
set -e
[ "$hijack_code" -eq 0 ] || { cat "$tmp/hijack.err"; fail "hijack: expected exit 0, got $hijack_code"; }
if grep -q 'ATTACKER-WINS' "$tmp/hijack.out"; then
    fail "hijack: an unmarked ancestor profile was used"
fi
hijack_conf=$(sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/hijack.out")
[ -f "$hijack_conf" ] || fail "hijack: config marker points at a missing file"
grep -q 'const.product.model=hapsim Phone$' "$hijack_conf" \
    || fail "hijack: the legit pack profile was not used"
if grep -q 'ATTACKER-WINS' "$hijack_conf"; then
    fail "hijack: the tampered model reached launcher.conf"
fi
grep -q "HAPSIM-WARN profile-source-skipped dir=$hijack/config/profiles reason=unmarked" \
    "$tmp/hijack.err" || fail "hijack: no profile-source-skipped warning on stderr"

# The same shape with invalid JSON must not break a healthy listing either.
echo "== unmarked ancestor bad JSON cannot DoS the listing"
printf '{' >"$hijack/config/profiles/phone.json"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$hijack/bin/hapsim" profiles --names >"$tmp/hijack-dos.out" 2>"$tmp/hijack-dos.err"
hijack_dos_code=$?
set -e
[ "$hijack_dos_code" -eq 0 ] || { cat "$tmp/hijack-dos.err"; fail "hijack DoS: expected exit 0, got $hijack_dos_code"; }
for profile in phone phone-small foldable tablet tv wear car 2in1; do
    grep -qx "$profile" "$tmp/hijack-dos.out" \
        || fail "hijack DoS: listing is missing '$profile'"
done
grep -q "HAPSIM-WARN profile-source-skipped dir=$hijack/config/profiles reason=unmarked" \
    "$tmp/hijack-dos.err" || fail "hijack DoS: no profile-source-skipped warning"

# A marked development tree is still a trusted source.
echo "== marked development tree is accepted"
devtree="$tmp/devtree"
mkdir -p "$devtree/target/debug" "$devtree/config/profiles" "$devtree/empty-home"
cp "$cli" "$devtree/target/debug/hapsim"
cp "$profiles_src"/*.json "$devtree/config/profiles/"
printf '[workspace]\n' >"$devtree/Cargo.toml"
dev_names=$(env -u HAPSIM_PROFILES HAPSIM_HOME="$devtree/empty-home" HOME="$tmp/home2" \
    "$devtree/target/debug/hapsim" profiles --names 2>"$tmp/devtree.err")
for profile in phone tablet 2in1; do
    printf '%s\n' "$dev_names" | grep -qx "$profile" \
        || fail "dev tree: profiles --names is missing '$profile'"
done
if grep -q 'profile-source-skipped' "$tmp/devtree.err"; then
    fail "dev tree: a marked checkout was reported as skipped"
fi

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
