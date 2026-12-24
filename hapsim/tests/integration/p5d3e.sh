#!/bin/sh
# P5-D3e: `hapsim run --via-emulator` orchestration, hard gate (fake hdc).
#
# The emulator path is exercised with a fake `hdc` script created in the test
# tmpdir and passed with --hdc, so this gate never needs a real emulator, a
# network or KVM.  It covers:
#   * the success flow and event order START -> INSTALL -> LAUNCH -> COLLECT,
#     one pure-JSON stdout document (schemaVersion 1, hashes, appStarted),
#     0600 files in a 0700 directory, exit 0;
#   * device selection: zero targets, multiple targets, an explicit
#     --device-id, and hostile bundle/ability rejected before hdc runs;
#   * --hilog-tag: the default tag and an explicit tag reach argv/evidence/JSON,
#     and hostile/empty tags are usage errors before hdc runs;
#   * install/launch/collect failures with typed reasons and no later step
#     (proved by the fake's argv log), and all-or-nothing evidence cleanup;
#   * evidence-dir containment (relative and absolute escapes, symlinked dir);
#   * flag exclusivity in both directions and byte-identical golden output for
#     the engine path when --via-emulator is off;
#   * sanitized event values and permissions under umask 000.
#
# It is wired into run-all.sh as a hard gate.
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
        echo "p5d3e: cargo not found" >&2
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
golden="$root/tests/integration/golden"
[ -d "$golden" ] || fail "missing $golden"

tmp=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p5d3e.XXXXXX")
# Unique per run, so two concurrent gates never delete each other's data and
# TMPDIR is honoured.  The golden snapshots embed the historical literal path;
# check_golden rewrites the actual prefix back to it before comparing.
golden_root=$(mktemp -d "${TMPDIR:-/tmp}/hapsim-p5d3e-golden.XXXXXX")
golden_literal=/tmp/hapsim-p5d3e-golden
cleanup() {
    rm -rf "$tmp"
    rm -rf "$golden_root"
}
trap 'cleanup' EXIT
trap 'cleanup; exit 130' INT
trap 'cleanup; exit 143' TERM HUP

# ---------------------------------------------------------------------------
# fake hdc: behavior switched by FAKE_HDC_MODE; argv is logged one per line
# ---------------------------------------------------------------------------
fake="$tmp/hdc"
cat >"$fake" <<'FAKE'
#!/bin/sh
log=${FAKE_HDC_LOG:?}
{
    echo CALL
    for arg in "$@"; do
        printf 'ARG %s\n' "$arg"
    done
} >>"$log"
mode=${FAKE_HDC_MODE:-ok}
case "$1" in
    list)
        cat "${FAKE_HDC_TARGETS:?}"
        exit 0
        ;;
    -t)
        shift # -t
        shift # device id (deliberately not validated by the fake)
        case "$1" in
            install)
                case "$mode" in
                    install-rc) exit 1 ;;
                    install-nomarker) echo "some other output"; exit 0 ;;
                esac
                echo "install bundle successfully."
                exit 0
                ;;
            shell)
                shell_cmd=$2
                case "$shell_cmd" in
                    "aa start"*)
                        case "$mode" in
                            launch-rc) exit 1 ;;
                            launch-nomarker) echo "not started"; exit 0 ;;
                        esac
                        echo "start ability successfully."
                        exit 0
                        ;;
                    snapshot_display*)
                        [ "$mode" = shot-rc ] && exit 1
                        echo "success: snapshot display"
                        exit 0
                        ;;
                    uitest*)
                        [ "$mode" = uitree-rc ] && exit 1
                        echo "DumpLayout saved to /data/local/tmp/x.json"
                        # The readiness probe echoes the dump. The real shape
                        # is a hollow top-level node (type "") whose first
                        # child is the typed `root`; `ready-missing` models a
                        # hollow dump (no matching window) and must not count
                        # as ready. The tree deliberately omits the bundle
                        # string: readiness must not depend on the framework's
                        # `bundleName` echo (mutation lock for the old
                        # bundle-substring probe).
                        if [ "$mode" = ready-missing ]; then
                            printf '{"attributes":{"type":""},"children":[]}\n'
                        else
                            printf '{"attributes":{"type":""},"children":[{"attributes":{"type":"root"},"children":[{"attributes":{"type":"Text"},"children":[]}]}]}\n'
                        fi
                        exit 0
                        ;;
                    hilog*)
                        [ "$mode" = hilog-empty ] && exit 0
                        tag=${shell_cmd#hilog -x -T }
                        printf '12-24 00:00:00.000 1 1 I A0f001/%s: %s_MARK\n' "$tag" "$tag"
                        exit 0
                        ;;
                    rm*) exit 0 ;;
                esac
                exit 0
                ;;
            file)
                guest=$3
                local_path=$4
                case "$guest" in
                    *.png)
                        if [ "$mode" = shot-badpng ]; then
                            printf 'not a png' >"$local_path"
                        else
                            printf '\211PNG\r\n\032\nfake-png-body' >"$local_path"
                        fi
                        ;;
                    *.json)
                        if [ "$mode" = uitree-invalid ]; then
                            printf '{not json' >"$local_path"
                        else
                            printf '{"node_count":1}\n' >"$local_path"
                        fi
                        ;;
                esac
                exit 0
                ;;
        esac
        ;;
