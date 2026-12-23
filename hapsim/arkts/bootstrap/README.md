# arkts/bootstrap

The first ArkTS program `hapsim_engine` runs (P3).

- `bootstrap.js` — plain JS compiled by SDK `es2abc` as an ES module
  (`--module --merge-abc --record-name com/hapsim/Bootstrap`) exporting
  `main(args)`; installs `globalThis.samgr` (SamgrHost), registers 53 entries,
  queries every one.  **2 are hand-written SAs**: `ability_manager` (real id
  180, descriptor `ohos.aafwk.AbilityManager`) and `bundle_manager` (401,
  `ohos.appexecfwk.BundleMgr`), with semantic method names that are
  **not wire-compatible** and are registry-local (framework-reachable only
  after the P5 native shim).  The **51 stubs** use placeholder ids
  9000–9099 (disjoint from real `system_ability_definition.h` constants),
  are always `stub:true`, answer `queryInterface`, and return
  `{code: -1, message: "UNIMPL <name>.<method>"}` from `call`.  There is no
  `ParamStore`, `BundleDb`, `AbilityHost`, `WindowHost` or `AppRunner`.
  The hand-written event is `HAPSIM-SA-HANDWRITTEN-OK` (not `...-REAL-OK`).
- `build.sh [OUT]` — compiles to
  `.work/sysroot/system/framework/hapsim-bootstrap.abc` by default.

Expected output on the image runtime:

```
HAPSIM-SA-REGISTRY-OK sas=53
HAPSIM-SA-HANDWRITTEN-OK id=180 name=ability_manager scope=registry-local methods="semantic hand-written, not wire-compatible"
HAPSIM-SA-HANDWRITTEN-OK id=401 name=bundle_manager scope=registry-local methods="semantic hand-written, not wire-compatible"
HAPSIM-SA-STUB-OK id=9000 name=window_manager scope=registry-local
HAPSIM-SA-CAPS real=2 stub=51 scope=registry-local methods="semantic hand-written, not wire-compatible"
HAPSIM-SA-QUERY-OK count=53
HAPSIM-BOOTSTRAP-DONE
```

The registry lives in ArkTS for now.  Native framework calls go through
`libsamgr_proxy.z.so` / `libipc_single.z.so`; same-SONAME shims that forward
into this registry are P5.

## P5-D0 ArkUI page facade (default off)

When the engine passes `--hapsim-arkui` in `main(args)` (it does so only when
launcher.conf carries `arkui_page_abc`, i.e. `hapsim run --with-arkui`), the
bootstrap installs a small declarative facade: globals `ViewPU`, `Column`,
`Text`, a host frame sink `__hapsim_frameSink`, and the API
`__hapsim_arkui` (`flush()`).  The page entry `arkuiRender` (see
`arkts/page/`) is called by the engine afterwards from the same abc, and
builds a node tree that `flush()` emits as `HAPSIM-VIEW-TREE` and passes to the
sink (`HAPSIM-FRAME-SINK-CALL`).  It is a simulator, not ArkUI; when the token
is absent no global is installed and no line is printed, so the default output
is byte-for-byte unchanged.  Deviations and the exact global minimum are in
`arkts/page/README.md`.
