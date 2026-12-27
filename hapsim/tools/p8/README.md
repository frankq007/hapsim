# tools/p8 — P8 facade surface gate and product entry gate

P8-A (§1–§8 of the doc) inventories the ArkUI global surface and gates it; it
implements no facade semantics. P8-B proved the committed complex HAP's
`pages/Index` record can run on the image 1.1 runtime. **P8-C productizes that
entry**: the same record now runs through the real CLI/engine
(`hapsim run --entry-ohm ... --entry-preload-abc ...`), and the test-only host
(`entry_host`) is gone. Facade semantics live in exactly one file,
`arkts/facade/facade.js`; `arkts/p8/preload.js` is a thin shell and
`arkts/bootstrap/bootstrap.js` installs the same core in D0 mode.

The narrative, the full 71-name table, and the P8-B/P8-C/P8-D boundary list are
in [docs/P8-FACADE-GAP.md](../../docs/P8-FACADE-GAP.md).  P8-D adds our own
ViewPU semantics (partial update, if/else, ForEach, `@Prop`/`@Link`, lifecycle)
to the same shared facade; the gate runs the committed complex Index and the
committed `tools/apps/viewpu` fixture through the product CLI.

## Files

| file | meaning |
|---|---|
| `p8_surface.py` | `extract` prints the per-record TSV; `gate` builds one probe per app and runs it in the host engine |
| `facade-assertions.tsv` | shape assertions for the globals the facade owns (`name<TAB>JS expression[<TAB>detail]`) |
| `implemented.txt` | globals the facade currently owns (`ViewPU`, `Column`, `Text`) |
| `runtime-provided.txt` | globals the image runtime provides, not the facade (`JSON`, `Reflect`); a present name must be in this file or `implemented.txt` |
| `expected-gap.tsv` | the 59-row `(app, record, name, calls)` missing baseline used as the run-all ratchet; duplicate `(app, record, name)` rows are rejected |
| `p8_entry.py` | P8-C gate driver: sha-check the HAP, build CLI + engine + preload into scratch, run the product CLI, parse `HAPSIM-P8-*`/`HAPSIM-VIEW-TREE`, assert strict or compare baseline |
| `entry-expected.tsv` | P8-C ratchet: real observed `state=ok` entry result (`record`, `ohm`, `tree_n`, `tree_text`, sha256 of the text field); `state=missing` + `missing`/`stage` when entry is still red |
| `p8_viewpu.py` | P8-D gate driver: builds the product CLI/engine and two driver preloads from the shared facade, runs the complex Index and the ViewPU fixture, asserts every before/after UITree snapshot, strict/baseline/emit-baseline |
| `viewpu-expected.tsv` | P8-D ratchet: per-frame `n` and `text_sha256` for complex (4 frames) and fixture (6 frames) plus lifecycle; written from a real run, duplicate keys rejected |
| `p8_chain.py` | P8-E chain gate driver: reproduces the seven-step path (home tap → tap → push → back → push → toggle → scroll) on the product CLI with runtime kit-mock registration; strict (expected TSV + P6 canonical, documented diffs only), baseline, negatives, emit modes |
| `chain-expected.tsv` | P8-E ratchet: every id-bearing snapshot node (`step`, `ord`, `id`, `type`, `text`), 143 rows; duplicate `(step, ord)` keys rejected |
| `chain-baseline.tsv` | P8-E ratchet: per-step raw/projection counts and shas, hilog/router/scroll facts, `CHAIN-OK steps/nav`; written from a real run |
| `p8-facade-chain.sh` | P8-E gate wrapper (in run-all): strict + baseline + 3 negative drills (event-missing, event-import-missing, gutted-mock abc) + 2 mutation drills, `/tmp` cp restores |
| `../arkts/p8/driver-chain.js` | P8-E gate-only driver preload (seven `__hapsimP8Step` snapshots + scroll snapshot) |
| `p8_components.py` | P8-F components-app gate driver: builds the product CLI/engine + `driver-components.abc` from the shared facade, runs the committed components HAP through `--entry-chain`, asserts the home Grid (60 cells), Detail Swiper (2 slides), the real tap/nav/back chain and a strict/baseline ratchet |
| [facade-required.txt](facade-required.txt) | the committed expected P8 `REQUIRED` roster, one name per line (27 as of P8-F); the components gate compares it to the facade's own `HAPSIM-P8-FACADE-OK globals=` line on every baseline run |
| `components-baseline.tsv` | P8-F ratchet: per-step raw/projection counts and shas, `home.cells=60`, `home.textalign=1`, `detail.slides=2`, `detail.justify=1`, `back.restored=1`, hilog/router/frame counts; written from a real run, duplicate keys rejected |
| `p8-facade-components.sh` | P8-F gate wrapper (in run-all): strict + baseline + 3 mutation drills (Grid roster removed, TextAlign.Center removed, TextAlign removed from REQUIRED+install → roster cell red), `/tmp` cp restores |
| `../arkts/p8/driver-components.js` | P8-F gate-only driver preload (three snapshots + semantic Grid/Swiper assertions + tap/nav/back) |
| `../arkts/mocks/` | `mockhilog.ts`/`mockrouter.ts` + `build.sh` (merged-abc es2abc build) + keyed `mockkits.sha256` sidecar (`<sha>  <bundle>/<module>`); the gate rebuilds and verifies the key's sha on every run |

