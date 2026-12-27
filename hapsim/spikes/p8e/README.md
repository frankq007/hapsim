# P8-E option-B spike: real kit-module registration on the image 1.1 runtime

Evidence that the runtime's own module machinery can import-resolve
`@ohos:hilog` and `@ohos:router` for the **committed** complex HAP's compiled
records, with no change to the HAP or its source.

The answer and the full evidence are in `docs/P8-E-B-SPIKE.md`. This directory
holds the commit-able probe sources; nothing here is a binary blob.

- `probe.cpp` — host C++ probe. dlopen's the image `libark_jsruntime.so`,
  drives `JSNApi` (CreateJSVM / SetBundleName / SetMockModuleList / Execute /
  ExecuteModuleBuffer), and exports `HiLogPrint` + `open/fopen/access/stat`
  (libark binds to them because the probe is linked `-rdynamic`; the stat
  wrappers redirect `/data/storage/el1/bundle/` to `$P8E_BUNDLE_ROOT`).
- `mocks/mockhilog.ts`, `mocks/mockrouter.ts` — the ArkTS implementations of
  the two kits, compiled into one mock module package.
- `shells/click-drive.js` — the shared facade plus a drive that invokes the
  real recorded `onClick` of one node; `build.sh` substitutes the node id.
- `build.sh` — sha-verifies the committed HAP, extracts its `modules.abc`
  read-only, patches a copy of the SDK libc++ headers to the image's `__h` ABI
  namespace, compiles the probe, builds the mock package with es2abc
  (`filesInfo` form, bare record names), and builds the facade preloads.
- `run-spike.sh` — runs three positive cases (item click, tap state mutation,
  sibling Detail record), one negative control, and the tracker candidate; it
  asserts the expected markers and exits nonzero on any mismatch.

## Run

```sh
cd hapsim
sh spikes/p8e/build.sh
sh spikes/p8e/run-spike.sh      # P8-E-SPIKE ALL PASS
```

Outputs and per-case logs go to `$P8E_WORK` (default `/tmp/hapsim-p8e-spike`).
Override `OHOS_SDK`, `ES2ABC`, `HAPSIM_IMAGE_SYSROOT`, `P8E_WORK` if the
toolchain or image sysroot lives elsewhere.

The committed HAP is only read (sha256 checked against the sidecar). No output
is written back to `tools/apps/complex/`.
