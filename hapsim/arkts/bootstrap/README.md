# arkts/bootstrap

The first ArkTS program `hapsim_engine` runs (P3).

- `bootstrap.js` — plain JS compiled by SDK `es2abc`; installs
  `globalThis.samgr` (SamgrHost), registers 53 fake SAs, queries every one.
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
