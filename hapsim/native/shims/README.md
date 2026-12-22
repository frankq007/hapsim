# P5-A native shims (spike)

Same-SONAME replacements for two libraries of the HarmonyOS emulator image:

| shim | real library | why |
|---|---|---|
| `libsamgr_proxy.z.so` | system ability manager client | P0.6: empty shim → missing `SystemAbilityManagerClient::GetInstance` |
| `libipc_single.z.so` | IPC skeleton / parcels | P0.6: empty shim → missing `IPCSkeleton::ResetCallingIdentity`; both empty → SIGSEGV |

Both replace the real libraries at once. Replacing only one leaves the closure
with unresolved symbols, which is why this is not configurable per library.

This is a **spike**: the goal is to prove the interception path works on the
real image (no missing symbols, no SIGSEGV, intercepted calls logged), not to
implement samgr/IPC semantics. MessageParcel, binder, SA dispatch, and
`BundleMgrHelper`'s real connection are P5-B.

## Layout

```
native/shims/
├── build.sh                  # OHOS clang build; requires SDK + image loader
├── gen_surface.py            # regenerates maps/stubs/coverage from the .syms
├── shim_common.{h,c}         # logging, counters, anti-self-recursion resolver
├── samgr_proxy.c             # 7 hand-written entries
├── ipc_single.c              # 19 hand-written entries (one forwards)
├── ldpath.h                  # HAPSIM-LDPATH diagnostic shared with the engine
├── generated/                # committed trap assembly generated from surface/
├── surface/                  # symbol lists, version scripts, coverage tables
├── probe/p5_probe.c          # loads libruntime.z.so, calls PreConnect
├── probe/resolve_probe.c     # verifies the resolver does not return the shim
└── out/<arch>/               # build output (git-ignored)
```

## Symbol surface (data, not guesswork)

The export surface is exactly what the extracted P0.6 closure imports from the
two libraries. From the repo root, with `S=.work/sysroot-p06`:

```sh
# 1. what the real libraries export
nm -D --defined-only "$S/system/lib64/chipset-pub-sdk/libsamgr_proxy.z.so" |
    awk '{print $NF}' | sed 's/@.*//' | sort -u > /tmp/samgr.exports
nm -D --defined-only "$S/system/lib64/platformsdk/libipc_single.z.so" |
    awk '{print $NF}' | sed 's/@.*//' | sort -u > /tmp/ipc.exports

# 2. what the whole closure imports
find "$S" \( -name '*.so' -o -name '*.so.*' \) -print0 |
    while IFS= read -r -d '' f; do
        nm -D --undefined-only "$f" 2>/dev/null | awk '{print $NF}'
    done | sed 's/@.*//' | sort -u > /tmp/all.undef

# 3. the shim surface
comm -12 /tmp/samgr.exports /tmp/all.undef > native/shims/surface/samgr_proxy.syms
comm -12 /tmp/ipc.exports   /tmp/all.undef > native/shims/surface/ipc_single.syms
```

Result: 8 needed from samgr (183 exported) and 104 needed from ipc (701
exported). Both real libraries version their symbols as `1.0`, so each shim
uses a version script with the same version; `local: *` hides everything else.

Coverage for the spike (full table in `surface/*_coverage.md`):

| coverage | count | meaning |
|---|---|---|
| entry | 25 | hand-written; controlled result (`NULL`, `0`, `-1`, empty string) |
| forward | 1 | `IPCPayloadStatistics::GetTotalCount` resolves and calls the real library |
| stub | 85 | generated trap: logs `HAPSIM-SHIM-HIT` and returns 0 |
| data-zero | 1 | `SystemAbilityLoadCallbackStub` VTT: 160 zero bytes |
| **not covered** | 175 + 597 | exports of the real libraries not imported by the P0.6 closure; not provided, so a future closure referencing them fails at load |

The 85 traps are honest placeholders. A trap returning 0 through a non-trivial
return ABI (e.g. an sret object) can make a caller misbehave; only the paths
P5-A exercises are known not to. That is why the task stops at interception.

## Injection and observability

`hapsim-launch` (not the engine) prepends
`<host>/lib64/hapsim/shims/<arch>/` to the child's `LD_LIBRARY_PATH`; `<arch>`
is the engine ELF's ABI. It also sets `HAPSIM_SHIM_MODE=prepend`,
`HAPSIM_SHIM_DIR`, and `HAPSIM_SHIM_LOG=<instance>/hapsim-shim.log`.

The engine prints, before `dlopen`:

```
HAPSIM-LDPATH mode=prepend shim="<abs>" order="<colon list>" first="<first>" match=1
```

Each intercepted call logs (stderr and the per-instance 0600 log):

```
HAPSIM-SHIM-HIT soname=<shim> symbol=<mangled> caller=engine via=entry|stub|forward count=N
```

The resolver logs `HAPSIM-SHIM-SKIP ... reason=shim-dir|self` and
`HAPSIM-SHIM-REAL soname=... path=... status=ok|fail`.

Switch: `HAPSIM_SHIM_MODE=off` (default `prepend`). Off injects nothing,
removes the three `HAPSIM_SHIM_*` variables from the child, logs nothing, and
does not print `HAPSIM-LDPATH`, so output and loading match pre-P5 exactly.
An unknown value is a configuration error (exit 2), not a silent fallback.

## Anti-self-recursion

A shim that needs the real implementation must not `dlopen` its own SONAME:
the loader would return the shim. `hapsim_shim_real_open()` walks
`LD_LIBRARY_PATH`, skips the directory named by `HAPSIM_SHIM_DIR`, and also
skips the shim's own file (via `dladdr`, so the guard still works when the
variable is unset). The first real file is opened by absolute path with
`RTLD_LAZY | RTLD_LOCAL`; no `RTLD_GLOBAL`, no `dlmopen` (musl has no usable
namespaces), no `dlsym(RTLD_NEXT)`.

`resolve_probe` checks `same_handle=0 same_symbol=0` both with and without
`HAPSIM_SHIM_DIR`; the p5 integration test asserts the skip reason.

## Build and test

```sh
native/shims/build.sh          # writes out/x86_64/
tests/integration/p5.sh        # full spike acceptance (needs .work/sysroot + p06)
```

The host (`HAPSIM_NO_RUNTIME`) engine has no dlopen path and never loads these
shims; there is deliberately no glibc variant pretending otherwise. The build
requires the OHOS SDK clang and the image loader because the probes are OHOS
musl binaries.

## Known limits / risks

- Only `libsamgr_proxy.z.so` and `libipc_single.z.so`; param/hilog shims are
  later phases.
- No wire semantics. `GetSystemAbilityManager` returns NULL, so framework code
  takes its "service unavailable" path; that is a controlled failure, not a
  working SA.
- The shim ABI is an approximation. Calls that are not intercepted are traps
  returning 0; any export outside the 112-symbol surface is absent and fails
  at load if a future closure needs it.
- The injected `LD_LIBRARY_PATH` applies to every `dlopen` in the engine
  process. Only same-named SONAMEs are affected today, but a future library
  with one of these two SONAMEs would also be intercepted.
- The per-instance log is written by the shim on first hit; a run that loads
  no shim produces no log file.
