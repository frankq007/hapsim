# tools/apps/viewpu — P8-D ViewPU semantics fixture

A small, real ArkTS app compiled with the **same SDK/ets-loader/es2abc
toolchain** as `tools/apps/complex`, committed as an unsigned HAP and executed
by the host facade. It is the honest fixture for the ViewPU features the P6
complex app does not contain:

| feature | fixture shape |
|---|---|
| `@State` | parent `show` / `label` / `value` / `rows` / `phase` |
| `if/else` | `Text` branch vs `Button` branch, switched by `show` |
| `@Prop` | child `Child.label`, updated through `updateStateVars` |
| `@Link` | child `Child.value`, two-way through the parent's backing property |
| `ForEach` | `rows` add (`concat`) and remove (`slice`) |
| lifecycle | `aboutToAppear` sets `phase`; `aboutToDisappear` sets `disappeared` |

The page imports **no device modules** (no hilog/router/ability services), so
the committed record can run on the host facade without faking anything.

## Committed artifact and provenance

```text
dist/entry-default-unsigned.hap         33146 bytes
sha256  d4c0ba65277fbb3368dfa8a4e4947fc0289a762382900cd6f678b5e2f7f9eae6
dist/entry-default-unsigned.hap.sha256  same digest (verified by the gate)
dist/build.log                          hvigor output of the recorded run
```

Build it yourself (any directory):

```bash
tools/apps/viewpu/build.sh
```

The script runs `hvigorw assembleHap --mode module -p product=default
-p buildMode=debug --no-daemon` from this directory and copies the unsigned
package to `dist/`. It uses these default tool paths, all overridable:

```text
/opt/command-line-tools/bin/hvigorw
/opt/command-line-tools/sdk
/opt/command-line-tools/tool/node
```

The only source inputs are `AppScope/` and `entry/` in this directory. The
unsigned HAP is sufficient because `hapsim run --entry-ohm` executes the HAP
on the host; no installation/signature check applies.

## How the gate uses it

`tests/integration/p8-facade-viewpu.sh` builds
`arkts/facade/facade.js` + `arkts/p8/driver-viewpu.js` into a preload abc and
runs:

```bash
hapsim run com.hapsim.p8viewpu \
    --hap tools/apps/viewpu/dist/entry-default-unsigned.hap \
    --entry-ohm '@bundle:&entry/src/main/ets/pages/Index&' \
    --entry-preload-abc <fixture driver abc> ...
```

The driver uses the compiled setters (`instance.show = false`, `instance.value
= 5`, `instance.label = 'beta'`, `instance.rows = ...`) and flushes the UITree
after each step. `tools/p8/p8_viewpu.py` asserts the before/after snapshots;
see `tools/p8/viewpu-expected.tsv` for the committed ratchet.

The gate does **not** build this app; it runs only the committed HAP, exactly
like `tools/apps/complex`.
