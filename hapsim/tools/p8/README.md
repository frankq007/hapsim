# tools/p8 — P8 facade surface, host-engine gate, and entry gate

P8-A (§1–§8 of the doc) inventories the ArkUI global surface and gates it; it
implements no facade semantics. P8-B adds an independent **entry** gate that
executes the committed complex HAP's `pages/Index` record on the image 1.1
runtime with `arkts/p8/facade.js` and asserts the static first frame. The two
gates have different objects and different red states. The narrative, the
full 71-name table, and the P8-B boundary list are in
[docs/P8-FACADE-GAP.md](../../docs/P8-FACADE-GAP.md).

## Files

| file | meaning |
|---|---|
| `p8_surface.py` | `extract` prints the per-record TSV; `gate` builds one probe per app and runs it in the host engine |
| `facade-assertions.tsv` | shape assertions for the globals the facade owns (`name<TAB>JS expression[<TAB>detail]`) |
| `implemented.txt` | globals the facade currently owns (today exactly `ViewPU`, `Column`, `Text`) |
| `runtime-provided.txt` | globals the image runtime provides, not the facade (`JSON`, `Reflect`); a present name must be in this file or `implemented.txt` |
| `expected-gap.tsv` | the 59-row `(app, record, name, calls)` missing baseline used as the run-all ratchet; duplicate `(app, record, name)` rows are rejected |
| `entry_host.c` | P8-B host: `dlopen` the image `libark_jsruntime.so`, optionally execute a facade script abc with `JSNApi::Execute`, then execute the HAP's `ets/modules.abc` record with `ExecuteModuleBufferSecure` |
| `build-entry-host.sh` | builds `entry_host` against the image sysroot/loader (OHOS clang; output defaults to `native/engine/out/entry_host`) |
| `p8_entry.py` | P8-B gate driver: sha-check the HAP, extract `modules.abc`, build facade+host into scratch, run, parse `HAPSIM-P8-ENTRY-*`/`HAPSIM-VIEW-TREE`, assert strict or compare baseline |
| `entry-expected.tsv` | P8-B ratchet: real observed `state=ok` entry result (`record`, `ohm`, `tree_n`, `tree_text`, sha256 of the text field); `state=missing` + `missing`/`stage` when entry is still red |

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
```

Environment overrides: `HAPSIM_IMAGE_SYSROOT`, `HAPSIM_ENGINE`,
`HAPSIM_CLI`, `ES2ABC`, `ARK_DISASM`.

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
(`arkts/bootstrap`), not the independent P8-B entry facade (see the entry-gate
section below, which has its own `entry-expected.tsv`). It is not a snapshot
to refresh casually:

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

## P8-B entry gate

The facade lives at `arkts/p8/facade.js` (plain script, **not** module;
`arkts/p8/build.sh` compiles it). It installs 17 globals and deliberately has
no `{}`/Proxy fallback: an unimplemented global stays absent and surfaces as
the runtime's own `ReferenceError`. After the installs it walks its own
`REQUIRED` list and checks `typeof globalThis[name]`; a missing one prints
`HAPSIM-P8-FACADE-FAIL reason=missing-global name=<n>` and throws (the host
then reports `FACADE ok=0`). The `globals=` field of `HAPSIM-P8-FACADE-OK` is
generated from that same list, so deleting an install for a global the first
frame never calls cannot leave a green entry with a false roster. The D0
`bootstrap.js` and the `--with-arkui` default path are untouched; the entry
host executes the facade only when given `--hapsim-p8-facade <abc>`, and then
prints its own `HAPSIM-P8-FACADE-OK` line.

The gate executes the committed HAP record with the real panda key URL
`@bundle:&entry/src/main/ets/pages/Index&`. It asserts: no pending
`ReferenceError`, `HAPSIM-VIEW-TREE n >= 12`, the title `P6 COMPLEX HOME`, and
the five `OPEN *` rows in array order. Scope is only this static first frame;
Detail/Settings, dynamic ForEach, List scroll, `setTimeout`, and
`aboutToAppear` are not implemented or executed.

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
or `.sha256`, es2abc, OHOS clang, baseline). The 120 s wrapper timeout
becomes an explicit red (`reason=timeout`), never a pass.

Baseline rules: `entry-expected.tsv` is written from a real run. A red entry
uses `state missing`, the name parsed from the real ReferenceError, and
`stage 1` (HAP record execution). A green entry uses `state ok` plus
`record`, `ohm`, `tree_n`, `tree_text`, and `tree_text_sha256`. Keys are
unique: like P8-A, a repeated key is rejected instead of silently replacing
the earlier value. Never add a name that the host did not actually report.
