#!/usr/bin/env bash
# Shared environment for running image-runtime binaries.  Sourced by
# run.sh and run-hap.sh.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
SYSROOT="${HAPSIM_IMAGE_SYSROOT:-$root/.work/sysroot}"
D="$SYSROOT/system/lib64"

[[ -x "$here/out/arkvm_host" && -x "$here/out/hap_host" ]] || "$here/build.sh" >&2

# Exact namespace.default.lib.paths order from the image's
# /etc/ld-musl-namespace-x86_64.ini, restricted to extracted dirs.
libpath="$D"
for sub in chipset-pub-sdk chipset-sdk platformsdk priv-platformsdk priv-module \
           module module/data module/multimedia module/security llndk \
           chipset-sdk-sp ndk; do
  [[ -d "$D/$sub" ]] && libpath="$libpath:$D/$sub"
done

export LD_LIBRARY_PATH="$libpath"
export ARK_LIB="$D/platformsdk/libark_jsruntime.so"

# Pin the runtime.  The manifest is the single source of truth for runtime
# versions (the SDK version in build/version.gni is separate).
if [[ "${HAPSIM_SKIP_RUNTIME_VERIFY:-0}" != "1" && -f "$here/runtime-manifest.json" ]]; then
  while IFS=$'\t' read -r rel want; do
    [[ -n "$rel" ]] || continue
    f="$SYSROOT$rel"
    if [[ ! -f "$f" ]]; then
      echo "runtime file missing: $f" >&2
      exit 1
    fi
    got="$(sha256sum "$f" | cut -d' ' -f1)"
    if [[ "$got" != "$want" ]]; then
      echo "runtime hash mismatch for $rel" >&2
      echo "  manifest: $want" >&2
      echo "  actual:   $got" >&2
      echo "  (set HAPSIM_SKIP_RUNTIME_VERIFY=1 to bypass)" >&2
      exit 1
    fi
  done < <(python3 -I -c '
import json, sys
m = json.load(open(sys.argv[1]))
for path, v in m.get("runtimeLibraries", {}).items():
    print(path + "\t" + v["sha256"])
' "$here/runtime-manifest.json")

  # etsstdlib.abc is pinned but intentionally not required: P0/P0.5 never
  # load it (static 1.2 format).  Verify it only when present in the sysroot.
  ets="$SYSROOT/system/etc/etsstdlib.abc"
  if [[ -f "$ets" ]]; then
    want="$(python3 -I -c '
import json, sys
print(json.load(open(sys.argv[1]))["etsStdlib"]["sha256"])
' "$here/runtime-manifest.json")"
    got="$(sha256sum "$ets" | cut -d' ' -f1)"
    if [[ "$got" != "$want" ]]; then
      echo "runtime hash mismatch for /system/etc/etsstdlib.abc" >&2
      echo "  manifest: $want" >&2
      echo "  actual:   $got" >&2
      exit 1
    fi
  fi
fi

# The build bakes the extracted loader's absolute path into the ELF
# interpreter, which breaks if the tree is moved.  Fall back to running the
# binary through the loader we extracted alongside it.
hapsim_exec() {
  local bin="$1"; shift
  local interp
  interp="$(readelf -l "$bin" 2>/dev/null | sed -n 's/.*interpreter: \(.*\)\]/\1/p')" || true
  if [[ -n "$interp" && ! -e "$interp" ]]; then
    exec "$SYSROOT/system/lib/ld-musl-x86_64.so.1" "$bin" "$@"
  fi
  exec "$bin" "$@"
}
