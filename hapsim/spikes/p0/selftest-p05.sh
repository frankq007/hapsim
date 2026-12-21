#!/usr/bin/env bash
# P0.5 acceptance test: execute a HAP's merged ets/modules.abc by its
# @bundle: entry record on the image runtime.
#
# The fixture is built the way a HAP is: one merged abc whose record name is
# the ohm-URL body (slashes, no extension), plus a module.json that names the
# bundle/module/srcEntry.  The entry prints a marker and exports a default
# class, so success is observable two ways.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
ES2ABC="${ES2ABC:-/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/ets-loader/bin/ark/build/bin/es2abc}"
API="${HAPSIM_API:-26}"

"$here/build.sh" >/dev/null

tmp="$here/out/p05"
rm -rf "$tmp"
mkdir -p "$tmp/ets"

cat > "$tmp/entry.js" <<'JS'
class Hello {}
print("HAPSIM-P05-ENTRY-EXECUTED");
export default Hello;
JS

cat > "$tmp/module.json" <<'JSON'
{
  "app": { "bundleName": "com.hapsim.fixture" },
  "module": {
    "name": "entry",
    "type": "entry",
    "srcEntry": "ets/entry.js"
  }
}
JSON

# Record names in a merged HAP abc are the ohm-URL body with slashes:
# com.hapsim.fixture/entry/ets/entry
"$ES2ABC" --module --merge-abc --target-api-version "$API" \
  --record-name 'com.hapsim.fixture/entry/ets/entry' \
  --output "$tmp/ets/modules.abc" "$tmp/entry.js" >/dev/null

out="$("$here/run-hap.sh" "$tmp" 2>/dev/null)"
if [[ "$out" != *"HAPSIM-P05-ENTRY-EXECUTED"* ]]; then
  echo "FAIL: entry did not run; output:" >&2
  echo "$out" >&2
  exit 1
fi
if [[ "$out" != *"HAPSIM-EXEC-OK @bundle:com.hapsim.fixture/entry/ets/entry"* ]]; then
  echo "FAIL: runtime did not report success; output:" >&2
  echo "$out" >&2
  exit 1
fi

# The entry's own marker above is the assertion that the record ran.
# GetExportObjectFromOhmUrl is not used for acceptance: this runtime returns
# the module object even for a missing name, so it cannot prove an export.

# An uncaught exception must be a crash (exit 1), not a silent success.
thr="$tmp/throw"
mkdir -p "$thr/ets"
cat > "$thr/entry.js" <<'JS'
print("HAPSIM-P05-THROW-ENTRY");
throw new Error("boom");
JS
cat > "$thr/module.json" <<'JSON'
{
  "app": { "bundleName": "com.hapsim.throw" },
  "module": { "name": "entry", "type": "entry", "srcEntry": "ets/entry.js" }
}
JSON
"$ES2ABC" --module --merge-abc --target-api-version "$API" \
  --record-name 'com.hapsim.throw/entry/ets/entry' \
  --output "$thr/ets/modules.abc" "$thr/entry.js" >/dev/null

set +e
tout="$("$here/run-hap.sh" "$thr" 2>&1)"
trc=$?
set -e
if [[ $trc -ne 1 ]]; then
  echo "FAIL: uncaught exception should exit 1, got rc=$trc; output:" >&2
  echo "$tout" >&2
  exit 1
fi
if [[ "$tout" != *"uncaught exception"* ]]; then
  echo "FAIL: uncaught exception was not reported; output:" >&2
  echo "$tout" >&2
  exit 1
fi

# A missing record must fail rather than silently "succeed".
set +e
"$here/run-hap.sh" "$tmp" --entry '@bundle:com.hapsim.fixture/entry/ets/missing' \
  >/dev/null 2>&1
rc=$?
set -e
if [[ $rc -ne 1 ]]; then
  echo "FAIL: missing record should exit 1, got rc=$rc" >&2
  exit 1
fi

# Invalid abc input is a config error (exit 2), not SIGABRT.
printf 'not a panda file\n' > "$tmp/bad.abc"
set +e
"$here/run-hap.sh" "$tmp" --abc "$tmp/bad.abc" >/dev/null 2>&1
badrc=$?
set -e
if [[ $badrc -ne 2 ]]; then
  echo "FAIL: invalid abc should exit 2, got rc=$badrc" >&2
  exit 1
fi

echo "PASS: image runtime executed HAP record @bundle:com.hapsim.fixture/entry/ets/entry (uncaught exceptions and bad abc handled)"
