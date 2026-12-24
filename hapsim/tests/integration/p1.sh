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
# Conflicting values make the layer order observable through `engine --check`:
# hapsim.para must beat system.para, and conf params must beat both.
printf 'const.product.devicetype=phone\nconst.hapsim.instance=from-system\nconst.hapsim.override=system\n' \
    >"$sysroot/system/etc/param/system.para"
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
grep -q '"warnings": \[' "$tmp/names.json" || fail "profiles --names --json has no warnings array"

echo "== version / completion"
"$cli" version | grep -q '^hapsim [0-9][0-9A-Za-z.+-]*$' || fail "version did not print a version line"
completion=$("$cli" completion bash) || fail "completion bash failed"
[ -n "$completion" ] || fail "completion bash printed nothing"
printf '%s\n' "$completion" | grep -q 'complete' || fail "completion bash has no completion body"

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
    'classpath_abc'; do
    grep -q "$line" "$conf" || fail "launcher.conf is missing '$line'"
done
# The conf carries the image's full search order, not a hand-built subset.
grep -q '^env *= *LD_LIBRARY_PATH=${H}/lib64:${H}/../vendor/lib64:.*${H}/lib64/module/ani' "$conf" \
    || fail "launcher.conf does not carry the documented library order"
if grep -q '/ndk' "$conf"; then
    fail "launcher.conf library order contains ndk"
fi

echo "== engine validation"
"$engine" "$conf" --check >"$tmp/engine.txt" 2>&1 || { cat "$tmp/engine.txt"; fail "engine rejected the generated conf"; }
grep -q 'HAPSIM-ENGINE-CONFIG-OK ' "$tmp/engine.txt" || fail "engine printed no OK marker"
grep -q "engine: var.H $host" "$tmp/engine.txt" || fail "engine did not resolve \${H}"
grep -q 'engine: ability_lib .*libruntime.z.so.*:.*libabilityms.z.so' "$tmp/engine.txt" \
    || fail "engine did not join the ability_lib continuation"
# --check exposes the merged table without touching the instance:
# system.para -> hapsim.para -> conf param (persist.para absent here).
grep -qx 'HAPSIM-ENGINE-PARAM const.product.devicetype=phone' "$tmp/engine.txt" \
    || fail "--check did not apply system.para"
grep -qx 'HAPSIM-ENGINE-PARAM const.hapsim.override=file' "$tmp/engine.txt" \
    || fail "hapsim.para did not override system.para in --check"
grep -qx 'HAPSIM-ENGINE-PARAM const.hapsim.instance=p1' "$tmp/engine.txt" \
    || fail "conf param did not override param_file in --check"
grep -q 'HAPSIM-ENGINE-CONFIG-OK .* merged=' "$tmp/engine.txt" \
    || fail "--check did not report the merged param count"

echo "== engine exec"
# The host engine is a stub: no runtime, nothing ran.  It must exit 2 (cannot
# start), emit START-FAILED (never READY), and say so.
live="--headless --instance live --data-root $data --host $host --sysroot $sysroot --engine $engine"
set +e
# shellcheck disable=SC2086
"$cli" run com.example.app $live >"$tmp/live.txt" 2>&1
live_code=$?
set -e
[ "$live_code" -eq 2 ] || { cat "$tmp/live.txt"; fail "stub run: expected exit 2, got $live_code"; }
# No bootstrap ran, so bootstrapOnly is a fact: false, not a mode constant.
grep -q 'HAPSIM-ENGINE-START-FAILED instance=live .*runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub' "$tmp/live.txt" \
    || fail "engine did not report a stub START-FAILED event"
if grep -q 'HAPSIM-ENGINE-READY' "$tmp/live.txt"; then
    fail "the stub start path emitted READY"
fi
grep -q 'HAPSIM-RUN exit status=2 instance=live .*runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub' "$tmp/live.txt" \
    || fail "run did not report the stub exit status/runtime/reason"
live_dir=$data/run/live
for sub in data/param data/app cache files storage/emulated/0 mnt/expand \
           data/storage/el1/bundle data/storage/el2/base; do
    [ -d "$live_dir/$sub" ] || fail "run did not create $sub"
done
[ -S "$live_dir/control.sock" ] || fail "run did not bind control.sock"
# persist.para is user state only: derived param_file/conf values stay out.
if [ -e "$live_dir/data/param/persist.para" ]; then
    fail "a fresh instance wrote derived params into persist.para"
fi

echo "== persist precedence / profile switch"
# A user value in persist.para is the highest layer (DESIGN §7.10): it is
# applied last, wins over the conf param, and survives a profile switch.
user_persist=$(printf 'hapsim.userKey=keep-me\nconst.product.model=Persisted Model')
printf '%s\n' "$user_persist" >"$live_dir/data/param/persist.para"
# --check observes persist.para as the highest layer.
"$engine" "$live_dir/launcher.conf" --check >"$tmp/check.txt" 2>&1 \
    || { cat "$tmp/check.txt"; fail "--check failed for the live instance"; }
