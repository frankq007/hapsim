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
#   * P6-2B follow-up: a lone entry that declares an HSP dependency is
#     accepted at preflight (P6-2C: the caller owns the package list), but it
#     still fails closed at install when the device reports the missing HSP;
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
# P6-2C packages: one entry (declares the library dependency), two HSPs and
# role/bundle/token negatives.
hap_hsp="$root/tests/hap/multi-hsp.hsp"
hap_hsp2="$root/tests/hap/multi-hsp-2.hsp"
hap_other="$root/tests/hap/multi-hsp-other-bundle.hsp"
hap_bad_token="$root/tests/hap/multi-hsp-bad-token.hsp"
hap_entry="$root/tests/hap/multi-entry.hap"
hap_entry2="$root/tests/hap/multi-entry-2.hap"
for f in "$hap_hsp" "$hap_hsp2" "$hap_other" "$hap_bad_token" "$hap_entry" "$hap_entry2"; do
    [ -f "$f" ] || fail "missing $f"
done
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
                    multi-dep)
                        # Model the real package manager: an entry package
                        # whose HSP was not installed earlier fails, and hdc
                        # still exits 0.
                        case "$3" in
                            *.hsp) ;;
                            *)
                                grep -q '^ARG .*\.hsp$' "$log" || {
                                    echo "msg:error: failed to install bundle. code:9568305 error: Failed to install the HAP or HSP because the dependent module does not exist."
                                    exit 0
                                }
                                ;;
                        esac
                        ;;
                    multi-fail-second)
                        [ "$(grep -c '^ARG install$' "$log")" -eq 2 ] && {
                            echo "msg:error: second package install failed"
                            exit 0
                        }
                        ;;
                    multi-fail-third)
                        [ "$(grep -c '^ARG install$' "$log")" -eq 3 ] && {
                            echo "msg:error: third package install failed"
                            exit 0
                        }
                        ;;
                esac
                echo "install bundle successfully."
                exit 0
                ;;
            uninstall)
                echo "uninstall bundle successfully."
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
                    bm\ uninstall*)
                        echo "uninstall bundle successfully."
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
    if isinstance(value, list):
        value = value[int(key)]
    else:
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

json_len() {
    python3 -I -c '
import json, sys
value = json.load(open(sys.argv[1]))
for key in sys.argv[2].split("."):
    value = value[int(key)] if isinstance(value, list) else value[key]
print(len(value))
' "$1" "$2"
}