## Commands

```bash
# Surface census (app, record, kind, name, calls, pa-line, provenance)
python3 tools/p8/p8_surface.py extract

# Strict gate: red until the 22-name gap is implemented (prints every missing)
tests/integration/p8-facade-gate.sh

# Green ratchet used by run-all
tests/integration/p8-facade-gate.sh --baseline tools/p8/expected-gap.tsv

# Assertion-deletion mutation drill
tests/integration/p8-facade-gate-mutation.sh

# P8-C product entry gate (builds target/debug/hapsim + the image engine)
tests/integration/p8-facade-entry.sh
tests/integration/p8-facade-entry.sh --baseline tools/p8/entry-expected.tsv
tests/integration/p8-facade-entry-mutation.sh
tests/integration/p8-facade-entry-baseline-negative.sh

# P8-D ViewPU semantics gate (complex @State/ForEach + committed fixture)
tests/integration/p8-facade-viewpu.sh
tests/integration/p8-facade-viewpu.sh --baseline tools/p8/viewpu-expected.tsv
tests/integration/p8-facade-viewpu-mutation.sh
tests/integration/p8-facade-viewpu-baseline-negative.sh

# P8-E seven-step interaction chain (kit mocks rebuilt + sha-verified each run)
tests/integration/p8-facade-chain.sh
tests/integration/p8-facade-chain.sh --baseline tools/p8/chain-baseline.tsv
python3 tools/p8/p8_chain.py --emit-baseline   # reviewed refresh, not automatic
python3 tools/p8/p8_chain.py --negative event-missing \
    --expect-red HAPSIM-P8-CHAIN-EVENT-MISSING
python3 tools/p8/p8_chain.py --negative event-import-missing \
    --expect-red HAPSIM-P8-CHAIN-EVENT-IMPORT-MISSING
# Product-form gutted-mock drill (gate wrapper does the source mutation,
# --no-verify build, /tmp restore and canonical sha re-verify):
python3 tools/p8/p8_chain.py --mocks-abc <gutted.abc> \
    --expect-red HAPSIM-P8-CHAIN-EVENT-IMPORT-MISSING --expect-no-echo

# P8-F components-app gate (Grid/GridItem/Swiper/FlexAlign/TextAlign);
# the mock abc is built for com.hapsim.p6components/entry and sha-verified
tests/integration/p8-facade-components.sh
tests/integration/p8-facade-components.sh \
    --baseline tools/p8/components-baseline.tsv
python3 tools/p8/p8_components.py              # strict
python3 tools/p8/p8_components.py --emit-baseline  # reviewed refresh
```

Reproduction prerequisite for a snapshot/frozen checkout: `arkts/mocks/build.sh`
defaults `OUT` to `<repo>/.work/sysroot/system/framework/hapsim-p8-mocks.abc`,
so pass it an explicit `OUT` under a scratch directory (or copy the sysroot to
scratch first). Do not symlink the workspace `.work/sysroot` from a snapshot —
the default `OUT` would write through the link into the real workspace.

Environment overrides: `HAPSIM_IMAGE_SYSROOT`, `HAPSIM_ENGINE`,
`HAPSIM_CLI`, `ES2ABC`, `ARK_DISASM`, `CARGO`.

## Exit codes

