# P5-A/P5-B/P5-C native shims

Same-SONAME replacements for two libraries of the HarmonyOS emulator image:

| shim | real library | why |
|---|---|---|
| `libsamgr_proxy.z.so` | system ability manager client | P0.6: empty shim → missing `SystemAbilityManagerClient::GetInstance` |
| `libipc_single.z.so` | IPC skeleton / parcels | P0.6: empty shim → missing `IPCSkeleton::ResetCallingIdentity`; both empty → SIGSEGV |

Both replace the real libraries at once. Replacing only one leaves the closure
with unresolved symbols, which is why this is not configurable per library.

P5-A proved the interception path works on the real image (no missing symbols,
no SIGSEGV, intercepted calls logged). P5-B adds the semantics that fit without
a wire: pure-buffer MessageParcel methods forward to the real library; remote
objects, file descriptors and Ashmem use a local handle table; `IPCObjectStub`
dispatch returns typed errors; BrokerRegistration forwards to the real registry
and keeps a local index; identity is synthetic but stable; SA traffic can be
traced. P5-C makes the framework path reachable: `GetSystemAbilityManager`
returns a local, vtable/RefBase-correct `ISystemAbilityManager` that hands out
per-SA local stub objects for registered ids (180/401 by default) and NULL for
unregistered ones; the broker refuses to wrap a local stub and returns the
typed `-38` path. There is still no binder wire, no DBinder and no full
`IRemoteObject` behind the stubs.

## Layout