json_lacks() {
    python3 -I -c '
import json, sys
value = json.load(open(sys.argv[1]))
for key in sys.argv[2].split("."):
    if isinstance(value, list):
        value = value[int(key)]
    elif isinstance(value, dict) and key in value:
        value = value[key]
    else:
        raise SystemExit(0)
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

# The install file arguments in call order (only `hdc install -r FILE` uses -r).
install_paths() {
    awk '/^ARG -r$/ {want=1; next} want && /^ARG / {sub(/^ARG /, ""); print; want=0}' "$tmp/log"
}

run_emu_multi() {
    mode=$1
    targets=$2
    data=$3
    shift 3
    invoke "$mode" "$targets" run com.example.app --via-emulator --json \
        --hdc "$fake" --data-root "$data" --instance t \
        --profile "$root/config/profiles/phone.json" "$@"
}

# Line number of a rollback argv in the fake log (0 when absent).
log_line() {
    grep -n -- "$1" "$tmp/log" | head -n 1 | cut -d: -f1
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

# P6-2B follow-up: `--via-emulator` preflights in EmulatorPackage mode, so a
# lone entry that declares an HSP dependency is accepted at preflight.  The
# fail-closed point is the device install: the fake `multi-dep` mode models the
# package manager rejecting the missing HSP (rc=0, no success marker).  This
# case exists so deleting either the preflight mode split or the install
# marker check cannot leave the path silently green.
echo "== P6-2C: a lone dependency-declaring entry fails closed at install"
dep_hap="$root/tests/hap/module-dependency.hap"
[ -f "$dep_hap" ] || fail "missing $dep_hap"
data=$(new_data dep-single)
run_emu_multi multi-dep "$tmp/targets-one" "$data" --hap "$dep_hap"
expect_reason install-failed 1
[ "$(json_get "$tmp/out.json" packages.0.install)" = failed ] \
    || fail "the dependency-declaring entry did not report install=failed"
[ "$(grep -c '^ARG install$' "$tmp/log")" -eq 1 ] \
    || fail "install was not attempted exactly once"
has_shell_call 'aa start' && fail "launch ran after the dependency install failure" || true
[ -z "$(ls -A "$data/run/t/evidence" 2>/dev/null)" ] \
    || fail "a dependency install failure left evidence"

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

# ---------------------------------------------------------------------------
# 10. P6-2C repeated --hap (narrow HSP support)
# ---------------------------------------------------------------------------
echo "== P6-2C: a single --hap success has no rollback path"
data=$(new_data p6-single-no-rollback)
run_emu ok "$tmp/targets-one" "$data"
[ "$rc" -eq 0 ] || fail "single-package success exited $rc ($(cat "$tmp/err.log"))"
[ "$(json_len "$tmp/out.json" packages)" -eq 1 ] || fail "single --hap packages is not length 1"
[ "$(json_get "$tmp/out.json" packages.0.install)" = ok ] || fail "single --hap install != ok"
json_lacks "$tmp/out.json" packages.0.uninstall || fail "a single-package success carries uninstall"
has_shell_call 'bm uninstall' && fail "a single --hap run attempted a rollback" || true
grep -q '^HAPSIM-EMU-ROLLBACK' "$tmp/err.log" && fail "a single --hap run emitted a rollback event" || true

echo "== P6-2C: positive order installs in given order and launches the entry"
data=$(new_data p6-multi-ok)
run_emu_multi multi-dep "$tmp/targets-one" "$data" \
    --hap "$hap_hsp" --hap "$hap_entry"
[ "$rc" -eq 0 ] || fail "multi-package success exited $rc ($(cat "$tmp/err.log"))"
[ "$(json_len "$tmp/out.json" packages)" -eq 2 ] || fail "packages is not length 2"
[ "$(json_get "$tmp/out.json" packages.0.role)" = hsp ] || fail "packages[0].role != hsp"
[ "$(json_get "$tmp/out.json" packages.0.module)" = library ] || fail "packages[0].module != library"
[ "$(json_get "$tmp/out.json" packages.0.hap)" = "$hap_hsp" ] || fail "packages[0].hap is wrong"
[ "$(json_get "$tmp/out.json" packages.0.hapSha256)" = "$(sha256sum "$hap_hsp" | cut -d' ' -f1)" ] \
    || fail "packages[0].hapSha256 is wrong"
[ "$(json_get "$tmp/out.json" packages.0.install)" = ok ] || fail "packages[0].install != ok"
[ "$(json_get "$tmp/out.json" packages.1.role)" = entry ] || fail "packages[1].role != entry"
[ "$(json_get "$tmp/out.json" packages.1.module)" = entry ] || fail "packages[1].module != entry"
[ "$(json_get "$tmp/out.json" packages.1.hap)" = "$hap_entry" ] || fail "packages[1].hap is wrong"
[ "$(json_get "$tmp/out.json" packages.1.install)" = ok ] || fail "packages[1].install != ok"
json_lacks "$tmp/out.json" packages.0.uninstall || fail "an installed package carries uninstall"
# The top-level fields stay the entry's (existing consumers).
[ "$(json_get "$tmp/out.json" hap)" = "$hap_entry" ] || fail "top-level hap is not the entry"
[ "$(json_get "$tmp/out.json" hapSha256)" = "$(sha256sum "$hap_entry" | cut -d' ' -f1)" ] \
    || fail "top-level hapSha256 is not the entry's"
[ "$(json_get "$tmp/out.json" appStarted)" = true ] || fail "appStarted != true"
expected_paths=$(printf '%s\n%s\n' "$hap_hsp" "$hap_entry")
[ "$(install_paths)" = "$expected_paths" ] \
    || fail "install order is not the given order: $(install_paths | tr '\n' ' ')"
[ "$(grep -c '^ARG install$' "$tmp/log")" -eq 2 ] || fail "not exactly two install calls"
[ "$(grep -c '^ARG aa start' "$tmp/log")" -eq 1 ] || fail "launch did not run exactly once"
grep -qx 'ARG aa start -a EntryAbility -b com.example.app' "$tmp/log" \
    || fail "launch did not use the entry bundle/ability"
grep -q '^HAPSIM-EMU-INSTALL pkg=1/2 module=library ok$' "$tmp/err.log" \
    || fail "missing per-package install event for the HSP"
grep -q '^HAPSIM-EMU-INSTALL pkg=2/2 module=entry ok$' "$tmp/err.log" \
    || fail "missing per-package install event for the entry"
grep -q '^HAPSIM-EMU-ROLLBACK' "$tmp/err.log" && fail "a successful run rolled back" || true
grep -q '^HAPSIM-WARN emulator-entry-not-last$' "$tmp/err.log" \
    && fail "a correct order warned entry-not-last" || true
ordered "$tmp/err.log" \
    'HAPSIM-EMU-START ' 'HAPSIM-EMU-INSTALL pkg=1/2 ' 'HAPSIM-EMU-INSTALL pkg=2/2 ' \
    'HAPSIM-EMU-INSTALL ok ' 'HAPSIM-EMU-LAUNCH ok ' 'HAPSIM-EMU-COLLECT ok '
for name in screenshot uitree hilog; do
    path=$(json_get "$tmp/out.json" "evidence.$name.path")
    [ -f "$path" ] || fail "multi-package run is missing $name"
done

echo "== P6-2C: only the entry fails at install, no evidence, no launch"
data=$(new_data p6-entry-only)
run_emu_multi multi-dep "$tmp/targets-one" "$data" --hap "$hap_entry"
expect_reason install-failed 1
[ "$(json_len "$tmp/out.json" packages)" -eq 1 ] || fail "packages is not length 1"
[ "$(json_get "$tmp/out.json" packages.0.install)" = failed ] || fail "entry install != failed"
[ "$(json_get "$tmp/out.json" failureDetail)" = "hdc install rc=0" ] \
    || fail "single-package failure detail changed: $(json_get "$tmp/out.json" failureDetail)"
[ "$(grep -c '^ARG install$' "$tmp/log")" -eq 1 ] || fail "an install ran after the failure"
has_shell_call 'aa start' && fail "launch ran after an install failure" || true
[ -z "$(ls -A "$data/run/t/evidence" 2>/dev/null)" ] || fail "an install failure left evidence"
grep -q '^HAPSIM-WARN ' "$tmp/err.log" && fail "a single --hap warned about order" || true

echo "== P6-2C: entry first is not blocked, warns, and the device fails it"
data=$(new_data p6-reverse)
run_emu_multi multi-dep "$tmp/targets-one" "$data" \
    --hap "$hap_entry" --hap "$hap_hsp"
expect_reason install-failed 1
grep -q '^HAPSIM-WARN emulator-entry-not-last$' "$tmp/err.log" \
    || fail "entry-not-last did not warn: $(grep HAPSIM-WARN "$tmp/err.log" || true)"
[ "$(json_len "$tmp/out.json" packages)" -eq 2 ] || fail "packages is not length 2"
[ "$(json_get "$tmp/out.json" packages.0.install)" = failed ] || fail "first package did not fail"
[ "$(json_get "$tmp/out.json" packages.1.install)" = skipped ] || fail "later package was not skipped"
json_lacks "$tmp/out.json" packages.1.uninstall || fail "a skipped package carries uninstall"
[ "$(grep -c '^ARG install$' "$tmp/log")" -eq 1 ] || fail "a later package was still installed"
grep -qx "ARG $hap_hsp" "$tmp/log" && fail "the HSP was installed after the failure" || true
has_shell_call 'aa start' && fail "launch ran after an install failure" || true
case "$(json_get "$tmp/out.json" failureDetail)" in
    *"package 1/2 module=entry"*) ;;
    *) fail "failureDetail does not name the package: $(json_get "$tmp/out.json" failureDetail)" ;;