| rc | meaning |
|---:|---|
| 0 | baseline matches row-for-row, every implemented-global assertion is `ok`, every present name is owned/runtime-provided, and each app has exactly one sentinel MISSING |
| 1 | strict gap, baseline drift (`HAPSIM-P8-BASELINE-NEW/STALE`), assertion failure or `HAPSIM-P8-ASSERTION-MISSING`, `HAPSIM-P8-UNASSERTED-PRESENT`, `HAPSIM-P8-SENTINEL-PRESENT/FAIL`, or probe failure |
| 2 | prerequisite missing (sysroot loader / `libark_jsruntime.so` / engine / CLI / es2abc / ark_disasm / baseline / assertion table / implemented / runtime-provided); nothing is faked |

The gate parses `HAPSIM-P8-*` events from stdout; the engine return code alone
is not the verdict (the probe does not throw, so rc=0 is expected even with a
large gap).

## Baseline update rules

`expected-gap.tsv` is the ratchet for the **D0/D1 production facade**
(`arkts/bootstrap`), not the P8 entry facade (see the entry-gate section
below, which has its own `entry-expected.tsv`). It is not a snapshot to
refresh casually:

1. P8-B implements a global; the assertion table and `implemented.txt` gain a
   line for it (a present name not in `implemented.txt` or
   `runtime-provided.txt` is `HAPSIM-P8-UNASSERTED-PRESENT`), and the gate must
   report that name `present`.
2. Delete exactly the baseline rows for that name (all records) in the same
   commit. A stale row makes `--baseline` red (`HAPSIM-P8-BASELINE-STALE`).
3. Keep the counts in this file, the TSV data rows, `docs/P8-FACADE-GAP.md`,
   and `README.md` equal. When the baseline is empty the facade is complete.
4. Never add rows to silence a new missing global; a new row is a new gap and
   must be explained in `docs/P8-FACADE-GAP.md` first.
5. The baseline rejects duplicate `(app, record, name)` keys
   (`HAPSIM-P8-BASELINE-BAD ... detail=duplicate-key`): a duplicate could
   otherwise hide a calls-count change or a set difference.

The per-record probe is generated fresh from the committed HAPs on every run;
nothing is cached, so a changed HAP or facade is observed immediately.

## P8-C product entry gate

One shared facade source, `arkts/facade/facade.js`, is concatenated ahead of
its two consumers:

* `arkts/bootstrap/build.sh` (and `arkts/page/build.sh`) compile it with
  `bootstrap.js`; `hapsimFacadeInstall("d0")` installs the three D0 globals and
  returns the shared tree core.
* `arkts/p8/build.sh` compiles it with the thin `arkts/p8/preload.js` script;
  `hapsimFacadeInstall("p8")` installs the entry globals and checks its own
  `REQUIRED` roster.  As of P8-F that is 27 names (the original 17 plus
  P8-D's `If`, `SynchedPropertySimpleOneWayPU`,
  `SynchedPropertySimpleTwoWayPU`, P8-E's `Toggle`, `ToggleType` and P8-F's
  `Grid`, `GridItem`, `Swiper`, `FlexAlign`, `TextAlign`); the complex Index
  first frame still only loads 17 of them.  The expected roster is committed
  once in [facade-required.txt](facade-required.txt) and the components gate
  checks the runtime `FACADE-OK globals=` against it (`ROSTER-OK count=27`).
* `arkts/p8/driver-complex.js` and `arkts/p8/driver-viewpu.js` are gate-only
  shells passed as `build.sh OUT SHELL`.  They add only `options.drive`, so
  they are not a second facade and do not add a global.

The facade deliberately has no `{}`/Proxy fallback: an unimplemented global
stays absent and surfaces as the runtime's own `ReferenceError`. Deleting an
install for a global the first frame never calls (for example
`SubscriberManager`, loaded only by `aboutToBeDeleted`) still fails the roster
check: `HAPSIM-P8-FACADE-FAIL reason=missing-global name=<n>`.

The gate builds the product artifacts (`target/debug/hapsim`,
`native/engine/out/hapsim_engine_ohos`, the preload abc) and runs:

```bash
hapsim run com.hapsim.p6complex --hap <committed HAP> \
    --entry-ohm '@bundle:&entry/src/main/ets/pages/Index&' \
    --entry-preload-abc <preload.abc> --instance p8-entry --data-root <scratch> \
    --host <overlay> --sysroot <image> --engine <built engine>
```

