#!/usr/bin/env bash
# P0 acceptance test: execute hello.abc on the image runtime, and prove the
# bytecode really runs by timing out an infinite loop.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
ES2ABC="${ES2ABC:-/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/ets-loader/bin/ark/build/bin/es2abc}"

"$here/build.sh" >/dev/null

tmp="$here/out"
mkdir -p "$tmp"

"$ES2ABC" --output "$tmp/hello.abc" "$here/fixtures/hello.js" >/dev/null
printf 'while (true) {}\n' > "$tmp/hang.js"
"$ES2ABC" --output "$tmp/hang.abc" "$tmp/hang.js" >/dev/null
printf 'throw new Error("boom");\n' > "$tmp/throw.js"
"$ES2ABC" --output "$tmp/throw.abc" "$tmp/throw.js" >/dev/null

out="$("$here/run.sh" "$tmp/hello.abc" hello.abc 2>/dev/null)"
if [[ "$out" != *"HELLO-FROM-ABC"* ]]; then
  echo "FAIL: expected hello output, got: $out" >&2
  exit 1
fi

# Uncaught exception -> crash exit 1 (DESIGN.md §7.13).
set +e
tout="$("$here/run.sh" "$tmp/throw.abc" throw.abc 2>&1)"
trc=$?
set -e
if [[ $trc -ne 1 || "$tout" != *"uncaught exception"* ]]; then
  echo "FAIL: throw.abc should exit 1 with 'uncaught exception', got rc=$trc:" >&2
  echo "$tout" >&2
  exit 1
fi

# Invalid input is a config error (exit 2), not SIGABRT.
: > "$tmp/empty.abc"
printf 'not a panda file\n' > "$tmp/junk.abc"
for bad in "$tmp/empty.abc" "$tmp/junk.abc"; do
  set +e
  "$here/run.sh" "$bad" x.abc >/dev/null 2>&1
  rc=$?
  set -e
  if [[ $rc -ne 2 ]]; then
    echo "FAIL: $bad should exit 2, got rc=$rc" >&2
    exit 1
  fi
done

set +e
timeout 3 "$here/run.sh" "$tmp/hang.abc" hang.abc >/dev/null 2>&1
rc=$?
set -e
if [[ $rc -ne 124 ]]; then
  echo "FAIL: hang.abc should time out (rc=124), got rc=$rc" >&2
  exit 1
fi

echo "PASS: image runtime executed abc (hello + timeout + exception/bad-input exit codes)"