esac
case "$(json_get "$tmp/out.json" failureDetail)" in
    *"dependent module does not exist"*) ;;
    *) fail "failureDetail lost the device output: $(json_get "$tmp/out.json" failureDetail)" ;;
esac
[ -z "$(ls -A "$data/run/t/evidence" 2>/dev/null)" ] || fail "a failed run left evidence"

echo "== P6-2C: second package fails, the first is rolled back"
data=$(new_data p6-second-fail)
run_emu_multi multi-fail-second "$tmp/targets-one" "$data" \
    --hap "$hap_hsp" --hap "$hap_entry"
expect_reason install-failed 1
[ "$(json_get "$tmp/out.json" packages.0.install)" = ok ] || fail "packages[0].install != ok"
[ "$(json_get "$tmp/out.json" packages.0.uninstall)" = ok ] || fail "packages[0].uninstall != ok"
[ "$(json_get "$tmp/out.json" packages.1.install)" = failed ] || fail "packages[1].install != failed"
json_lacks "$tmp/out.json" packages.1.uninstall || fail "the failed package carries uninstall"
grep -q '^HAPSIM-EMU-ROLLBACK pkg=1/2 module=library ok$' "$tmp/err.log" \
    || fail "missing rollback event: $(grep HAPSIM-EMU-ROLLBACK "$tmp/err.log" || true)"