The engine executes the preload script with `JSNApi::Execute`, then the HAP's
own `ets/modules.abc` record with `ExecuteModuleBufferSecure`. It asserts:
`HAPSIM-ENTRY-OK`, `HAPSIM-VIEW-TREE n >= 22`, the title `P6 COMPLEX HOME`,
and the five `OPEN *` rows in array order. Typed failures are
`entry-preload-missing`/`entry-preload-invalid`/`entry-preload-failed`,
`entry-record-missing` (runtime `Cannot find module ...`), and
`entry-module-failed` (`ReferenceError` or unprovable success); all are
`appStarted=false bootstrapOnly=false`. This gate's scope is the static first
frame. P8-E (§ below) extends the same record to the Detail/Settings sibling
pages, click dispatch and List scroll; `setTimeout`/timers remain out of
scope, so Index's own `aboutToAppear` still does not run.

```bash
# Strict: green only when the real record executes and the tree asserts pass
tests/integration/p8-facade-entry.sh

# Ratchet used by run-all: state=ok compares record/ohm/tree_n and the
# sha256 of the exact `text=` field; a changed tree is drift, not success
tests/integration/p8-facade-entry.sh --baseline tools/p8/entry-expected.tsv

# Mutation, two layers, each restored from /tmp with cp and required green:
#  - FontWeight: remove install + REQUIRED entry -> the real record raises
#    HAPSIM-P8-ENTRY-MISSING name=FontWeight
#  - SubscriberManager (never called by the first frame): remove only the
#    install -> HAPSIM-P8-FACADE-FAIL reason=missing-global name=SubscriberManager
tests/integration/p8-facade-entry-mutation.sh

# Baseline duplicate-key negative drill (self-test only, not in run-all):
# copies the baseline, appends a duplicate `record` line, requires exit 1
# with HAPSIM-P8-ENTRY-BASELINE-MISMATCH expected=duplicate-key observed=record
tests/integration/p8-facade-entry-baseline-negative.sh
```

Exit codes: 0 green; 1 entry/assert/baseline drift (including a duplicate
baseline key: `HAPSIM-P8-ENTRY-BASELINE-MISMATCH expected=duplicate-key
observed=<key>`); 2 prerequisite missing (sysroot/`libark_jsruntime.so`, HAP
or `.sha256`, es2abc, cargo, baseline). The 120 s wrapper timeout becomes an
explicit red (`reason=timeout`), never a pass.

Baseline rules: `entry-expected.tsv` is written from a real run. A red entry
uses `state missing`, the name parsed from the real `ReferenceError`, and
`stage 1` (HAP record execution). A green entry uses `state ok` plus
`record`, `ohm`, `tree_n`, `tree_text`, and `tree_text_sha256`. Keys are
unique: like P8-A, a repeated key is rejected instead of silently replacing
the earlier value. Never add a name that the engine did not actually report.

## P8-D ViewPU semantics gate

`arkts/facade/facade.js` now keeps a stable elmtId registry, records which
component read which property, and on `ObservedProperty*.set()` marks only
those elmtIds dirty; `updateDirtyElements()` runs just their update functions.
`observeComponentCreation2` reuses the node on update, `ForEach` clears and
rebuilds its rows, `If`/`ifElseBranchUpdateFunction` replaces a changed branch,
and `SynchedPropertySimpleOneWayPU`/`TwoWayPU` back `@Prop`/`@Link`.
`options.lifecycle` (fixture driver) enables `aboutToAppear`;
`options.drive(instance, flush, teardown)` is the only thing a gate shell adds.

Two scenarios share that one facade:

* complex Index (`tools/apps/complex`, committed signed HAP), driven through
  compiled `@State` setters: first frame, `count=1`, `items+foxtrot`,
  `items.slice(0,4)` → `n=22/22/24/20`.
* `tools/apps/viewpu` (committed unsigned HAP + sha256 sidecar, built by its
  own `build.sh`), driven through compiled setters: first frame, if/else
  `show=false`, `@Link value=5`, `@Prop label=beta`, ForEach add/remove →
  `n=17/17/17/17/19/15`, plus `aboutToAppear`/`aboutToDisappear`.