esac
exit 0
FAKE
chmod +x "$fake"
printf '[Empty]\n' >"$tmp/targets-zero"
printf 'emulator-5556\n' >"$tmp/targets-one"
printf '127.0.0.1:5555\nemulator-5556\n' >"$tmp/targets-two"
printf 'evil device\n' >"$tmp/targets-hostile"

rc=0
invoke() {
    mode=$1
    targets=$2
    shift 2
    : >"$tmp/log"
    set +e
    env FAKE_HDC_LOG="$tmp/log" FAKE_HDC_TARGETS="$targets" FAKE_HDC_MODE="$mode" \
        HAPSIM_EMU_SETTLE_MS=0 HAPSIM_EMU_READY_MS=0 "$cli_bin" "$@" >"$tmp/out.json" 2>"$tmp/err.log"
    rc=$?
    set -e
}

run_emu() {
    mode=$1
    targets=$2
    data=$3
    shift 3
    invoke "$mode" "$targets" run com.example.app --hap "$hap" --via-emulator \
        --hdc "$fake" --data-root "$data" --instance t \
        --profile "$root/config/profiles/phone.json" "$@"
}

new_data() {
    dir=$tmp/data-$1
    rm -rf "$dir"
    mkdir -p "$dir"
    printf '%s\n' "$dir"
}

