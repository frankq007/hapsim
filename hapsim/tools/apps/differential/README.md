# P6-G differential: hapsim preflight vs. emulator install

Evidence tooling for one round of comparing `hapsim <hap>` against the real
emulator's `hdc install`. **Not a gate** -- nothing in `run-all.sh` calls it,
and it needs a running phone7 emulator, the SDK signing material and Java.

- [`build_corpus.py`](build_corpus.py) -- deterministic corpus builder
  (standard library only). Writes `corpus/*.hap|hsp` and
  `corpus/manifest.tsv` (id, sha256, source, category). The P6-D mutator is
  imported, not modified.
- [`run_diff.py`](run_diff.py) -- for each sample: run `hapsim <hap> --json`,
  sign a copy with a debug profile whose `bundle-name` matches the sample and
  whose `device-ids` is the guest UDID, verify the bundle is absent, install,
  record hdc's message text (rc is always 0), uninstall on success, and
  re-check. Writes `evidence/{pre,post}-fix/`.
- [`corpus/`](corpus/) -- the 20 committed samples.
- [`evidence/`](evidence/) -- recorded outputs (`samples.tsv`, `hapsim.log`,
  `device.log`, `device-versions.txt`, `SHA256SUMS`) plus the
  `mutation/red.txt|green.txt` pair for the bundleName fix.

Method, full table, classification and limits:
[docs/P6-DIFFERENTIAL.md](../../docs/P6-DIFFERENTIAL.md).

Reproduce:

```sh
python3 -I tools/apps/differential/build_corpus.py
tools/emulator/start.sh
python3 -I tools/apps/differential/run_diff.py --out /tmp/p6g-evidence
tools/emulator/stop.sh
```

Safety: the runner refuses unless `hdc list targets` reports exactly one
target, never installs on a physical device, refuses if the sample's bundle is
already present, and only uninstalls the bundle it just installed.