Complex Index's real `aboutToAppear` imports hilog and calls `setTimeout`;
neither exists on the host facade, so the complex driver does **not** call it
and lifecycle is proven on the fixture instead. That is a documented GAP
(§11.4 of the doc), not a faked implementation. The removed-row/elmtId-update
behavior follows the real compiled records; if a real record ever disagrees,
the facade changes to match it and the difference is recorded in §11.4.

The gate prints `HAPSIM-P8-VIEWPU-FIRST/STATE/LIST-ADD/LIST-REMOVE/IF-ELSE/
PROP-LINK/LIFECYCLE/TRACE-EQUIV/OK`, plus one
`HAPSIM-P8-VIEWPU-UPDATES flush=N seq=… ids=… counts=… dirty=…
dependents=… created=…` per flush in the instrumented (`options.updates`)
runs. Every drive flush must have `ids == dependents == dirty` and each id
exactly once, so an extra elmtId is a typed `over-render` red and a missing
one is `under-render`. `--baseline` compares every frame's `n` and the
sha256 of its exact `text=` field (duplicate keys rejected) and ratchets the
update-id multisets (`*_frameN_updates`, `*_drive_updates`), excluding the
initial frame and teardown. A second run of the same complex driver with
`options.updates` false must match the ON run's n/text on every step
(`TRACE-EQUIV`; any delta is `TRACE-DELTA step=N` + red). The mutation drill
is bidirectional: under-mark (comment out the single
`owner.dirt_[id] = true;` line) and over-mark (also mark `id + 1`) must both
be `STRICT-RED` + exit 1, with a `/tmp` `cp` restore and a green re-run after
each direction. A 120 s wrapper timeout is an explicit red
(`reason=timeout`), never a pass.

## P8-E kit registration and seven-step interaction chain

The committed complex HAP imports `@kit.ArkUI` (compiled to `@ohos:hilog` and
`@ohos:router`). The product does **not** intercept `open`/`fopen`/`access`/
`stat` and does **not** map any `/data` path: the engine calls the runtime's
own `JSNApi::SetBundleName(bundle)` + `SetMockModuleList({@ohos:hilog →
@bundle:<bundle>/<module>/ets/mocks/mockhilog, @ohos:router → …
mockrouter})`, then pre-executes the two mock records from one merged abc on
the same VM with `ExecuteModuleBuffer`. The bundle root is the runtime's
module-registry key, not a filesystem location. The investigation and rejected
alternatives are in DESIGN.md §20.1 and docs/P8-FACADE-GAP.md §12.1.

Mock semantics are deliberately narrow, and the GAP is the contract:

* `router`: only `pushUrl` / `back` / `getParams`. `back` on an empty stack is
  a documented no-op that still reports the nav event; every other API is
  absent, so calling it is the runtime's own `TypeError` (typed red), never a
  silent `{}`.
* `hilog`: an observable sink only — one `HAPSIM-P8-CHAIN-HILOG <level> <tag>
  <message>` line per call. No file, socket or real logging service.
* Both re-check a registration marker on every call; a kit import that was not
  resolved at call time throws, which the facade classifies as
  `HAPSIM-P8-CHAIN-EVENT-IMPORT-MISSING`.

`arkts/mocks/build.sh` builds the abc from the committed TypeScript via
filesInfo + `es2abc --merge-abc`; the result is path-independent, and every
build (unless `--no-verify`, used only by the pushUrl mutation drill) checks
it against `arkts/mocks/mockkits.sha256`. The abc is not committed. In a
snapshot/frozen checkout, pass an explicit `OUT` under a scratch directory (or
copy the sysroot to scratch first); do not symlink the workspace
`.work/sysroot`, because the default `OUT` writes the abc into it.

The chain runs the P7-B six steps plus P6's home tap through the real CLI on
the image runtime: snapshot, tap `p6_home_tap` (`P6-COUNT`/`TAP` 0→1), tap
`p6_item_0` → push/execute `pages/Detail` → back → tap `pages/Settings` →
toggle → `scrollList` offset 13. `p8_chain.py` asserts the seven expected
snapshots (`chain-expected.tsv`), maps them 1:1 onto the seven P6 canonical
UITrees with only the documented diffs (unresolved `$r` strings, unmodelled
`setTimeout`, full-build list rows outside the viewport), plus the real handler
hilog lines, the three router events, three click-induced changes
(`CLICK-CHANGE proof=home-tap`/`nav-item`/`toggle`), and `SCROLL … built=25
mode=full-build-offset virtualization=none`. List scrolling is honest: every
row stays in the tree and only `scrollOffset` changes.

