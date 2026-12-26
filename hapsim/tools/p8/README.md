# tools/p8 — P8-A facade surface + host-engine gate

P8-A only inventories the ArkUI global surface and gates it. It implements no
new facade semantics. The narrative and the full 71-name table are in
[docs/P8-FACADE-GAP.md](../../docs/P8-FACADE-GAP.md).

## Files

| file | meaning |
|---|---|
| `p8_surface.py` | `extract` prints the per-record TSV; `gate` builds one probe per app and runs it in the host engine |
| `facade-assertions.tsv` | shape assertions for the globals the facade owns (`name<TAB>JS expression[<TAB>detail]`) |
| `implemented.txt` | globals the facade currently owns (today exactly `ViewPU`, `Column`, `Text`) |
| `runtime-provided.txt` | globals the image runtime provides, not the facade (`JSON`, `Reflect`); a present name must be in this file or `implemented.txt` |
| `expected-gap.tsv` | the 59-row `(app, record, name, calls)` missing baseline used as the run-all ratchet; duplicate `(app, record, name)` rows are rejected |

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

`expected-gap.tsv` is a ratchet, not a snapshot to refresh casually:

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
