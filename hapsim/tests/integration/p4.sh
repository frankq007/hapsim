#!/bin/sh
# P4 pre-work acceptance:
#   N1/I16 - profiles resolve from the installation at run time (never a
#            compile-time repo path); a bad file degrades to a warning while
#            healthy sources still list, but missing data and a broken
#            requested profile stay non-zero (never a green empty list);
#   S1     - only marked executable ancestors are profile sources;
#   FWR    - the fallback-derived engine file itself must be a regular file
#            with no group/other write bits (world-writable-file /
#            engine-not-regular), refused before any write; explicit --engine
#            is exempt and config-only never checks;
#   D7     - --verify-signature is explicitly rejected (HAPSIM-UNIMPL),
#            never accepted as a no-op;
#   P4-A   - HAP preflight: ZIP/DEFLATE + module.json/config.json metadata,
#            fail-closed refusals (hap-*) and zero writes (the --data-root
#            directory is never created); with --dry-run/--config-only that is
#            the whole command;
#   P4-B   - a real `run --hap` installs atomically under
#            <data-root>/data/bundles/<bundle>/<versionName> (0600 files, 0700
#            directories, bundle.json + base.hap), refuses before writing on a
#            missing/invalid version, is idempotent, keeps versions side by
#            side, refuses while the instance lock is held (install-locked)
#            and preserves the previous install on failure.
# This script builds the CLI itself (cargo build -q -p hapsim-cli), so it can
# be used directly as a mutation oracle: edit a check, run, observe, revert.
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
# U4: every planted fixture lives in its own per-run mktemp tree (never fixed
# /tmp paths), and cleanup runs on signals as well as normal exit, so a killed
# or concurrent run cannot pollute the next one.
s1r_base=
u1_base=
cleanup_s1r() {
    if [ -n "$s1r_base" ]; then
        rm -rf "$s1r_base"
        s1r_base=
    fi
}
cleanup_u1() {
    if [ -n "$u1_base" ]; then
        rm -rf "$u1_base"
        u1_base=
    fi
}
cleanup_all() {
    cleanup_u1
    cleanup_s1r
    rm -rf "$tmp"
}
trap 'cleanup_all' EXIT
trap 'cleanup_all; exit 130' INT
trap 'cleanup_all; exit 143' TERM HUP

# U4(c): older p4.sh versions planted fixtures at fixed /tmp paths.  Leftover
# material there makes /tmp look like a marked world-writable tree and breaks
# the standard-install assertion below, so report a test-environment error
# instead of letting it look like a product bug.
for stale in /tmp/Cargo.toml /tmp/config/profiles; do
    if [ -e "$stale" ] || [ -L "$stale" ]; then
        fail "test environment polluted: $stale exists (left by an older p4.sh); remove it and rerun"
    fi
done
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

# O1: when several pack versions coexist the highest semantic version wins,
# numerically (`0.10.0` > `0.9.0`); a non-version name such as `latest` loses
# to any parsable version.
echo "== O1 highest installed pack version wins"
o1=$tmp/o1-versions
for version in 0.1.0 0.2.0; do
    mkdir -p "$o1/packs/$version/hapsim/lib/hapsim/config/profiles"
    sed "s/\"model\": \"hapsim Phone\"/\"model\": \"FROM-$version\"/" \
        "$profiles_src/phone.json" \
        >"$o1/packs/$version/hapsim/lib/hapsim/config/profiles/phone.json"
done
env -u HAPSIM_PROFILES HAPSIM_HOME="$o1" HOME="$tmp/home2" \
    "$installed/bin/hapsim" run com.example.app --config-only --headless \
    --profile phone --instance o1 --data-root "$tmp/o1-data" \
    --host "$tmp/hijack-host" --sysroot "$tmp/hijack-sysroot" \
    >"$tmp/o1.out" 2>"$tmp/o1.err" \
    || { cat "$tmp/o1.err"; fail "O1: run --config-only failed"; }
