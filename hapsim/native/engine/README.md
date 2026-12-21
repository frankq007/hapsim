# native/engine — P1–P3 engine

`hapsim_engine` is the process that hosts ArkVM, the fake SystemAbility
registry and (later) ArkUI inside one address space.  It is built twice from
the same sources:

| binary | build | runtime |
|---|---|---|
| `out/hapsim_engine` | host `cc -DHAPSIM_NO_RUNTIME` | config check, instance tree, param seeding; a live run reports `runtime=stub appStarted=false` and exits 2 (cannot start) |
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

Required keys: `var.H`, `var.SYSROOT`, `ark_lib`, `ui_lib`, `ability_lib`,
`bundle_lib`, `window_lib`, `samgr_lib`, `instance_root`, `instance`, `env`,
`classpath_abc`, `main_module`, `main_function`, `param_file`, `param`,
`anr_timeout_ms`.

## Instance and params (P1)

A real run (`--check` off) creates:

```
<instance_root>/<instance>/
├── launcher.conf         written by the CLI before exec
├── .lock                 flock(LOCK_EX|LOCK_NB), pid written; held for lifetime
├── control.sock          bound + listening Unix socket (P3 keeps it for lifetime)
├── cache/ files/ mnt/expand/
├── data/{app,bundles,param}/
├── storage/emulated/0/
└── sdcard -> storage/emulated/0
```

Param precedence (later wins): `data/param/persist.para` → each `param_file`
→ `param` entries in launcher.conf.  The merged table is written back to
`data/param/persist.para`; `engine: param K=V` lines mirror it.

`--fresh` is executed by the engine, not the CLI.  After `flock` succeeds
(and before params are seeded or the socket is bound) the engine removes
`data/app`, `data/storage` and `cache`; `data/bundles`,
`data/param/persist.para` and the external-storage tree survive.  A live lock
is refused first, so a second start never deletes a live instance's data.

The `env` entries in launcher.conf are **printed only**; the engine does not
call `setenv`.  The caller must set `LD_LIBRARY_PATH` itself (the P3 test
does), otherwise the OHOS build cannot find the image libraries.

## Locking and the control socket

* The instance directory tree is created first; `.lock` is then opened and
  `flock(LOCK_EX|LOCK_NB)` taken **before params are seeded and before the
  socket is bound**.  The fd is never closed, so the kernel releases the lock
  when the process exits (a crash cannot leave a stale lock).  A second
  engine exits 2 with the pid read from `.lock`.  The `--fresh` reset runs
  immediately after the lock is taken, so it can never touch a live
  instance's data.
* `control.sock` is bound after the lock.  On `EADDRINUSE` the engine first
  `connect()`s to the path: a live listener makes it exit 2; a dead socket
  (`ECONNREFUSED`/`ENOENT`/`ENOTSOCK`) is unlinked and rebound.  `listen`
  uses `SOMAXCONN`.
* The socket is only bound and listening in P1–P3; there is no accept loop
  and no command is served.

## Bootstrap (P3)

`arkts/bootstrap/bootstrap.js` is compiled by SDK `es2abc` into
`<sysroot>/system/framework/hapsim-bootstrap.abc`.  The OHOS engine loads it
through `panda::JSNApi::Execute` and the abc:

1. installs `globalThis.samgr` (`SamgrHost.install`);
2. registers 53 fake SAs (`FakeSAs.install`), **all of them stubs**, each
   exposing only `queryInterface` and an `UNIMPL` `call`;
3. queries every SA and prints
   `HAPSIM-BOOTSTRAP-OK sas=53` / `HAPSIM-SA-QUERY-OK count=53`.

This is the ArkTS-side registry only; no framework method is dispatched and
no `ParamStore`/`BundleDb`/`AbilityHost`/`WindowHost` exists yet.  The
same-SONAME `libsamgr_proxy` / `libipc_single` native shims (needed to
intercept framework calls) remain a P5 item.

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
ArkTS exception, `2` config/usage error **or any live run of the host
(no-runtime) build, which cannot start an app**, `3` JSVM creation/symbol
failure.  The host build prints `HAPSIM-UNIMPL runtime-stub` on stderr and
`HAPSIM-ENGINE-READY ... runtime=stub appStarted=false` on stdout before
exiting 2.  The CLI owns `--timeout` and reports `124` after killing the
engine; the engine itself has no timeout or ANR path.

## Not yet (P4+)

- self re-exec / signal cleanup (`HAPSIM_ENGINE_REEXEC`);
- control loop on `control.sock` (the socket is bound and listening but not
  served);
- hilog ring buffer, ANR watchdog, timeout enforcement (the CLI owns the
  timeout and kills the engine);
- AbilityRuntime/ArkUI loading, HAP module records, input, screenshots;
- native `libsamgr_proxy` / `libipc_single` shims.
