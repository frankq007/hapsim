# arkts/bootstrap

The first ArkTS program `hapsim_engine` runs (P3).

- `bootstrap.js` — plain JS (an IIFE, no exported `main`) compiled by SDK
  `es2abc`; installs `globalThis.samgr` (SamgrHost), registers 53 fake SAs,
  queries every one.  All 53 are empty stubs: `queryInterface` answers and
  `call` returns `{code: -1, message: "UNIMPL <name>.<method>"}`.  There is
  no `ParamStore`, `BundleDb`, `AbilityHost`, `WindowHost` or `AppRunner`.
- `build.sh [OUT]` — compiles to
  `.work/sysroot/system/framework/hapsim-bootstrap.abc` by default.

Expected output on the image runtime:

```
HAPSIM-BOOTSTRAP-OK sas=53
HAPSIM-SA-QUERY-OK count=53
HAPSIM-BOOTSTRAP-DONE
```

The registry lives in ArkTS for now.  Native framework calls go through
`libsamgr_proxy.z.so` / `libipc_single.z.so`; same-SONAME shims that forward
into this registry are P5.
