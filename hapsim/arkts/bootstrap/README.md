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