json_get() {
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

json_lacks() {
    python3 -I -c '
import json, sys
value = json.load(open(sys.argv[1]))
for key in sys.argv[2].split("."):
    if not isinstance(value, dict) or key not in value:
        raise SystemExit(0)
    value = value[key]
raise SystemExit(1)
' "$1" "$2"
}

expect_reason() {
    want_reason=$1
    want_rc=$2
    [ "$rc" -eq "$want_rc" ] || fail "expected exit $want_rc, got $rc ($(cat "$tmp/err.log"))"
    [ "$(json_get "$tmp/out.json" failureReason)" = "$want_reason" ] \
        || fail "expected failureReason=$want_reason, got $(cat "$tmp/out.json")"
    detail=$(json_get "$tmp/out.json" failureDetail 2>/dev/null || true)
    [ -n "$detail" ] && [ "$detail" != null ] \
        || fail "failure document has no non-empty failureDetail"
    [ "$(json_get "$tmp/out.json" appStarted)" = false ] \
        || fail "a failed run claimed appStarted=true"
    [ "$(json_get "$tmp/out.json" evidence)" = "{}" ] \
        || fail "a failed run claimed evidence"
}

ordered() {
    file=$1
    shift
    prev=0
    for needle in "$@"; do
        n=$(grep -n "$needle" "$file" | head -n 1 | cut -d: -f1)
        [ -n "$n" ] || fail "$file: missing '$needle' (order check)"
        [ "$n" -gt "$prev" ] || fail "$file: '$needle' is out of order"
        prev=$n
    done
}

calls_of() {
    grep -c '^CALL$' "$tmp/log" 2>/dev/null || true
}

has_shell_call() {
    grep -q "^ARG $1" "$tmp/log" 2>/dev/null
}

# ---------------------------------------------------------------------------
# 1. success flow
# ---------------------------------------------------------------------------
echo "== success: events, JSON document, hashes and permissions"
data=$(new_data success)
run_emu ok "$tmp/targets-one" "$data"
[ "$rc" -eq 0 ] || fail "success flow exited $rc ($(cat "$tmp/err.log"))"
[ "$(json_get "$tmp/out.json" schemaVersion)" = 1 ] || fail "schemaVersion != 1"
[ "$(json_get "$tmp/out.json" viaEmulator)" = true ] || fail "viaEmulator != true"
[ "$(json_get "$tmp/out.json" appStarted)" = true ] || fail "appStarted != true"
[ "$(json_get "$tmp/out.json" exitCode)" = 0 ] || fail "exitCode != 0"
[ "$(json_get "$tmp/out.json" bundle)" = com.example.app ] || fail "bundle is wrong"
[ "$(json_get "$tmp/out.json" module)" = entry ] || fail "module is wrong"
[ "$(json_get "$tmp/out.json" ability)" = EntryAbility ] || fail "ability is wrong"
[ "$(json_get "$tmp/out.json" device)" = emulator-5556 ] || fail "device is wrong"
[ "$(json_get "$tmp/out.json" hapSha256)" = "$(sha256sum "$hap" | cut -d' ' -f1)" ] \
    || fail "hapSha256 is wrong"
json_lacks "$tmp/out.json" failureReason || fail "a success carried failureReason"
json_lacks "$tmp/out.json" failureDetail || fail "a success carried failureDetail"
grep -q 'HAPSIM-EMU' "$tmp/out.json" && fail "stdout contains an event line"
ordered "$tmp/err.log" \
    'HAPSIM-EMU-START ' \
    'HAPSIM-EMU-INSTALL ok ' \
    'HAPSIM-EMU-LAUNCH ok ' \
    'HAPSIM-EMU-COLLECT ok '
grep -q '^HAPSIM-EMU-COLLECT ok .*files=screenshot,uitree,hilog$' "$tmp/err.log" \
    || fail "COLLECT event does not name the three files"

evidence_dir=$(json_get "$tmp/out.json" evidenceDir)
[ "$evidence_dir" = "$data/run/t/evidence" ] || fail "evidenceDir is wrong: $evidence_dir"
[ "$(stat -c '%a' "$evidence_dir")" = 700 ] || fail "evidence dir is not 0700"
for name in screenshot uitree hilog; do
    path=$(json_get "$tmp/out.json" "evidence.$name.path")
    [ -f "$path" ] || fail "missing evidence file $name: $path"
    [ "$(stat -c '%a' "$path")" = 600 ] || fail "$path is not 0600"
    [ "$(json_get "$tmp/out.json" "evidence.$name.sha256")" = "$(sha256sum "$path" | cut -d' ' -f1)" ] \
        || fail "$name sha256 does not match the file"
done
[ "$(od -An -tx1 -N8 "$evidence_dir/screenshot.png" | tr -d ' \n')" = 89504e470d0a1a0a ] \
    || fail "screenshot is not a PNG"
[ "$(json_get "$tmp/out.json" hilogLines)" = 1 ] || fail "hilogLines != 1"
[ "$(json_get "$tmp/out.json" hilogTag)" = HAPSIM_O4 ] || fail "hilogTag is not the default"
grep -qx 'ARG hilog -x -T HAPSIM_O4' "$tmp/log" \
    || fail "the default hilog tag did not reach hdc"
printf '12-24 00:00:00.000 1 1 I A0f001/HAPSIM_O4: HAPSIM_O4_MARK\n' >"$tmp/expected-hilog.txt"
cmp -s "$tmp/expected-hilog.txt" "$evidence_dir/hilog.txt" \
    || fail "hilog.txt is not the default tag's captured output"

# The fake recorded argv arrays, not a host shell string.
grep -qx 'ARG emulator-5556' "$tmp/log" || fail "install/launch did not use -t emulator-5556"
grep -qx 'ARG aa start -a EntryAbility -b com.example.app' "$tmp/log" \
    || fail "the launch argument is not the token-built string"
grep -qx 'ARG aa force-stop com.example.app' "$tmp/log" \
    || fail "the launch did not cold-start the target bundle"
grep -qx 'ARG uitest dumpLayout -p /data/local/tmp/hapsim-emu-ready.json -b com.example.app -m false; cat /data/local/tmp/hapsim-emu-ready.json' "$tmp/log" \
    || fail "the readiness probe is not the fixed-path token-built string"
grep -qx "ARG $hap" "$tmp/log" || fail "install did not pass the HAP path as one argument"

# ---------------------------------------------------------------------------
# 1b. --hilog-tag: explicit tag reaches argv, evidence and JSON
# ---------------------------------------------------------------------------
echo "== --hilog-tag: explicit tag replaces the default"
data=$(new_data hilog-tag)
run_emu ok "$tmp/targets-one" "$data" --hilog-tag HAPSIM_P6
[ "$rc" -eq 0 ] || fail "explicit --hilog-tag exited $rc ($(cat "$tmp/err.log"))"
[ "$(json_get "$tmp/out.json" hilogTag)" = HAPSIM_P6 ] \
    || fail "hilogTag is not the explicit tag"
[ "$(json_get "$tmp/out.json" hilogLines)" = 1 ] || fail "explicit-tag hilogLines != 1"
grep -qx 'ARG hilog -x -T HAPSIM_P6' "$tmp/log" \
    || fail "the explicit tag did not reach hdc"
grep -qx 'ARG hilog -x -T HAPSIM_O4' "$tmp/log" \
    && fail "the default tag was used despite --hilog-tag" || true
log_path=$data/run/t/evidence/hilog.txt
printf '12-24 00:00:00.000 1 1 I A0f001/HAPSIM_P6: HAPSIM_P6_MARK\n' >"$tmp/expected-hilog-tag.txt"
cmp -s "$tmp/expected-hilog-tag.txt" "$log_path" \
    || fail "hilog.txt is not the explicit tag's captured output"
[ "$(json_get "$tmp/out.json" evidence.hilog.sha256)" = "$(sha256sum "$log_path" | cut -d' ' -f1)" ] \
    || fail "explicit-tag hilog sha256 does not match the file"
[ "$(json_get "$tmp/out.json" evidence.hilog.path)" = "$log_path" ] \
    || fail "explicit-tag hilog path is wrong"

# A tag is a shell-safe token: the charset is checked before any HAP read or
# hdc call, and the error names both flags.
echo "== --hilog-tag: hostile and empty tags are usage errors before hdc"
n=0
for bad in 'evil tag' 'x;id' '$(id)' '' '-r'; do
    n=$((n + 1))
    data=$(new_data "hilog-bad$n")
    invoke ok "$tmp/targets-one" run com.example.app --hap "$hap" --via-emulator \
        --hdc "$fake" --data-root "$data" --instance t \
        --hilog-tag "$bad" \
        --profile "$root/config/profiles/phone.json"
    [ "$rc" -eq 2 ] || fail "hostile tag '$bad' exited $rc, expected 2"
    grep -q -- '--hilog-tag' "$tmp/err.log" \
        || fail "hostile tag '$bad' error did not name --hilog-tag"
    grep -q -- '--via-emulator' "$tmp/err.log" \
        || fail "hostile tag '$bad' error did not name --via-emulator"
    [ "$(calls_of)" -eq 0 ] || fail "hdc ran for hostile tag '$bad'"
    [ -e "$data/run" ] && fail "hostile tag '$bad' created a run/ tree" || true
    [ -s "$tmp/out.json" ] && fail "hostile tag '$bad' wrote a stdout document" || true
done
# The inline empty form is rejected the same way.
data=$(new_data hilog-empty-inline)
invoke ok "$tmp/targets-one" run com.example.app --hap "$hap" --via-emulator \
    --hdc "$fake" --data-root "$data" --instance t --hilog-tag= \
    --profile "$root/config/profiles/phone.json"
[ "$rc" -eq 2 ] || fail "--hilog-tag= exited $rc, expected 2"
grep -q -- '--hilog-tag' "$tmp/err.log" || fail "--hilog-tag= error did not name --hilog-tag"
[ "$(calls_of)" -eq 0 ] || fail "hdc ran for --hilog-tag="

# ---------------------------------------------------------------------------
# 2. device selection and hostile tokens
# ---------------------------------------------------------------------------
echo "== device selection: zero, ambiguous, explicit id, hostile tokens"
data=$(new_data zero)
run_emu ok "$tmp/targets-zero" "$data"
expect_reason emulator-not-running 1

data=$(new_data multi)
run_emu ok "$tmp/targets-two" "$data"
expect_reason device-ambiguous 1

data=$(new_data picked)
run_emu ok "$tmp/targets-two" "$data" --device-id emulator-5556
[ "$rc" -eq 0 ] || fail "explicit --device-id exited $rc ($(cat "$tmp/err.log"))"
[ "$(json_get "$tmp/out.json" device)" = emulator-5556 ] || fail "explicit device is wrong"
grep -qx 'ARG 127.0.0.1:5555' "$tmp/log" && fail "the other target was used"

data=$(new_data absent)
run_emu ok "$tmp/targets-two" "$data" --device-id not-connected
expect_reason device-ambiguous 1

# --device-id is validated by its own charset rule before any HAP read/hdc
# call; the usage error must name the flag and the path.
data=$(new_data device-id-token)
invoke ok "$tmp/targets-one" run com.example.app --hap "$hap" --via-emulator \
    --hdc "$fake" --data-root "$data" --instance t \
    --device-id 'evil device;$(id)' \
    --profile "$root/config/profiles/phone.json"
[ "$rc" -eq 2 ] || fail "hostile --device-id exited $rc, expected 2"
grep -q -- '--device-id' "$tmp/err.log" || fail "hostile --device-id error did not name --device-id"
grep -q -- '--via-emulator' "$tmp/err.log" || fail "hostile --device-id error did not name --via-emulator"
[ "$(calls_of)" -eq 0 ] || fail "hdc ran for a hostile --device-id"
[ -s "$tmp/out.json" ] && fail "a hostile --device-id wrote a stdout document"

# A hostile bundle/ability is rejected before any HAP read or hdc call.
data=$(new_data hostile)
invoke ok "$tmp/targets-one" run 'com.example;$(id)' --hap "$hap" --via-emulator \
    --hdc "$fake" --data-root "$data" --instance t \
    --profile "$root/config/profiles/phone.json"
[ "$rc" -eq 2 ] || fail "hostile bundle exited $rc, expected 2"
grep -q -- '--via-emulator' "$tmp/err.log" || fail "hostile-bundle error did not name --via-emulator"
[ "$(calls_of)" -eq 0 ] || fail "hdc ran for a hostile bundle"
[ -s "$tmp/out.json" ] && fail "a usage error wrote a stdout document"

invoke ok "$tmp/targets-one" run com.example.app --hap "$hap" --via-emulator \
    --hdc "$fake" --data-root "$data" --instance t --ability '$(id)' \
    --profile "$root/config/profiles/phone.json"
[ "$rc" -eq 2 ] || fail "hostile ability exited $rc, expected 2"
[ "$(calls_of)" -eq 0 ] || fail "hdc ran for a hostile ability"

# A device id with a space can only come from the device; the event must keep
# one token and must not forge appStarted.
data=$(new_data hostile-device)
run_emu ok "$tmp/targets-hostile" "$data"
[ "$rc" -eq 0 ] || fail "hostile device id exited $rc ($(cat "$tmp/err.log"))"
grep -q '^HAPSIM-EMU-START hap=.* device=evil_device$' "$tmp/err.log" \
    || fail "the hostile device id was not sanitized: $(grep HAPSIM-EMU-START "$tmp/err.log")"
grep -q 'HAPSIM-EMU-START .*appStarted' "$tmp/err.log" \
    && fail "a device id forged an appStarted field"

# ---------------------------------------------------------------------------
# 3. install failures (rc and marker), no launch
# ---------------------------------------------------------------------------
echo "== install failures: rc!=0 and rc=0 without the marker"
data=$(new_data install-rc)
run_emu install-rc "$tmp/targets-one" "$data"
expect_reason install-failed 1
has_shell_call 'aa start' && fail "launch ran after an install failure" || true

data=$(new_data install-nomarker)
run_emu install-nomarker "$tmp/targets-one" "$data"
expect_reason install-failed 1
has_shell_call 'aa start' && fail "launch ran after a marker-less install" || true

# ---------------------------------------------------------------------------
# 4. launch failure, no collection
# ---------------------------------------------------------------------------
echo "== launch failure: typed reason, no collect"
data=$(new_data launch)
run_emu launch-rc "$tmp/targets-one" "$data"
expect_reason launch-failed 1
grep -q '^ARG snapshot_display' "$tmp/log" && fail "collection ran after a launch failure" || true
# A non-zero `aa start` is a hard failure: exactly one attempt.
[ "$(grep -c '^ARG aa start' "$tmp/log" || true)" -eq 1 ] \
    || fail "a non-zero aa start was retried"

# rc=0 without the success marker is aa's stop/start race: bounded retries,
# then launch-failed, still without any collection.
data=$(new_data launch-nomarker)
run_emu launch-nomarker "$tmp/targets-one" "$data"
expect_reason launch-failed 1
[ "$(grep -c '^ARG aa start' "$tmp/log" || true)" -eq 3 ] \
    || fail "a marker-less aa start was not retried exactly three times"
grep -q '^ARG snapshot_display' "$tmp/log" && fail "collection ran after a marker-less launch" || true
[ -z "$(ls -A "$data/run/t/evidence" 2>/dev/null)" ] || fail "a launch failure left evidence"

# ---------------------------------------------------------------------------
# 5. collection failures: typed reason, all-or-nothing evidence
# ---------------------------------------------------------------------------
echo "== collect failures: snapshot rc, invalid UITree, invalid PNG"
data=$(new_data shot)
run_emu shot-rc "$tmp/targets-one" "$data"
expect_reason collect-failed 1
grep -q '^ARG uitest dumpLayout -p /data/local/tmp/hapsim-emu.json' "$tmp/log" \
    && fail "UITree collection ran after a screenshot failure" || true
[ -z "$(ls -A "$data/run/t/evidence" 2>/dev/null)" ] || fail "a failed collect left files"

# The app window is a precondition: when the probe never reports the bundle,
# collect fails without taking a screenshot or leaving evidence behind.
data=$(new_data ready)
run_emu ready-missing "$tmp/targets-one" "$data"
expect_reason collect-failed 1
grep -q '^HAPSIM-EMU-LAUNCH ok ' "$tmp/err.log" || fail "readiness ran before launch"
grep -q '^ARG snapshot_display' "$tmp/log" && fail "screenshot ran before the window was ready" || true
[ -z "$(ls -A "$data/run/t/evidence" 2>/dev/null)" ] \
    || fail "a failed readiness wait left evidence files"

data=$(new_data uitree)
run_emu uitree-invalid "$tmp/targets-one" "$data"
expect_reason collect-failed 1
[ -z "$(ls -A "$data/run/t/evidence" 2>/dev/null)" ] \
    || fail "an invalid UITree left claimed-good files"

data=$(new_data badpng)
run_emu shot-badpng "$tmp/targets-one" "$data"
expect_reason collect-failed 1
# A failure document still names the tag that was requested, even though no
# evidence is claimed.
[ "$(json_get "$tmp/out.json" hilogTag)" = HAPSIM_O4 ] \
    || fail "a collect-failed document lost the default hilogTag"
[ -z "$(ls -A "$data/run/t/evidence" 2>/dev/null)" ] \
    || fail "a non-PNG screenshot left claimed-good files"

# Empty hilog is allowed but recorded.
data=$(new_data hilog-empty)
run_emu hilog-empty "$tmp/targets-one" "$data"
[ "$rc" -eq 0 ] || fail "empty hilog exited $rc ($(cat "$tmp/err.log"))"
[ "$(json_get "$tmp/out.json" hilogLines)" = 0 ] || fail "hilogLines != 0"
[ -f "$data/run/t/evidence/hilog.txt" ] || fail "empty hilog was not recorded"

# ---------------------------------------------------------------------------
# 6. evidence-dir containment
# ---------------------------------------------------------------------------
echo "== evidence dir: relative and absolute escapes, symlinked dir"
data=$(new_data escape)
outside="$tmp/outside-evidence"
rm -rf "$outside"
run_emu ok "$tmp/targets-one" "$data" --evidence-dir ../x
expect_reason evidence-dir-invalid 2
[ -e "$data/run/x" ] && fail "a relative escape created $data/run/x" || true
[ "$(calls_of)" -eq 0 ] || fail "hdc ran before the evidence dir was rejected"

run_emu ok "$tmp/targets-one" "$data" --evidence-dir "$outside"
expect_reason evidence-dir-invalid 2
[ -e "$outside" ] && fail "an absolute escape created $outside" || true
[ "$(calls_of)" -eq 0 ] || fail "hdc ran before the evidence dir was rejected"

# A symlinked evidence dir is refused, and nothing is written through it.
mkdir -p "$data/run/t"
ln -s "$outside" "$data/run/t/evidence"
run_emu ok "$tmp/targets-one" "$data"
expect_reason evidence-dir-invalid 2
[ -e "$outside/screenshot.png" ] && fail "evidence was written through a symlink" || true
rm -f "$data/run/t/evidence"

# The default evidence dir still works after the refused cases.
run_emu ok "$tmp/targets-one" "$data"
[ "$rc" -eq 0 ] || fail "default evidence dir exited $rc ($(cat "$tmp/err.log"))"

# ---------------------------------------------------------------------------
# 7. flag exclusivity, both directions
# ---------------------------------------------------------------------------
echo "== flag exclusivity"
direct() {
    set +e
    "$cli_bin" "$@" >"$tmp/out.json" 2>"$tmp/err.log"
    rc=$?
    set -e
}

direct run com.example.app --hap "$hap" --via-emulator --with-arkui
[ "$rc" -eq 2 ] || fail "--with-arkui + --via-emulator exited $rc"
grep -q -- '--via-emulator' "$tmp/err.log" || fail "error did not name --via-emulator"
grep -q -- '--with-arkui' "$tmp/err.log" || fail "error did not name --with-arkui"

for flag in --with-wm --with-etsstdlib --config-only --dry-run; do
    direct run com.example.app --hap "$hap" --via-emulator "$flag"
    [ "$rc" -eq 2 ] || fail "$flag + --via-emulator exited $rc"
    grep -q -- '--via-emulator' "$tmp/err.log" || fail "$flag error did not name --via-emulator"
    grep -q -- "$flag" "$tmp/err.log" || fail "$flag error did not name $flag"
done
for spec in --frame-out=x --frame-size=32x32 --frame-format=png --frame-force --trace-sa=all; do
    direct run com.example.app --hap "$hap" --via-emulator "$spec"
    [ "$rc" -eq 2 ] || fail "$spec + --via-emulator exited $rc"
    flag=${spec%%=*}
    grep -q -- "$flag" "$tmp/err.log" || fail "$spec error did not name $flag"
done

for flag_and_value in '--emulator-dir:d' '--device-id:dev' '--hilog-tag:HAPSIM_P6' '--evidence-dir:ev' '--hdc:/bin/hdc'; do
    flag=${flag_and_value%%:*}
    value=${flag_and_value#*:}
    direct run com.example.app "$flag" "$value"
    [ "$rc" -eq 2 ] || fail "$flag without --via-emulator exited $rc"
    grep -q -- "$flag" "$tmp/err.log" || fail "$flag error did not name $flag"
    grep -q -- '--via-emulator' "$tmp/err.log" || fail "$flag error did not name --via-emulator"
done

direct run com.example.app --via-emulator
[ "$rc" -eq 2 ] || fail "--via-emulator without --hap exited $rc"
grep -q -- '--hap' "$tmp/err.log" || fail "missing --hap error did not name --hap"

# ---------------------------------------------------------------------------
# 8. off path: byte-identical golden output (pre-change binary snapshots)
# ---------------------------------------------------------------------------
echo "== off path: golden stdout/stderr/exit"
check_golden() {
    name=$1
    shift
    rm -rf "$golden_root"/data "$golden_root"/data2 "$golden_root"/data3 "$golden_root"/data4
    set +e
    "$cli_bin" "$@" >"$tmp/g.out" 2>"$tmp/g.err"
    grc=$?
    set -e
    # The snapshots carry the historical literal data-root; rewrite this run's
    # unique prefix back to it so the comparison is path-independent.
    sed "s|$golden_root|$golden_literal|g" "$tmp/g.out" >"$tmp/g.out.norm"
    sed "s|$golden_root|$golden_literal|g" "$tmp/g.err" >"$tmp/g.err.norm"
    if ! cmp -s "$tmp/g.out.norm" "$golden/$name.stdout"; then
        diff -u "$golden/$name.stdout" "$tmp/g.out.norm" | head -20 >&2 || true
        fail "$name stdout drifted"
    fi
    if ! cmp -s "$tmp/g.err.norm" "$golden/$name.stderr"; then
        diff -u "$golden/$name.stderr" "$tmp/g.err.norm" | head -20 >&2 || true
        fail "$name stderr drifted"
    fi
    [ "$grc" = "$(cat "$golden/$name.rc")" ] || fail "$name exit $grc drifted"
}

mkdir -p "$golden_root"
G=$golden_root
check_golden config-only run com.example.app --hap "$hap" --config-only \
    --data-root "$G/data" --instance golden --profile config/profiles/phone.json \
    --host "$G/host" --sysroot "$G/sysroot" --engine "$G/engine"
check_golden dry-run-json run com.example.app --hap "$hap" --dry-run --json \
    --data-root "$G/data2" --instance golden --profile config/profiles/phone.json \
    --host "$G/host" --sysroot "$G/sysroot" --engine "$G/engine"
check_golden dry-run-plan-json run com.example.app --dry-run --json \
    --data-root "$G/data3" --instance golden --profile config/profiles/phone.json \
    --host "$G/host" --sysroot "$G/sysroot" --engine "$G/engine"
check_golden launch run com.example.app \
    --data-root "$G/data4" --instance golden --profile config/profiles/phone.json \
    --host "$G/host" --sysroot "$G/sysroot" --engine /bin/true --timeout 2

# ---------------------------------------------------------------------------
# 9. permissions do not follow the umask
# ---------------------------------------------------------------------------
echo "== permissions under umask 000"
old_umask=$(umask)
umask 000
data=$(new_data umask)
run_emu ok "$tmp/targets-one" "$data"
umask "$old_umask"
[ "$rc" -eq 0 ] || fail "umask-000 run exited $rc ($(cat "$tmp/err.log"))"
[ "$(stat -c '%a' "$data/run/t/evidence")" = 700 ] || fail "umask 000 widened the evidence dir"
for name in screenshot.png uitree.json hilog.txt; do
    [ "$(stat -c '%a' "$data/run/t/evidence/$name")" = 600 ] \
        || fail "umask 000 widened $name"
done

echo "P5D3E-INTEGRATION-OK"