grep -qx 'ARG bm uninstall -n com.example.app -m library' "$tmp/log" \
    || fail "rollback did not use the token-built bm command"
install_line=$(log_line "ARG $hap_hsp")
fail_line=$(log_line "ARG $hap_entry")
rollback_line=$(log_line 'ARG bm uninstall -n com.example.app -m library')
[ -n "$install_line" ] && [ -n "$fail_line" ] && [ -n "$rollback_line" ] \
    || fail "missing install/rollback argv in the fake log"
[ "$rollback_line" -gt "$fail_line" ] || fail "rollback ran before the failing install"
grep -q '^ARG .*\$(' "$tmp/log" && fail "shell expansion reached hdc" || true
grep -q '^ARG -c$' "$tmp/log" && fail "a host shell -c reached hdc" || true
[ -z "$(ls -A "$data/run/t/evidence" 2>/dev/null)" ] || fail "a rolled-back run left evidence"
case "$(json_get "$tmp/out.json" failureDetail)" in
    *"rollback: pkg=1/2 module=library ok"*) ;;
    *) fail "failureDetail lost the rollback: $(json_get "$tmp/out.json" failureDetail)" ;;
esac

echo "== P6-2C: three packages roll back in reverse install order"
data=$(new_data p6-third-fail)
run_emu_multi multi-fail-third "$tmp/targets-one" "$data" \
    --hap "$hap_hsp" --hap "$hap_hsp2" --hap "$hap_entry"
expect_reason install-failed 1
[ "$(json_len "$tmp/out.json" packages)" -eq 3 ] || fail "packages is not length 3"
for index in 0 1; do
    [ "$(json_get "$tmp/out.json" "packages.$index.install")" = ok ] \
        || fail "packages[$index].install != ok"
    [ "$(json_get "$tmp/out.json" "packages.$index.uninstall")" = ok ] \
        || fail "packages[$index].uninstall != ok"
done
[ "$(json_get "$tmp/out.json" packages.2.install)" = failed ] || fail "packages[2].install != failed"
util_line=$(log_line 'ARG bm uninstall -n com.example.app -m util')
library_line=$(log_line 'ARG bm uninstall -n com.example.app -m library')
[ -n "$util_line" ] && [ -n "$library_line" ] || fail "missing reverse rollback argv"
[ "$util_line" -lt "$library_line" ] \
    || fail "rollback is not reverse order (util=$util_line library=$library_line)"
grep -q '^HAPSIM-EMU-ROLLBACK pkg=2/3 module=util ok$' "$tmp/err.log" \
    || fail "missing reverse rollback event for util"
grep -q '^HAPSIM-EMU-ROLLBACK pkg=1/3 module=library ok$' "$tmp/err.log" \
    || fail "missing reverse rollback event for library"

echo "== P6-2C: entry in the middle is rolled back before an earlier HSP"
data=$(new_data p6-entry-rollback)
run_emu_multi multi-fail-third "$tmp/targets-one" "$data" \
    --hap "$hap_hsp" --hap "$hap_entry" --hap "$hap_hsp2"
expect_reason install-failed 1
grep -q '^HAPSIM-WARN emulator-entry-not-last$' "$tmp/err.log" \
    || fail "the entry-not-last warning is missing"
[ "$(json_get "$tmp/out.json" packages.1.role)" = entry ] || fail "packages[1].role != entry"
[ "$(json_get "$tmp/out.json" packages.1.install)" = ok ] || fail "the entry did not install"
[ "$(json_get "$tmp/out.json" packages.1.uninstall)" = ok ] || fail "the entry was not rolled back"
[ "$(json_get "$tmp/out.json" packages.0.uninstall)" = ok ] || fail "the HSP was not rolled back"
entry_uninstall=$(log_line 'ARG bm uninstall -n com.example.app -m entry')
hsp_uninstall=$(log_line 'ARG bm uninstall -n com.example.app -m library')
[ -n "$entry_uninstall" ] && [ -n "$hsp_uninstall" ] || fail "missing module-scoped rollback argv"
[ "$entry_uninstall" -lt "$hsp_uninstall" ] \
    || fail "the entry was not uninstalled before the HSP"