Negative drills: tapping a node with no handler is `EVENT-MISSING`; deleting
the kit registration marker so the mock throws is `EVENT-IMPORT-MISSING`; and
the product-form "no usable mock" drill guts the committed mock sources
(registration marker removed, hilog/router bodies empty), builds them with
`--no-verify`, and runs the chain against that abc. The handler's own
`TypeError` must be a typed red and `--expect-no-echo` requires zero
`CHAIN-HILOG`/`CHAIN-ROUTER` lines; the sources are restored from `/tmp` via
`cp` and the canonical abc is rebuilt and sha-verified. The mutation drills
break `onClick` dispatch and `pushUrl`; both must be red with
`FAIL reason=nav-missing`, then restored from `/tmp` via `cp` and re-run green
(the mock drill also rebuilds and sha-verifies the canonical abc). Exit codes:
0 green; 1 strict/baseline/negative/mutation red; 2 prerequisite missing
(sysroot, HAP, cargo, es2abc, baseline). The 120 s wrapper timeout is an
explicit red.

## P8-F components-app coverage (Grid/GridItem/Swiper/FlexAlign/TextAlign)

The second committed app (`tools/apps/components`, bundle
`com.hapsim.p6components`) is the coverage target for the five names the
complex app never loads. `p8_components.py` builds the product CLI/engine +
`driver-components.abc` from the single shared facade and runs the HAP through
the same product path as the chain (`--entry-ohm` for `pages/Index`,
`--entry-preload-abc`, `--entry-mocks-abc`, `--entry-chain`). The engine
executes the real `pages/Detail` sibling record for the `nav:push` reply.

Semantics proved from the actual records, not shapes:

* home: `cmp_home_title/state/open/image`; `cmp_grid` is a `Grid` with exactly
  **60** `GridItem` cells under its `ForEach`; every `cmp_cell_N` Text is
  `CMP-CELL-N` and recorded `TextAlign.Center`; `columnsTemplate`,
  `columnsGap`, `rowsGap`, `layoutWeight`, image `width/height/objectFit` are
  read back from the node.
* tap `cmp_home_open` runs the compiled handler: mock hilog
  `HAPSIM_CMP_NAV_DETAIL` + router `pushUrl pages/Detail`; the Detail record's
  `aboutToAppear` prints `HAPSIM_CMP_DETAIL_APPEAR`; `cmp_swiper` is a
  `Swiper` with exactly two `Column` slides, each `justifyContent ===
  FlexAlign.Center`, and `index/autoPlay/loop/indicator` recorded.
* tap `cmp_detail_back` runs the compiled handler (`HAPSIM_CMP_BACK_DETAIL` +
  router `back`); `pageBack()` restores the home tree and the gate requires
  its id|type|text projection to equal the first frame byte-for-byte.
* the app has no `Toggle`/`List`; this gate does not require them.

The mock abc is built for `com.hapsim.p6components/entry` and checked against
the keyed `arkts/mocks/mockkits.sha256` entry on every build (`build.sh` now
selects `<sha>  <bundle>/<module>`); `--no-verify` stays reserved for mutation
drills. Three mutation drills must be typed reds and are restored from `/tmp`
with `cp`: removing the `Grid` install makes the REQUIRED self-check fail
(`FACADE-FAIL reason=missing-global name=Grid`); removing
`TextAlign.Center` makes the driver fail (`CHAIN-FAIL
reason=textalign-global`); and removing `TextAlign` from **both** the
`REQUIRED` array and the install line leaves the facade's self-check green, so
only the committed roster cell catches it (`ROSTER-FAIL … missing=TextAlign`,
rc 1). Baseline `components-baseline.tsv` is written from a
real run and rejects duplicate keys; the gate prints
`HAPSIM-P8-COMPONENTS-OK …`, `HAPSIM-P8-ROSTER-OK count=27`,
`HAPSIM-P8-COMPONENTS-BASELINE-OK …` and
`HAPSIM-P8-COMPONENTS-GATE-OK strict=1 baseline=1 mutations=3`. The docs
ledger is `docs/P8-FACADE-GAP.md` §13, including the P8-A census → covering
gate map (the census numbers stay frozen: 59 rows / 22 unique).
