# ForEach reorder on a real device: MOVE or RECREATE?

Device observation for [GAP §12.8](../../../../docs/P8-FACADE-GAP.md#128-动态-foreachkeyed-diff本-facade-的文档化模型已设备验证):
does real ArkUI, when a keyed `ForEach` is reordered at runtime, keep the
surviving rows (move: same inspector id, item builder not re-run) or
re-create them (new inspector id, builder re-run)?

## Verdict

**MOVE.** All three keys survive, the inspector `hashcode` of every row is
identical before and after the reorder, and the item builder does not run
again (the post-click hilog slice is byte-identical to the pre-click slice).

Raw evidence, run 1 (window 27; see `run1/uitree/` and the canon files):

| row | hashcode before | list order before | hashcode after | list order after |
|---|---|---|---|---|
| `fr_row_one` | `27:15` | 0 (`[56,192][329,266]`) | `27:15` | 1 (`[56,280][329,354]`) |
| `fr_row_two` | `27:16` | 1 (`[56,280][329,354]`) | `27:16` | 2 (`[56,368][329,442]`) |
| `fr_row_three` | `27:17` | 2 (`[56,368][371,442]`) | `27:17` | 0 (`[56,192][371,266]`) |

Run 2 has the same per-node `:N` (`15/16/17`) and the same order; only the
host window prefix differs (`27:` -> `28:`).

`logs/0001-01-before-reorder.hilog.txt` and
`logs/0002-02-after-reorder.hilog.txt` are byte-identical in each run: three
`HAPSIM_FR_BUILDER key=<item>` lines with the same timestamps, so the builder
ran once per row at first render and never again after the reorder. The
button click at `(628,1151)` therefore reused all surviving rows.

Because the reordered array keeps all three keys, there is no newly added key
whose builder call could appear; the only builder-execution question is the
survivors', answered above.

## Fixture

`tools/apps/foreach-reorder`, bundle `com.hapsim.foreachreorder`, entry module
`entry`, ability `EntryAbility`. One page, no router, no timers; the only
device module is hilog.

- `@State items: string[] = ['one','two','three']`
- keyed `ForEach` (key generator `(item) => item`) inside a `List`; each row is
  `Text('ROW <item>').id('fr_row_<item>')`
- the item builder calls `rowFontSize(item)`, which logs
  `HAPSIM_FR_BUILDER key=<item>` (tag `HAPSIM_FR`, domain `0xF003`) and returns
  the font size. ArkTS rejects a bare statement in the builder body, so the
  call is spelled as an attribute argument; it runs once per builder execution.
- `Button('REORDER').id('fr_reorder').onClick(() => this.items = ['three','one','two'])`

## Recording

Host: WSL2 Linux 6.6.87.2, `DISPLAY=:0` (WSLg), `/dev/kvm`, software Mesa
(llvmpipe). Toolchain: command-line-tools 26.0.1.450, Emulator 26.0.1.200, hdc
3.2.0e, hvigor 6.26.22; system image HarmonyOS 7.0.0.130 (API 26, x86).
Full `versions.txt` in `environment/`.

The HAP in `dist/` is 63973 bytes, sha256
`d57b80bdedb638bd37f83da42f51e0290c5a9173c349277ab865947d3e4e1dbf`, signed
with the SDK debug material for this guest UDID. The step script is
`dist/o5-steps.txt`, sha256
`0bc470f9c8c620dae7f0f244e81a5cd4032af93fd76a4a26f971cc1b76d60292`.

Commands (from the repo root; the emulator was started from a copy of the
deployed `phone7` instance by `tools/emulator/start.sh` and stopped by
`tools/emulator/stop.sh` after both runs):

```bash
export DISPLAY=:0
tools/emulator/start.sh
HDC=/opt/command-line-tools/sdk/default/openharmony/toolchains/hdc
UDID=$($HDC -t 127.0.0.1:5555 shell bm get -u | tr -d '\r' | grep -E '^[0-9A-Fa-f]{32,}$')
tools/apps/foreach-reorder/build.sh --device-id "$UDID"

# run 1 (product record path; installs, launches, 2 captures, selfcheck replay)
./target/debug/hapsim record --via-emulator --out /tmp/fr-ev/run1 \
  --bundle com.hapsim.foreachreorder \
  --hap tools/apps/foreach-reorder/dist/entry-default-signed.hap \
  --steps-file tools/apps/foreach-reorder/dist/o5-steps.txt \
  --hdc "$HDC" --profile config/profiles/phone.json --hilog-tag HAPSIM_FR

# run 2, same boot: force-stop so launch really rebuilds, clear the log ring
$HDC -t 127.0.0.1:5555 shell aa force-stop com.hapsim.foreachreorder
$HDC -t 127.0.0.1:5555 shell hilog -r
./target/debug/hapsim record --via-emulator --out /tmp/fr-ev/run2 ... (same options)

tools/emulator/stop.sh
```

Each record: `capture 01-before-reorder` (first frame + UITree + hilog) ->
`click fr_reorder` -> `capture 02-after-reorder`. Both runs exited 0 and the
in-record host replay passed.

## Two runs, same verdict

`run1/manifest.json` and `run2/manifest.json` are byte-identical (sha256
`ca7adf5f6203130e38ece048107ef8793eba81cb135a2ed3e8b2f7af0cc20362`): same frame
sha and canonical-UITree sha per step (`118e2104...`/`a259972a...` before,
`ad23d5a7...`/`9f534a49...` after). The raw per-step UITree JSON differs only
in the host window prefix (`hostWindowId`/`hashcode`/`hierarchy` `27` vs `28`),
which a new launch changes; every node-local number is identical. So both runs
give MOVE.

Screenshots: `screenshots/before.png` is the first frame captured by the
product record path (`run1/emulator/evidence/screenshot.png`).
`screenshots/after.png` was taken with `tools/emulator/screenshot.sh` right
after run 2 while the reordered state was still on screen (the device dump
next to it showed `three, one, two` with hashcodes `28:17/28:15/28:16`).

## What is committed here

Per run: `manifest.json`, `record-info.json`, `input/events.json`, both raw
UITree JSON files and canonical text, and both hilog slices. `SHA256SUMS`
covers exactly the committed files.

The record's own per-step frames (`frames/0001-*.png`, `frames/0002-*.png`)
are 1539343-byte uncompressed 418x920 PNGs each (6.2 MB for both runs), so
they are not committed. Their shas stay in each run's `manifest.json`
(`steps[].frame.sha256`, and `finalState.frameSha256`), and the record tree
remains replayable on the recording host under `/tmp/fr-ev/`. The record's
generated `SHA256SUMS` (which names those frames) is likewise not committed;
`SHA256SUMS` at this directory's root is the committed-file manifest.
