# native/engine — P1–P3 engine

`hapsim_engine` is the process that hosts ArkVM, the fake SystemAbility
registry and (later) ArkUI inside one address space.  It is built twice from
the same sources:

| binary | build | runtime |
|---|---|---|
| `out/hapsim_engine` | host `cc -DHAPSIM_NO_RUNTIME` | config check, instance tree, param seeding; a live run reports `runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub` and exits 2 (cannot start) |
| `out/hapsim_engine_ohos` | OHOS clang + image musl loader | additionally `dlopen`s `libark_jsruntime.so` and executes `classpath_abc` (the bootstrap) |

```
native/engine/
├── conf.c / conf.h       launcher.conf parser, ${H}/${SYSROOT}, required keys
├── launcher.c            argv, instance dirs/lock/control.sock, params, ArkVM
├── build.sh              host build (config + instance + params)
├── build-ohos.sh         image-runtime build (adds ArkVM bootstrap)
├── selftest.sh           config, instance, param, lock cases
├── tests/launcher.conf   fixture
└── out/                  build output (gitignored)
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
* `hapsim-launch` escapes CR/LF and other C0 controls in values as `\n`,
  `\r`, `\xNN`, so a hostile bundle name cannot start a new `key = value`
  line.  The engine does not unescape; it simply never sees a second line.

Required keys: `var.H`, `var.SYSROOT`, `ark_lib`, `ui_lib`, `ability_lib`,
`bundle_lib`, `window_lib`, `samgr_lib`, `instance_root`, `instance`, `env`,
`classpath_abc`, `main_module`, `main_function`, `param_file`, `param`.

## Instance and params (P1)

A real run (`--check` off) creates:

```
<instance_root>/<instance>/
├── launcher.conf         written by the CLI before exec (0600)
├── .lock                 flock(LOCK_EX|LOCK_NB), pid written, 0600; held for lifetime
├── control.sock          bound + listening (P3 keeps it for lifetime; no accept)
├── cache/ files/ mnt/expand/
├── data/{app,bundles,param}/
├── data/storage/el1/bundle/
├── data/storage/el2/base/
├── storage/emulated/0/   real directory
└── sdcard -> <instance>/storage/emulated/0   (absolute target)
```

The instance directory itself is 0700; `.lock` and `launcher.conf` are
0600.  `files/` and `mnt/expand/` are created but not written (no mount or
path-mapping implementation); `data/log` and `storage/self/primary` are P4+.
`persist.para` is user-created and user-owned: the engine only reads it, and
neither sets nor checks its mode (0600 is not enforced; see DESIGN §18.2).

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
  path is necessarily stale; there is no `connect()` probe.  `listen` uses
  `SOMAXCONN`.
* The socket is only bound and listening in P1–P3; there is no accept loop
  and no command is served.

## Bootstrap (P3)

`arkts/bootstrap/bootstrap.js` is compiled by SDK `es2abc` into
`<sysroot>/system/framework/hapsim-bootstrap.abc`.  The OHOS engine loads it
through `panda::JSNApi::Execute` and the abc:

1. installs `globalThis.samgr` (`SamgrHost.install`);
2. registers 53 entries (`FakeSAs.install`): **2 hand-written SAs** —
   `ability_manager` (real id 180, descriptor `ohos.aafwk.AbilityManager`)
   and `bundle_manager` (401, `ohos.appexecfwk.BundleMgr`) — plus **51
   stubs** with placeholder ids 9000–9099, always `stub:true` and exposing
   only `queryInterface` and an `UNIMPL` `call`;
3. queries every entry and prints
   `HAPSIM-BOOTSTRAP-OK sas=53` / `HAPSIM-SA-QUERY-OK count=53`, plus
   `HAPSIM-SA-HANDWRITTEN-OK id=180 ...` / `id=401 ...`,
   `HAPSIM-SA-STUB-OK id=9000 ...` and `HAPSIM-SA-CAPS real=2 stub=51`.

The hand-written SAs are semantic and registry-local: their method names are
shims for this registry, **not wire-compatible**, and they are only findable
by real id/name inside the bootstrap registry.  This is the ArkTS-side
registry only; the real framework cannot reach them until the same-SONAME
`libsamgr_proxy` / `libipc_single` native shims exist (P5).  No framework
method is dispatched and no `ParamStore`/`BundleDb`/`AbilityHost`/
`WindowHost` exists yet.

## Usage

```bash
./build.sh && ./selftest.sh
./build-ohos.sh
../../arkts/bootstrap/build.sh
../../target/debug/hapsim run com.example.app --engine "$PWD/out/hapsim_engine" --headless
../../tests/integration/p3.sh        # image ArkVM + bootstrap, end to end
# `--headless` is accepted but inert: it only sets const.hapsim.headless and
# the CLI prints `HAPSIM-WARN option-inert headless`.
```

Exit codes: `0` ok (config check, or a successful OHOS launch), `1` uncaught
ArkTS exception (`reason=bootstrap-failed`), `2` config/usage error **or any
live run of the host (no-runtime) build, which cannot start an app**, `3`
JSVM/runtime-init failure (`reason=symbols` or `jsvm-create`), a diagnostic
subcode of `2`, `124` from the CLI's `--timeout`.  The host build prints
`HAPSIM-UNIMPL runtime-stub` on stderr and
`HAPSIM-ENGINE-START-FAILED ... runtime=stub appStarted=false
bootstrapOnly=false reason=runtime-stub` on stdout before exiting 2 (never
`READY`).  Every fatal path — including `hapsim_die`, conf parsing and
usage — emits the same START-FAILED event with a reason token, so the
distinction between exit-2 causes is the token, not the exit code:
`usage-error`, `config-error`, `instance-locked`, `socket-error`,
`abc-missing`, `abc-invalid`, `runtime-lib`, `runtime-stub`,
`internal-error` (all exit 2), `symbols`/`jsvm-create` (exit 3), and
`bootstrap-failed` (exit 1).  `bootstrapOnly` is a fact: it stays false
until the bootstrap actually starts, so every pre-bootstrap failure reports
false; a successful P1–P3 run reports `appStarted=false
bootstrapOnly=true`.  The CLI normalizes a contradictory `appStarted=true
bootstrapOnly=true` status to `runtime=unknown` with both booleans false.
The CLI owns `--timeout` and kills only the direct child; process-group
cleanup is P4.  The engine has no timeout or ANR path (hapsim targets
OpenHarmony, not Android).

On every exit path (including `hapsim_die`) the engine writes one
`status runtime=<stub|arkvm|none> appStarted=<true|false>
bootstrapOnly=<true|false> reason=<token>` line to a private fd 3 supplied
by the CLI.  `--check` success uses `reason=config-check` and a successful
bootstrap uses `reason=ok` (both exit 0); `engine-error` is only the
structure's default initial value.  The CLI falls back to the last
`HAPSIM-ENGINE-` stdout line and reports `runtime=unknown` if the engine
died before reporting.

## Not yet (P4+)

- self re-exec / signal cleanup (`HAPSIM_ENGINE_REEXEC`);
- control loop on `control.sock` (the socket is bound and listening but not
  served);
- hilog ring buffer and timeout enforcement (the CLI owns the timeout and
  kills the engine);
- AbilityRuntime/ArkUI loading, HAP module records, input, screenshots;
- native `libsamgr_proxy` / `libipc_single` shims.