grep -qx 'HAPSIM-ENGINE-PARAM hapsim.userKey=keep-me' "$tmp/check.txt" \
    || fail "persist.para user key is missing from --check"
grep -qx 'HAPSIM-ENGINE-PARAM const.product.model=Persisted Model' "$tmp/check.txt" \
    || fail "persist.para did not win over the conf param in --check"
grep -qx 'HAPSIM-ENGINE-PARAM const.hapsim.instance=live' "$tmp/check.txt" \
    || fail "derived instance param is missing from --check"
grep -qx 'HAPSIM-ENGINE-PARAM const.hapsim.override=file' "$tmp/check.txt" \
    || fail "param_file value is missing from --check"
run_live_profile() {
    # shellcheck disable=SC2086
    "$cli" run com.example.app --headless --profile "$1" --instance live \
        --data-root "$data" --host "$host" --sysroot "$sysroot" --engine "$engine" \
        >"$tmp/persist-$1.txt" 2>&1
}
for profile_name in phone tablet; do
    set +e
    run_live_profile "$profile_name"
    persist_code=$?
    set -e
    [ "$persist_code" -eq 2 ] || { cat "$tmp/persist-$profile_name.txt"; fail "persist run ($profile_name): expected stub exit 2, got $persist_code"; }
    grep -qx 'engine: param hapsim.userKey=keep-me' "$tmp/persist-$profile_name.txt" \
        || fail "persist.para user key was not applied ($profile_name)"
    grep -qx 'engine: param const.product.model=Persisted Model' "$tmp/persist-$profile_name.txt" \
        || fail "persist.para did not win over the conf param ($profile_name)"
    grep -qx 'engine: param const.hapsim.instance=live' "$tmp/persist-$profile_name.txt" \
        || fail "derived instance param is missing from the merged set ($profile_name)"
    [ "$(cat "$live_dir/data/param/persist.para")" = "$user_persist" ] \
        || fail "the engine rewrote persist.para ($profile_name)"
    if grep -q '^const.hapsim.instance=' "$live_dir/data/param/persist.para"; then
        fail "derived const.hapsim.instance leaked into persist.para"
    fi
done

echo "== reserved persist keys"
# persist.para is the highest layer, but not absolute: derived const.* facts
# and the ro.* namespace stay read-only.  Only the two product keys may be
# overridden.
reserved_dir=$data/run/reserved
"$cli" run com.example.app --config-only --profile tablet --instance reserved \
    --data-root "$data" --host "$host" --sysroot "$sysroot" >"$tmp/reserved-conf.txt" \
    || fail "reserved: --config-only failed"