```
native/shims/
├── build.sh                  # OHOS clang build; requires SDK + image loader
├── gen_surface.py            # regenerates maps/stubs/coverage from the .syms
├── shim_common.{h,c}         # logging, counters, resolver, RefBase bridge, status file
├── semantics.{h,c}           # portable IPC semantics (parcel/handle/fd/broker/SA/trace)
├── local_sa.cpp              # P5-C local ISystemAbilityManager + per-SA stubs (SDK clang++)
├── samgr_proxy.c             # 7 hand-written entries; manager factory calls local_sa
├── ipc_single.c              # 42 hand-written entries (15 forward, 27 local) + broker guard
├── ldpath.h                  # HAPSIM-LDPATH diagnostic shared with the engine
├── vtable_check.py           # P5-D: image _ZTV vs committed surface/vtable_group_{a,b}.txt
├── generated/                # committed trap assembly generated from surface/
├── surface/                  # symbol lists, version scripts, coverage tables, vtable baselines
├── tests/{run.sh,semantics_test.c}  # host unit test for semantics.c + ipc_single.c wiring (198 checks)
├── probe/p5_probe.c          # loads libruntime.z.so, calls PreConnect
├── probe/resolve_probe.c     # verifies the resolver does not return the shim
├── probe/p5b_probe.c         # on-image semantics probe (fake SA, handles, trace)
├── probe/p5c_probe.c         # framework-path probe (image vtable, local manager/stubs)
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

Coverage after P5-B (full table in `surface/*_coverage.md`):

| coverage | samgr | ipc | meaning |
|---|---|---|---|
| forward | 1 | 15 | transparent: resolves the real symbol and calls it (buffer parcel methods, interface token, BrokerRegistration, ServiceRegistry, `IPCPayloadStatistics::GetTotalCount`) |
| local | 6 | 27 | shim semantics: handle tables, identity, dispatch, local ISystemAbilityManager proxy (P5-C), controlled NULL/empty results; no wire or kernel object |
| stub (trap) | 0 | 62 | generated trap: logs `HAPSIM-SHIM-HIT` and returns 0 |
| data-zero | 1 | 0 | `SystemAbilityLoadCallbackStub` VTT: 160 zero bytes |
| **not covered** | 175 | 597 | exports of the real libraries not imported by the P0.6 closure; not provided, so a future closure referencing them fails at load |

The remaining traps are honest placeholders for APIs the P0.6 closure imports
but that this phase does not implement (DBinder, `OnRemoteDump`, death/refresh
recipients, …). A trap returning 0 through a non-trivial return ABI can make a
caller misbehave; only the paths the probes and `p5.sh` exercise are known not
to. A forward that cannot reach the real library is **not** a zero result; see
"Fail-closed status" below.

## P5-B semantics

The parts that need no real framework live in `semantics.c` (portable C11,
libc + pthread) so the same code runs in the musl shims and in a host unit
test. `ipc_single.c` only translates the C++ ABIs (`sptr`, `std::u16string`,
`std::function`) into opaque pointers.

**MessageParcel.** `MessageParcel` still derives from the real `Parcel` in
`libutils.z.so`; forwarding the constructor builds a genuine object. The pure
buffer methods — ctor (both overloads), dtor, `Append`, `ReadRawData`,
`WriteRawData`, `GetRawDataSize`, `GetRawDataCapacity`, `ReadInterfaceToken`,
`WriteInterfaceToken` — call the real implementation. Object, fd and Ashmem
methods are local:

- `WriteRemoteObject`/`ReadRemoteObject`, `WriteAshmem`/`ReadAshmem`: the blob
  written into the real buffer is 16 bytes `{magic, kind, id}`. The local table
  maps `id` to the `RefBase*`; `put` retains it once with
  `RefBase::IncStrongRef(objectId=id)` and the parcel destructor releases it
  with the same id. Reading does not retain in the shim: the caller constructs
  its own `sptr`, which increments.
- `WriteFileDescriptor`/`ReadFileDescriptor`: `F_DUPFD_CLOEXEC` copies the fd;
  the parcel owns that copy and `ReadFileDescriptor` returns a fresh dup.
- ids are `(generation << 32) | (slot + 1)`. A forged, stale, out-of-range,
  wrong-kind or already-released id returns a negative errno and logs
  `HAPSIM-SHIM-FAIL`; it never aliases a reused slot and never crashes. No
  binder/ashmem kernel object is faked: these handles are process-local.
- `Append` transfers the local ownership with the copied bytes. After the real
  `Append` ran, the semantics core adds each source object to the destination
  with one more owner (each parcel releases its own reference; the slot lives
  until the last owner is gone) and duplicates each fd under its globally
  unique id. The destination can read what it appended, and destroying the
  source first does not invalidate it. fd ids are process-global for exactly
  this reason. The merge can fail (destination table full, fd dup failure, an
  unregistered source parcel); the wrapper then returns **false**. Note that
  the *real* `Append` has already copied the raw bytes into the destination at
  that point — only the local handle table was not merged — so a failed Append
  does not mean the destination buffer is unchanged, and a later
  `ReadRemoteObject`/`ReadFileDescriptor` will not find the handle. Anything
  merged before the failure is released by the destination's destructor.

**Dispatch.** `IPCObjectStub::{SendRequest,OnRemoteRequest,ProcessProto}` look
the stub up in a 64-entry local SA registry:

| condition | result |
|---|---|
| data/reply NULL or not a registered parcel | `-EINVAL` (`-22`) |
| stub pointer not registered | `-ENOENT` (`-2`) |
| registered with a NULL handler | `-ENOSYS` (`-38`) |
| handler returns N | N (a positive or negative N is returned unchanged) |
| duplicate `saId` registration | `-EEXIST` (`-17`) |

Each dispatch logs `HAPSIM-SHIM-DISPATCH via=... saId=... code=... result=...
rc=...`. `p5b_probe.c` registers a fake SA through `hapsim_sa_register`;
P5-C's local manager also registers 180/401 lazily through the same entry.
Both names are HAPSIM-only exports in the ipc version script (no image library
imports them). P5-C adds `hapsim_sa_dispatch_id`, used by the local stub
objects (same validation order: `-22`, `-2`, `-38`, handler value).

**BrokerRegistration.** `Get/Register/Unregister/NewInstance` forward to the
real registry (so `NewInstance` keeps the real behavior), and the shim also
records a local name→delegator index plus an observation counter, logged as
`HAPSIM-SHIM-BROKER-REGISTER name=... index=N result=N count=N`. The local
entry is added only when the real `Register` returns success, `Unregister`
removes it, and `Get` returns NULL (after writing the fatal status) when the
real library is unavailable instead of a fabricated fallback object. **Callers
must not dereference a NULL `Get()`**: a framework path that does so would
SIGSEGV before the engine reads the status, losing the `symbols`/exit-3 signal.
`p5b_probe.c` asserts the NULL contract by comparing the pointer only; P5-C's
framework path must null-check and take its service-unavailable branch. The
real `std::function` creator is forwarded, not copied **for real objects**.
P5-C: when the object is a local SA stub, `NewInstance` copies nothing and
returns an empty sptr, logging
`HAPSIM-SHIM-BROKER new-instance result=none reason=local-stub-unsupported
rc=-38`; the stub is not a full `IRemoteObject`, so wrapping it in a real
client proxy would dispatch into the wrong virtual slots. The local table is
protected by one mutex; the real call sites are single-threaded during
start-up.

**Identity.** `GetCallingPid`/`GetCallingUid` are real; tokens use the fixed
rule `0x48415053_00000000 | uid` (high word is the "HAPS" marker). Same uid ⇒
same token on every run; nothing is random. String returns that have no local
meaning (`GetCallingSid`, device ids, `ResetCallingIdentity`,
`ConvertToSecureString`) are valid empty strings.

## P5-C local proxy, registration and stubs

`local_sa.cpp` is compiled by the SDK clang++ (`-std=c++17 -fno-exceptions
-fno-rtti`) against the OHOS source headers **for declarations only**: no
libc++ type is odr-used (`nm -u local_sa.o` has no `std::__n1`), and the ipc
shim is linked with `-nostdlib++` plus a real `DT_NEEDED libutils.z.so` (the
local stubs use the image's `RefBase`, exactly like the real `libipc_single`).
The manager's virtual functions are hand-declared in the image's order read
from `_ZTVN4OHOS25SystemAbilityManagerProxyE`; the source header order does
not match the image.

| entry / symbol | category | behavior |
|---|---|---|
| `SystemAbilityManagerClient::GetInstance` | proxy factory (local) | returns the singleton client |
| `SystemAbilityManagerClient::GetSystemAbilityManager` | proxy factory (local) | writes a local manager sptr into sret; `result=local`; NULL + `reason=local-factory-missing` if the local factory is absent |
| `ISystemAbilityManager::GetSystemAbility` / `CheckSystemAbility` (+ remote variants) | local proxy | registered id -> the id's local stub as a real sptr (one ref per call); unregistered/invalid -> NULL |
| `ISystemAbilityManager::CheckSystemAbility(int32_t, bool&)` | local proxy | same object as the one-arg overload; writes `isExist = (stub != NULL)` only when the caller's pointer is non-NULL (the image contract: true means the SA exists), so a hit reports 1 and a miss clears it to 0 |
| `ISystemAbilityManager::RemoveSystemAbility` | local proxy | unregisters the id (0) or returns `-ENOENT`; count drops |
| `ISystemAbilityManager::ListSystemAbilities` | local proxy | zeroed 24-byte POD (valid empty libc++ vector) |
| other 39 `ISystemAbilityManager` virtuals | controlled error | log `HAPSIM-SHIM-SA-UNIMPL method=... rc=-38` |
| `hapsim_sa_register` | registration | store by id; duplicate -> `-EEXIST (-17)`, old stub is not replaced |
| `hapsim_sa_unregister` | registration | remove by id; 0, or `-ENOENT (-2)` for an unknown id |
| `hapsim_sa_lookup` / `hapsim_sa_count` / `hapsim_sa_dispatch_id` | registration | lookup/count; dispatch-by-id with the same `-22/-2/-38` rules |
| `hapsim_local_manager_sptr` | local factory | returns the retained manager sptr (samgr shim calls it through `dlsym`) |
| `hapsim_local_get_ability` / `hapsim_local_release_sptr` | local stub | get one retained stub sptr / release one sptr (decides the `-0x20` vs `-0x18` vbase slot) |
| `hapsim_local_refcount` / `hapsim_local_manager_refcount` | observability | current `RefBase` strong count (test/probe only) |
| `hapsim_local_is_stub` | observability | pointer-identity check used by the broker guard |
| `BrokerRegistration::NewInstance` | controlled error (local stub) / forward (others) | empty sptr + `rc=-38` log for a local stub; real forwarding otherwise |
| `IPCObjectStub::{SendRequest,OnRemoteRequest,ProcessProto}` | local stub dispatch | same typed errors as P5-B, by stub pointer |
| `HAPSIM-ABILITY-*` (ArkTS bootstrap) | AbilityHost skeleton | init/register/launch/destroy events, typed failure reasons, `appStarted=false` |

Local stub objects are `virtual Parcelable, virtual RefBase` so their vtable
header matches `IRemoteObject`'s two-virtual-base layout: the image's inline
sptr code converts `IRemoteObject* -> RefBase*` via `vptr[-0x20]` (the manager,
a single-base `IRemoteBroker`, uses `-0x18`). A stub keeps one permanent
strong reference, so the same id always returns the same object and its
refcount baseline is 1. **The stub is not a full `IRemoteObject`**: its
virtual slots are not the image's; the broker guard stops the realistic wrap
path, but nothing generically prevents a caller from invoking those slots.

`LocalSAM::AsObject()` returns NULL. The manager is a local object with no
wire identity, so handing framework code a non-null `IRemoteObject` sptr
would let it retain/release or dispatch through an object that cannot back
either. The vtable slot still exists (the image's `IRemoteBroker` shape
requires it), but callers that need an `IRemoteObject` must treat the manager
as unavailable instead of unwrapping it.

**P5-D slot-order check (2026-12-23).** `vtable_check.py` compares the
image's `_ZTVN4OHOS25SystemAbilityManagerProxyE` slot by slot against two
independent, committed baselines under `surface/`: `vtable_group_a.txt` (the
`LocalSAM` declaration order in `local_sa.cpp`, the complete-object view) and
`vtable_group_b.txt` (the `if_system_ability_manager.h` declaration order,
the interface-subobject view whose slots are `_ZThn112_` thunks).  Both are
hand-transcribed, never generated by the script, and the script never reads
the OHOS source tree.  The window is the 40 interface slots at absolute vptr
+0x18..+0x150; `+0x00`/`+0x08` are nameless nulls in both groups and `+0x10`
is the local AsObject, so the leading slots are not asserted.  The two groups
differ only in the last 9 slots, which are rotated one position; every one of
those implementations is a one-line `-38` unimplemented stub, so a misread
there changes the method name in the error, not memory safety.  Note what is
and is not proven: the script checks the *declared order* of the 40 slots,
while the probes still exercise only five of them (List +0x18, Get +0x20,
Check +0x28, Remove +0x30, Check(id,bool&) +0x60).  The construction vtables
(`_ZTC...ISystemAbilityManagerE`) are not usable as a naming source: they
hold 32 `__cxa_pure_virtual` slots plus 5 RefBase slots and no named
`SystemAbilityManagerProxy` override.  `p5.sh` scenario A0 runs the check on
the image and proves that tampering either baseline exits 1.  The same run
passes `--local-obj`, which reads *our* table from `local_sa.o`
(`_ZTV8LocalSAM` +0x30..+0x168, 40 named slots via `.rela.data.rel.ro`) and
compares it to baseline A, so a declaration drift in `local_sa.cpp` is caught
even while the image still matches; because local_sa uses opaque parameter
stand-ins and distinct names for the image overloads, that comparison pins
declaration order by method name (after a small alias map) and parameter
shape (value vs reference).  A0
also proves the swap negative: `--local-swap 0x160,0x168` (the relocation
layout a swapped `OnUserStateChanged`/`SetSamgrIpcPrior` produces) must exit 1
with a local mismatch.

## Injection and observability

`hapsim-launch` (not the engine) prepends
`<host>/lib64/hapsim/shims/<arch>/` to the child's `LD_LIBRARY_PATH`; `<arch>`
is the engine ELF's ABI. It also sets `HAPSIM_SHIM_MODE=prepend`,
`HAPSIM_SHIM_DIR`, and `HAPSIM_SHIM_LOG=<instance>/hapsim-shim.log`.

The engine prints, before `dlopen`:

```
HAPSIM-LDPATH mode=prepend shim="<abs>" order="<colon list>" first="<first>" match=1
```

Generated traps and the hand-written entries marked `logs HIT` in
`surface/*_coverage.md` log; many local entries return their controlled result
silently (a per-call HIT for hot identity paths would flood the log). Every
intercepted call that logs does so on both stderr and the per-instance 0600 log:

```
HAPSIM-SHIM-HIT soname=<shim> symbol=<mangled> caller=engine via=entry|stub|forward count=N
HAPSIM-SHIM-DISPATCH via=send-request|on-remote-request|process-proto saId=... result=... rc=...
HAPSIM-SHIM-BROKER-REGISTER name=... index=N result=1 count=N
HAPSIM-SHIM-FAIL reason=bad-handle|bad-handle-blob|fd-get|sa-register|...
```

**Fail-closed status.** A forward that cannot reach the real library writes one
line to `$HAPSIM_SHIM_STATUS` (the launcher sets it to
`<instance>/hapsim-shim-status`; `O_TRUNC|O_NOFOLLOW|O_NONBLOCK`, `fchmod` 0600
on every open, regular file only):

```
HAPSIM-SHIM-REAL-FAIL soname=... symbol=... reason=real-unavailable
```

An empty pre-created file cannot distinguish "no failure" from "the failure
could not be written". Therefore the "already wrote" flag is only set after a
successful write, and **any** failure of the channel itself — `open`,
`fstat`/not-regular, `fchmod`, or a short `write` — logs
`status-open-failed`/`status-not-regular`/`status-chmod-failed`/
`status-write-failed` and hard-exits with status 3. That is the engine's
`symbols` exit code, and because `_exit` skips the engine's atexit writer, no
READY/`HAPSIM-BOOTSTRAP-OK` line can appear: an unwritable channel can never be
mistaken for a clean run. A missing `HAPSIM_SHIM_STATUS` is *no channel*
(standalone use), so it only logs `status-path-unset` and the caller still
returns its controlled error; launch-injected runs always set it.

The launcher, while holding the instance lock and before spawning the engine,
removes any status file from a previous run (off mode included) and, when shims
are injected, pre-creates an empty 0600 and writable file. The engine reads it
after the runtime starts and before reporting READY with
`open(O_NOFOLLOW)` + `fstat(S_ISREG)` (not `fopen`), and maps a failure to the
existing `symbols` failure: `reason=symbols`, exit 3, no `HAPSIM-BOOTSTRAP-OK`.
Under injection an absent file (including the pre-created empty one) is no
failure; a file that exists but is unreadable, not regular, or carries a
non-marker line is itself a failure. The read only applies when
`HAPSIM_SHIM_DIR` is set, i.e. when launch actually injected shims; the
`HAPSIM_SHIM_*` status channel is an internal contract between the launcher,
shim and engine, not a user interface. The bootstrap's own reason is kept on
stderr when the status forces the failure. Off mode removes the variable and
creates no file.

**SA trace.** `--trace-sa[=off|all|saId=N|<file>]` becomes `HAPSIM_TRACE_SA`
(and `HAPSIM_TRACE_SA_FILE` for a path; a path implies `all`). The `saId=`
value is validated in both the `=` and space forms (digits only, non-empty,
≤ 0xFFFFFFFF); `--trace-sa=saId=abc` is a usage error. Every dispatched SA call
writes

```
HAPSIM-SA-TRACE saId=... saName=... command=... result=<ok|invalid-parcel|invalid-handle|unimplemented|unknown-object|error> layer=shim-native
```

to stderr and the instance log, and appends a TSV row (`saId, name, command,
result, layer`, `fchmod` 0600 on every open, `O_APPEND|O_NOFOLLOW`) when a file
is given. An open failure logs `HAPSIM-SHIM-FAIL reason=trace-open-failed` once
instead of failing silently. This is **shim-layer observability only**: there
is no wire, so "an SA request arrived" means it passed through a shim dispatch
entry. The default is off, and the launcher strips inherited `HAPSIM_TRACE_SA*`
variables.

The resolver logs `HAPSIM-SHIM-SKIP ... reason=shim-dir|self|not-regular` and
`HAPSIM-SHIM-REAL soname=... path=... status=ok|fail`. It requires a regular
file, so a directory/FIFO named like the SONAME is skipped (`not-regular`);
a regular file that fails `dlopen` (corrupt/wrong ABI) is logged `status=fail`
and the search continues. Only a successful handle is cached; a negative
result is cached only after every `LD_LIBRARY_PATH` component was tried.

Switch: `HAPSIM_SHIM_MODE=off` (default `prepend`). Off injects nothing,
removes the three `HAPSIM_SHIM_*` variables from the child, logs nothing, and
does not print `HAPSIM-LDPATH`, so output and loading match pre-P5 exactly.
An unknown value is a configuration error (exit 2), not a silent fallback.

## Anti-self-recursion

A shim that needs the real implementation must not `dlopen` its own SONAME:
the loader would return the shim. `hapsim_shim_real_open()` walks
`LD_LIBRARY_PATH`, skips the directory named by `HAPSIM_SHIM_DIR`, and also
skips the shim's own file (via `dladdr`, so the guard still works when the
variable is unset). Each remaining candidate must be a regular file (checked
with `fstat`), and the first one that `dlopen`s successfully is opened by its
candidate path (absolute when the `LD_LIBRARY_PATH` component is absolute)
with `RTLD_LAZY | RTLD_LOCAL`; no `RTLD_GLOBAL`, no `dlmopen` (musl has no
usable namespaces), no `dlsym(RTLD_NEXT)`. A candidate that exists but does
not load is reported and skipped, and the negative result is cached only after
the whole list is exhausted.

`resolve_probe` requires both `from_shim` and `from_real` to be non-NULL,
checks `same_handle=0 same_symbol=0` both with and without
`HAPSIM_SHIM_DIR`, and pins `real_realpath` to the p06 real library; the p5
integration test asserts the skip reason and the exact real path.

A relative component in the caller's `LD_LIBRARY_PATH` yields a relative
candidate path (interpreted by `dlopen` relative to the current directory),
exactly as the loader would treat it. `hapsim-launch` prepends an absolute
shim directory but does not rewrite the caller's other components; give
absolute components if the process may change its working directory.

> Manual-harness caveat (observed in the P5-D spike, 2026-12-23): only
> `HAPSIM_SHIM_DIR` makes every shim skip the whole shim directory. Without
> it the `dladdr` guard skips only the *same file*; another shim (or a copy)
> with the same SONAME can be taken as the "real" library, producing
> shim→shim recursion. In the spike this showed up as a 100% CPU spin inside
> the dynamic linker's symbol lookup (`libappexecfwk_core.z.so` did not
> finish in 90 s); setting `HAPSIM_SHIM_DIR` made the same load finish in
> under a second. The product path (launch) always sets the variable, so it
> is unaffected. Any manual harness that prepends the shim directory to
> `LD_LIBRARY_PATH` must also set `HAPSIM_SHIM_MODE=prepend` and
> `HAPSIM_SHIM_DIR`. A possible follow-up (not implemented) is to strengthen
> the guard by recognizing a candidate that is itself a shim (for example by
> checking for `hapsim_shim_*` exports).

## Build and test

```sh
native/shims/build.sh            # writes out/x86_64/ (shims + four probes)
native/shims/tests/run.sh        # host unit test of semantics.c + wiring (198 checks)
tests/integration/p5.sh          # full acceptance (needs .work/sysroot + p06)
```

`p5.sh` stays independent of `run-all.sh` on purpose: `run-all.sh` is the
P1–P3 gate and does not require the P0.6 extraction, while P5 needs the real
`libipc_single.z.so`/`libsamgr_proxy.z.so` closure. Run both.

P5-B/P5-C scenarios in `p5.sh`:

| scenario | what it proves |
|---|---|
| B | `BundleMgrHelper::PreConnect` reaches `GetSystemAbility(401)`, gets the local stub, and the broker guard rejects it with the typed `-38` line |
| B2 | `p5c_probe` (37 checks): manager non-NULL through the image's sret/vtable ABI, Get/Check return one retained stub (`refs=1->2->3`, release back to 1), `CheckSystemAbility(id,bool&)` reports `isExist=1` on a hit and clears it to 0 on a miss, unregistered/negative ids NULL, List is an empty vector, 402 register/duplicate `-17`/dispatch `-22` and `-38`/Remove/count, manager permanent ref |
| G | parcel/token forwarding, object/Ashmem/fd round-trips, `Append` carrying the local handle tables (source destroyed first), forged ids rejected, fake-SA dispatch errors and a non-zero handler result, stable identity, broker singleton, `CheckInputSysAbilityId` boundaries |
| H1/H2/H3 | trace to a TSV file (a pre-existing 0644 file is tightened to 0600 under umask 000), `saId=` filtering, and default-off |
| I/I2/I4 | with no real library on the path the shim writes `HAPSIM-SHIM-REAL-FAIL` (0600 even from a pre-existing 0644 file); a directory/unwritable destination logs `status-open-failed` and hard-exits 3; with `RLIMIT_FSIZE=0` and `SIGXFSZ` ignored, open succeeds, write fails, the file stays empty and the process still hard-exits 3 |
| J | end-to-end in one process: the real engine loads the shims, a forward fails and writes the status, the engine reads it and exits `reason=symbols`/3 without `HAPSIM-BOOTSTRAP-OK`, keeping the bootstrap reason on stderr |
| J2/J3 | after that failure the same instance, and a `--fresh` rerun, succeed because the launcher removes the stale status before spawning |
| J4–J7 | direct engine: a directory, symlink (O_NOFOLLOW), or unreadable status is a failure (exit 3); without `HAPSIM_SHIM_DIR` the same file is ignored |

The host (`HAPSIM_NO_RUNTIME`) engine has no dlopen path and never loads these
shims; there is deliberately no glibc variant pretending otherwise. Note the
precise claim: `plan_shim` looks only at the mode and whether the shim
directory exists, so a host pack that contains the directory still has the
three `HAPSIM_SHIM_*` variables (and a prepended `LD_LIBRARY_PATH`) placed in
the stub's environment. The stub never loads a shim, so it produces no
`HAPSIM-SHIM-HIT`, no per-instance log and no `HAPSIM-LDPATH`; it still reports
`runtime=stub` and exits 2. `p5.sh` scenario F asserts exactly that (and that
no bootstrap success is faked). The build requires the OHOS SDK clang and the
image loader because the probes are OHOS musl binaries.

## Known limits / risks

- Only `libsamgr_proxy.z.so` and `libipc_single.z.so`; param/hilog shims are
  later phases.
- No wire semantics: no binder thread/transaction, no DBinder, no
  `OnRemoteDump`, no death/refresh recipient delivery.
- The local stub objects are RefBase/identity-shaped, not full
  `IRemoteObject`s: their virtual slots are not the image's and must not be
  called. The broker guard blocks the one realistic wrap path; there is no
  generic defense. Real implementations of SA 180/401 (and all other services)
  are still absent, so dispatch only reaches the typed `-38`.
- No AppRunner/HAP loading, no ArkUI/window/first frame, `appStarted` stays
  false (a separate decision). The AbilityHost skeleton is lifecycle-only and
  lives inside `bootstrap.js`, not yet as the DESIGN's separate module.
- Handle tables are process-local and bounded: 4096 parcels, 1024 objects per
  parcel, 256 fds per parcel, 64 SAs, 256 broker names. Exhaustion returns
  `-ENOMEM`/`-EEXIST` and logs; it never silently drops an entry. A handle
  carries no wire identity: another process cannot use it.
- The local SA registry is populated by the test hook and by P5-C's lazy
  defaults (180/401); there are no real service implementations behind those
  stubs.
- The shim ABI is an approximation. Calls that remain traps return 0; any
  export outside the 112-symbol surface (plus the HAPSIM-only
  `hapsim_shim_resolve_real`, `hapsim_sa_register/unregister/count` and
  `hapsim_local_*`) is absent and fails at load if a future closure needs it.
- The injected `LD_LIBRARY_PATH` applies to every `dlopen` in the engine
  process. Only same-named SONAMEs are affected today, but a future library
  with one of these two SONAMEs would also be intercepted.
- The per-instance log is written by the shim on first hit; a run that loads
  no shim produces no log file.
- **Log/status trust boundary**: the shim appends to `HAPSIM_SHIM_LOG` and
  writes `HAPSIM_SHIM_STATUS` with `O_NOFOLLOW | O_NONBLOCK`, only if `fstat`
  says `S_ISREG`, and calls `fchmod(0600)` on every open (an existing 0644 file
  must not stay world-readable). A symlink or FIFO planted in a shared/
  pre-extracted data root therefore cannot redirect or block the write. The
  instance directory itself is created 0700 by the launcher/engine; the shim
  does not re-check its ownership or mode. Treat the data root as belonging to
  the launching user.
  The stale-status problem is fixed rather than mitigated: the launcher, while
  holding the instance lock and before spawning the engine, unlinks
  `<instance>/hapsim-shim-status` (off mode too) and, when shims are injected,
  pre-creates an empty 0600 file and verifies it is writable. The engine reads
  it with `open(O_NOFOLLOW)` + `fstat(S_ISREG)` (not `fopen`), treats "absent"
  as no failure and "present but unreadable/not regular" as a failure, and
  only consults it when `HAPSIM_SHIM_DIR` is set. `p5.sh` J2/J3 prove a failed
  run followed by a fix (same instance, or `--fresh`) succeeds.
- **Thread safety**: the semantics core guards its tables with one mutex. The
  hit table (`g_hits`) is not locked (only its counters are atomic); this is
  safe for the single-threaded start-up path P5 exercises. Broker registration
  is recorded under the mutex but the real call is single-threaded at start-up.
  A caller that enters the shims from several threads must review both.
- The resolver order is the literal `LD_LIBRARY_PATH` order; `access()` and
  then `dlopen()` are two syscalls, so a concurrently replaced candidate can
  still fail at load. It is then logged `status=fail` and skipped like any
  other unloadable file.