grep -q '^HAPSIM-EMU-ROLLBACK pkg=2/3 module=entry ok$' "$tmp/err.log" \
    || fail "missing entry rollback event"
grep -q '^HAPSIM-EMU-ROLLBACK pkg=1/3 module=library ok$' "$tmp/err.log" \
    || fail "missing HSP rollback event after the entry"
[ -z "$(ls -A "$data/run/t/evidence" 2>/dev/null)" ] || fail "an entry rollback left evidence"

echo "== P6-2C: role, bundle, token and non-emulator refusals happen before hdc"
data=$(new_data p6-two-entries)
run_emu_multi multi-ok "$tmp/targets-one" "$data" \
    --hap "$hap_hsp" --hap "$hap_entry" --hap "$hap_entry2"
[ "$rc" -eq 2 ] || fail "two entries exited $rc, expected 2"
[ "$(json_get "$tmp/out.json" error.code)" = hap-package-role ] || fail "two-entry code is wrong"
grep -q -- '--hap #2' "$tmp/err.log" || fail "two-entry error did not name package 2"
grep -q -- '--hap #3' "$tmp/err.log" || fail "two-entry error did not name package 3"
grep -q 'feature1' "$tmp/err.log" || fail "two-entry error did not name the module"
[ "$(calls_of)" -eq 0 ] || fail "hdc ran for two entries"
[ -e "$data/run" ] && fail "a role refusal created a run/ tree" || true

data=$(new_data p6-no-entry)
run_emu_multi multi-ok "$tmp/targets-one" "$data" --hap "$hap_hsp" --hap "$hap_hsp2"
[ "$rc" -eq 2 ] || fail "no entry exited $rc, expected 2"
[ "$(json_get "$tmp/out.json" error.code)" = hap-package-role ] || fail "no-entry code is wrong"
grep -q 'shared' "$tmp/err.log" || fail "no-entry error did not explain the shared modules"
[ "$(calls_of)" -eq 0 ] || fail "hdc ran without an entry"

data=$(new_data p6-other-bundle)
run_emu_multi multi-ok "$tmp/targets-one" "$data" --hap "$hap_other" --hap "$hap_entry"
[ "$rc" -eq 2 ] || fail "bundle mismatch exited $rc, expected 2"
[ "$(json_get "$tmp/out.json" error.code)" = hap-bundle-mismatch ] || fail "bundle code is wrong"
grep -q 'com.example.other' "$tmp/err.log" || fail "bundle error lost the HSP bundle"
grep -q 'com.example.app' "$tmp/err.log" || fail "bundle error lost the entry bundle"
[ "$(calls_of)" -eq 0 ] || fail "hdc ran for a bundle mismatch"

data=$(new_data p6-bad-token)
run_emu_multi multi-ok "$tmp/targets-one" "$data" --hap "$hap_bad_token" --hap "$hap_entry"
[ "$rc" -eq 2 ] || fail "bad module token exited $rc, expected 2"
[ "$(json_get "$tmp/out.json" error.code)" = hap-package-role ] || fail "bad-token code is wrong"
grep -q 'library-x' "$tmp/err.log" || fail "bad-token error did not name the module"
grep -q -- '--hap #1' "$tmp/err.log" || fail "bad-token error did not name the package"
[ "$(calls_of)" -eq 0 ] || fail "hdc ran for a non-token module name"

data=$(new_data p6-multi-engine)
direct run com.example.app --hap "$hap_hsp" --hap "$hap_entry" --json
[ "$rc" -eq 2 ] || fail "multiple --hap without --via-emulator exited $rc, expected 2"
grep -q -- '--hap' "$tmp/err.log" || fail "engine-path list error did not name --hap"
grep -q -- '--via-emulator' "$tmp/err.log" || fail "engine-path list error did not name --via-emulator"
[ -e "$data/run" ] && fail "the engine-path refusal wrote a run/ tree" || true

echo "P5D3E-INTEGRATION-OK"