reserved_conf=$(sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/reserved-conf.txt")
mkdir -p "$reserved_dir/data/param"
cat >"$reserved_dir/data/param/persist.para" <<'EOF'
const.hapsim.instance=evil
const.ohos.apiversion=99
const.product.model=USER_MODEL
ro.x=y
hapsim.userKey=keep-me
EOF
"$engine" "$reserved_conf" --check >"$tmp/reserved.txt" 2>&1 \
    || { cat "$tmp/reserved.txt"; fail "reserved: --check failed"; }
grep -qx 'HAPSIM-ENGINE-PARAM const.hapsim.instance=reserved' "$tmp/reserved.txt" \
    || fail "persist.para overrode the derived instance"
if grep -qx 'HAPSIM-ENGINE-PARAM const.hapsim.instance=evil' "$tmp/reserved.txt"; then
    fail "a reserved const.hapsim.instance reached the merged table"
fi
grep -q 'warning: reserved param const.hapsim.instance' "$tmp/reserved.txt" \
    || fail "no warning for a reserved instance key"
grep -qx 'HAPSIM-ENGINE-PARAM const.ohos.apiversion=26' "$tmp/reserved.txt" \
    || fail "persist.para overrode const.ohos.apiversion"
grep -q 'warning: reserved param const.ohos.apiversion' "$tmp/reserved.txt" \
    || fail "no warning for a reserved apiversion key"
grep -qx 'HAPSIM-ENGINE-PARAM const.product.model=USER_MODEL' "$tmp/reserved.txt" \
    || fail "const.product.model is not overridable via persist.para"
grep -qx 'HAPSIM-ENGINE-PARAM hapsim.userKey=keep-me' "$tmp/reserved.txt" \
    || fail "a non-const user key was not applied"
if grep -q 'HAPSIM-ENGINE-PARAM ro\.' "$tmp/reserved.txt"; then
    fail "a read-only ro.* key reached the merged table"
fi
grep -q 'warning: reserved param ro.x' "$tmp/reserved.txt" \
    || fail "no warning for a reserved ro.* key"

echo "== fresh"
mkdir -p "$live_dir/data/app/marker-dir"
touch "$live_dir/data/app/marker-dir/keep"
mkdir -p "$live_dir/data/bundles"
touch "$live_dir/data/bundles/installed.hap"
mkdir -p "$live_dir/data/storage/el1/bundle" "$live_dir/data/storage/el2/base"
touch "$live_dir/data/storage/el1/bundle/keep" "$live_dir/data/storage/el2/base/keep"
set +e
# shellcheck disable=SC2086
"$cli" run com.example.app --fresh $live >/dev/null 2>&1
fresh_code=$?
set -e
# The reset now happens in the engine, which still exits 2 as a stub.
[ "$fresh_code" -eq 2 ] || fail "--fresh run: expected stub exit 2, got $fresh_code"
[ -e "$live_dir/data/app/marker-dir" ] && fail "--fresh did not clear app data"
[ -e "$live_dir/data/storage/el1/bundle/keep" ] && fail "--fresh kept data/storage/el1/bundle content"
[ -e "$live_dir/data/storage/el2/base/keep" ] && fail "--fresh kept data/storage/el2/base content"
[ -d "$live_dir/data/storage/el1/bundle" ] || fail "--fresh did not recreate data/storage/el1/bundle"
[ -d "$live_dir/data/storage/el2/base" ] || fail "--fresh did not recreate data/storage/el2/base"
[ -e "$live_dir/data/bundles/installed.hap" ] || fail "--fresh deleted installed bundles"
[ -e "$live_dir/data/param/persist.para" ] || fail "--fresh deleted persist.para"
grep -qx 'hapsim.userKey=keep-me' "$live_dir/data/param/persist.para" \
    || fail "--fresh corrupted the user persist.para"

echo "== fresh partial failure"
# A subtree the engine cannot fully delete must fail loudly: non-zero exit,
# reason=fresh-partial, `--json` error.deleted/remaining naming exactly what is
# gone and what remains, no bootstrap, and no unrelated data touched.
mkdir -p "$live_dir/data/app/partial-ok" "$live_dir/data/storage/el1/bundle" \
    "$live_dir/cache/partial/sub"
touch "$live_dir/data/app/partial-ok/keep" \
    "$live_dir/data/storage/el1/bundle/keep" \
    "$live_dir/cache/partial/sub/keep" \
    "$live_dir/data/bundles/installed.hap"
cp "$live_dir/data/param/persist.para" "$tmp/persist-before-partial"
if [ "$(id -u)" -eq 0 ]; then
    # Root bypasses directory mode bits, so the reset cannot be made to fail.
    # A skip is visible on stderr and does not pretend to be a pass.
    echo "SKIPPED: fresh partial failure (root ignores directory mode bits)" >&2
else
    chmod 0555 "$live_dir/cache"
    set +e
    # shellcheck disable=SC2086
    "$cli" run com.example.app --fresh --json $live \
        >"$tmp/fresh-partial.json" 2>"$tmp/fresh-partial.err"
    partial_code=$?
    set -e
    chmod 0755 "$live_dir/cache"
    if [ "$partial_code" -ne 2 ]; then
        cat "$tmp/fresh-partial.json" "$tmp/fresh-partial.err" >&2
        fail "--fresh partial: expected exit 2, got $partial_code"
    fi
    grep -q '"code": "fresh-partial"' "$tmp/fresh-partial.json" \
        || fail "--fresh partial: JSON has no fresh-partial code"
    grep -q '"reason": "fresh-partial"' "$tmp/fresh-partial.json" \
        || fail "--fresh partial: JSON has no fresh-partial reason"
    if grep -q '"mode":' "$tmp/fresh-partial.json"; then
        fail "--fresh partial: a run document was emitted instead of an error object"
    fi
    # The pretty-printed arrays are small; extract their members exactly.
    json_deleted=$(awk '/"deleted": \[/{in_array=1; next} in_array && /\]/{exit} \
        in_array{gsub(/[", ]/, ""); if ($0 != "") printf "%s%s", sep, $0; sep=","}' \
        "$tmp/fresh-partial.json")
    json_remaining=$(awk '/"remaining": \[/{in_array=1; next} in_array && /\]/{exit} \
        in_array{gsub(/[", ]/, ""); if ($0 != "") printf "%s%s", sep, $0; sep=","}' \
        "$tmp/fresh-partial.json")
    [ "$json_deleted" = "data/app,data/storage" ] \
        || fail "--fresh partial: deleted[] is '$json_deleted'"
    [ "$json_remaining" = "cache" ] \
        || fail "--fresh partial: remaining[] is '$json_remaining'"
    grep -q 'cache: permission-denied' "$tmp/fresh-partial.json" \
        || fail "--fresh partial: the errno detail is missing from the JSON"
    grep -q 'fresh reset incomplete: deleted \[data/app,data/storage\] remaining \[cache\]' \
        "$tmp/fresh-partial.err" \
        || fail "--fresh partial: the text error does not list both subtrees"
    if grep -q 'HAPSIM-ENGINE-READY\|HAPSIM-BOOTSTRAP-OK\|reason=ok' \
        "$tmp/fresh-partial.err"; then
        fail "--fresh partial: the bootstrap ran despite the failed reset"
    fi
    # The criterion is the filesystem: cache lost content but survives, so it
    # must be reported as remaining, never as deleted.
    [ ! -e "$live_dir/cache/partial/sub/keep" ] \
        || fail "--fresh partial: the writable child was not removed"
    [ -d "$live_dir/cache/partial" ] \
        || fail "--fresh partial: cache was fully deleted despite the mode"
    [ ! -e "$live_dir/data/app" ] || fail "--fresh partial: data/app survived"
    [ ! -e "$live_dir/data/storage" ] || fail "--fresh partial: data/storage survived"
    [ -e "$live_dir/data/bundles/installed.hap" ] \
        || fail "--fresh partial: unrelated data/bundles was deleted"
    cmp -s "$tmp/persist-before-partial" "$live_dir/data/param/persist.para" \
        || fail "--fresh partial: unrelated persist.para was touched"

    # Retry after fixing the permissions: the leftover subtree is cleared.  The
    # host engine is a stub, so the run itself still ends with runtime-stub
    # (exit 2) -- but not with fresh-partial.  The exit-0 success path is
    # covered by native/engine/selftest.sh with the runtime engine.
    set +e
    # shellcheck disable=SC2086
    "$cli" run com.example.app --fresh $live >"$tmp/fresh-retry.txt" 2>&1
    retry_code=$?
    set -e
    [ "$retry_code" -eq 2 ] || fail "--fresh retry: expected stub exit 2, got $retry_code"
    grep -q 'reason=runtime-stub' "$tmp/fresh-retry.txt" \
        || fail "--fresh retry: expected runtime-stub, got: $(cat "$tmp/fresh-retry.txt")"
    if grep -q 'fresh-partial' "$tmp/fresh-retry.txt"; then
        fail "--fresh retry: the fixed permissions still reported a partial reset"
    fi
    [ ! -e "$live_dir/cache/partial" ] || fail "--fresh retry: cache was not cleared"
    [ -d "$live_dir/cache" ] || fail "--fresh retry: cache was not recreated"
    cmp -s "$tmp/persist-before-partial" "$live_dir/data/param/persist.para" \
        || fail "--fresh retry: persist.para was touched"
    echo "ok: fresh partial failure is visible and the retry completes"
fi

echo "== storage layout / sdcard / permissions"
for sub in data/storage/el1/bundle data/storage/el2/base; do
    [ -d "$live_dir/$sub" ] || fail "missing P4 storage dir $sub"
done
[ -L "$live_dir/sdcard" ] || fail "sdcard is not a symlink"
[ "$(readlink "$live_dir/sdcard")" = "$live_dir/storage/emulated/0" ] \
    || fail "sdcard target is not absolute: $(readlink "$live_dir/sdcard")"
[ "$(realpath "$live_dir/sdcard")" = "$(realpath "$live_dir/storage/emulated/0")" ] \
    || fail "sdcard does not resolve to storage/emulated/0"
[ ! -L "$live_dir/storage/emulated/0" ] || fail "storage/emulated/0 is itself a symlink"
[ -d "$live_dir/storage/emulated/0" ] || fail "storage/emulated/0 is not a real directory"
[ "$(stat -c %a "$live_dir")" = 700 ] || fail "instance dir is not 0700"
[ "$(stat -c %a "$data")" = 700 ] || fail "data root is not 0700"
[ "$(stat -c %a "$data/run")" = 700 ] || fail "run/ is not 0700"
[ "$(stat -c %a "$live_dir/.lock")" = 600 ] || fail ".lock is not 0600"
[ "$(stat -c %a "$live_dir/control.sock")" = 600 ] || fail "control.sock is not 0600"
[ "$(stat -c %a "$live_dir/launcher.conf")" = 600 ] || fail "launcher.conf is not 0600"
# persist.para is user-maintained, so the engine only tightens its mode.
[ "$(stat -c %a "$live_dir/data/param/persist.para")" = 600 ] \
    || fail "persist.para is not 0600"

echo "== relative --data-root"
rel_cwd=$tmp/relcwd
mkdir -p "$rel_cwd"
set +e
(
    cd "$rel_cwd" &&
        "$cli" run com.example.app --headless --instance rel --data-root reldata \
            --host "$host" --sysroot "$sysroot" --engine "$engine"
) >"$tmp/rel.txt" 2>&1
rel_code=$?
set -e
[ "$rel_code" -eq 2 ] || { cat "$tmp/rel.txt"; fail "relative data-root: expected stub exit 2, got $rel_code"; }
rel_dir=$rel_cwd/reldata/run/rel
[ -L "$rel_dir/sdcard" ] || fail "relative data-root: sdcard is not a symlink"
[ "$(readlink "$rel_dir/sdcard")" = "$rel_dir/storage/emulated/0" ] \
    || fail "relative data-root: sdcard target is not absolute: $(readlink "$rel_dir/sdcard")"
[ ! -L "$rel_dir/storage/emulated/0" ] \
    || fail "relative data-root: storage/emulated/0 is a symlink"
[ -d "$rel_dir/storage/emulated/0" ] \
    || fail "relative data-root: storage/emulated/0 is not a directory"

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

echo "== engine failure reasons (instance-locked / socket-error)"
# The CLI refuses a live instance at the probe; the engine's authoritative
# flock is the second line of defence and must name the reason itself.
flock "$live_dir/.lock" sleep 2 &
holder=$!
sleep 0.2
set +e
"$engine" "$live_dir/launcher.conf" --instance live --headless >"$tmp/locked.txt" 2>&1
locked_code=$?
set -e
wait "$holder"
[ "$locked_code" -eq 2 ] || { cat "$tmp/locked.txt"; fail "engine on a live lock: expected exit 2, got $locked_code"; }
grep -q 'HAPSIM-ENGINE-START-FAILED .*reason=instance-locked' "$tmp/locked.txt" \
    || fail "engine did not report reason=instance-locked"

# A control.sock path longer than sun_path must fail as socket-error, and the
# CLI must forward both the START-FAILED event and the exit event.
long=$tmp/socket-long/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
mkdir -p "$long"
set +e
"$cli" run com.example.app --headless --instance sock --data-root "$long" \
    --host "$host" --sysroot "$sysroot" --engine "$engine" >"$tmp/socket.txt" 2>&1
sock_code=$?
set -e
[ "$sock_code" -eq 2 ] || { cat "$tmp/socket.txt"; fail "long socket path: expected exit 2, got $sock_code"; }
grep -q 'HAPSIM-ENGINE-START-FAILED .*reason=socket-error' "$tmp/socket.txt" \
    || fail "engine did not report reason=socket-error"
grep -q 'HAPSIM-RUN exit status=2 instance=sock .* reason=socket-error' "$tmp/socket.txt" \
    || fail "the exit event did not forward reason=socket-error"

echo "== config-only/dry-run on a live instance"
# A live instance keeps its conf: config-only/dry-run print only, exit 0, and
# launch still refuses with exit 2.
cp "$live_dir/launcher.conf" "$tmp/conf-before-live"
flock "$live_dir/.lock" sleep 3 &
holder=$!
sleep 0.2
# shellcheck disable=SC2086
"$cli" run com.example.app --config-only $live >"$tmp/live-config.txt" 2>&1 \
    || fail "config-only on a live instance returned nonzero"
grep -q 'instance is running' "$tmp/live-config.txt" \
    || fail "config-only did not mark the live instance"
grep -q 'HAPSIM-CONFIG-OK .* not written (instance is running)' "$tmp/live-config.txt" \
    || fail "config-only did not say the conf was not written"
cmp -s "$live_dir/launcher.conf" "$tmp/conf-before-live" \
    || fail "config-only overwrote a live instance's launcher.conf"
# shellcheck disable=SC2086
"$cli" run com.example.app --config-only --json $live >"$tmp/live-config.json" 2>/dev/null \
    || fail "config-only --json on a live instance returned nonzero"
grep -q '"instanceRunning": true' "$tmp/live-config.json" \
    || fail "config-only --json did not report instanceRunning=true"
grep -q '"launcherConf": null' "$tmp/live-config.json" \
    || fail "config-only --json did not null launcherConf on a live instance"
# shellcheck disable=SC2086
"$cli" run com.example.app --dry-run $live >"$tmp/live-dry.txt" 2>&1 \
    || fail "dry-run on a live instance returned nonzero"
grep -q 'instance is running' "$tmp/live-dry.txt" || fail "dry-run did not mark the live instance"
grep -q 'var.H' "$tmp/live-dry.txt" || fail "dry-run did not print the un-written conf"
cmp -s "$live_dir/launcher.conf" "$tmp/conf-before-live" \
    || fail "dry-run overwrote a live instance's launcher.conf"
set +e
# shellcheck disable=SC2086
"$cli" run com.example.app $live >/dev/null 2>&1
live_launch_code=$?
set -e
wait "$holder"
[ "$live_launch_code" -eq 2 ] || fail "launch on a live instance: expected exit 2, got $live_launch_code"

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

echo "== exit 3 (ArkTS runtime init)"
# Exit 3 is the ArkTS runtime-init diagnostic subcode (missing JSNApi symbols or
# a NULL CreateJSVM).  The host engine is built without ArkVM, so it cannot
# reach those paths; a fake engine emits the exact fd 3 status and
# START-FAILED event the OHOS build emits there and exits 3.  This proves the
# CLI forwards the code and reason unchanged instead of folding them into 2.
for reason in symbols jsvm-create; do
    fake3=$tmp/engine-$reason
    cat >"$fake3" <<EOF
#!/bin/sh
printf 'status runtime=arkvm appStarted=false bootstrapOnly=false reason=$reason\n' >&3
printf 'HAPSIM-ENGINE-START-FAILED runtime=arkvm appStarted=false bootstrapOnly=false reason=$reason\n'
exit 3
EOF
    chmod +x "$fake3"
    set +e
    "$cli" run com.example.app --headless --instance "exit3-$reason" --data-root "$data" \
        --host "$host" --sysroot "$sysroot" --engine "$fake3" >"$tmp/exit3-$reason.txt" 2>&1
    exit3_code=$?
    set -e
    [ "$exit3_code" -eq 3 ] \
        || { cat "$tmp/exit3-$reason.txt"; fail "exit 3 ($reason): expected 3, got $exit3_code"; }
    grep -q "HAPSIM-RUN exit status=3 instance=exit3-$reason .*runtime=arkvm appStarted=false bootstrapOnly=false reason=$reason" \
        "$tmp/exit3-$reason.txt" \
        || fail "exit 3 ($reason): CLI did not forward runtime/status/reason"
    grep -q "HAPSIM-ENGINE-START-FAILED .*reason=$reason" "$tmp/exit3-$reason.txt" \
        || fail "exit 3 ($reason): START-FAILED event was not teed"
done
# The JSON contract carries the same exit code and reason.
set +e
"$cli" run com.example.app --headless --instance exit3-json --data-root "$data" \
    --host "$host" --sysroot "$sysroot" --engine "$tmp/engine-symbols" --json \
    >"$tmp/exit3.json" 2>"$tmp/exit3.err"
exit3_json_code=$?
set -e
[ "$exit3_json_code" -eq 3 ] || { cat "$tmp/exit3.err"; fail "exit 3 --json: expected 3, got $exit3_json_code"; }
grep -q '"exitCode": 3' "$tmp/exit3.json" || fail "exit 3 --json: exitCode is not 3"
grep -q '"failureReason": "symbols"' "$tmp/exit3.json" \
    || fail "exit 3 --json: failureReason is not symbols"
grep -q '"runtime": "arkvm"' "$tmp/exit3.json" || fail "exit 3 --json: runtime is not arkvm"

echo "== grandchild holding stdout"
# The engine writes its status on fd 3 and sets FD_CLOEXEC, so a grandchild
# that keeps stdout open must neither add seconds nor blank the fields.
hold=$tmp/hold-engine
cat >"$hold" <<'EOF'
#!/bin/sh
printf 'status runtime=stub appStarted=false bootstrapOnly=true reason=runtime-stub\n' >&3
sleep 2 3>&- &
printf 'HAPSIM-ENGINE-START-FAILED runtime=stub appStarted=false bootstrapOnly=true reason=runtime-stub\n'
exit 2
EOF
chmod +x "$hold"
start=$(date +%s)
set +e
# shellcheck disable=SC2086
"$cli" run com.example.app --headless --instance hold --data-root "$data" \
    --host "$host" --sysroot "$sysroot" --engine "$hold" >"$tmp/hold.txt" 2>&1
hold_code=$?
set -e
elapsed=$(( $(date +%s) - start ))
[ "$hold_code" -eq 2 ] || { cat "$tmp/hold.txt"; fail "grandchild: expected exit 2, got $hold_code"; }
[ "$elapsed" -le 1 ] || fail "grandchild holding stdout stalled the CLI for ${elapsed}s"
grep -q 'HAPSIM-RUN exit status=2 instance=hold .*runtime=stub appStarted=false' "$tmp/hold.txt" \
    || fail "grandchild holding stdout blanked the runtime fields"

echo "== spoofed runtime token"
# App output is never scanned: only lines whose first token is HAPSIM-ENGINE-
# count, and their runtime must be one the engine contract allows.
spoof=$tmp/spoof-engine
cat >"$spoof" <<'EOF'
#!/bin/sh
printf 'HAPSIM-ENGINE-START-FAILED runtime=stub appStarted=false bootstrapOnly=true reason=runtime-stub\n'
printf 'runtime=evil appStarted=true bootstrapOnly=false\n'
exit 2
EOF
chmod +x "$spoof"
set +e
# shellcheck disable=SC2086
"$cli" run com.example.app --headless --instance spoof --data-root "$data" \
    --host "$host" --sysroot "$sysroot" --engine "$spoof" >"$tmp/spoof.txt" 2>&1
spoof_code=$?
set -e
[ "$spoof_code" -eq 2 ] || { cat "$tmp/spoof.txt"; fail "spoof: expected exit 2, got $spoof_code"; }
grep -q 'HAPSIM-RUN exit status=2 instance=spoof .*runtime=stub appStarted=false' "$tmp/spoof.txt" \
    || fail "spoofed runtime=evil changed the reported runtime"

echo "== instances / path / lock liveness"
# A lock file with no holder is stale: it must not read as running.
mkdir -p "$data/run/stale"
printf '4242\n' >"$data/run/stale/.lock"
HAPSIM_HOME=$data "$cli" instances >"$tmp/instances.txt" || fail "instances failed"
grep -q '^live' "$tmp/instances.txt" || fail "instances did not list live"
[ "$(awk '$1 == "stale" { print $2 }' "$tmp/instances.txt")" = no ] \
    || fail "a stale lock file read as running"
[ "$(awk '$1 == "live" { print $2 }' "$tmp/instances.txt")" = no ] \
    || fail "an unlocked instance read as running"
# A real flock holder is live, detected from the lock alone (control.sock is
# stale here and is never probed).
flock "$live_dir/.lock" sleep 3 &
holder=$!
sleep 0.2
HAPSIM_HOME=$data "$cli" instances >"$tmp/instances-live.txt" || fail "instances failed"
[ "$(awk '$1 == "live" { print $2 }' "$tmp/instances-live.txt")" = yes ] \
    || fail "the flock holder was not detected as running"
# Repeated probes against a live instance must not hang.
start=$(date +%s)
i=0
while [ "$i" -lt 30 ]; do
    HAPSIM_HOME=$data "$cli" instances --json >/dev/null || fail "instances --json failed"
    i=$((i + 1))
done
elapsed=$(( $(date +%s) - start ))
[ "$elapsed" -le 3 ] || fail "30 instances probes took ${elapsed}s (lock probe is blocking?)"
HAPSIM_HOME=$data "$cli" instances --json | grep -q '"running": true' \
    || fail "instances --json did not report the lock holder"
wait "$holder"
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
grep -q '"bootstrapOnly": false' "$tmp/launch.json" || fail "json bootstrapOnly is missing"
grep -q '"instanceRunning": false' "$tmp/launch.json" || fail "json instanceRunning is missing"
grep -q '"failureReason": "runtime-stub"' "$tmp/launch.json" || fail "json failureReason is missing"
grep -q '"engineStdout": "HAPSIM-ENGINE-START-FAILED' "$tmp/launch.json" \
    || fail "json engineStdout does not carry the failure event"
grep -q '"schemaVersion": 1' "$tmp/launch.json" || fail "json schemaVersion missing"
grep -q 'HAPSIM-RUN exit status=2 instance=live .*bootstrapOnly=false reason=runtime-stub' "$tmp/launch.err" \
    || fail "--json did not emit bootstrapOnly/reason in the exit event on stderr"

echo "== conf value escaping"
# A newline in a user-controlled value must not become a second conf line.
hostile_bundle=$(printf 'com.example.app\nparam const.hapsim.injected=1')
"$cli" run "$hostile_bundle" --config-only --instance hostile \
    --data-root "$data" --host "$host" --sysroot "$sysroot" >"$tmp/hostile.txt" \
    || fail "hostile bundle --config-only failed"
hostile_conf=$(sed -n 's/^HAPSIM-CONFIG-OK //p' "$tmp/hostile.txt")
if grep -qx 'param const.hapsim.injected=1' "$hostile_conf"; then
    fail "a hostile bundle value injected a conf line"
fi
grep -q 'com.example.app\\nparam const.hapsim.injected=1' "$hostile_conf" \
    || fail "the hostile value was not escaped visibly"

echo "== failures"
expect_exit_2() {
    set +e
    "$@" >/dev/null 2>&1
    status=$?
    set -e
    [ "$status" -eq 2 ] || fail "expected exit 2, got $status: $*"
}
expect_json_error() {
    want_code=$1
    shift
    set +e
    "$@" >"$tmp/error.json" 2>"$tmp/error.err"
    error_status=$?
    set -e
    [ "$error_status" -eq 2 ] || fail "expected exit 2, got $error_status: $*"
    grep -q '"schemaVersion": 1' "$tmp/error.json" || fail "error JSON has no schemaVersion: $*"
    grep -q '"error"' "$tmp/error.json" || fail "error JSON has no error object: $*"
    grep -q "\"code\": \"$want_code\"" "$tmp/error.json" \
        || fail "error JSON code is not '$want_code': $*"
    grep -q '"message"' "$tmp/error.json" || fail "error JSON has no message: $*"
    grep -q '^hapsim: ' "$tmp/error.err" || fail "human error missing from stderr: $*"
}
expect_exit_2 "$cli" run com.example.app
expect_exit_2 "$cli" run --config-only
expect_exit_2 "$cli" run com.example.app --config-only --dry-run
# shellcheck disable=SC2086
expect_exit_2 "$cli" run com.example.app --dry-run --profile nope $common
expect_exit_2 "$cli" run com.example.app --dry-run --instance ../escape \
    --data-root "$data" --host "$host" --sysroot "$sysroot"
expect_exit_2 "$cli" run com.example.app --dry-run --renderer vulkan
set +e
"$cli" run com.example.app --dry-run --audio host >"$tmp/audio.txt" 2>&1
audio_code=$?
set -e
[ "$audio_code" -eq 2 ] || fail "--audio host: expected exit 2, got $audio_code"
grep -q 'HAPSIM-UNIMPL audio-host' "$tmp/audio.txt" \
    || fail "--audio host did not print HAPSIM-UNIMPL audio-host"
expect_exit_2 "$cli" frobnicate
# shellcheck disable=SC2086
expect_exit_2 "$cli" run com.example.app --instance no-engine $common --engine "$tmp/missing-engine"
# --json failures use the same one-document contract on stdout, with the
# human text still on stderr.
# shellcheck disable=SC2086
expect_json_error profile "$cli" run com.example.app --dry-run --json --profile nope $common
# shellcheck disable=SC2086
expect_json_error unsupported "$cli" run com.example.app --dry-run --json --renderer gpu $common
# shellcheck disable=SC2086
expect_json_error usage "$cli" run com.example.app --dry-run --json --nope $common
expect_json_error usage "$cli" frobnicate --json
# P4-A: --hap now preflights metadata (never installs).  A missing file is
# hap-missing in both invocation forms, and neither creates the data root.
set +e
# shellcheck disable=SC2086
"$cli" run com.example.app --dry-run --hap "$tmp/none.hap" $common >"$tmp/hap.txt" 2>&1
hap_code=$?
set -e
[ "$hap_code" -eq 2 ] || fail "--hap: expected exit 2, got $hap_code"
grep -q 'reason=hap-missing' "$tmp/hap.txt" || fail "--hap did not report hap-missing"
set +e
"$cli" "$tmp/none.hap" >"$tmp/hap-hint.txt" 2>&1
hint_code=$?
set -e
[ "$hint_code" -eq 2 ] || fail "top-level .hap preflight: expected exit 2, got $hint_code"
grep -q 'reason=hap-missing' "$tmp/hap-hint.txt" \
    || fail "top-level .hap preflight did not report hap-missing"

echo "== failure reason / fd3 status"
# Every hapsim_die path is a structured failure: conf error -> exit 2,
# START-FAILED reason=config-error, and bootstrapOnly=false (no bootstrap ran).
bad_conf=$tmp/bad.conf
grep -v '^main_function' "$conf" >"$bad_conf"
mkfifo "$tmp/status.fifo"
cat "$tmp/status.fifo" >"$tmp/status.line" &
reader=$!
set +e
"$engine" "$bad_conf" --check >"$tmp/bad-engine.txt" 2>&1 3>"$tmp/status.fifo"
bad_code=$?
set -e
wait "$reader"
[ "$bad_code" -eq 2 ] || { cat "$tmp/bad-engine.txt"; fail "conf error: expected exit 2, got $bad_code"; }
grep -q 'HAPSIM-ENGINE-START-FAILED runtime=none appStarted=false bootstrapOnly=false reason=config-error' \
    "$tmp/bad-engine.txt" || fail "conf error did not emit START-FAILED reason=config-error"
grep -q 'status runtime=none appStarted=false bootstrapOnly=false reason=config-error' \
    "$tmp/status.line" || fail "conf error did not write the fd3 status line"
# Usage errors use their own token and are still structured.
set +e
"$engine" >"$tmp/usage.txt" 2>&1
usage_code=$?
set -e
[ "$usage_code" -eq 2 ] || fail "usage error: expected exit 2, got $usage_code"
grep -q 'HAPSIM-ENGINE-START-FAILED runtime=none appStarted=false bootstrapOnly=false reason=usage-error' \
    "$tmp/usage.txt" || fail "usage error did not emit START-FAILED reason=usage-error"

echo "== removed watchdog surface"
# HISTORICAL-REMOVED: the UI-watchdog option/key was deleted in batch B (exit 3
# is an ArkTS runtime-init failure).  p1.sh and *.md are exempt because this note
# and the docs (batch C) live there; the code surface must be clean.
set +e
grep -rni --exclude-dir=target --exclude-dir=out --exclude=p1.sh --exclude='*.md' 'anr' \
    "$root/crates" "$root/native" "$root/tests" >"$tmp/anr.txt" 2>/dev/null
anr_grep=$?
set -e
if [ "$anr_grep" -ne 1 ]; then
    cat "$tmp/anr.txt" >&2
    fail "the removed watchdog surface is still present (grep status $anr_grep)"
fi

echo "P1-INTEGRATION-OK"