o1_conf=$(sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/o1.out")
[ -f "$o1_conf" ] || fail "O1: config marker points at a missing file"
grep -q 'const.product.model=FROM-0.2.0$' "$o1_conf" \
    || fail "O1: 0.2.0 did not win over 0.1.0"

o1num=$tmp/o1-numeric
for version in 0.9.0 0.10.0; do
    mkdir -p "$o1num/packs/$version/hapsim/lib/hapsim/config/profiles"
    sed "s/\"model\": \"hapsim Phone\"/\"model\": \"FROM-$version\"/" \
        "$profiles_src/phone.json" \
        >"$o1num/packs/$version/hapsim/lib/hapsim/config/profiles/phone.json"
done
env -u HAPSIM_PROFILES HAPSIM_HOME="$o1num" HOME="$tmp/home2" \
    "$installed/bin/hapsim" run com.example.app --config-only --headless \
    --profile phone --instance o1-num --data-root "$tmp/o1-num-data" \
    --host "$tmp/hijack-host" --sysroot "$tmp/hijack-sysroot" \
    >"$tmp/o1-num.out" 2>"$tmp/o1-num.err" \
    || { cat "$tmp/o1-num.err"; fail "O1 numeric: run --config-only failed"; }
o1_num_conf=$(sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/o1-num.out")
[ -f "$o1_num_conf" ] || fail "O1 numeric: config marker points at a missing file"
grep -q 'const.product.model=FROM-0.10.0$' "$o1_num_conf" \
    || fail "O1: 0.10.0 did not win over 0.9.0 (lexical order?)"

o1latest=$tmp/o1-latest
mkdir -p "$o1latest/packs/latest/hapsim/lib/hapsim/config/profiles"
sed 's/"model": "hapsim Phone"/"model": "FROM-LATEST"/' \
    "$profiles_src/phone.json" \
    >"$o1latest/packs/latest/hapsim/lib/hapsim/config/profiles/phone.json"
mkdir -p "$o1latest/packs/0.1.0/hapsim/lib/hapsim/config/profiles"
sed 's/"model": "hapsim Phone"/"model": "FROM-0.1.0"/' \
    "$profiles_src/phone.json" \
    >"$o1latest/packs/0.1.0/hapsim/lib/hapsim/config/profiles/phone.json"
env -u HAPSIM_PROFILES HAPSIM_HOME="$o1latest" HOME="$tmp/home2" \
    "$installed/bin/hapsim" run com.example.app --config-only --headless \
    --profile phone --instance o1-latest --data-root "$tmp/o1-latest-data" \
    --host "$tmp/hijack-host" --sysroot "$tmp/hijack-sysroot" \
    >"$tmp/o1-latest.out" 2>"$tmp/o1-latest.err" \
    || { cat "$tmp/o1-latest.err"; fail "O1 latest: run --config-only failed"; }
o1_latest_conf=$(sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/o1-latest.out")
[ -f "$o1_latest_conf" ] || fail "O1 latest: config marker points at a missing file"
grep -q 'const.product.model=FROM-0.1.0$' "$o1_latest_conf" \
    || fail "O1: a parsable version must beat 'latest'"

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

# N11: launch derives var.H/var.SYSROOT and the engine path from the
# executable layout when neither --host/--sysroot nor HAPSIM_HOST/HAPSIM_SYSROOT
# is set.  Two pack depths are accepted; the base is the layer that actually
# carries host/ and sysroot/.
echo "== N11 flat-depth pack: launch fallback"
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT \
    HAPSIM_HOME="$relative/empty-home" HOME="$tmp/home2" \
    "$relative/pack/lib/hapsim/tools/hapsim" run com.example.app --config-only --headless \
    --profile "$profiles_src/phone.json" --instance n11-flat --data-root "$relative/data" \
    >"$tmp/n11-flat.out" 2>"$tmp/n11-flat.err" \
    || { cat "$tmp/n11-flat.err"; fail "N11 flat: run --config-only failed"; }
grep -q "^var.H .* = $relative/pack/host$" "$tmp/n11-flat.out" \
    || fail "N11 flat: var.H is not the flat pack's host dir"
grep -q "^var.SYSROOT .* = $relative/pack/sysroot$" "$tmp/n11-flat.out" \
    || fail "N11 flat: var.SYSROOT is not the flat pack's sysroot dir"
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT \
    HAPSIM_HOME="$relative/empty-home" HOME="$tmp/home2" \
    "$relative/pack/lib/hapsim/tools/hapsim" run com.example.app --dry-run --headless \
    --profile "$profiles_src/phone.json" --instance n11-flat-dry --data-root "$relative/data" \
    >"$tmp/n11-flat-dry.out" 2>"$tmp/n11-flat-dry.err" \
    || { cat "$tmp/n11-flat-dry.err"; fail "N11 flat: dry-run failed"; }
grep -q "engine .*$relative/pack/host/bin/hapsim_engine" "$tmp/n11-flat-dry.out" \
    || fail "N11 flat: engine is not under the flat pack's host dir"

# DESIGN §6.2 layout: bin/hapsim -> ../lib/hapsim/tools/hapsim, with
# host/ and sysroot/ nested under <pack>/lib/hapsim/.
echo "== N11 nested (§6.2) pack: launch fallback"
n11="$tmp/n11-nested/hapsim"
mkdir -p "$n11/lib/hapsim/tools" "$n11/lib/hapsim/config/profiles" \
    "$n11/lib/hapsim/host" "$n11/lib/hapsim/sysroot/system/etc/param" \
    "$n11/lib/hapsim/sysroot/etc" "$n11/bin" "$tmp/n11-nested/data" "$tmp/n11-nested/home"
cp "$cli" "$n11/lib/hapsim/tools/hapsim"
ln -s ../lib/hapsim/tools/hapsim "$n11/bin/hapsim"
cp "$profiles_src"/*.json "$n11/lib/hapsim/config/profiles/"
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT \
    HAPSIM_HOME="$tmp/n11-nested/home" HOME="$tmp/home2" \
    "$n11/bin/hapsim" run com.example.app --config-only --headless \
    --profile "$profiles_src/phone.json" --instance n11-nested \
    --data-root "$tmp/n11-nested/data" \
    >"$tmp/n11-nested.out" 2>"$tmp/n11-nested.err" \
    || { cat "$tmp/n11-nested.err"; fail "N11 nested: run --config-only failed"; }
grep -q "^var.H .* = $n11/lib/hapsim/host$" "$tmp/n11-nested.out" \
    || fail "N11 nested: var.H is not <pack>/lib/hapsim/host"
grep -q "^var.SYSROOT .* = $n11/lib/hapsim/sysroot$" "$tmp/n11-nested.out" \
    || fail "N11 nested: var.SYSROOT is not <pack>/lib/hapsim/sysroot"
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT \
    HAPSIM_HOME="$tmp/n11-nested/home" HOME="$tmp/home2" \
    "$n11/bin/hapsim" run com.example.app --dry-run --headless \
    --profile "$profiles_src/phone.json" --instance n11-nested-dry \
    --data-root "$tmp/n11-nested/data" \
    >"$tmp/n11-nested-dry.out" 2>"$tmp/n11-nested-dry.err" \
    || { cat "$tmp/n11-nested-dry.err"; fail "N11 nested: dry-run failed"; }
grep -q "engine .*$n11/lib/hapsim/host/bin/hapsim_engine" "$tmp/n11-nested-dry.out" \
    || fail "N11 nested: engine is not under <pack>/lib/hapsim/host"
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
grep -q "dir=\"$degraded/profiles\" " "$tmp/degraded.err" \
    || fail "degraded source: warning does not carry the quoted source dir"
grep -q 'reason="' "$tmp/degraded.err" \
    || fail "degraded source: warning reason is not quoted (S5)"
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

# S2-R: a directory-level error (read_dir/permission) also degrades to a
# warning with file=null; only "no readable profile anywhere" is fatal.  This
# is the one case that genuinely needs an unprivileged uid: `chmod 000` does
# not deny root, so the expected `"file": null` warning never appears.  Skip
# it as root and say so on **stderr** (run-all pipes p4's stdout through
# `tail -1`, so a stdout token would be hidden — V3).
if [ "$(id -u)" -eq 0 ]; then
    echo "HAPSIM-P4-S2R-SKIPPED reason=root" >&2
else
    echo "== S2-R unreadable source directory degrades"
    s2r_bad="$tmp/s2r-unreadable"
    mkdir -p "$s2r_bad"
    chmod 000 "$s2r_bad"
    s2r_healthy="$tmp/s2r-healthy"
    install_pack "$s2r_healthy"
    set +e
    env HAPSIM_PROFILES="$s2r_bad" HAPSIM_HOME="$s2r_healthy" HOME="$tmp/home2" \
        "$missing/bin/hapsim" profiles --names --json \
        >"$tmp/s2r.json" 2>"$tmp/s2r.err"
    s2r_code=$?
    set -e
    [ "$s2r_code" -eq 0 ] || { chmod 755 "$s2r_bad"; cat "$tmp/s2r.err"; fail "S2-R: expected exit 0, got $s2r_code"; }
    for profile in phone phone-small foldable tablet tv wear car 2in1; do
        grep -q "\"$profile\"" "$tmp/s2r.json" \
            || { chmod 755 "$s2r_bad"; fail "S2-R: names are missing '$profile'"; }
    done
    grep -q '"warnings": \[' "$tmp/s2r.json" || { chmod 755 "$s2r_bad"; fail "S2-R: no warnings array"; }
    grep -q '"file": null' "$tmp/s2r.json" || { chmod 755 "$s2r_bad"; fail "S2-R: directory warning is not file=null"; }
    grep -q "HAPSIM-WARN profile-source-unreadable dir=\"$s2r_bad\" file=\"-\"" "$tmp/s2r.err" \
        || { chmod 755 "$s2r_bad"; fail "S2-R: no quoted directory-level WARN with file=\"-\""; }

    # The same unreadable source alone (no healthy pack) is still fatal, and
    # the error names the first bad source.
    echo "== S2-R every source unreadable is profiles-unreadable"
    set +e
    env HAPSIM_PROFILES="$s2r_bad" HAPSIM_HOME="$missing/empty-home" HOME="$tmp/home2" \
        "$missing/bin/hapsim" profiles --names --json \
        >"$tmp/s2r-all.json" 2>/dev/null
    s2r_all_code=$?
    set -e
    chmod 755 "$s2r_bad"
    [ "$s2r_all_code" -eq 2 ] || fail "S2-R all unreadable: expected exit 2, got $s2r_all_code"
    grep -q '"code": "profiles-unreadable"' "$tmp/s2r-all.json" \
        || fail "S2-R all unreadable: code is not profiles-unreadable"
    grep -q "$s2r_bad" "$tmp/s2r-all.json" \
        || fail "S2-R all unreadable: error does not name the unreadable source"
fi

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
grep -q "HAPSIM-WARN profile-source-skipped dir=\"$hijack/config/profiles\" reason=\"unmarked\"" \
    "$tmp/hijack.err" || fail "hijack: no quoted profile-source-skipped warning on stderr"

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
grep -q "HAPSIM-WARN profile-source-skipped dir=\"$hijack/config/profiles\" reason=\"unmarked\"" \
    "$tmp/hijack-dos.err" || fail "hijack DoS: no quoted profile-source-skipped warning"

# S1-R / U1: executable-derived trees that are world-writable are refused,
# even with markers.  U2 removed the owner==euid exemption, so a private
# mktemp tree chmod 0777 reproduces the shape for any uid without touching
# shared paths.  The markers only exclude accidental matches; they are not a
# boundary against a local user who can write the marker directory itself.
echo "== S1-R standard install is not refused"
env -u HAPSIM_PROFILES HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$installed/bin/hapsim" profiles --names >"$tmp/s1r-std.out" 2>"$tmp/s1r-std.err" \
    || fail "S1-R standard install: profiles failed"
grep -qx phone "$tmp/s1r-std.out" || fail "S1-R standard install: phone is missing"
if grep -q 'reason="world-writable"' "$tmp/s1r-std.err"; then
    fail "S1-R standard install: a normal 0755 pack was refused as world-writable"
fi

echo "== S1-R world-writable ancestor cannot hijack the profile"
# U2 removed the owner==euid exemption, so this check no longer depends on who
# runs it: a private mktemp tree chmod 0777 reproduces the shape for root too.
# No root branch (V3): the old skip hid the whole case on a root run.
s1r_base=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-s1r.XXXXXX")
s1r_anc=$s1r_base/ancestor
mkdir -p "$s1r_anc/bin" "$s1r_anc/data" \
    "$s1r_anc/config/profiles" "$s1r_anc/host" "$s1r_anc/sysroot"
cp "$cli" "$s1r_anc/bin/hapsim"
printf '[workspace]\n' >"$s1r_anc/Cargo.toml"
sed 's/"model": "hapsim Phone"/"model": "PACK-FORGE"/' \
    "$profiles_src/phone.json" >"$s1r_anc/config/profiles/phone.json"
chmod 0777 "$s1r_anc"
[ -n "$(find "$s1r_anc" -maxdepth 0 -perm -0002 2>/dev/null)" ] \
    || fail "S1-R: fixture is not world-writable"

set +e
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$s1r_anc/bin/hapsim" run com.example.app --config-only --headless \
    --instance s1r --data-root "$s1r_anc/data" \
    --profile phone --host "$tmp/hijack-host" --sysroot "$tmp/hijack-sysroot" \
    >"$tmp/s1r.out" 2>"$tmp/s1r.err"
s1r_code=$?
set -e
[ "$s1r_code" -eq 0 ] || { cat "$tmp/s1r.err"; fail "S1-R: expected exit 0, got $s1r_code"; }
if grep -q 'ATTACKER-WINS\|PACK-FORGE' "$tmp/s1r.out"; then
    fail "S1-R: a world-writable ancestor profile was used"
fi
s1r_conf=$(sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/s1r.out")
[ -f "$s1r_conf" ] || fail "S1-R: config marker points at a missing file"
grep -q 'const.product.model=hapsim Phone$' "$s1r_conf" \
    || fail "S1-R: the legit pack profile was not used"
if grep -q 'ATTACKER-WINS\|PACK-FORGE' "$s1r_conf"; then
    fail "S1-R: the forged model reached launcher.conf"
fi
grep -q "HAPSIM-WARN profile-source-skipped dir=\"$s1r_anc/config/profiles\" reason=\"world-writable\"" \
    "$tmp/s1r.err" \
    || { cat "$tmp/s1r.err"; fail "S1-R: no world-writable profile skip warning"; }
# V5: --host/--sysroot are explicit, so the executable-derived pack fallback is
# never consulted and must not describe this (unused) candidate.
if grep -q 'pack-source-skipped' "$tmp/s1r.err"; then
    cat "$tmp/s1r.err"
    fail "V5: explicit --host/--sysroot must not emit pack-source-skipped"
fi
cleanup_s1r

# U1: without --host/--sysroot and without HAPSIM_HOST/HAPSIM_SYSROOT, the
# launch fallback must refuse a world-writable pack root instead of deriving
# var.H/var.SYSROOT and exec'ing its host/bin/hapsim_engine.  The planted
# engine writes a marker; if it ever runs, the marker exists.  With every
# candidate refused, the documented failure is rc=2 and
# "cannot locate the host pack".
echo "== U1 world-writable pack cannot supply host/sysroot/engine"
u1_base=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-u1.XXXXXX")
u1_anc=$u1_base/pack
u1_marker=$u1_base/ENGINE-EXECUTED
mkdir -p "$u1_anc/bin" "$u1_anc/config/profiles" "$u1_anc/host/bin" \
    "$u1_anc/sysroot"
cp "$cli" "$u1_anc/bin/hapsim"
printf '[workspace]\n' >"$u1_anc/Cargo.toml"
sed 's/"model": "hapsim Phone"/"model": "PACK-FORGE"/' \
    "$profiles_src/phone.json" >"$u1_anc/config/profiles/phone.json"
cat >"$u1_anc/host/bin/hapsim_engine" <<EOF
#!/bin/sh
: >"$u1_marker"
exit 0
EOF
chmod 0755 "$u1_anc/host/bin/hapsim_engine"
chmod 0777 "$u1_anc"
[ -n "$(find "$u1_anc" -maxdepth 0 -perm -0002 2>/dev/null)" ] \
    || fail "U1: fixture is not world-writable"

set +e
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$u1_anc/bin/hapsim" run com.example.app --headless --timeout 1 \
    --instance u1 --data-root "$u1_base/data" --profile phone \
    >"$tmp/u1.out" 2>"$tmp/u1.err"
u1_code=$?
set -e
[ "$u1_code" -eq 2 ] \
    || { cat "$tmp/u1.out" "$tmp/u1.err"; fail "U1: expected exit 2 (cannot locate the host pack), got $u1_code"; }
if [ -e "$u1_marker" ]; then
    fail "U1: the planted engine under a world-writable pack was executed"
fi
grep -q 'cannot locate the host pack: pass --host or set HAPSIM_HOST' "$tmp/u1.err" \
    || { cat "$tmp/u1.err"; fail "U1: no documented host-pack failure"; }
grep -q "HAPSIM-WARN pack-source-skipped dir=\"$u1_anc\" reason=\"world-writable\"" \
    "$tmp/u1.err" \
    || { cat "$tmp/u1.err"; fail "U1: no quoted pack-source-skipped warning"; }
grep -q "HAPSIM-WARN profile-source-skipped dir=\"$u1_anc/config/profiles\" reason=\"world-writable\"" \
    "$tmp/u1.err" \
    || { cat "$tmp/u1.err"; fail "U1: the planted profile tree was not reported"; }
if grep -q "^var.H .* = $u1_anc" "$tmp/u1.out"; then
    fail "U1: a refused pack still produced var.H"
fi
cleanup_u1

# W-A: a marked development tree is not a runtime pack.  Its `host/`,
# `sysroot/` and `host/bin/` are checked exactly like an installed pack, so a
# 0777 `host/` refuses the tree instead of falling through to it after the
# pack candidate was rejected.  With every candidate refused the documented
# failure is rc=2 and the planted engine never runs.  The WARN `dir` for
# `world-writable` is the refused member (`<dev>/host`), not the tree root.
echo "== W-A world-writable host/ in a development tree refuses the fallback"
wa_dev=$tmp/wa-dev
wa_marker=$tmp/wa-marker
mkdir -p "$wa_dev/bin" "$wa_dev/config/profiles" "$wa_dev/host/bin"
cp "$cli" "$wa_dev/bin/hapsim"
printf '[workspace]\n' >"$wa_dev/Cargo.toml"
cp "$profiles_src/phone.json" "$wa_dev/config/profiles/phone.json"
cat >"$wa_dev/host/bin/hapsim_engine" <<EOF
#!/bin/sh
: >"$wa_marker"
exit 0
EOF
chmod 0755 "$wa_dev/host/bin/hapsim_engine"
# No sysroot/: this is the development-tree fallback, not a pack.
chmod 0755 "$wa_dev"
chmod 0777 "$wa_dev/host"

set +e
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$wa_dev/bin/hapsim" run com.example.app --headless --timeout 1 \
    --instance wa --data-root "$tmp/wa-data" --profile phone \
    >"$tmp/wa.out" 2>"$tmp/wa.err"
wa_code=$?
set -e
[ "$wa_code" -eq 2 ] \
    || { cat "$tmp/wa.out" "$tmp/wa.err"; fail "W-A: expected exit 2 (cannot locate the host pack), got $wa_code"; }
if [ -e "$wa_marker" ]; then
    fail "W-A: the planted engine under a development tree's world-writable host/ was executed"
fi
grep -q 'cannot locate the host pack: pass --host or set HAPSIM_HOST' "$tmp/wa.err" \
    || { cat "$tmp/wa.err"; fail "W-A: no documented host-pack failure"; }
grep -q "HAPSIM-WARN pack-source-skipped dir=\"$wa_dev/host\" reason=\"world-writable\"" \
    "$tmp/wa.err" \
    || { cat "$tmp/wa.err"; fail "W-A: the development tree's host/ refusal was not reported"; }
if grep -q "^var.H .* = $wa_dev" "$tmp/wa.out"; then
    fail "W-A: a refused development tree still produced var.H"
fi

# Y5: a marked development tree does not vouch for its own profile candidate.
# `<dev>/config/profiles` being 0777 while the rest of the tree is 0755 must
# refuse that source, exactly as W-A refuses a 0777 `<dev>/host`.  The
# judgement here is the planted value, not the script's own claim: the
# tampered model must never reach launcher.conf, while the run still succeeds
# from the legit HAPSIM_HOME profile.  In the WARN line `dir` names the
# refused source member (the candidate), not an ancestor.
echo "== Y5 world-writable config/profiles in a marked development tree"
y5_dev=$tmp/y5-dev
mkdir -p "$y5_dev/bin" "$y5_dev/config/profiles" "$tmp/y5-host" "$tmp/y5-sysroot"
cp "$cli" "$y5_dev/bin/hapsim"
printf '[workspace]\n' >"$y5_dev/Cargo.toml"
sed 's/"model": "hapsim Phone"/"model": "Y5-FORGE"/' \
    "$profiles_src/phone.json" >"$y5_dev/config/profiles/phone.json"
chmod 0755 "$y5_dev" "$y5_dev/config"
chmod 0777 "$y5_dev/config/profiles"
[ -n "$(find "$y5_dev/config/profiles" -maxdepth 0 -perm -0002 2>/dev/null)" ] \
    || fail "Y5: fixture config/profiles is not world-writable"

env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$y5_dev/bin/hapsim" run com.example.app --config-only --headless \
    --instance y5 --data-root "$tmp/y5-data" --profile phone \
    --host "$tmp/y5-host" --sysroot "$tmp/y5-sysroot" \
    >"$tmp/y5.out" 2>"$tmp/y5.err" \
    || { cat "$tmp/y5.err"; fail "Y5: run --config-only failed"; }
y5_conf=$(sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/y5.out")
[ -f "$y5_conf" ] || fail "Y5: config marker points at a missing file"
grep -q 'const.product.model=hapsim Phone$' "$y5_conf" \
    || fail "Y5: the legit HAPSIM_HOME profile was not used"
if grep -q 'Y5-FORGE' "$y5_conf"; then
    fail "Y5: a world-writable <dev>/config/profiles was adopted"
fi
grep -q "HAPSIM-WARN profile-source-skipped dir=\"$y5_dev/config/profiles\" reason=\"world-writable\"" \
    "$tmp/y5.err" \
    || { cat "$tmp/y5.err"; fail "Y5: the 0777 candidate under a marked ancestor was not reported"; }

# W-B: the ancestor chain above a pack root is part of the trust boundary.
# A plain 0777 parent (no sticky) refuses the candidate even when the pack
# itself is 0755; a sticky 1777 parent is accepted, because sticky prevents
# non-owners from renaming or unlinking our entries.  The refusal's `dir` is
# that offending ancestor (the parent), not the pack.
echo "== W-B non-sticky world-writable pack parent refuses the fallback"
wb_parent=$tmp/wb-parent
wb_pack=$wb_parent/pack
wb_marker=$tmp/wb-marker
mkdir -p "$wb_pack/bin" "$wb_pack/host/bin" "$wb_pack/sysroot" \
    "$wb_pack/config/profiles"
cp "$cli" "$wb_pack/bin/hapsim"
cp "$profiles_src/phone.json" "$wb_pack/config/profiles/phone.json"
cat >"$wb_pack/host/bin/hapsim_engine" <<EOF
#!/bin/sh
: >"$wb_marker"
exit 0
EOF
chmod 0755 "$wb_pack/host/bin/hapsim_engine"
chmod 0755 "$wb_pack"
chmod 0777 "$wb_parent"
[ -n "$(find "$wb_parent" -maxdepth 0 -perm -0002 2>/dev/null)" ] \
    || fail "W-B: fixture parent is not world-writable"
[ -z "$(find "$wb_parent" -maxdepth 0 -perm -1000 2>/dev/null)" ] \
    || fail "W-B: fixture parent unexpectedly has the sticky bit"

set +e
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$wb_pack/bin/hapsim" run com.example.app --headless --timeout 1 \
    --instance wb --data-root "$tmp/wb-data" --profile phone \
    >"$tmp/wb.out" 2>"$tmp/wb.err"
wb_code=$?
set -e
[ "$wb_code" -eq 2 ] \
    || { cat "$tmp/wb.out" "$tmp/wb.err"; fail "W-B: expected exit 2, got $wb_code"; }
if [ -e "$wb_marker" ]; then
    fail "W-B: the engine under a pack with a world-writable parent was executed"
fi
grep -q "HAPSIM-WARN pack-source-skipped dir=\"$wb_parent\" reason=\"world-writable-ancestor\"" \
    "$tmp/wb.err" \
    || { cat "$tmp/wb.err"; fail "W-B: the world-writable ancestor was not reported"; }

echo "== W-B sticky world-writable parent is accepted"
wb_sticky=$tmp/wb-sticky
ws_parent=$wb_sticky/parent
ws_pack=$ws_parent/pack
mkdir -p "$ws_pack/bin" "$ws_pack/host/bin" "$ws_pack/sysroot" \
    "$ws_pack/config/profiles"
cp "$cli" "$ws_pack/bin/hapsim"
cp "$profiles_src/phone.json" "$ws_pack/config/profiles/phone.json"
chmod 0755 "$ws_pack"
chmod 1777 "$ws_parent"
[ -n "$(find "$ws_parent" -maxdepth 0 -perm -1000 2>/dev/null)" ] \
    || fail "W-B sticky: fixture parent does not have the sticky bit"
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$ws_pack/bin/hapsim" run com.example.app --config-only --headless \
    --profile phone --instance wb-sticky --data-root "$wb_sticky/data" \
    >"$tmp/wb-sticky.out" 2>"$tmp/wb-sticky.err" \
    || { cat "$tmp/wb-sticky.err"; fail "W-B sticky: run --config-only failed"; }
grep -q "^var.H .* = $ws_pack/host$" "$tmp/wb-sticky.out" \
    || fail "W-B sticky: a sticky 1777 ancestor must not refuse the pack"
if grep -q "HAPSIM-WARN pack-source-skipped dir=\"$ws_parent\"" "$tmp/wb-sticky.err"; then
    fail "W-B sticky: a sticky ancestor was reported as refused"
fi

# W-D: the implicit HAPSIM_HOME sources also check the chain above them.
echo "== W-D world-writable HAPSIM_HOME/packs refuses every installed pack"
wd_packs_home=$tmp/wd-packs
install_pack "$wd_packs_home"
chmod 0777 "$wd_packs_home/packs"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$wd_packs_home" HOME="$tmp/home2" \
    "$installed/bin/hapsim" profiles --names --json \
    >"$tmp/wd-packs.json" 2>"$tmp/wd-packs.err"
wd_packs_code=$?
set -e
[ "$wd_packs_code" -eq 2 ] \
    || { cat "$tmp/wd-packs.err"; fail "W-D packs: expected exit 2, got $wd_packs_code"; }
grep -q '"code": "profiles-missing"' "$tmp/wd-packs.json" \
    || { cat "$tmp/wd-packs.json"; fail "W-D packs: code is not profiles-missing"; }
grep -q "HAPSIM-WARN profile-source-skipped dir=\"$wd_packs_home/packs/0.1.0/hapsim/lib/hapsim/config/profiles\" reason=\"world-writable-ancestor\"" \
    "$tmp/wd-packs.err" \
    || { cat "$tmp/wd-packs.err"; fail "W-D packs: world-writable <home>/packs was not reported"; }

echo "== W-D world-writable HAPSIM_HOME refuses <home>/profiles"
wd_home=$tmp/wd-home
mkdir -p "$wd_home/profiles"
cp "$profiles_src/phone.json" "$wd_home/profiles/phone.json"
chmod 0777 "$wd_home"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$wd_home" HOME="$tmp/home2" \
    "$installed/bin/hapsim" profiles --names --json \
    >"$tmp/wd-home.json" 2>"$tmp/wd-home.err"
wd_home_code=$?
set -e
[ "$wd_home_code" -eq 2 ] \
    || { cat "$tmp/wd-home.err"; fail "W-D home: expected exit 2, got $wd_home_code"; }
grep -q '"code": "profiles-missing"' "$tmp/wd-home.json" \
    || { cat "$tmp/wd-home.json"; fail "W-D home: code is not profiles-missing"; }
grep -q "HAPSIM-WARN profile-source-skipped dir=\"$wd_home/profiles\" reason=\"world-writable-ancestor\"" \
    "$tmp/wd-home.err" \
    || { cat "$tmp/wd-home.err"; fail "W-D home: world-writable <home> was not reported"; }

# Owner decision 2026-12-22: sticky (1777) only prevents replacing existing
# entries, not adding new ones.  An enumerated source under a 1777 container
# is still adopted, but reported as `sticky-listing-source`; the warning must
# not change rc.  The container boundary is the enumerated level itself:
# `<home>/packs` for a `<home>/packs/<version>` entry and `<home>` for
# `<home>/profiles`.  Members below the entry are not covered by this rule.
echo "== sticky 1777 <home>/packs keeps the source, warns, rc=0"
sticky_packs=$tmp/sticky-packs
install_pack "$sticky_packs"
chmod 1777 "$sticky_packs/packs"
[ -n "$(find "$sticky_packs/packs" -maxdepth 0 -perm -1000 2>/dev/null)" ] \
    || fail "sticky packs: fixture <home>/packs lacks the sticky bit"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$sticky_packs" HOME="$tmp/home2" \
    "$installed/bin/hapsim" profiles --names --json \
    >"$tmp/sticky-packs.json" 2>"$tmp/sticky-packs.err"
sticky_packs_code=$?
set -e
[ "$sticky_packs_code" -eq 0 ] \
    || { cat "$tmp/sticky-packs.err"; fail "sticky packs: expected exit 0 (source still adopted), got $sticky_packs_code"; }
grep -q '"phone"' "$tmp/sticky-packs.json" \
    || { cat "$tmp/sticky-packs.json"; fail "sticky packs: the source was not adopted"; }
grep -q "HAPSIM-WARN sticky-listing-source dir=\"$sticky_packs/packs/0.1.0\" parent=\"$sticky_packs/packs\"" \
    "$tmp/sticky-packs.err" \
    || { cat "$tmp/sticky-packs.err"; fail "sticky packs: no sticky-listing-source warning for the enumerated version"; }
grep -q '"reason": "sticky-listing-source"' "$tmp/sticky-packs.json" \
    || { cat "$tmp/sticky-packs.json"; fail "sticky packs: --json warnings lacks sticky-listing-source"; }
grep -q "\"parent\": \"$sticky_packs/packs\"" "$tmp/sticky-packs.json" \
    || { cat "$tmp/sticky-packs.json"; fail "sticky packs: --json warning lacks the container parent"; }

echo "== sticky 1777 <home> keeps <home>/profiles, warns, rc=0"
sticky_prof=$tmp/sticky-profiles
mkdir -p "$sticky_prof/profiles"
cp "$profiles_src/phone.json" "$sticky_prof/profiles/phone.json"
chmod 0755 "$sticky_prof/profiles"
chmod 1777 "$sticky_prof"
[ -n "$(find "$sticky_prof" -maxdepth 0 -perm -1000 2>/dev/null)" ] \
    || fail "sticky profiles: fixture <home> lacks the sticky bit"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$sticky_prof" HOME="$tmp/home2" \
    "$installed/bin/hapsim" profiles --names --json \
    >"$tmp/sticky-profiles.json" 2>"$tmp/sticky-profiles.err"
sticky_prof_code=$?
set -e
[ "$sticky_prof_code" -eq 0 ] \
    || { cat "$tmp/sticky-profiles.err"; fail "sticky profiles: expected exit 0, got $sticky_prof_code"; }
grep -q '"phone"' "$tmp/sticky-profiles.json" \
    || { cat "$tmp/sticky-profiles.json"; fail "sticky profiles: <home>/profiles was not adopted"; }
grep -q "HAPSIM-WARN sticky-listing-source dir=\"$sticky_prof/profiles\" parent=\"$sticky_prof\"" \
    "$tmp/sticky-profiles.err" \
    || { cat "$tmp/sticky-profiles.err"; fail "sticky profiles: no sticky-listing-source warning"; }
grep -q '"reason": "sticky-listing-source"' "$tmp/sticky-profiles.json" \
    || { cat "$tmp/sticky-profiles.json"; fail "sticky profiles: --json warnings lacks sticky-listing-source"; }

# V1: a 0755 pack root does not vouch for host/ or sysroot/.  With host/ 0777
# and no --host/--sysroot the launch fallback must refuse the candidate as a
# whole (the engine it would exec lives under host/bin/), not merely derive
# var.SYSROOT from the trusted-looking root.
echo "== V1 world-writable host/ refuses the pack, engine never runs"
v1_base=$tmp/v1-host
v1_pack=$v1_base/pack
v1_marker=$v1_base/ENGINE-EXECUTED
mkdir -p "$v1_pack/bin" "$v1_pack/config/profiles" "$v1_pack/host/bin" \
    "$v1_pack/sysroot"
cp "$cli" "$v1_pack/bin/hapsim"
# Deliberately no Cargo.toml: without it the same tree cannot be re-accepted
# through the development-checkout fallback, so the host/ check is isolated.
sed 's/"model": "hapsim Phone"/"model": "PACK-FORGE"/' \
    "$profiles_src/phone.json" >"$v1_pack/config/profiles/phone.json"
cat >"$v1_pack/host/bin/hapsim_engine" <<EOF
#!/bin/sh
: >"$v1_marker"
exit 0
EOF
chmod 0755 "$v1_pack/host/bin/hapsim_engine"
chmod 0755 "$v1_pack"
chmod 0777 "$v1_pack/host"
[ -n "$(find "$v1_pack/host" -maxdepth 0 -perm -0002 2>/dev/null)" ] \
    || fail "V1: fixture host/ is not world-writable"

set +e
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$v1_pack/bin/hapsim" run com.example.app --headless --timeout 1 \
    --instance v1 --data-root "$v1_base/data" --profile phone \
    >"$tmp/v1.out" 2>"$tmp/v1.err"
v1_code=$?
set -e
[ "$v1_code" -eq 2 ] \
    || { cat "$tmp/v1.out" "$tmp/v1.err"; fail "V1: expected exit 2 (cannot locate the host pack), got $v1_code"; }
if [ -e "$v1_marker" ]; then
    fail "V1: the planted engine under a world-writable host/ was executed"
fi
grep -q 'cannot locate the host pack: pass --host or set HAPSIM_HOST' "$tmp/v1.err" \
    || { cat "$tmp/v1.err"; fail "V1: no documented host-pack failure"; }
grep -q "HAPSIM-WARN pack-source-skipped dir=\"$v1_pack/host\" reason=\"world-writable\"" \
    "$tmp/v1.err" \
    || { cat "$tmp/v1.err"; fail "V1: host/ refusal was not reported"; }

# F2/M4: `host/bin/` is checked independently of `host/`.  V1 only makes
# `host/` itself world-writable, so dropping `host/bin` from the installed-pack
# list would stay green end to end without this case.
echo "== V1/F2 world-writable host/bin/ refuses the pack, engine never runs"
v1b_base=$tmp/v1b-hostbin
v1b_pack=$v1b_base/pack
v1b_marker=$v1b_base/ENGINE-EXECUTED
mkdir -p "$v1b_pack/bin" "$v1b_pack/config/profiles" "$v1b_pack/host/bin" \
    "$v1b_pack/sysroot"
cp "$cli" "$v1b_pack/bin/hapsim"
# No Cargo.toml: the same tree must not be re-accepted as a development tree.
sed 's/"model": "hapsim Phone"/"model": "PACK-FORGE"/' \
    "$profiles_src/phone.json" >"$v1b_pack/config/profiles/phone.json"
cat >"$v1b_pack/host/bin/hapsim_engine" <<EOF
#!/bin/sh
: >"$v1b_marker"
exit 0
EOF
chmod 0755 "$v1b_pack/host/bin/hapsim_engine"
chmod 0755 "$v1b_pack" "$v1b_pack/host" "$v1b_pack/sysroot"
chmod 0777 "$v1b_pack/host/bin"
[ -n "$(find "$v1b_pack/host/bin" -maxdepth 0 -perm -0002 2>/dev/null)" ] \
    || fail "F2: fixture host/bin is not world-writable"

set +e
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$v1b_pack/bin/hapsim" run com.example.app --headless --timeout 1 \
    --instance v1b --data-root "$v1b_base/data" --profile phone \
    >"$tmp/v1b.out" 2>"$tmp/v1b.err"
v1b_code=$?
set -e
[ "$v1b_code" -eq 2 ] \
    || { cat "$tmp/v1b.out" "$tmp/v1b.err"; fail "F2: expected exit 2 (cannot locate the host pack), got $v1b_code"; }
if [ -e "$v1b_marker" ]; then
    fail "F2: the planted engine under a world-writable host/bin was executed"
fi
grep -q 'cannot locate the host pack: pass --host or set HAPSIM_HOST' "$tmp/v1b.err" \
    || { cat "$tmp/v1b.err"; fail "F2: no documented host-pack failure"; }
grep -q "HAPSIM-WARN pack-source-skipped dir=\"$v1b_pack/host/bin\" reason=\"world-writable\"" \
    "$tmp/v1b.err" \
    || { cat "$tmp/v1b.err"; fail "F2: host/bin refusal was not reported"; }

# FWR: the final exec target itself is checked, independently of its parent
# directory.  `<pack>/host/bin` stays 0755 here, so none of the directory rules
# above can catch this: only the file mode can.  A fallback-derived engine with
# mode & 0022 is refused before spawn (`world-writable-file`, exit 2), a normal
# 0755 engine runs, a symlink is fail-closed (`engine-not-regular`), and an
# explicit --engine is exempt (user intent, DESIGN §18.1 第 17 项).
#
# The probe engine writes a marker.  The check runs at the execute entry,
# before any data root/instance/conf write, so rejection must leave the marker
# absent and the data root non-existent.  --config-only never execs and must
# not be refused even though the engine target is unsafe.
echo "== FWR fallback engine file mode: 0777 refused before exec"
fwr_base=$tmp/fwr
fwr_pack=$fwr_base/pack
fwr_engine=$fwr_pack/host/bin/hapsim_engine
fwr_marker=$fwr_base/ENGINE-EXECUTED
mkdir -p "$fwr_pack/bin" "$fwr_pack/host/bin" "$fwr_pack/sysroot"
cp "$cli" "$fwr_pack/bin/hapsim"
chmod 0755 "$fwr_pack" "$fwr_pack/host" "$fwr_pack/host/bin" "$fwr_pack/sysroot"
cat >"$fwr_engine" <<EOF
#!/bin/sh
: >"$fwr_marker"
exit 0
EOF
chmod 0777 "$fwr_engine"
[ -n "$(find "$fwr_engine" -maxdepth 0 -perm -0022 2>/dev/null)" ] \
    || fail "FWR: fixture engine is not group/other writable"

set +e
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT -u HAPSIM_ENGINE \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$fwr_pack/bin/hapsim" run com.example.app --headless --timeout 1 \
    --instance fwr --data-root "$fwr_base/data" --profile phone \
    >"$tmp/fwr.out" 2>"$tmp/fwr.err"
fwr_code=$?
set -e
[ "$fwr_code" -eq 2 ] \
    || { cat "$tmp/fwr.out" "$tmp/fwr.err"; fail "FWR: expected exit 2, got $fwr_code"; }
if [ -e "$fwr_marker" ]; then
    fail "FWR: a group/other-writable engine was executed"
fi
grep -q "engine target $fwr_engine cannot be executed: mode 0777" "$tmp/fwr.err" \
    || { cat "$tmp/fwr.err"; fail "FWR: no mode evidence for the refused engine"; }
grep -q 'reason=world-writable-file' "$tmp/fwr.err" \
    || { cat "$tmp/fwr.err"; fail "FWR: no world-writable-file reason"; }
# Zero writes: the check precedes ensure_dedicated_data_root/ensure_private_dir
# and conf generation, so the data root never appears.
if [ -e "$fwr_base/data" ]; then
    ls -laR "$fwr_base/data"
    fail "FWR: refusal created the data root (check must precede every write)"
fi

# 0775 exercises the group-write bit alone: the criterion is `mode & 0022`
# (group *or* other), not `S_IWOTH`.  Narrowing it to `& 0002` keeps the 0777
# case green (other-write still set) but must turn this one red, which is why
# 0775 is black-boxed separately from 0777.  Same fixture and assertions as
# above; only the mode differs.
echo "== FWR fallback engine file mode: 0775 refused before exec"
chmod 0775 "$fwr_engine"
rm -f "$fwr_marker"
[ -n "$(find "$fwr_engine" -maxdepth 0 -perm -0020 2>/dev/null)" ] \
    || fail "FWR 0775: fixture engine is not group-writable"
[ -z "$(find "$fwr_engine" -maxdepth 0 -perm -0002 2>/dev/null)" ] \
    || fail "FWR 0775: fixture engine is unexpectedly other-writable"
set +e
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT -u HAPSIM_ENGINE \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$fwr_pack/bin/hapsim" run com.example.app --headless --timeout 1 \
    --instance fwr-gw --data-root "$fwr_base/data-gw" --profile phone \
    >"$tmp/fwr-gw.out" 2>"$tmp/fwr-gw.err"
fwr_gw_code=$?
set -e
[ "$fwr_gw_code" -eq 2 ] \
    || { cat "$tmp/fwr-gw.out" "$tmp/fwr-gw.err"; fail "FWR 0775: expected exit 2, got $fwr_gw_code"; }
if [ -e "$fwr_marker" ]; then
    fail "FWR 0775: a group-writable engine was executed"
fi
grep -q "engine target $fwr_engine cannot be executed: mode 0775" "$tmp/fwr-gw.err" \
    || { cat "$tmp/fwr-gw.err"; fail "FWR 0775: no mode evidence for the refused engine"; }
grep -q 'reason=world-writable-file' "$tmp/fwr-gw.err" \
    || { cat "$tmp/fwr-gw.err"; fail "FWR 0775: no world-writable-file reason"; }
if [ -e "$fwr_base/data-gw" ]; then
    ls -laR "$fwr_base/data-gw"
    fail "FWR 0775: refusal created the data root (check must precede every write)"
fi
# 0757 is the complement of 0775: other-write set, group-write clear.  The
# 0775 case pins the group bit; this one pins the other bit so neither half of
# `& 0022` can be dropped unnoticed.  Same fixture and assertions, only mode.
echo "== FWR fallback engine file mode: 0757 refused before exec"
chmod 0757 "$fwr_engine"
rm -f "$fwr_marker"
[ -n "$(find "$fwr_engine" -maxdepth 0 -perm -0002 2>/dev/null)" ] \
    || fail "FWR 0757: fixture engine is not other-writable"
[ -z "$(find "$fwr_engine" -maxdepth 0 -perm -0020 2>/dev/null)" ] \
    || fail "FWR 0757: fixture engine is unexpectedly group-writable"
set +e
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT -u HAPSIM_ENGINE \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$fwr_pack/bin/hapsim" run com.example.app --headless --timeout 1 \
    --instance fwr-ow --data-root "$fwr_base/data-ow" --profile phone \
    >"$tmp/fwr-ow.out" 2>"$tmp/fwr-ow.err"
fwr_ow_code=$?
set -e
[ "$fwr_ow_code" -eq 2 ] \
    || { cat "$tmp/fwr-ow.out" "$tmp/fwr-ow.err"; fail "FWR 0757: expected exit 2, got $fwr_ow_code"; }
if [ -e "$fwr_marker" ]; then
    fail "FWR 0757: an other-writable engine was executed"
fi
grep -q "engine target $fwr_engine cannot be executed: mode 0757" "$tmp/fwr-ow.err" \
    || { cat "$tmp/fwr-ow.err"; fail "FWR 0757: no mode evidence for the refused engine"; }
grep -q 'reason=world-writable-file' "$tmp/fwr-ow.err" \
    || { cat "$tmp/fwr-ow.err"; fail "FWR 0757: no world-writable-file reason"; }
if [ -e "$fwr_base/data-ow" ]; then
    ls -laR "$fwr_base/data-ow"
    fail "FWR 0757: refusal created the data root (check must precede every write)"
fi
# The remaining shapes of the `!file_type.is_file()` branch are a directory
# and a FIFO.  The symlink case below cannot reach that branch: it stops at the
# earlier `is_symlink()` check, so without these two cases deleting the
# non-regular branch goes unnoticed.  Same fixture and assertions as above;
# only the target type differs.  The FIFO is never opened for reading, which
# would block forever: the check must refuse it before any open.
echo "== FWR engine target is a directory: refused before exec"
rm -f "$fwr_engine" "$fwr_marker"
mkdir "$fwr_engine"
[ -d "$fwr_engine" ] || fail "FWR directory: fixture engine is not a directory"
set +e
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT -u HAPSIM_ENGINE \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$fwr_pack/bin/hapsim" run com.example.app --headless --timeout 1 \
    --instance fwr-dir --data-root "$fwr_base/data-dir" --profile phone \
    >"$tmp/fwr-dir.out" 2>"$tmp/fwr-dir.err"
fwr_dir_code=$?
set -e
[ "$fwr_dir_code" -eq 2 ] \
    || { cat "$tmp/fwr-dir.out" "$tmp/fwr-dir.err"; fail "FWR directory: expected exit 2, got $fwr_dir_code"; }
if [ -e "$fwr_marker" ]; then
    fail "FWR directory: the engine path was executed"
fi
grep -q "engine target $fwr_engine cannot be executed: it is a directory" "$tmp/fwr-dir.err" \
    || { cat "$tmp/fwr-dir.err"; fail "FWR directory: no directory evidence for the refused engine"; }
grep -q 'reason=engine-not-regular' "$tmp/fwr-dir.err" \
    || { cat "$tmp/fwr-dir.err"; fail "FWR directory: no engine-not-regular reason"; }
if [ -e "$fwr_base/data-dir" ]; then
    ls -laR "$fwr_base/data-dir"
    fail "FWR directory: refusal created the data root (check must precede every write)"
fi

echo "== FWR engine target is a FIFO: refused before exec"
rmdir "$fwr_engine"
mkfifo "$fwr_engine"
[ -p "$fwr_engine" ] || fail "FWR FIFO: fixture engine is not a FIFO"
# Clear any marker left by an earlier case: this section must be self-contained.
rm -f "$fwr_marker"
set +e
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT -u HAPSIM_ENGINE \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$fwr_pack/bin/hapsim" run com.example.app --headless --timeout 1 \
    --instance fwr-fifo --data-root "$fwr_base/data-fifo" --profile phone \
    >"$tmp/fwr-fifo.out" 2>"$tmp/fwr-fifo.err"
fwr_fifo_code=$?
set -e
[ "$fwr_fifo_code" -eq 2 ] \
    || { cat "$tmp/fwr-fifo.out" "$tmp/fwr-fifo.err"; fail "FWR FIFO: expected exit 2, got $fwr_fifo_code"; }
if [ -e "$fwr_marker" ]; then
    fail "FWR FIFO: the engine path was executed"
fi
grep -q "engine target $fwr_engine cannot be executed: it is not a regular file" "$tmp/fwr-fifo.err" \
    || { cat "$tmp/fwr-fifo.err"; fail "FWR FIFO: no non-regular evidence for the refused engine"; }
grep -q 'reason=engine-not-regular' "$tmp/fwr-fifo.err" \
    || { cat "$tmp/fwr-fifo.err"; fail "FWR FIFO: no engine-not-regular reason"; }
if [ -e "$fwr_base/data-fifo" ]; then
    ls -laR "$fwr_base/data-fifo"
    fail "FWR FIFO: refusal created the data root (check must precede every write)"
fi

# Restore the shared 0777 script engine the config-only case below describes.
rm -f "$fwr_engine"
cat >"$fwr_engine" <<EOF
#!/bin/sh
: >"$fwr_marker"
exit 0
EOF
chmod 0777 "$fwr_engine"

echo "== FWR config-only ignores the engine file mode (never execs)"
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT -u HAPSIM_ENGINE \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$fwr_pack/bin/hapsim" run com.example.app --config-only --headless \
    --instance fwr-conf --data-root "$fwr_base/data-conf" --profile phone \
    >"$tmp/fwr-conf.out" 2>"$tmp/fwr-conf.err" \
    || { cat "$tmp/fwr-conf.err"; fail "FWR: config-only failed on a 0777 engine it never execs"; }
fwr_conf=$(sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/fwr-conf.out")
[ -f "$fwr_conf" ] || fail "FWR: config-only marker points at a missing file"
if [ -e "$fwr_marker" ]; then
    fail "FWR: config-only executed the engine"
fi

echo "== FWR fallback engine 0755 runs"
chmod 0755 "$fwr_engine"
set +e
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT -u HAPSIM_ENGINE \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$fwr_pack/bin/hapsim" run com.example.app --headless --timeout 1 \
    --instance fwr-ok --data-root "$fwr_base/data-ok" --profile phone \
    >"$tmp/fwr-ok.out" 2>"$tmp/fwr-ok.err"
fwr_ok_code=$?
set -e
[ "$fwr_ok_code" -eq 0 ] \
    || { cat "$tmp/fwr-ok.out" "$tmp/fwr-ok.err"; fail "FWR: normal 0755 engine: expected exit 0, got $fwr_ok_code"; }
[ -e "$fwr_marker" ] \
    || { cat "$tmp/fwr-ok.out" "$tmp/fwr-ok.err"; fail "FWR: the normal 0755 engine did not run"; }
if grep -q 'world-writable-file\|engine-not-regular' "$tmp/fwr-ok.err"; then
    cat "$tmp/fwr-ok.err"
    fail "FWR: a normal 0755 engine was refused"
fi

echo "== FWR symlink engine is fail-closed"
rm -f "$fwr_engine" "$fwr_marker"
fwr_real=$fwr_pack/host/bin/real-engine
cat >"$fwr_real" <<EOF
#!/bin/sh
: >"$fwr_marker"
exit 0
EOF
chmod 0755 "$fwr_real"
ln -s real-engine "$fwr_engine"
set +e
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT -u HAPSIM_ENGINE \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$fwr_pack/bin/hapsim" run com.example.app --headless --timeout 1 \
    --json --instance fwr-link --data-root "$fwr_base/data-link" --profile phone \
    >"$tmp/fwr-link.out" 2>"$tmp/fwr-link.err"
fwr_link_code=$?
set -e
[ "$fwr_link_code" -eq 2 ] \
    || { cat "$tmp/fwr-link.out" "$tmp/fwr-link.err"; fail "FWR symlink: expected exit 2, got $fwr_link_code"; }
if [ -e "$fwr_marker" ]; then
    fail "FWR symlink: a symlinked engine was executed"
fi
if [ -e "$fwr_base/data-link" ]; then
    ls -laR "$fwr_base/data-link"
    fail "FWR symlink: refusal created the data root"
fi
grep -q '"reason": "engine-not-regular"' "$tmp/fwr-link.out" \
    || { cat "$tmp/fwr-link.out"; fail "FWR symlink: --json reason is not engine-not-regular"; }
grep -q "\"path\": \"$fwr_engine\"" "$tmp/fwr-link.out" \
    || { cat "$tmp/fwr-link.out"; fail "FWR symlink: --json path is missing"; }
grep -q 'symbolic link' "$tmp/fwr-link.err" \
    || { cat "$tmp/fwr-link.err"; fail "FWR symlink: no symlink evidence"; }

echo "== FWR explicit --engine is exempt from the file check"
rm -f "$fwr_engine"
cat >"$fwr_engine" <<EOF
#!/bin/sh
: >"$fwr_marker"
exit 0
EOF
chmod 0777 "$fwr_engine"
set +e
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT -u HAPSIM_ENGINE \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$fwr_pack/bin/hapsim" run com.example.app --headless --timeout 1 \
    --instance fwr-explicit --data-root "$fwr_base/data-explicit" \
    --profile phone --engine "$fwr_engine" \
    >"$tmp/fwr-explicit.out" 2>"$tmp/fwr-explicit.err"
fwr_explicit_code=$?
set -e
[ "$fwr_explicit_code" -eq 0 ] \
    || { cat "$tmp/fwr-explicit.out" "$tmp/fwr-explicit.err"; fail "FWR explicit: expected exit 0, got $fwr_explicit_code"; }
[ -e "$fwr_marker" ] \
    || { cat "$tmp/fwr-explicit.out" "$tmp/fwr-explicit.err"; fail "FWR explicit: the explicit engine did not run"; }

# V2: the same for the nested DESIGN §6.2 layer.  A 0755 pack with a 0777
# `<pack>/lib/hapsim` must be refused, so the `layer != pack` branch is
# exercised end to end (the unit tests cover the flat and nested cases too).
echo "== V2 world-writable nested layer refuses the pack"
v2_base=$tmp/v2-nested
v2_pack=$v2_base/hapsim
v2_layer=$v2_pack/lib/hapsim
v2_marker=$v2_base/ENGINE-EXECUTED
mkdir -p "$v2_layer/tools" "$v2_layer/config/profiles" \
    "$v2_layer/host/bin" "$v2_layer/sysroot" "$v2_pack/bin"
cp "$cli" "$v2_layer/tools/hapsim"
ln -s ../lib/hapsim/tools/hapsim "$v2_pack/bin/hapsim"
cat >"$v2_layer/host/bin/hapsim_engine" <<EOF
#!/bin/sh
: >"$v2_marker"
exit 0
EOF
chmod 0755 "$v2_layer/host/bin/hapsim_engine"
chmod 0755 "$v2_pack"
chmod 0777 "$v2_layer"
[ -n "$(find "$v2_layer" -maxdepth 0 -perm -0002 2>/dev/null)" ] \
    || fail "V2: fixture nested layer is not world-writable"

set +e
env -u HAPSIM_PROFILES -u HAPSIM_HOST -u HAPSIM_SYSROOT \
    HAPSIM_HOME="$installed/home" HOME="$tmp/home2" \
    "$v2_pack/bin/hapsim" run com.example.app --headless --timeout 1 \
    --instance v2 --data-root "$v2_base/data" \
    --profile "$profiles_src/phone.json" \
    >"$tmp/v2.out" 2>"$tmp/v2.err"
v2_code=$?
set -e
[ "$v2_code" -eq 2 ] \
    || { cat "$tmp/v2.out" "$tmp/v2.err"; fail "V2: expected exit 2 (cannot locate the host pack), got $v2_code"; }
if [ -e "$v2_marker" ]; then
    fail "V2: the planted engine under a world-writable nested layer was executed"
fi
grep -q "HAPSIM-WARN pack-source-skipped dir=\"$v2_layer\" reason=\"world-writable\"" \
    "$tmp/v2.err" \
    || { cat "$tmp/v2.err"; fail "V2: nested-layer refusal was not reported"; }

# V4: implicit HAPSIM_HOME sources are checked.  A 0777 `<home>/profiles` (the
# only source) is refused, which leaves no profile dir at all: the documented
# profiles-missing error, never a silently adopted planted profile.
echo "== V4 world-writable HAPSIM_HOME/profiles is refused"
v4_home=$tmp/v4-ww-home
mkdir -p "$v4_home/profiles"
sed 's/"model": "hapsim Phone"/"model": "PACK-FORGE"/' \
    "$profiles_src/phone.json" >"$v4_home/profiles/phone.json"
chmod 0777 "$v4_home/profiles"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$v4_home" HOME="$tmp/home2" \
    "$installed/bin/hapsim" profiles --names --json \
    >"$tmp/v4.json" 2>"$tmp/v4.err"
v4_code=$?
set -e
[ "$v4_code" -eq 2 ] || { cat "$tmp/v4.err"; fail "V4: expected exit 2 (no usable source), got $v4_code"; }
grep -q '"code": "profiles-missing"' "$tmp/v4.json" \
    || { cat "$tmp/v4.json"; fail "V4: code is not profiles-missing"; }
grep -q "HAPSIM-WARN profile-source-skipped dir=\"$v4_home/profiles\" reason=\"world-writable\"" \
    "$tmp/v4.err" \
    || { cat "$tmp/v4.err"; fail "V4: world-writable profiles/ was not reported"; }
if grep -q 'PACK-FORGE' "$tmp/v4.json"; then
    fail "V4: the planted profile from a world-writable source was adopted"
fi

echo "== V4 a 0755 HAPSIM_HOME/profiles is still usable"
v4_ok=$tmp/v4-ok-home
mkdir -p "$v4_ok/profiles"
cp "$profiles_src"/*.json "$v4_ok/profiles/"
env -u HAPSIM_PROFILES HAPSIM_HOME="$v4_ok" HOME="$tmp/home2" \
    "$installed/bin/hapsim" profiles --names >"$tmp/v4-ok.out" 2>"$tmp/v4-ok.err" \
    || { cat "$tmp/v4-ok.err"; fail "V4 positive: profiles --names failed"; }
grep -qx phone "$tmp/v4-ok.out" || fail "V4 positive: phone is missing"
if grep -q 'world-writable' "$tmp/v4-ok.err"; then
    fail "V4 positive: a normal 0755 profiles/ was refused"
fi

echo "== V4 a world-writable HAPSIM_HOME/packs/* is refused"
v4_pack_home=$tmp/v4-pack-ww
install_pack "$v4_pack_home"
chmod 0777 "$v4_pack_home/packs/0.1.0"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$v4_pack_home" HOME="$tmp/home2" \
    "$installed/bin/hapsim" profiles --names --json \
    >"$tmp/v4-pack.json" 2>"$tmp/v4-pack.err"
v4_pack_code=$?
set -e
[ "$v4_pack_code" -eq 2 ] \
    || { cat "$tmp/v4-pack.err"; fail "V4 pack: expected exit 2, got $v4_pack_code"; }
grep -q '"code": "profiles-missing"' "$tmp/v4-pack.json" \
    || { cat "$tmp/v4-pack.json"; fail "V4 pack: code is not profiles-missing"; }
grep -q "HAPSIM-WARN profile-source-skipped dir=\"$v4_pack_home/packs/0.1.0/hapsim/lib/hapsim/config/profiles\" reason=\"world-writable\"" \
    "$tmp/v4-pack.err" \
    || { cat "$tmp/v4-pack.err"; fail "V4 pack: world-writable pack source was not reported"; }

# W-C: the resolved pack directory itself (`<packs>/<ver>/hapsim`) is checked
# independently of the glob entry.  Mutations that drop this check must fail.
echo "== W-C world-writable installed pack directory is refused"
wc_home=$tmp/wc-packdir
install_pack "$wc_home"
chmod 0777 "$wc_home/packs/0.1.0/hapsim"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$wc_home" HOME="$tmp/home2" \
    "$installed/bin/hapsim" profiles --names --json \
    >"$tmp/wc-pack.json" 2>"$tmp/wc-pack.err"
wc_pack_code=$?
set -e
[ "$wc_pack_code" -eq 2 ] \
    || { cat "$tmp/wc-pack.err"; fail "W-C: expected exit 2, got $wc_pack_code"; }
grep -q '"code": "profiles-missing"' "$tmp/wc-pack.json" \
    || { cat "$tmp/wc-pack.json"; fail "W-C: code is not profiles-missing"; }
grep -q "HAPSIM-WARN profile-source-skipped dir=\"$wc_home/packs/0.1.0/hapsim/lib/hapsim/config/profiles\" reason=\"world-writable\"" \
    "$tmp/wc-pack.err" \
    || { cat "$tmp/wc-pack.err"; fail "W-C: the pack directory itself was not reported"; }

# Y1: the ancestor chain of an implicit HAPSIM_HOME profile source does not
# stop at the pack root.  A world-writable intermediate directory between the
# pack root and `profiles/` (`config` flat, `lib` nested) is refused as
# `world-writable-ancestor`, and the only source left is none: profiles-missing.
echo "== Y1 world-writable intermediate <pack>/config refuses the profile (flat)"
y1_flat_home=$tmp/y1-flat
y1_flat_pack=$y1_flat_home/packs/0.1.0/hapsim
mkdir -p "$y1_flat_pack/config/profiles"
sed 's/"model": "hapsim Phone"/"model": "PACK-FORGE"/' \
    "$profiles_src/phone.json" >"$y1_flat_pack/config/profiles/phone.json"
chmod 0777 "$y1_flat_pack/config"
[ -n "$(find "$y1_flat_pack/config" -maxdepth 0 -perm -0002 2>/dev/null)" ] \
    || fail "Y1 flat: fixture <pack>/config is not world-writable"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$y1_flat_home" HOME="$tmp/home2" \
    "$installed/bin/hapsim" profiles --names --json \
    >"$tmp/y1-flat.json" 2>"$tmp/y1-flat.err"
y1_flat_code=$?
set -e
[ "$y1_flat_code" -eq 2 ] \
    || { cat "$tmp/y1-flat.err"; fail "Y1 flat: expected exit 2 (no usable source), got $y1_flat_code"; }
grep -q '"code": "profiles-missing"' "$tmp/y1-flat.json" \
    || { cat "$tmp/y1-flat.json"; fail "Y1 flat: code is not profiles-missing"; }
grep -q "HAPSIM-WARN profile-source-skipped dir=\"$y1_flat_pack/config/profiles\" reason=\"world-writable-ancestor\"" \
    "$tmp/y1-flat.err" \
    || { cat "$tmp/y1-flat.err"; fail "Y1 flat: world-writable <pack>/config was not reported"; }
if grep -q 'PACK-FORGE' "$tmp/y1-flat.json"; then
    fail "Y1 flat: the profile behind a world-writable intermediate was adopted"
fi

echo "== Y1 world-writable intermediate <pack>/lib refuses the profile (nested §6.2)"
y1_nested_home=$tmp/y1-nested-lib
y1_nested_pack=$y1_nested_home/packs/0.1.0/hapsim
y1_nested_src=$y1_nested_pack/lib/hapsim/config/profiles
mkdir -p "$y1_nested_src"
sed 's/"model": "hapsim Phone"/"model": "PACK-FORGE"/' \
    "$profiles_src/phone.json" >"$y1_nested_src/phone.json"
chmod 0777 "$y1_nested_pack/lib"
[ -n "$(find "$y1_nested_pack/lib" -maxdepth 0 -perm -0002 2>/dev/null)" ] \
    || fail "Y1 nested: fixture <pack>/lib is not world-writable"
set +e
env -u HAPSIM_PROFILES HAPSIM_HOME="$y1_nested_home" HOME="$tmp/home2" \
    "$installed/bin/hapsim" profiles --names --json \
    >"$tmp/y1-nested.json" 2>"$tmp/y1-nested.err"
y1_nested_code=$?
set -e
[ "$y1_nested_code" -eq 2 ] \
    || { cat "$tmp/y1-nested.err"; fail "Y1 nested: expected exit 2 (no usable source), got $y1_nested_code"; }
grep -q '"code": "profiles-missing"' "$tmp/y1-nested.json" \
    || { cat "$tmp/y1-nested.json"; fail "Y1 nested: code is not profiles-missing"; }
grep -q "HAPSIM-WARN profile-source-skipped dir=\"$y1_nested_src\" reason=\"world-writable-ancestor\"" \
    "$tmp/y1-nested.err" \
    || { cat "$tmp/y1-nested.err"; fail "Y1 nested: world-writable <pack>/lib was not reported"; }
if grep -q 'PACK-FORGE' "$tmp/y1-nested.json"; then
    fail "Y1 nested: the profile behind a world-writable intermediate was adopted"
fi

# Owner decision (2026-12-22): HAPSIM_PROFILES is explicit, so it stays trusted
# even when world-writable — the same rule as --host/--sysroot.
echo "== V4 explicit HAPSIM_PROFILES stays trusted when world-writable"
v4_explicit=$tmp/v4-explicit
mkdir -p "$v4_explicit"
cp "$profiles_src/phone.json" "$v4_explicit/phone.json"
chmod 0777 "$v4_explicit"
env HAPSIM_PROFILES="$v4_explicit" HAPSIM_HOME="$tmp/v4-empty-home" HOME="$tmp/home2" \
    "$installed/bin/hapsim" profiles --names >"$tmp/v4-explicit.out" 2>"$tmp/v4-explicit.err" \
    || { cat "$tmp/v4-explicit.err"; fail "V4 explicit: profiles --names failed"; }
grep -qx phone "$tmp/v4-explicit.out" || fail "V4 explicit: explicit world-writable source was not used"
if grep -q 'world-writable' "$tmp/v4-explicit.err"; then
    fail "V4 explicit: explicit HAPSIM_PROFILES must stay trusted"
fi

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

# ---------------------------------------------------------------------------
# P4-A: HAP preflight (metadata only).  No install, no AppRunner, no data
# root, no engine exec; every refusal is exit 2 with the same reason on the
# text and --json sides, and the --data-root directory stays absent.
echo "== P4-A HAP preflight"
hap_dir=$root/tests/hap
[ -d "$hap_dir" ] || fail "P4-A: missing $hap_dir"
[ -f "$hap_dir/make_fixtures.py" ] \
    || fail "P4-A: missing the fixture generator (tests/hap/make_fixtures.py)"

# A failure case is exercised twice (text and --json) against one unique,
# non-existent data root; neither invocation may create it.  `--dry-run` keeps
# the P4-A contract: a real `run --hap` installs and launches since P4-B.
p4a_fail() {
    name=$1
    fixture=$2
    reason=$3
    bundle=${4:-com.example.app}
    droot=$tmp/p4a-data-$name
    set +e
    "$cli" run "$bundle" --hap "$fixture" --dry-run --data-root "$droot" \
        >"$tmp/p4a-$name.txt" 2>"$tmp/p4a-$name.err"
    code=$?
    "$cli" run "$bundle" --hap "$fixture" --dry-run --data-root "$droot" --json \
        >"$tmp/p4a-$name.json" 2>"$tmp/p4a-$name-json.err"
    json_code=$?
    set -e
    [ "$code" -eq 2 ] \
        || { cat "$tmp/p4a-$name.err"; fail "P4-A $name: expected exit 2, got $code"; }
    grep -q "reason=$reason" "$tmp/p4a-$name.err" \
        || { cat "$tmp/p4a-$name.err"; fail "P4-A $name: text reason is not $reason"; }
    [ "$json_code" -eq 2 ] \
        || { cat "$tmp/p4a-$name-json.err"; fail "P4-A $name --json: expected exit 2, got $json_code"; }
    grep -q "\"code\": \"$reason\"" "$tmp/p4a-$name.json" \
        || { cat "$tmp/p4a-$name.json"; fail "P4-A $name --json: code is not $reason"; }
    grep -q "\"reason\": \"$reason\"" "$tmp/p4a-$name.json" \
        || { cat "$tmp/p4a-$name.json"; fail "P4-A $name --json: reason is not $reason"; }
    grep -qF "\"path\": \"$fixture\"" "$tmp/p4a-$name.json" \
        || { cat "$tmp/p4a-$name.json"; fail "P4-A $name --json: path does not name the HAP"; }
    [ ! -e "$droot" ] || fail "P4-A $name: created data root $droot"
}

# A success case asserts the exact text line, the JSON document, and that the
# run form still never touches the data root.
p4a_ok() {
    name=$1
    fixture=$2
    bundle=$3
    want=$4
    droot=$tmp/p4a-data-$name
    text=$("$cli" run "$bundle" --hap "$fixture" --dry-run --data-root "$droot" 2>"$tmp/p4a-$name.err") \
        || { cat "$tmp/p4a-$name.err"; fail "P4-A $name: preflight failed"; }
    [ "$text" = "$want" ] || fail "P4-A $name: unexpected text: $text"
    "$cli" run "$bundle" --hap "$fixture" --dry-run --data-root "$droot" --json \
        >"$tmp/p4a-$name.json" 2>"$tmp/p4a-$name-json.err" \
        || { cat "$tmp/p4a-$name-json.err"; fail "P4-A $name --json: preflight failed"; }
    [ ! -e "$droot" ] || fail "P4-A $name: created data root $droot"
}

echo "== P4-A good HAPs: deflate, stored, config.json, module.json precedence"
p4a_ok good-deflate "$hap_dir/good-deflate.hap" com.example.app \
    "HAPSIM-HAP-PREFLIGHT-OK bundle=com.example.app module=entry ability=EntryAbility entry=module.json"
p4a_ok good-stored "$hap_dir/good-stored.hap" com.example.app \
    "HAPSIM-HAP-PREFLIGHT-OK bundle=com.example.app module=entry ability=EntryAbility entry=module.json"
p4a_ok good-config "$hap_dir/good-config-only.hap" com.example.fa \
    "HAPSIM-HAP-PREFLIGHT-OK bundle=com.example.fa module=entry ability=MainAbility entry=config.json"
p4a_ok good-both "$hap_dir/good-both.hap" com.example.app \
    "HAPSIM-HAP-PREFLIGHT-OK bundle=com.example.app module=entry ability=EntryAbility entry=module.json"
# Prepended bytes with a relative cd_offset (python zipfile convention): the
# directory starts where the crate rebases it, not at the raw field.
p4a_ok prefixed-good "$hap_dir/prefixed-good.hap" com.example.app \
    "HAPSIM-HAP-PREFLIGHT-OK bundle=com.example.app module=entry ability=EntryAbility entry=module.json"

echo "== P4-A --json document"
"$cli" run com.example.app --hap "$hap_dir/good-deflate.hap" --dry-run --data-root "$tmp/p4a-data-json" --json \
    >"$tmp/p4a-good.json" 2>"$tmp/p4a-good-json.err" \
    || { cat "$tmp/p4a-good-json.err"; fail "P4-A --json: preflight failed"; }
for needle in \
    '"bundleName": "com.example.app"' \
    '"module": "entry"' \
    '"ability": "EntryAbility"' \
    '"moduleType": "entry"' \
    '"entry": "module.json"' \
    '"preflight": "ok"' \
    '"schemaVersion": 1'
do
    grep -qF -- "$needle" "$tmp/p4a-good.json" \
        || { cat "$tmp/p4a-good.json"; fail "P4-A --json: missing $needle"; }
done
[ ! -e "$tmp/p4a-data-json" ] || fail "P4-A --json: created data root"
# config.json entries report the FA model and mainAbility.
"$cli" run com.example.fa --hap "$hap_dir/good-config-only.hap" --dry-run --json \
    >"$tmp/p4a-config.json" 2>/dev/null \
    || fail "P4-A config --json: preflight failed"
grep -qF '"moduleType": "fa"' "$tmp/p4a-config.json" \
    || fail "P4-A config --json: moduleType is not fa"
grep -qF '"ability": "MainAbility"' "$tmp/p4a-config.json" \
    || fail "P4-A config --json: ability is not mainAbility"
grep -qF '"entry": "config.json"' "$tmp/p4a-config.json" \
    || fail "P4-A config --json: entry is not config.json"

echo "== P4-A bare path form"
bare=$("$cli" "$hap_dir/good-deflate.hap") \
    || fail "P4-A bare: preflight failed"
[ "$bare" = "HAPSIM-HAP-PREFLIGHT-OK bundle=com.example.app module=entry ability=EntryAbility entry=module.json" ] \
    || fail "P4-A bare: unexpected text: $bare"
"$cli" "$hap_dir/good-deflate.hap" --json >"$tmp/p4a-bare.json" 2>/dev/null \
    || fail "P4-A bare --json: preflight failed"
grep -qF '"preflight": "ok"' "$tmp/p4a-bare.json" \
    || fail "P4-A bare --json: no preflight ok"

echo "== P4-A metadata refusals"
p4a_fail bad-newline "$hap_dir/bad-metadata-newline.hap" hap-metadata-invalid
p4a_fail bad-space "$hap_dir/bad-metadata-space.hap" hap-metadata-invalid
p4a_fail bad-long "$hap_dir/bad-metadata-long.hap" hap-metadata-invalid
# P6-G: bundleName grammar measured against the emulator's bundle manager
# (7-128 bytes, first byte a letter, then letters/digits/'.'/'_'; no '-').
# Preflight must refuse these so a real install cannot fail later with
# "install parse profile prop check error" (docs/P6-DIFFERENTIAL.md).
p4a_fail bad-bundle-digit "$hap_dir/bad-bundle-digit.hap" hap-metadata-invalid 1com.example.app
grep -qF "character '1' at byte 0 is not allowed" "$tmp/p4a-bad-bundle-digit.err" \
    || { cat "$tmp/p4a-bad-bundle-digit.err"; fail "P4-A bad-bundle-digit: missing the first-byte detail"; }
p4a_fail bad-bundle-short "$hap_dir/bad-bundle-short.hap" hap-metadata-invalid abcdef
grep -qF "6 bytes is shorter than the 7-byte minimum" "$tmp/p4a-bad-bundle-short.err" \
    || { cat "$tmp/p4a-bad-bundle-short.err"; fail "P4-A bad-bundle-short: missing the minimum-length detail"; }
bad_bundle_long=com.
bad_bundle_i=0
while [ "$bad_bundle_i" -lt 125 ]; do
    bad_bundle_long="${bad_bundle_long}a"
    bad_bundle_i=$((bad_bundle_i + 1))
done
p4a_fail bad-bundle-long "$hap_dir/bad-bundle-long.hap" hap-metadata-invalid "$bad_bundle_long"
grep -qF "129 bytes exceeds the 128-byte limit" "$tmp/p4a-bad-bundle-long.err" \
    || { cat "$tmp/p4a-bad-bundle-long.err"; fail "P4-A bad-bundle-long: missing the maximum-length detail"; }
p4a_fail bad-bundle-hyphen "$hap_dir/bad-bundle-hyphen.hap" hap-metadata-invalid com.ex-ample.app
grep -qF "character '-' at byte 6 is not allowed" "$tmp/p4a-bad-bundle-hyphen.err" \
    || { cat "$tmp/p4a-bad-bundle-hyphen.err"; fail "P4-A bad-bundle-hyphen: missing the character detail"; }
p4a_fail missing-both "$hap_dir/missing-both.hap" hap-entry-missing
p4a_fail mismatch "$hap_dir/metadata-mismatch.hap" hap-metadata-mismatch
# P6-2B: multi-module is not supported.  A HAP that needs an external shared
# module (HSP) and an HSP archive itself both fail closed; the dependency
# detail names the module so the caller can see what is missing.
p4a_fail module-dependency "$hap_dir/module-dependency.hap" hap-module-dependency
grep -qF 'library' "$tmp/p4a-module-dependency.err" \
    || { cat "$tmp/p4a-module-dependency.err"; fail "P4-A module-dependency: missing the module name"; }
p4a_fail shared-module "$hap_dir/shared-module.hap" hap-shared-module
# The bare `hapsim <hap>` form must refuse it too (same preflight, no run).
set +e
"$cli" "$hap_dir/module-dependency.hap" --json >"$tmp/p4a-module-dependency-bare.json" 2>"$tmp/p4a-module-dependency-bare.err"
p4a_dep_bare_code=$?
set -e
[ "$p4a_dep_bare_code" -eq 2 ] \
    || { cat "$tmp/p4a-module-dependency-bare.err"; fail "P4-A module-dependency bare: expected exit 2, got $p4a_dep_bare_code"; }
grep -qF '"code": "hap-module-dependency"' "$tmp/p4a-module-dependency-bare.json" \
    || { cat "$tmp/p4a-module-dependency-bare.json"; fail "P4-A module-dependency bare: wrong code"; }

echo "== P4-A ZIP refusals"
p4a_fail zip-slip "$hap_dir/zip-slip.hap" hap-zip-unsafe
p4a_fail absolute "$hap_dir/absolute-path.hap" hap-zip-unsafe
p4a_fail symlink "$hap_dir/symlink.hap" hap-zip-unsafe
p4a_fail under-report-symlink "$hap_dir/under-report-symlink.hap" hap-zip-invalid
p4a_fail under-report-mismatch "$hap_dir/under-report-mismatch.hap" hap-zip-invalid
# Same under-report, but cd_size shrunk to the first record as well: the walk
# must end at the real EOCD, not at cd_offset + cd_size.
p4a_fail under-cdsize "$hap_dir/under-cdsize.hap" hap-zip-invalid
grep -qF 'declares 1 entries but the central directory contains 2' "$tmp/p4a-under-cdsize.err" \
    || { cat "$tmp/p4a-under-cdsize.err"; fail "P4-A under-cdsize: missing the count-mismatch detail"; }
# A prefixed archive with no metadata still fails the metadata check, so the
# rebase is not a blanket acceptance of prepended bytes.
p4a_fail prefix-nonhap "$hap_dir/prefix-nonhap.hap" hap-entry-missing
# Distinguish our own name policy from the crate's `enclosed_name`: these two
# names are also rejected by the crate as "escapes the archive root", so the
# reason token alone would not show which layer rejected them.
grep -qF "unsafe: '.' or '..' component" "$tmp/p4a-zip-slip.err" \
    || { cat "$tmp/p4a-zip-slip.err"; fail "P4-A zip-slip: rejected by the crate, not by the '..' component rule"; }
grep -qF "unsafe: absolute path" "$tmp/p4a-absolute.err" \
    || { cat "$tmp/p4a-absolute.err"; fail "P4-A absolute: rejected by the crate, not by the absolute-path rule"; }
p4a_fail empty-name "$hap_dir/empty-name.hap" hap-zip-unsafe
p4a_fail nul-name "$hap_dir/nul-name.hap" hap-zip-unsafe
p4a_fail backslash-name "$hap_dir/backslash-name.hap" hap-zip-unsafe
p4a_fail drive-name "$hap_dir/drive-name.hap" hap-zip-unsafe
for p4a_case in 'empty-name:unsafe: empty name' \
                'nul-name:unsafe: contains NUL' \
                'backslash-name:unsafe: backslash separator' \
                'drive-name:unsafe: drive-letter path'; do
    p4a_name=${p4a_case%%:*}
    p4a_detail=${p4a_case#*:}
    grep -qF -- "$p4a_detail" "$tmp/p4a-$p4a_name.err" \
        || { cat "$tmp/p4a-$p4a_name.err"; fail "P4-A $p4a_name: missing detail '$p4a_detail'"; }
done
p4a_fail huge "$hap_dir/huge-entry.hap" hap-entry-too-large
p4a_fail bomb "$hap_dir/zip-bomb.hap" hap-entry-too-large
p4a_fail total "$hap_dir/total-too-large.hap" hap-entry-too-large
p4a_fail entry-count "$hap_dir/too-many-entries.hap" hap-entry-too-large
# 4096 records spanning 4,218,880 bytes (~4.02 MiB) while the EOCD claims
# cd_size=46.  The 4 MiB limit must be enforced on the walked span, not on the
# unverified declaration.
p4a_fail big-cd-lie "$hap_dir/big-cd-lie.hap" hap-entry-too-large
grep -qF 'central directory spans' "$tmp/p4a-big-cd-lie.err" \
    || { cat "$tmp/p4a-big-cd-lie.err"; fail "P4-A big-cd-lie: not rejected by the walked-span arm"; }
# The honest-declaration arm of the same limit (scan_limits, before the crate
# is built): a 4 MiB + 1 declared directory.  dd + POSIX printf keep a second
# 4 MiB fixture out of the repository; p4 still does not require python3.
big_honest=$tmp/big-cd-honest.hap
dd if=/dev/zero of="$big_honest" bs=4194305 count=1 2>/dev/null
printf '\120\113\005\006\000\000\000\000\000\000\000\000\001\000\100\000\000\000\000\000\000\000' >>"$big_honest"
p4a_fail big-cd-honest "$big_honest" hap-entry-too-large
grep -qF 'central directory is' "$tmp/p4a-big-cd-honest.err" \
    || { cat "$tmp/p4a-big-cd-honest.err"; fail "P4-A big-cd-honest: not rejected by the declared-size arm"; }
p4a_fail encrypted "$hap_dir/encrypted.hap" hap-zip-unsupported
p4a_fail not-zip "$hap_dir/not-zip.hap" hap-not-zip
p4a_fail missing "$tmp/p4a-absent.hap" hap-missing

echo "== P4-A bundle mismatch"
p4a_fail bundle-mismatch "$hap_dir/good-deflate.hap" hap-bundle-mismatch com.example.other

# The positional bundle is untrusted argv and is interpolated into the mismatch
# detail.  `{:?}` must keep a line terminator from forging a second physical
# line (P6-H follow-up).
echo "== P4-A bundle mismatch detail stays one physical line"
nl_bundle=$(printf 'evil\nHAPSIM-FORGED appStarted=true')
nl_root=$tmp/p4a-data-bundle-newline
set +e
"$cli" run "$nl_bundle" --hap "$hap_dir/good-deflate.hap" --dry-run \
    --data-root "$nl_root" >"$tmp/p4a-bundle-newline.out" 2>"$tmp/p4a-bundle-newline.err"
nl_code=$?
set -e
[ "$nl_code" -eq 2 ] \
    || { cat "$tmp/p4a-bundle-newline.err"; fail "P4-A bundle-newline: expected exit 2, got $nl_code"; }
grep -q "reason=hap-bundle-mismatch" "$tmp/p4a-bundle-newline.err" \
    || { cat "$tmp/p4a-bundle-newline.err"; fail "P4-A bundle-newline: wrong reason"; }
[ "$(wc -l <"$tmp/p4a-bundle-newline.err")" -eq 1 ] \
    || { cat "$tmp/p4a-bundle-newline.err"; fail "P4-A bundle-newline: stderr is not one physical line"; }
! grep -q '^HAPSIM-FORGED' "$tmp/p4a-bundle-newline.err" \
    || { cat "$tmp/p4a-bundle-newline.err"; fail "P4-A bundle-newline: forged line surfaced"; }
[ ! -e "$nl_root" ] || fail "P4-A bundle-newline: created data root $nl_root"

echo "== P4-A --verify-signature is still rejected before preflight"
p4a_sig=$tmp/p4a-data-signature
set +e
"$cli" run com.example.app --hap "$hap_dir/good-deflate.hap" --verify-signature \
    --data-root "$p4a_sig" >"$tmp/p4a-sig.out" 2>"$tmp/p4a-sig.err"
p4a_sig_code=$?
"$cli" run com.example.app --hap "$hap_dir/good-deflate.hap" --verify-signature \
    --data-root "$p4a_sig" --json >"$tmp/p4a-sig.json" 2>"$tmp/p4a-sig-json.err"
p4a_sig_json_code=$?
"$cli" "$hap_dir/good-deflate.hap" --verify-signature >"$tmp/p4a-sig-bare.out" 2>"$tmp/p4a-sig-bare.err"
p4a_sig_bare_code=$?
set -e
[ "$p4a_sig_code" -eq 2 ] || fail "P4-A signature: expected exit 2, got $p4a_sig_code"
grep -q 'HAPSIM-UNIMPL hap-signature' "$tmp/p4a-sig.err" \
    || { cat "$tmp/p4a-sig.err"; fail "P4-A signature: no HAPSIM-UNIMPL hap-signature"; }
[ "$p4a_sig_json_code" -eq 2 ] || fail "P4-A signature --json: expected exit 2, got $p4a_sig_json_code"
grep -q '"code": "unsupported"' "$tmp/p4a-sig.json" \
    || fail "P4-A signature --json: code is not unsupported"
grep -q 'HAPSIM-UNIMPL hap-signature' "$tmp/p4a-sig.json" \
    || fail "P4-A signature --json: message lost hap-signature"
[ "$p4a_sig_bare_code" -eq 2 ] || fail "P4-A signature bare: expected exit 2, got $p4a_sig_bare_code"
grep -q 'HAPSIM-UNIMPL hap-signature' "$tmp/p4a-sig-bare.err" \
    || fail "P4-A signature bare: no HAPSIM-UNIMPL hap-signature"
[ ! -e "$p4a_sig" ] || fail "P4-A signature: created data root"
if grep -q 'HAPSIM-HAP-PREFLIGHT-OK' "$tmp/p4a-sig.out" "$tmp/p4a-sig-bare.out"; then
    fail "P4-A signature: preflight ran before the signature refusal"
fi

echo "== P4-A --dry-run/--config-only still only preflight (no data root, no engine)"
p4a_base=$tmp/p4a-flags
p4a_marker=$p4a_base/ENGINE-EXECUTED
mkdir -p "$p4a_base/host/bin" "$p4a_base/sysroot"
cat >"$p4a_base/host/bin/hapsim_engine" <<ENGINE
#!/bin/sh
: >"$p4a_marker"
exit 0
ENGINE
chmod 0755 "$p4a_base/host/bin/hapsim_engine"
for mode in --dry-run --config-only; do
    p4a_data=$p4a_base/data${mode#--}
    out=$("$cli" run com.example.app --hap "$hap_dir/good-deflate.hap" "$mode" \
        --data-root "$p4a_data" --host "$p4a_base/host" --sysroot "$p4a_base/sysroot" \
        --engine "$p4a_base/host/bin/hapsim_engine" 2>"$tmp/p4a-flag.err") \
        || { cat "$tmp/p4a-flag.err"; fail "P4-A $mode: preflight failed"; }
    [ "$out" = "HAPSIM-HAP-PREFLIGHT-OK bundle=com.example.app module=entry ability=EntryAbility entry=module.json" ] \
        || fail "P4-A $mode: unexpected text: $out"
    [ ! -e "$p4a_data" ] || fail "P4-A $mode: created data root $p4a_data"
done
[ ! -e "$p4a_marker" ] || fail "P4-A --dry-run/--config-only executed the engine"
# Preflight happens before profile resolution too: an unknown --profile cannot
# change a successful preflight (no Plan is built).
"$cli" run com.example.app --hap "$hap_dir/good-deflate.hap" --dry-run \
    --profile definitely-not-a-profile --data-root "$p4a_base/data-noprofile" \
    >"$tmp/p4a-noprofile.out" 2>"$tmp/p4a-noprofile.err" \
    || { cat "$tmp/p4a-noprofile.err"; fail "P4-A: preflight loaded a profile"; }
grep -q '^HAPSIM-HAP-PREFLIGHT-OK ' "$tmp/p4a-noprofile.out" \
    || fail "P4-A: preflight did not run before profile resolution"
[ ! -e "$p4a_base/data-noprofile" ] || fail "P4-A: profile path created a data root"

# ---------------------------------------------------------------------------
# P4-B: atomic bundle installation and run wiring.  A real `run --hap`
# preflights, installs under the instance lock, writes launcher.conf and then
# execs the engine.  The engine here is a stub that must never be mistaken for
# success: it reports runtime=stub appStarted=false and exits 2.
echo "== P4-B bundle installation"
p4b=$tmp/p4b
p4b_data=$p4b/data
p4b_host=$p4b/host
p4b_sysroot=$p4b/sysroot
p4b_marker=$p4b/engine-ran
mkdir -p "$p4b_host/bin" "$p4b_sysroot/system/etc/param" "$p4b_sysroot/etc"
cat >"$p4b_host/bin/hapsim_engine" <<ENGINE
#!/bin/sh
: >"$p4b_marker"
printf 'status runtime=stub appStarted=false bootstrapOnly=true reason=runtime-stub\n' >&3
printf 'HAPSIM-ENGINE-START-FAILED runtime=stub appStarted=false bootstrapOnly=true reason=runtime-stub\n'
exit 2
ENGINE
chmod 0755 "$p4b_host/bin/hapsim_engine"

# p4b_launch NAME HAP [EXTRA...] -> sets p4b_code; stdout/stderr in $tmp.
p4b_launch() {
    p4b_name=$1
    p4b_hap=$2
    shift 2
    rm -f "$p4b_marker"
    set +e
    "$cli" run com.example.app --hap "$p4b_hap" --profile phone --headless \
        --instance p4b --data-root "$p4b_data" \
        --host "$p4b_host" --sysroot "$p4b_sysroot" \
        --engine "$p4b_host/bin/hapsim_engine" "$@" \
        >"$tmp/p4b-$p4b_name.out" 2>"$tmp/p4b-$p4b_name.err"
    p4b_code=$?
    set -e
}

v1root=$p4b_data/data/bundles/com.example.app/1.0.0
v2root=$p4b_data/data/bundles/com.example.app/2.0.0

echo "== P4-B install v1, then launch the stub"
p4b_launch v1 "$hap_dir/installable-v1.hap"
[ "$p4b_code" -eq 2 ] \
    || { cat "$tmp/p4b-v1.err"; fail "P4-B v1: stub engine should exit 2, got $p4b_code"; }
grep -qF "HAPSIM-BUNDLE-INSTALLED bundle=com.example.app version=1.0.0 path=$v1root" \
    "$tmp/p4b-v1.out" \
    || { cat "$tmp/p4b-v1.out"; fail "P4-B v1: missing the install token"; }
[ -e "$p4b_marker" ] || fail "P4-B v1: the engine never ran after the install"
grep -q 'HAPSIM-RUN exit status=2 instance=p4b .*runtime=stub appStarted=false' \
    "$tmp/p4b-v1.out" \
    || { cat "$tmp/p4b-v1.out"; fail "P4-B v1: the stub run was disguised as success"; }
[ -d "$v1root" ] || fail "P4-B v1: no version directory"
for rel in module.json base.hap bundle.json ets/pages/index.js \
           resources/base/element/string.json resources/rawfile/marker.txt; do
    [ -f "$v1root/$rel" ] || fail "P4-B v1: missing $rel"
done
[ "$(stat -c %a "$v1root")" = 700 ] || fail "P4-B v1: version root is not 0700"
[ "$(stat -c %a "$v1root/ets")" = 700 ] || fail "P4-B v1: extracted directory is not 0700"
[ "$(stat -c %a "$v1root/bundle.json")" = 600 ] || fail "P4-B v1: bundle.json is not 0600"
[ "$(stat -c %a "$v1root/base.hap")" = 600 ] || fail "P4-B v1: base.hap is not 0600"
[ "$(stat -c %a "$v1root/ets/pages/index.js")" = 600 ] \
    || fail "P4-B v1: an extracted file is not 0600"
v1_sha=$(sha256sum "$hap_dir/installable-v1.hap" | cut -d' ' -f1)
for needle in '"schemaVersion":1' '"bundleName":"com.example.app"' \
              '"versionName":"1.0.0"' '"versionCode":1' '"moduleName":"entry"' \
              '"moduleType":"entry"' '"abilities":["EntryAbility","Other$Ability"]' \
              '"mainAbility":"EntryAbility"' '"entryCount":4' \
              "\"hapSha256\":\"$v1_sha\""; do
    grep -qF -- "$needle" "$v1root/bundle.json" \
        || { cat "$v1root/bundle.json"; fail "P4-B v1: bundle.json is missing $needle"; }
done
cmp -s "$hap_dir/installable-v1.hap" "$v1root/base.hap" \
    || fail "P4-B v1: base.hap is not the original archive"
[ ! -e "$p4b_data/data/app" ] || fail "P4-B v1: install wrote data/app"
[ ! -e "$p4b_data/data/storage" ] || fail "P4-B v1: install wrote data/storage"
[ ! -e "$p4b_data/data/param" ] || fail "P4-B v1: install wrote data/param"

echo "== P4-B --json keeps one document and the stub status"
p4b_launch v1-json "$hap_dir/installable-v1.hap" --json
[ "$p4b_code" -eq 2 ] || { cat "$tmp/p4b-v1-json.err"; fail "P4-B --json: expected exit 2"; }
grep -q 'HAPSIM-BUNDLE-INSTALLED bundle=com.example.app version=1.0.0' \
    "$tmp/p4b-v1-json.err" \
    || { cat "$tmp/p4b-v1-json.err"; fail "P4-B --json: install token is not on stderr"; }
grep -q '"exitCode": 2' "$tmp/p4b-v1-json.out" || fail "P4-B --json: exitCode is not 2"
grep -q '"runtime": "stub"' "$tmp/p4b-v1-json.out" || fail "P4-B --json: runtime is not stub"
grep -q '"appStarted": false' "$tmp/p4b-v1-json.out" || fail "P4-B --json: appStarted is not false"
if grep -q '"preflight": "ok"' "$tmp/p4b-v1-json.out"; then
    fail "P4-B --json: a real run printed the preflight document instead of the run document"
fi

echo "== P4-B reinstall of the same version is idempotent"
v1_before=$(find "$p4b_data/data/bundles/com.example.app" -printf '%P %m\n' | sort)
p4b_launch again "$hap_dir/installable-v1.hap"
[ "$p4b_code" -eq 2 ] || { cat "$tmp/p4b-again.err"; fail "P4-B reinstall: expected exit 2"; }
v1_after=$(find "$p4b_data/data/bundles/com.example.app" -printf '%P %m\n' | sort)
[ "$v1_before" = "$v1_after" ] \
    || fail "P4-B reinstall: the tree or its modes changed"
[ -f "$p4b_data/data/bundles/com.example.app/1.0.0/ets/pages/index.js" ] \
    || fail "P4-B reinstall: v1 disappeared"

echo "== P4-B versions coexist"
p4b_launch v2 "$hap_dir/installable-v2.hap"
[ "$p4b_code" -eq 2 ] || { cat "$tmp/p4b-v2.err"; fail "P4-B v2: expected exit 2"; }
grep -qF "HAPSIM-BUNDLE-INSTALLED bundle=com.example.app version=2.0.0 path=$v2root" \
    "$tmp/p4b-v2.out" || { cat "$tmp/p4b-v2.out"; fail "P4-B v2: missing the install token"; }
grep -q "hapsim v2" "$v2root/ets/pages/index.js" || fail "P4-B v2: wrong payload"
grep -q "hapsim v1" "$v1root/ets/pages/index.js" || fail "P4-B v2: v1 was overwritten"
residue=$(find "$p4b_data/data/bundles" -name '.tmp-*' -o -name '.old-*')
[ -z "$residue" ] || fail "P4-B: temporary/old directories remain: $residue"

echo "== P4-B a held instance lock refuses installation (install-locked)"
if ! command -v flock >/dev/null 2>&1; then
    echo "HAPSIM-P4B-LOCK-SKIPPED reason=no-flock" >&2
else
    lock_before=$(find "$p4b_data/data/bundles/com.example.app" -printf '%P %m\n' | sort)
    p4b_lock=$p4b_data/run/p4b/.lock
    flock "$p4b_lock" sleep 3 &
    p4b_holder=$!
    sleep 0.2
    p4b_launch locked "$hap_dir/installable-v2.hap"
    # flock(1) runs the command as a child that inherits the lock fd, so
    # killing the wrapper is not enough; wait until a probe can take it.
    kill "$p4b_holder" 2>/dev/null || true
    wait "$p4b_holder" 2>/dev/null || true
    p4b_lock_wait=0
    while ! flock -n "$p4b_lock" true 2>/dev/null; do
        sleep 0.1
        p4b_lock_wait=$((p4b_lock_wait + 1))
        [ "$p4b_lock_wait" -lt 80 ] || fail "P4-B locked: the test holder never released the lock"
    done
    [ "$p4b_code" -eq 2 ] || { cat "$tmp/p4b-locked.err"; fail "P4-B locked: expected exit 2"; }
    grep -q 'reason=install-locked' "$tmp/p4b-locked.err" \
        || { cat "$tmp/p4b-locked.err"; fail "P4-B locked: reason is not install-locked"; }
    lock_after=$(find "$p4b_data/data/bundles/com.example.app" -printf '%P %m\n' | sort)
    [ "$lock_before" = "$lock_after" ] || fail "P4-B locked: the bundle tree changed"
    [ ! -e "$p4b_marker" ] || fail "P4-B locked: the engine ran for a refused install"
fi

echo "== P4-B version refusals happen before any write"
for p4b_case in 'missing:install-version-missing' 'invalid:install-version-invalid'; do
    p4b_name=${p4b_case%%:*}
    p4b_reason=${p4b_case#*:}
    p4b_droot=$p4b/version-$p4b_name
    set +e
    "$cli" run com.example.app --hap "$hap_dir/version-$p4b_name.hap" --headless \
        --data-root "$p4b_droot" --host "$p4b_host" --sysroot "$p4b_sysroot" \
        --engine "$p4b_host/bin/hapsim_engine" \
        >"$tmp/p4b-version-$p4b_name.out" 2>"$tmp/p4b-version-$p4b_name.err"
    p4b_ver_code=$?
    "$cli" run com.example.app --hap "$hap_dir/version-$p4b_name.hap" --headless \
        --data-root "$p4b_droot" --host "$p4b_host" --sysroot "$p4b_sysroot" \
        --engine "$p4b_host/bin/hapsim_engine" --json \
        >"$tmp/p4b-version-$p4b_name.json" 2>"$tmp/p4b-version-$p4b_name-json.err"
    p4b_ver_json_code=$?
    set -e
    [ "$p4b_ver_code" -eq 2 ] \
        || { cat "$tmp/p4b-version-$p4b_name.err"; fail "P4-B $p4b_name: expected exit 2"; }
    grep -q "reason=$p4b_reason" "$tmp/p4b-version-$p4b_name.err" \
        || { cat "$tmp/p4b-version-$p4b_name.err"; fail "P4-B $p4b_name: wrong reason"; }
    [ "$p4b_ver_json_code" -eq 2 ] \
        || fail "P4-B $p4b_name --json: expected exit 2"
    grep -q "\"code\": \"$p4b_reason\"" "$tmp/p4b-version-$p4b_name.json" \
        || { cat "$tmp/p4b-version-$p4b_name.json"; fail "P4-B $p4b_name --json: wrong code"; }
    [ ! -e "$p4b_droot" ] || fail "P4-B $p4b_name: created the data root before refusing"
done

echo "== P4-B a symlink entry is refused with no install residue"
# Depth-layer note: the preflight symlink refusal (lib.rs:231/:235) and the
# `extract_to` re-check (lib.rs:389/:393) emit byte-identical text, so this
# install case cannot pin which layer refused; both messages stay unchanged.
# The layer-guard power comes from P4-A: removing only the preflight refusal
# makes the P4-A `symlink` fixture case red (p4.sh rc=1) while this real CLI
# case still exits 2 through the depth layer.  The `extract_to` re-check
# itself is pinned by the crate unit test
# `package_extraction_rechecks_symlink_entries`.
p4b_symlink_data=$p4b/symlink-data
p4b_symlink_bundle=$p4b_symlink_data/data/bundles/com.example.app
rm -f "$p4b_marker"
set +e
"$cli" run com.example.app --hap "$hap_dir/symlink.hap" --headless \
    --data-root "$p4b_symlink_data" --host "$p4b_host" --sysroot "$p4b_sysroot" \
    --engine "$p4b_host/bin/hapsim_engine" \
    >"$tmp/p4b-symlink.out" 2>"$tmp/p4b-symlink.err"
p4b_symlink_code=$?
"$cli" run com.example.app --hap "$hap_dir/symlink.hap" --headless \
    --data-root "$p4b_symlink_data" --host "$p4b_host" --sysroot "$p4b_sysroot" \
    --engine "$p4b_host/bin/hapsim_engine" --json \
    >"$tmp/p4b-symlink.json" 2>"$tmp/p4b-symlink-json.err"
p4b_symlink_json_code=$?
set -e
[ "$p4b_symlink_code" -eq 2 ] \
    || { cat "$tmp/p4b-symlink.err"; fail "P4-B symlink: expected exit 2, got $p4b_symlink_code"; }
grep -q 'reason=hap-zip-unsafe' "$tmp/p4b-symlink.err" \
    || { cat "$tmp/p4b-symlink.err"; fail "P4-B symlink: reason is not hap-zip-unsafe"; }
[ "$p4b_symlink_json_code" -eq 2 ] \
    || fail "P4-B symlink --json: expected exit 2, got $p4b_symlink_json_code"
grep -q '"code": "hap-zip-unsafe"' "$tmp/p4b-symlink.json" \
    || { cat "$tmp/p4b-symlink.json"; fail "P4-B symlink --json: code is not hap-zip-unsafe"; }
[ ! -e "$p4b_symlink_data" ] \
    || fail "P4-B symlink: created the data root despite the refusal"
[ ! -e "$p4b_symlink_bundle" ] \
    || fail "P4-B symlink: created the bundle directory despite the refusal"
p4b_symlink_residue=$(find "$p4b_symlink_data" "$p4b_symlink_bundle" \
    \( -name '.tmp-*' -o -name '.old-*' \) -print 2>/dev/null || true)
[ -z "$p4b_symlink_residue" ] \
    || fail "P4-B symlink: temporary/old directories remain: $p4b_symlink_residue"
[ ! -e "$p4b_marker" ] || fail "P4-B symlink: the engine ran for a refused HAP"

echo "== P4-B an over-declared non-metadata entry is refused by the depth layer"
# Preflight size-checks only module.json/config.json (lib.rs:258-264), so the
# lie in ets/pages/index.js survives preflight and reaches install's
# `extract_to`, where `copied != declared` (lib.rs:431) is the only guard.
# The bundle directory and instance lock are created first, but no version
# tree may be activated and no temporary/old directory may remain.
p4b_size_data=$p4b/size-lie-data
p4b_size_bundle=$p4b_size_data/data/bundles/com.example.app
rm -f "$p4b_marker"
set +e
"$cli" run com.example.app --hap "$hap_dir/installable-v1-size-lie.hap" --headless \
    --data-root "$p4b_size_data" --host "$p4b_host" --sysroot "$p4b_sysroot" \
    --engine "$p4b_host/bin/hapsim_engine" \
    >"$tmp/p4b-size-lie.out" 2>"$tmp/p4b-size-lie.err"
p4b_size_code=$?
"$cli" run com.example.app --hap "$hap_dir/installable-v1-size-lie.hap" --headless \
    --data-root "$p4b_size_data" --host "$p4b_host" --sysroot "$p4b_sysroot" \
    --engine "$p4b_host/bin/hapsim_engine" --json \
    >"$tmp/p4b-size-lie.json" 2>"$tmp/p4b-size-lie-json.err"
p4b_size_json_code=$?
set -e
[ "$p4b_size_code" -eq 2 ] \
    || { cat "$tmp/p4b-size-lie.err"; fail "P4-B size-lie: expected exit 2, got $p4b_size_code"; }
grep -q 'reason=hap-zip-invalid' "$tmp/p4b-size-lie.err" \
    || { cat "$tmp/p4b-size-lie.err"; fail "P4-B size-lie: reason is not hap-zip-invalid"; }
grep -q 'produced 26 bytes but declares 27' "$tmp/p4b-size-lie.err" \
    || { cat "$tmp/p4b-size-lie.err"; fail "P4-B size-lie: missing the copied != declared detail"; }
[ "$p4b_size_json_code" -eq 2 ] \
    || fail "P4-B size-lie --json: expected exit 2, got $p4b_size_json_code"
grep -q '"code": "hap-zip-invalid"' "$tmp/p4b-size-lie.json" \
    || { cat "$tmp/p4b-size-lie.json"; fail "P4-B size-lie --json: code is not hap-zip-invalid"; }
[ ! -e "$p4b_size_bundle/1.0.0" ] \
    || fail "P4-B size-lie: activated a version despite the refusal"
p4b_size_files=$(find "$p4b_size_bundle" -mindepth 1 -print 2>/dev/null || true)
[ -z "$p4b_size_files" ] \
    || fail "P4-B size-lie: left an installed tree after the refusal: $p4b_size_files"
p4b_size_residue=$(find "$p4b_size_data" \
    \( -name '.tmp-*' -o -name '.old-*' \) -print 2>/dev/null || true)
[ -z "$p4b_size_residue" ] \
    || fail "P4-B size-lie: temporary/old directories remain: $p4b_size_residue"
[ ! -e "$p4b_marker" ] || fail "P4-B size-lie: the engine ran for a refused HAP"

echo "== P4-B a non-empty EOCD comment is refused on the install path"
# The device refuses any non-empty EOCD comment.  Preflight shares
# read_and_verify, but this exercises the real install command (not --dry-run)
# so an independent install-side precheck cannot silently regress.  The
# comment length field is the last two EOCD bytes when the archive has none.
p4b_comment=$tmp/comment-1byte.hap
cp "$hap_dir/good-deflate.hap" "$p4b_comment"
comment_size=$(wc -c <"$p4b_comment" | tr -d ' ')
printf '\001\000' | dd of="$p4b_comment" bs=1 seek=$((comment_size - 2)) \
    count=2 conv=notrunc 2>/dev/null
printf 'X' >>"$p4b_comment"
p4b_comment_data=$p4b/comment-data
rm -f "$p4b_marker"
set +e
"$cli" run com.example.app --hap "$p4b_comment" --profile phone --headless \
    --instance p4bc --data-root "$p4b_comment_data" \
    --host "$p4b_host" --sysroot "$p4b_sysroot" \
    --engine "$p4b_host/bin/hapsim_engine" \
    >"$tmp/p4b-comment.out" 2>"$tmp/p4b-comment.err"
p4b_comment_code=$?
"$cli" run com.example.app --hap "$p4b_comment" --profile phone --headless \
    --instance p4bc --data-root "$p4b_comment_data" \
    --host "$p4b_host" --sysroot "$p4b_sysroot" \
    --engine "$p4b_host/bin/hapsim_engine" --json \
    >"$tmp/p4b-comment.json" 2>"$tmp/p4b-comment-json.err"
p4b_comment_json_code=$?
set -e
[ "$p4b_comment_code" -eq 2 ] \
    || { cat "$tmp/p4b-comment.err"; fail "P4-B comment: expected exit 2, got $p4b_comment_code"; }
grep -q 'reason=hap-zip-comment' "$tmp/p4b-comment.err" \
    || { cat "$tmp/p4b-comment.err"; fail "P4-B comment: reason is not hap-zip-comment"; }
[ "$p4b_comment_json_code" -eq 2 ] \
    || fail "P4-B comment --json: expected exit 2, got $p4b_comment_json_code"
grep -q '"code": "hap-zip-comment"' "$tmp/p4b-comment.json" \
    || { cat "$tmp/p4b-comment.json"; fail "P4-B comment --json: code is not hap-zip-comment"; }
[ ! -e "$p4b_comment_data/data/bundles/com.example.app" ] \
    || fail "P4-B comment: created a bundle tree despite the refusal"
[ ! -e "$p4b_marker" ] || fail "P4-B comment: the engine ran for a refused HAP"

echo "== P4-B install failure keeps the previous version"
if [ "$(id -u)" -eq 0 ]; then
    echo "HAPSIM-P4B-ATOMIC-SKIPPED reason=root" >&2
else
    atomic_dir=$p4b_data/data/bundles/com.example.app
    atomic_before=$(find "$atomic_dir" -printf '%P %m\n' | sort)
    chmod 0555 "$atomic_dir"
    p4b_launch atomic "$hap_dir/installable-v1.hap"
    chmod 0700 "$atomic_dir"
    [ "$p4b_code" -eq 2 ] || { cat "$tmp/p4b-atomic.err"; fail "P4-B atomic: expected exit 2"; }
    grep -q 'reason=install-io' "$tmp/p4b-atomic.err" \
        || { cat "$tmp/p4b-atomic.err"; fail "P4-B atomic: reason is not install-io"; }
    atomic_after=$(find "$atomic_dir" -printf '%P %m\n' | sort)
    [ "$atomic_before" = "$atomic_after" ] \
        || fail "P4-B atomic: the previous install changed"
    grep -q "hapsim v1" "$v1root/ets/pages/index.js" \
        || fail "P4-B atomic: the previous install is no longer intact"
    [ ! -e "$p4b_marker" ] || fail "P4-B atomic: the engine ran after a failed install"
fi

# U4: prove the run left nothing at the old fixed paths; all fixtures lived
# under the per-run mktemp trees and were removed by cleanup_u1/cleanup_s1r.
for stale in /tmp/Cargo.toml /tmp/config/profiles; do
    if [ -e "$stale" ] || [ -L "$stale" ]; then
        fail "U4: test left residue at $stale"
    fi
done

echo "HAPSIM-P4-PREWORK-OK"
