# native/engine — P1–P4 engine

`hapsim_engine` is the process that hosts ArkVM, the fake SystemAbility
registry and (later) ArkUI inside one address space.  It is built three ways
from the same sources:

| binary | build | runtime |
|---|---|---|
| `out/hapsim_engine` | host `cc -DHAPSIM_NO_RUNTIME` | config check, instance tree, param seeding; a live run reports `runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub` and exits 2 (cannot start) |
| `out/hapsim_engine_ohos` | OHOS clang + image musl loader | additionally calls `com.hapsim.Bootstrap.main(args)` through `native/runtime-shim` |
| `out/hapsim_engine_runtime` | host `cc` without `-DHAPSIM_NO_RUNTIME` | built only by `selftest.sh`; runs the same P4 entry path against a fake ArkVM so the argv contract, entry-missing/failed mapping and the missing-symbol WARNs are covered |

```
native/engine/
├── conf.c / conf.h       launcher.conf parser, ${H}/${SYSROOT}, required keys
├── launcher.c            argv, instance dirs/lock/control.sock, params,
│                         Bootstrap argv, runtime result -> reason/exit
├── build.sh              host build (config + instance + params)
├── build-ohos.sh         image-runtime build (runtime-shim + ArkVM)
├── selftest.sh           config, instance, param, lock, entry/argv, failures
├── tests/launcher.conf   fixture
├── tests/stub_runtime.c  fake ArkVM: required symbols + argv trace file,
│                         fault injection (-DHAPSIM_STUB_HAS_PENDING adds
│                         HasPendingException for the verified path)
└── out/                  build output (gitignored)

native/runtime-shim/
├── runtime_shim.h        HapsimRuntimeConfig / result codes
└── runtime_shim.c        the only ArkVM JSNApi ABI user
```

## launcher.conf format

Produced by `hapsim-launch` (`hapsim run --config-only`).

* `#` starts a comment; blank lines are ignored.
* `key = value`; `=` is the first `=` on the line.  Surrounding whitespace is
  trimmed.
* **An indented line continues the previous key.**  Each continued line is
  another value of that key, in order:
  * library lists (`ability_lib`, `window_lib`) are joined with `:` by the
    engine;
  * `native_modules` is written with a trailing comma and joined with no
    separator;
  * `env`, `param_file` and `param` repeat the key, one entry each.
* `${NAME}` is replaced by a `var.NAME` value; nested references are rejected.
* `hapsim-launch` escapes CR/LF and other C0 controls (except TAB) in values
  as `\n`, `\r`, `\xNN`, so a hostile bundle name cannot start a new
  `key = value` line.  The engine does not unescape; it simply never sees a
  second line.  A **hand-edited** conf is still untrusted: the engine's own
  diagnostics and param echoes pass through `hapsim_line_safe_copy`, which
  drops Unicode line terminators from the interpolated values, so a raw CR/LF
  cannot split a stderr line or forge a `HAPSIM-*` event (P6-E).

**Parse limits (P6-F, fail-closed).**  A hand-edited conf is untrusted, so the
parser rejects rather than truncates:

| input | limit | refusal |
|---|---|---|
| `launcher.conf` line (content, no CR/LF) | 64 KiB | `conf-line-too-long`, exit 2 |
| `launcher.conf` size | 1 MiB (checked with `fstat` first) | `conf-too-large`, exit 2 |
| `launcher.conf` entries (key lines + continuations) | 1024 | `conf-too-many-keys`, exit 2 |
| `param_file`/`persist.para` line | 64 KiB | `param-line-too-long`, exit 2 |
| `param_file`/`persist.para` size | 1 MiB (`fstat` first) | `param-too-large`, exit 2 |
| `param_file`/`persist.para` lines | 4096 (comments and blank lines count; `launcher.conf` entries do not) | `param-too-many-lines`, exit 2 |

Exactly a limit is accepted; one more byte is rejected.  The values are far
above anything `hapsim-launch` writes (measured: longest generated line 464 B,
61 entries), so normal confs are unaffected.  A missing `param_file` is still
only a warning; only an existing oversized one fails.

