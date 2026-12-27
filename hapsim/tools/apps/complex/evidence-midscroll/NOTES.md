# One non-bottom sub-row List scroll on the complex Settings page

Evidence (a) for [GAP §12.9](../../../../docs/P8-FACADE-GAP.md#129-list-窗口化证据不足b-工作流-stop不改产品语义):
a single, deliberately short swipe on the complex Settings list, then the
UITree, to see whether a **partially cut top row** pins the window start rule.
Product semantics are unchanged (still full-build + offset, §12.6).

## Verdict

One low-velocity swipe inside row 0 moves the list by **104 px (run 1) / 103 px
(run 2)** — 0.71 / 0.70 of the 147 px row stride. The built set is still rows
`0..11` (12 items, no tail), but the top row is now **clipped to 29/30 visible
px** and the bottom row is clipped to 125/124 px. Both edges of the window are
therefore "partially visible rows are still built".

This **kills `start=ceil(o/147)` and `start=round(o/147)`** (they predict
`1..12`, but row 0 is present and row 12 is absent) and the **px-literal
`clamp(o,0,13)`** reading (`13..24`). It does **not** separate
`start=floor(o/147)` from the geometric-intersection rule — they coincide at
this offset — and it does **not** kill the bottom-clamp fragment ("start 0
unless scrolled to the end"), because a sub-row offset already yields start 0.
So the sample narrows the family but does not leave one unique rule; see the
rule table below. No implementation is proposed.

## Fixture

`tools/apps/complex` (`com.hapsim.p6complex`), Settings page: a `List({space:4})`
of 24 rows (`p6_settings_row_0..23`, each 38 vp = 133 px) plus one tail item
(`p6_settings_tail`), 25 items total. Measured geometry (same as §12.9): List
bounds `[70,772][1186,2410]`, viewport **H = 1638 px**, row **stride 147 px**
(133 px row + 14 px space), content height 3661 px, max scroll **2023 px**.

## Step script

`dist/o5-steps-midscroll.txt`, sha256
`091aca95e8e333ff75b15d8cab9282115c6a04b4f53315e89e458cf7f193a27d`. The
smallest chain that reaches the list and stops above the bottom:

```
capture 01-home
page 01-home pages/Index
expect 01-home p6_home_title|Text|P6 COMPLEX HOME
click p6_home_settings
capture 02-settings
page 02-settings pages/Settings
expect 02-settings p6_settings_title|Text|P6 SETTINGS
expect 02-settings p6_settings_state|Text|P6-SETTINGS-STATE: off
expect 02-settings p6_settings_row_0|Text|P6-SETTING-ROW-0
swipe p6_settings_row_0 200
capture 03-settings-midscroll
page 03-settings-midscroll pages/Settings
expect 03-settings-midscroll p6_settings_title|Text|P6 SETTINGS
expect 03-settings-midscroll p6_settings_state|Text|P6-SETTINGS-STATE: off
```

**Swipe geometry.** The file grammar's swipe is `<node-id> <velocity>`; the
record tool derives the pixels from the node's bounds (no hard-coded
coordinates): horizontal centre, from 95 % to 5 % of the node height, and the
5th `uitest uiInput swipe` argument is **velocity (px/s)**, not a duration
(DESIGN §19 / P7-B §1.3). From row 0 bounds `[70,772][1186,905]`:

| field | value |
|---|---|
| target node | `p6_settings_row_0` (bounds `[70,772][1186,905]`, height 133) |
| start point | `(628, 898)` = cx, y0 + floor(133·19/20) |
| end point | `(628, 778)` = cx, y0 + floor(133/20) |
| finger travel | 120 px = 0.82 stride, bottom → top (content up, offset increases; scroll direction = down the list) |
| velocity | 200 px/s (the uitest minimum; low velocity keeps the fling short) |

`p6_settings_row_0` is the swipe target on purpose: the tool's travel is 90 %
of the target's bounds height, so swiping the **List** node (`p6_settings_rows`,
H = 1638) would travel 1474 px ≈ 10 rows, while swiping a **row** (133 px)
travels ~120 px < one stride — the requested fractional distance. The list
clamps at 2023 px, so neither run can reach the bottom.

