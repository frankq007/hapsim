# P6 differential: hapsim preflight vs. emulator install

Evidence tooling for comparing `hapsim <hap>` against the real emulator's
`hdc install`. **Not a gate** -- nothing in `run-all.sh` calls it, and it needs
a running phone7 emulator, the SDK signing material and Java.

- [`build_corpus.py`](build_corpus.py) -- deterministic corpus builder
  (standard library only). Writes `corpus/*.hap|hsp`, `corpus/manifest.tsv`
  (id, sha256, file, source, category, expect, notes, companion, bundle) and
  `corpus/SHA256SUMS`; two runs produce identical bytes. The P6-D mutator is
  imported, not modified.
- [`run_diff.py`](run_diff.py) -- the unattended runner. For each sample: run
  `hapsim <hap> --json` (stdout/stderr kept apart), sign a copy with a debug
  profile whose `bundle-name` matches the sample and whose `device-ids` is the
  guest UDID, verify the bundle is absent, install (installing a manifest
  `companion` HSP first for combination samples), record hdc's message text
  (rc is always 0), uninstall everything it installed, and re-check. It has a
  per-sample timeout, one retry when no verdict is attributable, an emulator
  restart on loss of the hdc target, a total wall-clock cap, and writes
  `samples.tsv`, `report.csv`, `report.md`, per-sample evidence and
  `SHA256SUMS` after every sample (a fatal error still leaves a report).
- [`corpus/`](corpus/) -- the 60 committed samples.
- [`evidence/`](evidence/) -- recorded outputs. `p6k/` is the current 60-sample
  round; `pre-fix/` and `post-fix/` are the historical P6-G 23-sample rounds
  (`mutation/red.txt|green.txt` is the bundleName mutation evidence).

Method, full table, classification and limits:
[docs/P6-DIFFERENTIAL.md](../../docs/P6-DIFFERENTIAL.md).

Reproduce:

```sh
python3 -I tools/apps/differential/build_corpus.py
tools/emulator/start.sh
python3 -I tools/apps/differential/run_diff.py --out /tmp/p6k-evidence
tools/emulator/stop.sh
```

Useful runner flags: `--device-id` (required when more than one target is
connected), `--sample-timeout`, `--total-timeout`, `--retries`, `--no-restart`,
`--only id,id`, `--resume`.

Safety: the runner refuses unless `hdc list targets` reports exactly one target
(or the explicit `--device-id`), refuses a non-loopback target without
`--allow-remote`, never installs on a physical device, refuses if the sample's
bundle is already present (except the HSP of the same combination), and only
uninstalls bundles it just installed.