Required keys: `var.H`, `var.SYSROOT`, `ark_lib`, `ui_lib`, `ability_lib`,
`bundle_lib`, `window_lib`, `samgr_lib`, `instance_root`, `instance`, `env`,
`classpath_abc`, `main_module`, `main_function`, `param_file`, `param`.
`bundle`, `module`, `ability` and `hap` are optional.  From P4 on,
`main_module`/`main_function` are not just copied: an empty value is
`config-error`/exit 2 exactly like a missing one, and a non-empty pair drives
the module/export lookup described below.

## Instance and params (P1)

A real run (`--check` off) creates:

```
<instance_root>/<instance>/
├── launcher.conf         written by the CLI before exec (0600)
├── .lock                 flock(LOCK_EX|LOCK_NB), pid written, 0600; held for lifetime
├── control.sock          bound only (P3 keeps it for lifetime; no listen/accept)
├── cache/ files/ mnt/expand/
├── data/{app,bundles,param}/
├── data/storage/el1/bundle/
├── data/storage/el2/base/
├── storage/emulated/0/   real directory
└── sdcard -> <instance>/storage/emulated/0   (absolute target)
```

The instance directory itself is 0700, and the engine tightens the data root
and `run/` to 0700 as well.  `.lock`, `launcher.conf` and `control.sock` are
0600.  At startup the engine also chmods every regular file already in
`data/param` (including a user-maintained `persist.para`) to 0600; it still
does not create or write `persist.para`.  This permission tightening is
owner-approved, settled behaviour (2026-12-22), not an open question.
`files/` and `mnt/expand/` are
created but not written (no mount or path-mapping implementation);
`data/log` and `storage/self/primary` are P4+.