## Recording

Host: WSL2, `DISPLAY=:0` (WSLg), `/dev/kvm`, llvmpipe. Emulator started from a
copy of deployed `phone7` by `tools/emulator/start.sh`, stopped after both runs
by `tools/emulator/stop.sh`. The guest UDID
`454D5504…000` matches the committed signed HAP (sha256
`70e2f28cc4f121bc97846856cc9da4e46cb54dede1bbcf91a5e7eb253de5e937`,
98454 bytes). Full `versions.txt` in `environment/`.

```bash
export DISPLAY=:0
tools/emulator/start.sh
HDC=/opt/command-line-tools/sdk/default/openharmony/toolchains/hdc
# run 1
./target/debug/hapsim record --via-emulator --out /tmp/midscroll-ev/run1 \
  --bundle com.hapsim.p6complex \
  --hap tools/apps/complex/dist/entry-default-signed.hap \
  --steps-file tools/apps/complex/dist/o5-steps-midscroll.txt \
  --hdc "$HDC" --profile config/profiles/phone.json --hilog-tag HAPSIM_P6
# run 2, same boot: force-stop so the launch really rebuilds, clear the log ring
$HDC -t 127.0.0.1:5555 shell aa force-stop com.hapsim.p6complex
$HDC -t 127.0.0.1:5555 shell hilog -r
./target/debug/hapsim record --via-emulator --out /tmp/midscroll-ev/run2 ... (same options)
tools/emulator/stop.sh
```

Both runs exited 0 and the in-record host replay self-check passed (each prints
`HAPSIM-REPLAY-DONE steps=3 frames=3 … ok`).

## Measurements (from the after-scroll UITree)

Offset is derived from the **first built row's bounds versus its pre-scroll
bounds** (row stride 147 px), never from the swipe delta:
`o = pre_row0.bottom − post_row0.bottom = 905 − 801/802`.

| run | offset o | o / 147 | built rows | count | tail | row 0 visible | row 11 visible | canon 02 == 03 |
|---|---|---|---|---|---|---|---|---|
| 1 | **104 px** | 0.7075 | `0..11` | 12 | no | 29 px (`[70,772][1186,801]`) | 125 px (clipped at 2410; unclipped bottom 2418) | yes |
| 2 | **103 px** | 0.7007 | `0..11` | 12 | no | 30 px (`[70,772][1186,802]`) | 124 px (clipped at 2410; unclipped bottom 2419) | yes |

Cross-checks: row 1 top gives the same offset (919 − 815/816 = 104/103), and
row 0 is built **despite** being only 29/30 px visible, so partially visible
rows at **both** edges are built. The tail item (index 24) is far below the
window and is not built. The canonical UITree excludes bounds, so before and
after are byte-identical in all three per-step canon files across both runs
(`e78b0e86…` for steps 02 and 03): a sub-row scroll changes no id/text, which
is exactly why the id set, not the frame, answers the start-rule question.

Two-run note: the step-3 **frames** differ (run 1 `cc0b901a…`, run 2
`54bb9c02…`) because the fling settles 1 px apart; the **canonical** sets are
identical. The low-velocity fling was near-deterministic here (1 px), unlike
the "tens of pixels" warning for mid-list flings in P7-B §1.2 — but the sample
is still an observation, not a reproducibility promise.

## Rule elimination

Candidate start rules for offset `o` (px), stride `S = 147`, item height 133,
`H = 1638`, `N = 25`, `C = 12`; predicted built set:

