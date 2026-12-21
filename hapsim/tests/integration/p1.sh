#!/bin/sh
# P1 acceptance: --config-only produces a readable launcher.conf,
# --dry-run resolves a plan, and the engine skeleton validates the result.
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
        echo "p1: cargo not found; install Rust or set CARGO" >&2
        exit 2
    fi
fi
case "$cargo_bin" in
    */*) [ -x "$cargo_bin" ] || { echo "p1: $cargo_bin is not executable" >&2; exit 2; } ;;
    *) command -v "$cargo_bin" >/dev/null 2>&1 || { echo "p1: $cargo_bin not on PATH" >&2; exit 2; } ;;
esac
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

"$root/native/engine/build.sh" >/dev/null
engine="$root/native/engine/out/hapsim_engine"
[ -x "$engine" ] || fail "missing $engine"

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p1.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
HAPSIM_HOME="$tmp/home"
export HAPSIM_HOME

host=$tmp/host
sysroot=$tmp/sysroot
data=$tmp/data
mkdir -p "$host" "$sysroot/system/etc/param" "$sysroot/etc"
printf 'const.product.devicetype=phone\n' >"$sysroot/system/etc/param/system.para"
printf 'const.hapsim.override=file\n' >"$sysroot/etc/hapsim.para"

common="--headless --instance p1 --data-root $data --host $host --sysroot $sysroot"

echo "== profiles"
names=$("$cli" profiles --names)
for profile in phone phone-small foldable tablet tv wear car 2in1; do
    printf '%s\n' "$names" | grep -qx "$profile" || fail "profiles --names is missing '$profile'"
done
"$cli" profiles phone | grep -q '"deviceType": "phone"' || fail "profiles phone did not print the profile"
"$cli" profiles --json | grep -q '"densityDpi"' || fail "profiles --json is not JSON"
"$cli" profiles --names --json >"$tmp/names.json"
grep -q '"schemaVersion": 1' "$tmp/names.json" || fail "profiles --names --json has no schemaVersion"
grep -q '"names"' "$tmp/names.json" || fail "profiles --names --json is not a names document"

echo "== dry run"
# shellcheck disable=SC2086
"$cli" run com.example.app --dry-run $common >"$tmp/dry.txt" || fail "--dry-run failed"
grep -q 'HAPSIM-DRY-RUN-OK instance=p1' "$tmp/dry.txt" || fail "no dry-run marker"
grep -q 'launcher.conf' "$tmp/dry.txt" || fail "dry run did not mention launcher.conf"
[ -f "$data/run/p1/launcher.conf" ] || fail "--dry-run did not write launcher.conf"

echo "== config only"
# shellcheck disable=SC2086
"$cli" run com.example.app --config-only --profile phone $common >"$tmp/conf.txt" \
    || fail "--config-only failed"
grep -q 'HAPSIM-CONFIG-OK ' "$tmp/conf.txt" || fail "no config-only marker"
conf=$(sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/conf.txt")
[ -f "$conf" ] || fail "marker points at a missing file: $conf"
for line in \
    'const.hapsim.display.size=1080x2400' \
    'const.hapsim.instance=p1' \
    'const.hapsim.locale=en-US' \
    'const.hapsim.renderer=software' \
    'classpath_abc' \
    'anr_timeout_ms'; do
    grep -q "$line" "$conf" || fail "launcher.conf is missing '$line'"
done

echo "== engine validation"
"$engine" "$conf" --check >"$tmp/engine.txt" 2>&1 || { cat "$tmp/engine.txt"; fail "engine rejected the generated conf"; }
grep -q 'HAPSIM-ENGINE-CONFIG-OK ' "$tmp/engine.txt" || fail "engine printed no OK marker"
grep -q "engine: var.H $host" "$tmp/engine.txt" || fail "engine did not resolve \${H}"
grep -q 'engine: ability_lib .*libruntime.z.so.*:.*libabilityms.z.so' "$tmp/engine.txt" \
    || fail "engine did not join the ability_lib continuation"

echo "== engine exec"
# The host engine is a stub: no runtime, nothing ran.  It must exit 2 (cannot
# start) and say so, never look like a normal exit.
live="--headless --instance live --data-root $data --host $host --sysroot $sysroot --engine $engine"
set +e
# shellcheck disable=SC2086
"$cli" run com.example.app $live >"$tmp/live.txt" 2>&1
live_code=$?
set -e
[ "$live_code" -eq 2 ] || { cat "$tmp/live.txt"; fail "stub run: expected exit 2, got $live_code"; }
grep -q 'HAPSIM-ENGINE-READY instance=live .*runtime=stub appStarted=false' "$tmp/live.txt" \
    || fail "engine did not report runtime=stub appStarted=false"
grep -q 'HAPSIM-RUN exit status=2 instance=live .*runtime=stub appStarted=false' "$tmp/live.txt" \
    || fail "run did not report the stub exit status/runtime"
live_dir=$data/run/live
for sub in data/param data/app cache files storage/emulated/0 mnt/expand; do
    [ -d "$live_dir/$sub" ] || fail "run did not create $sub"
done
[ -S "$live_dir/control.sock" ] || fail "run did not bind control.sock"
grep -qx 'const.hapsim.instance=live' "$live_dir/data/param/persist.para" \
    || fail "param store did not record the instance"
grep -qx 'const.hapsim.override=file' "$live_dir/data/param/persist.para" \
    || fail "param_file was not seeded"

echo "== fresh"
mkdir -p "$live_dir/data/app/marker-dir"
touch "$live_dir/data/app/marker-dir/keep"
mkdir -p "$live_dir/data/bundles"
touch "$live_dir/data/bundles/installed.hap"
set +e
# shellcheck disable=SC2086
"$cli" run com.example.app --fresh $live >/dev/null 2>&1
fresh_code=$?
set -e
# The reset now happens in the engine, which still exits 2 as a stub.
[ "$fresh_code" -eq 2 ] || fail "--fresh run: expected stub exit 2, got $fresh_code"
[ -e "$live_dir/data/app/marker-dir" ] && fail "--fresh did not clear app data"
[ -e "$live_dir/data/bundles/installed.hap" ] || fail "--fresh deleted installed bundles"
[ -e "$live_dir/data/param/persist.para" ] || fail "--fresh deleted persist.para"

echo "== fresh vs live instance"
# A process holding the instance flock means "already running".  A second
# start must exit 2 without --fresh deleting the live instance's data.
mkdir -p "$live_dir/data/app/live-marker"
touch "$live_dir/data/app/live-marker/keep"
flock "$live_dir/.lock" sleep 2 &
holder=$!
sleep 0.2
set +e
# shellcheck disable=SC2086
"$cli" run com.example.app --fresh $live >/dev/null 2>&1
race_code=$?
set -e
wait "$holder"
[ "$race_code" -eq 2 ] || fail "second start on a live lock: expected exit 2, got $race_code"
[ -e "$live_dir/data/app/live-marker/keep" ] \
    || fail "--fresh deleted data of a live instance"

echo "== timeout"
slow=$tmp/slow-engine
printf '#!/bin/sh\nsleep 5\n' >"$slow"
chmod +x "$slow"
set +e
"$cli" run com.example.app --instance slow --data-root "$data" --host "$host" \
    --sysroot "$sysroot" --engine "$slow" --timeout 0.2 >"$tmp/slow.txt" 2>&1
slow_code=$?
set -e
[ "$slow_code" -eq 124 ] || fail "timeout: expected exit 124, got $slow_code"
grep -q 'HAPSIM-RUN exit status=124' "$tmp/slow.txt" || fail "timeout did not report exit status 124"

echo "== instances / path"
HAPSIM_HOME=$data "$cli" instances >"$tmp/instances.txt" || fail "instances failed"
grep -q '^live' "$tmp/instances.txt" || fail "instances did not list live"
HAPSIM_HOME=$data "$cli" instances --json | grep -q '"running"' || fail "instances --json missing running"
[ "$(HAPSIM_HOME=$data "$cli" path --instance live)" = "$live_dir" ] || fail "path --instance mismatch"

echo "== json"
# shellcheck disable=SC2086
"$cli" run com.example.app --dry-run --json $common >"$tmp/plan.json" || fail "--json failed"
grep -q '"mode": "dry-run"' "$tmp/plan.json" || fail "json mode missing"
grep -q '"engineArgs"' "$tmp/plan.json" || fail "json engineArgs missing"

echo "== json launch exit event"
set +e
# shellcheck disable=SC2086
"$cli" run com.example.app --json $live >"$tmp/launch.json" 2>"$tmp/launch.err"
launch_code=$?
set -e
[ "$launch_code" -eq 2 ] || fail "--json launch: expected stub exit 2, got $launch_code"
grep -q '"runtime": "stub"' "$tmp/launch.json" || fail "json runtime is missing"
grep -q '"appStarted": false' "$tmp/launch.json" || fail "json appStarted is missing"
grep -q '"schemaVersion": 1' "$tmp/launch.json" || fail "json schemaVersion missing"
grep -q 'HAPSIM-RUN exit status=2 instance=live' "$tmp/launch.err" \
    || fail "--json did not emit the exit event on stderr"

echo "== failures"
expect_exit_2() {
    set +e
    "$@" >/dev/null 2>&1
    status=$?
    set -e
    [ "$status" -eq 2 ] || fail "expected exit 2, got $status: $*"
}
expect_exit_2 "$cli" run com.example.app
expect_exit_2 "$cli" run --config-only
expect_exit_2 "$cli" run com.example.app --config-only --dry-run
# shellcheck disable=SC2086
expect_exit_2 "$cli" run com.example.app --dry-run --profile nope $common
expect_exit_2 "$cli" run com.example.app --dry-run --instance ../escape \
    --data-root "$data" --host "$host" --sysroot "$sysroot"
expect_exit_2 "$cli" run com.example.app --dry-run --renderer vulkan
expect_exit_2 "$cli" frobnicate
# shellcheck disable=SC2086
expect_exit_2 "$cli" run com.example.app --instance no-engine $common --engine "$tmp/missing-engine"
# DESIGN §8: --anr-timeout 0 disables the watchdog and is accepted; nonzero is
# still an unimplemented request.
# shellcheck disable=SC2086
"$cli" run com.example.app --dry-run --anr-timeout 0 $common >/dev/null \
    || fail "--anr-timeout 0 was rejected"
# shellcheck disable=SC2086
expect_exit_2 "$cli" run com.example.app --dry-run --anr-timeout 2 $common
# HAP preflight is P4: --hap is rejected, and the top-level hint must not send
# users to the rejected flag.
set +e
# shellcheck disable=SC2086
"$cli" run com.example.app --dry-run --hap "$tmp/none.hap" $common >"$tmp/hap.txt" 2>&1
hap_code=$?
set -e
[ "$hap_code" -eq 2 ] || fail "--hap: expected exit 2, got $hap_code"
grep -q 'HAPSIM-UNIMPL hap-preflight' "$tmp/hap.txt" || fail "--hap did not print HAPSIM-UNIMPL"
set +e
"$cli" "$tmp/none.hap" >"$tmp/hap-hint.txt" 2>&1
hint_code=$?
set -e
[ "$hint_code" -eq 2 ] || fail "top-level .hap hint: expected exit 2, got $hint_code"
grep -qF -- '--hap is rejected today' "$tmp/hap-hint.txt" \
    || fail "top-level .hap hint still points at the rejected --hap flag"

echo "P1-INTEGRATION-OK"