Param precedence (later wins): `system.para` → `hapsim.para` (both are the
conf's `param_file` entries, in conf order) → `param` entries in
launcher.conf → `data/param/persist.para`.  **`persist.para` is normally
highest**, but reserved namespaces stay read-only: all `ro.*` keys and every
`const.*` key except `const.product.model` and `const.product.devicetype`
(so `const.hapsim.instance`, `const.ohos.apiversion` and the other derived
`const.*` facts cannot be overridden).  A persist line for a reserved key is
ignored and logged as `engine: warning: reserved param <key> ignored ...`;
non-`const.*` user keys and the two product keys still win.  The file holds
only keys the user set, and the merged/derived table is **never written
back** (a fresh instance has no `persist.para`).  `engine: param K=V` lines
mirror the merged table; `--check` prints it as `HAPSIM-ENGINE-PARAM K=V` on
stderr without touching the instance.

`--fresh` is executed by the engine, not the CLI.  After `flock` succeeds
(and before any subdirectory is created, params are seeded, or the socket is
bound) the engine removes
`data/app`, `data/storage` and `cache`; `data/bundles`,
`data/param/persist.para` and the external-storage tree survive.  A live lock
is refused first, so a second start never deletes a live instance's data.

The reset is **not atomic**: each subtree is attempted and recorded on its
own.  The criterion is the filesystem, not the first errno -- a subtree is
`deleted` only when it is verifiably gone after the attempt; a partial delete
(even one that leaves an empty directory) is `remaining`.  If any subtree
fails, the engine does not create the directory tree and does not run the
bootstrap: it exits 2 with `reason=fresh-partial`, and the fd 3 status line
plus `HAPSIM-ENGINE-START-FAILED` gain the optional, backward-compatible keys
`freshDeleted=data/app,data/storage freshRemaining=cache
freshDetail=cache:permission-denied` (`-` means an empty list; consumers must
ignore unknown keys).  The per-path errno detail is also printed to stderr.
A successful reset keeps the status line and JSON documents unchanged.

The `env` entries in launcher.conf are **printed only**; the engine handles
them with `conf_require`/`conf_count`/`conf_print` and never calls
`setenv`/`putenv`.  Keep the **conf-declared order** separate from the
**path that actually takes effect at runtime**: the caller must set
`LD_LIBRARY_PATH` itself (the P3 test does), otherwise the OHOS build
cannot find the image libraries.  The full 18-entry order comes from
`docs/RUNTIME-FROM-IMAGE.md` §2.1 (no `ndk`).  `p3.sh` only overlays
`lib64/ndk/libffrt.so` into a temporary `lib64/` when the dev sysroot lacks
`lib64/libffrt.so`, and prints one stderr line
(`p3: dev-sysroot libffrt host overlay active: ...`) when it does; a real
image ships it in `lib64` and the branch does not
trigger.  That is test-environment-only, not a reason for `ndk` in the
product conf.

## Locking and the control socket

* The instance directory itself is created first; `.lock` is then opened and
  `flock(LOCK_EX|LOCK_NB)` taken **before any subdirectory is created, params
  are seeded, the socket is bound, or `--fresh` deletes anything**.  The fd
  is never closed, so the kernel releases the lock when the process exits (a
  crash cannot leave a stale lock).  A second engine exits 2 with the pid
  read from `.lock`.  The CLI's liveness probe is the same non-blocking
  flock; `control.sock` is not consulted.
* `control.sock` is unlinked and rebound after the lock.  Because the lock
  guarantees no other engine owns the instance, anything already at that
  path is necessarily stale; there is no `connect()` probe.  P1–P3 only call
  `bind` (mode 0600): they never call `listen`, never accept, and serve no
  command, so a backlog is not applicable.
* The socket is only bound in P1–P3; there is no listen/accept loop and no
  command is served.

## Bootstrap entry and argv (P4)

The runtime build no longer executes `classpath_abc` as a script.  It hands
`classpath_abc`, `main_module`, `main_function` and the Bootstrap argv to
`native/runtime-shim` (`HapsimRuntimeConfig` / `hapsim_runtime_start`).  That
layer `dlopen`s `ark_lib`, instantiates the merged module with
`ExecuteModuleBufferSecure`, looks up the export with
`GetExportObjectFromOhmUrl`, checks `entry->IsFunction(vm)`, builds one
`ArrayRef` of `StringRef`s and calls `FunctionRef::Call` with a single
`string[]` argument.  The module record is `main_module` with `.` mapped to
`/` (`com.hapsim.Bootstrap` -> `com/hapsim/Bootstrap`, ohm URL
`@bundle:com/hapsim/Bootstrap`); the exact symbols are listed in
`docs/RUNTIME-FROM-IMAGE.md`.

Bootstrap argv, one element per slot, never concatenated/escaped/reordered:

```
argv[0] = bundle name (opt->bundle, else launcher.conf bundle; never the host HAP path)
"--instance", <launcher.conf instance>
"--module",   <opt->module, else launcher.conf module, else "">
["--ability", <opt->ability>]      (the pair is omitted when --ability is absent)
["--headless"]
"--"                               (always, even with no want params)
for each want, in engine-argv order: <--ps|--pi|--pb|--psn|--pp>, <key>, <value>
```

`selftest.sh` makes the fake ArkVM write one element per line to
`HAPSIM_STUB_TRACE_FILE`, so the entry name and the argv array (including an
empty element and the trailing `--`) are asserted verbatim.  It also records
the actual `Call` receiver, `thisObj` and `argv[0]` so a shim that builds the
array but passes another one fails.  This locks the **call contract only**;
the real ArkVM symbol names and arity are pinned by `nm -D` plus disassembly
(see `docs/RUNTIME-FROM-IMAGE.md` §4.7), which the fake cannot replace.

`--ability` is taken from engine argv only; there is no fallback to the
`ability` key in launcher.conf.  The CLI passes the pair only when `--ability`
is given; without it the pair is omitted, so a run without `--ability` behaves
like a hand-written conf.

Result mapping:

| runtime result | fd 3 / exit |
|---|---|
| verified success | `reason=ok`, `appStarted=false bootstrapOnly=true`, `HAPSIM-BOOTSTRAP-OK instance=...` |
| `HasPendingException` missing | `reason=bootstrap-unverified`, same booleans, no `BOOTSTRAP-OK`, exit 0 |
| module/export missing, non-callable, or module eval failure | `reason=bootstrap-entry-missing`, `bootstrapOnly=false`, exit 2, no READY |
| uncaught exception in `main` with the export still resolvable | `reason=bootstrap-failed`, `bootstrapOnly=true`, exit 1 |

A module top-level throw (Execute false + pending + unresolvable export) is
indistinguishable from a missing record through the public symbols, so it is
reported as `bootstrap-entry-missing`; only a resolvable export plus
`Execute` false reaches `bootstrap-failed`.  On the real image a missing named
export falls back to the default/first export, so entry-missing is only
provable with the fake VM; `p3.sh` covers the normal entry only.

The success event is emitted by one function (`emit_bootstrap_success`).
Plan A is implemented now: `HAPSIM-BOOTSTRAP-OK` + `reason=ok` is the success
event and `appStarted` stays false.  If the owner chooses B
(`HAPSIM-APP-STARTED`, appStarted=false) or C (appStarted=true), only that
function plus docs/tests change.

The host (`HAPSIM_NO_RUNTIME`) build stays honest: it never resolves the entry
or fakes a run.  It reports `runtime=stub appStarted=false bootstrapOnly=false
reason=runtime-stub` and exits 2.

## Bootstrap registry (P3)

`arkts/bootstrap/bootstrap.js` is compiled by SDK `es2abc` as a merged module
(`--merge-abc`, record `com/hapsim/Bootstrap`) into
`<sysroot>/system/framework/hapsim-bootstrap.abc`.  The engine reaches it via
the P4 entry path above (`ExecuteModuleBufferSecure` + `GetExportObjectFromOhmUrl`
+ `Call`), and `export function main(args)` does:

1. installs `globalThis.samgr` (`SamgrHost.install`);
2. registers 53 entries (`FakeSAs.install`): **2 hand-written SAs** —
   `ability_manager` (real id 180, descriptor `ohos.aafwk.AbilityManager`)
   and `bundle_manager` (401, `ohos.appexecfwk.BundleMgr`) — plus **51
   stubs** with placeholder ids 9000–9099, always `stub:true` and exposing
   only `queryInterface` and an `UNIMPL` `call`;
3. queries every entry and prints
   `HAPSIM-SA-REGISTRY-OK sas=53` / `HAPSIM-SA-QUERY-OK count=53`, plus
   `HAPSIM-SA-HANDWRITTEN-OK id=180 ...` / `id=401 ...`,
   `HAPSIM-SA-STUB-OK id=9000 ...` and `HAPSIM-SA-CAPS real=2 stub=51`.

The hand-written SAs are semantic and registry-local: their method names are
shims for this registry, **not wire-compatible**, and they are only findable
by real id/name inside the bootstrap registry.  This is the ArkTS-side
registry only; the real framework cannot reach them until the same-SONAME
`libsamgr_proxy` / `libipc_single` native shims exist (P5).  No framework
method is dispatched and no `ParamStore`/`BundleDb`/`AbilityHost`/
`WindowHost` exists yet.

`arkts/bootstrap/selftest.js` (Node) loads `bootstrap.js` in an isolated vm
context and checks the 53-entry table against a separate manifest, the
placeholder range (9000–9099) against real ids, lookup by name and descriptor,
and the sanitization of `samgr.register`/UNIMPL messages: C0/C1 controls and
U+2028/U+2029 are stripped, and id/name tokens are capped at 64 UTF-16 code units
plus `...`.  `HAPSIM_SA_DEFINITION` is read only when explicitly set: an
unreadable header fails the selftest, a readable one must match the checked-in
fallback id set (missing/extra entries are reported), and an unset variable
prints that the fallback is in use.  `run-all.sh` runs this after the engine
selftest and exits 2 when no node is available.  `p3.sh` asserts
`window_manager` by both `id=9000` and name.

## Usage

```bash
./build.sh && ./selftest.sh
./build-ohos.sh
../../arkts/bootstrap/build.sh
node ../../arkts/bootstrap/selftest.js   # SA table/ids/message sanitizing
../../target/debug/hapsim run com.example.app --engine "$PWD/out/hapsim_engine" --headless
../../tests/integration/p3.sh        # image ArkVM + bootstrap, end to end
# `--headless` is accepted but inert: it only sets const.hapsim.headless and
# the CLI prints `HAPSIM-WARN option-inert headless`.
```

Exit codes: `0` the process ended normally (the config check; a verified OHOS
bootstrap; **or** a bootstrap that could not be verified —
`reason=bootstrap-unverified`, see below), `1` uncaught ArkTS exception or
`Execute` returning false (`reason=bootstrap-failed`), `2` config/usage error
**or any live run of the host (no-runtime) build, which cannot start an app**,
`3` ArkTS-runtime init failure (`reason=symbols` or `jsvm-create`), a diagnostic
subcode of `2`, `124` from the CLI's `--timeout`.  A missing/non-callable
module export is `bootstrap-entry-missing` (exit 2, `bootstrapOnly=false`); an
exception in `main` is `bootstrap-failed` (exit 1).  The host build prints
`HAPSIM-UNIMPL runtime-stub` on stderr and
`HAPSIM-ENGINE-START-FAILED ... runtime=stub appStarted=false
bootstrapOnly=false reason=runtime-stub` on stdout before exiting 2 (never
`READY`).  Every fatal path — including `hapsim_die`, conf parsing and
usage — emits the same START-FAILED event with a reason token, so the
distinction between exit-2 causes is the token, not the exit code:
`usage-error`, `config-error`, `conf-line-too-long`, `conf-too-large`,
`conf-too-many-keys`, `param-line-too-long`, `param-too-large`,
`param-too-many-lines`, `instance-locked`, `socket-error`,
`abc-missing`, `abc-invalid`, `runtime-lib`, `runtime-stub`,
`bootstrap-entry-missing`, `fresh-partial`, `internal-error` (all exit 2),
`symbols`/`jsvm-create` (exit 3), `bootstrap-failed` (exit 1), and
`bootstrap-unverified` (exit 0).  A verified
bootstrap (`reason=ok`, `HAPSIM-BOOTSTRAP-OK`) requires
`HasPendingException` to be present; when that optional symbol is missing the
engine cannot prove success, so it prints the WARN, omits
`HAPSIM-BOOTSTRAP-OK`, and reports `reason=bootstrap-unverified` with
`appStarted=false bootstrapOnly=true` while still exiting 0.  Exit 0 therefore
means only that the process ended normally, not that the bootstrap succeeded.
`bootstrapOnly` is a fact: it stays false
until the bootstrap actually starts, so every pre-bootstrap failure (including
`bootstrap-entry-missing`) reports false; a successful P4 run reports
`appStarted=false bootstrapOnly=true`.  The CLI normalizes a contradictory `appStarted=true
bootstrapOnly=true` status to `runtime=unknown` with both booleans false and
prints
`HAPSIM-WARN status-contradictory instance=<instance> (appStarted=true with bootstrapOnly=true; status normalized to runtime=unknown appStarted=false bootstrapOnly=false)`
on stderr (never in the JSON stdout document).

A CLI-side fail-fast before spawn — unknown option, profile error, missing
engine binary, or an explicit `--instance` on a live instance — has a different
shape: it returns the JSON `error.code` (`usage|io|profile|config|unsupported`)
and emits no engine event or fd 3 line.  The CLI owns `--timeout`, puts the
engine in its own process group, and on expiry sends SIGTERM and then SIGKILL
to the whole group before returning 124.  A `--timeout` above 365 days is a
usage error (exit 2), never a silent "no timeout".

`runtime=unknown` can coexist with any exit code, including 0; in that case
`appStarted`, `bootstrapOnly` and `failureReason` are not trustworthy, and an
agent must not infer that the app started.  A 124 timeout and a SIGKILL/abort
do not run `atexit`, so those runs have no fd 3 status and normally no
parseable `HAPSIM-ENGINE-` terminal line: the CLI reports `runtime=unknown`
and synthesizes no reason.  The engine has no timeout or ANR path (hapsim
targets OpenHarmony, not Android).

On every exit path (including `hapsim_die`) the engine writes one
`status runtime=<stub|arkvm|none> appStarted=<true|false>
bootstrapOnly=<true|false> reason=<token>` line to a private fd 3 supplied
by the CLI.  `--check` success uses `reason=config-check` and a verified
bootstrap uses `reason=ok` (both exit 0); a bootstrap whose success cannot be
proven (missing `HasPendingException`) uses `reason=bootstrap-unverified`,
also exit 0.  `ok`/`config-check` are internal tokens, so the
CLI does not put them in `failureReason` or append `reason=` to the
`HAPSIM-RUN exit` event; `bootstrap-unverified` is not internal and does
appear there.  `engine-error` is only the structure's default
initial value.  The CLI falls back to the last `HAPSIM-ENGINE-` stdout line
and reports `runtime=unknown` when there is no fd 3 line and no parseable
terminal event.

## Not yet (P5+)

- self re-exec / signal cleanup (`HAPSIM_ENGINE_REEXEC`);
- control loop on `control.sock` (the socket is bound but not listening,
  accepting or served);
- hilog ring buffer and timeout enforcement (the CLI owns the timeout and
  kills the engine's process group);
- AbilityRuntime/ArkUI loading, HAP module records, input, screenshots;
- native `libsamgr_proxy` / `libipc_single` shims.