| rule | 05 (o=0) | 07 (o=2023, bottom) | new (o≈104) | survives 05+07+new? |
|---|---|---|---|---|
| `start = floor(o/S)`, 12 items | 0..11 | 13..24 | **0..11** ✓ | **yes** |
| `start = ceil(o/S)`, 12 items | 0..11 | 14..25 (out of range) | **1..12** ✗ | **no** |
| `start = round(o/S)`, 12 items | 0..11 | 14..25 (out of range) | **1..12** ✗ | **no** |
| `start = offset` (raw; builder floors) | 0..11 | 13..24 | 0..11 | yes (≡ floor) |
| `start = clamp(o, 0, 13)` (px literal) | 0 | 13 | **13..24** ✗ | **no** |
| `start = clamp(floor(o/S), 0, 13)` | 0..11 | 13..24 | 0..11 | yes (≡ floor; the clamp never binds for o ≤ 2023) |
| geometric `[o, o+H]` (intersecting, partial counts) | 0..11 | 13..24 | **0..11** ✓ | **yes** |
| bottom-clamp ("start 0 unless at bottom") | 0..11 | 13..24 | 0..11 (start 0) | **yes, not killed** |

Reading of the result:

- **`ceil` and `round` die on the new sample.** Both give `floor + 1` when the
  fractional part is ≥ 0.5; here `o/S = 0.7075`, so they predict `1..12`,
  while the device builds `0..11`. This holds **even if** a bottom clamp is
  added to ceil/round, because at `o = 104` the clamp is inactive; that is the
  new discrimination the bottom sample could not give (at 07, raw ceil/round
  are out of range and only a clamp would rescue them).
- **`floor` and geometric are indistinguishable here.** With item height
  133 < stride 147, geometric `start` equals `floor(o/S)` for every offset
  whose fractional part is below `133/147 ≈ 0.905`; they differ only when the
  viewport top lies in the 14 px inter-row gap, where `floor` names a row whose
  bottom is already above the viewport (the device excludes it). At 0.707 they
  agree. A sample with `frac(o/S) ∈ [0.905, 1)` would separate them.
- **Geometric capacity is not a constant 12.** Over `o ∈ [0,2023]` the
  intersection rule yields 12 items for 1946 offsets and **13** for 78 (e.g.
  `o = 127`, when the bottom edge reaches the next row's top while the top row
  is still partially visible). 05, 07 and this sample all land on 12, so they
  do **not** pin "always exactly 12"; they pin "12 at these offsets".
- **Bottom-clamp is not killed.** Because the new offset is < 1 row, its start
  is 0 either way. A non-bottom swipe of **≥ 2 rows** (start would be > 0) is
  needed to kill it and to make `floor`/geometric produce a nonzero start.

## What this means for §12.9

The new sample rules out the ceil/round family and the px-literal clamp
reading, and confirms that partial rows at both edges belong to the window. It
leaves `floor ≡ geometric` (plus the gap refinement) and the bottom-clamp
fragment both consistent with all three committed samples. Per the STOP rule,
no rule is written as unique and no implementation is proposed. Two cheap
follow-ups would finish the job: (i) one non-bottom swipe of ≥ 2 rows (kills
bottom-clamp, forces a nonzero `floor` start); (ii) one offset with
`frac(o/S) ∈ [0.905, 1)` (separates `floor` from geometric). Neither is
implemented here.

## What is committed

Per run: `manifest.json`, `record-info.json`, `input/events.json`, both/all
per-step raw UITree JSON and canonical text, and the per-step hilog slices.
Top level: `screenshots/before.png`, `screenshots/after.png`,
`environment/versions.txt`, this file, and `SHA256SUMS` over exactly the
committed files.

`before.png` is the top-of-list state (offset 0, row 0 top = 772) and
`after.png` is run 2's mid-scroll state (offset 103, row 0 clipped to 30 px),
both full-resolution 1256×2760 device screenshots taken with
`tools/emulator/screenshot.sh`. `after.png` was captured while run 2's scrolled
state was still on screen; `before.png` after a velocity-20000 downward swipe
reset the same list to offset 0 (verified: row 0 `[70,772][1186,905]`,
rows `0..11`). These two resets are screenshot steps, not recorded inputs.

The record's own per-step frames (`frames/000{1,2,3}-*.png`) are masked
418×920 PNGs and are **not** committed; their shas stay in each run's
`manifest.json` and the trees remain replayable on the recording host under
`/tmp/midscroll-ev/`. The record-generated `SHA256SUMS` (which names those
frames) is likewise not committed; `SHA256SUMS` at this directory's root is the
committed-file manifest.
