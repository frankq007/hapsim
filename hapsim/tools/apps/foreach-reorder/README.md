# ForEach reorder observation app

Status: **evidence app (2026-12-27)**. Not a gate: `tests/integration/run-all.sh`
does not call it, and the emulator dependency stays out of the hard gates.

This is the smallest ArkTS HAP that answers one question on a real device:
when a keyed `ForEach` array is reordered at runtime, does ArkUI **move** the
surviving rows (same inspector id, item builder not re-run) or **re-create**
them (new id, builder re-run)? The answer is committed in
[evidence/NOTES.md](evidence/NOTES.md): **MOVE**, which makes the shared
facade's keyed model in GAP §12.8 device-supported.

## Shape

```text
AppScope/app.json5                 bundle com.hapsim.foreachreorder
build.sh                           copied from tools/apps/components/build.sh
entry/src/main/ets/pages/Index.ets one page: keyed ForEach + reorder button
dist/                              signed debug HAP + .sha256 + o5-steps.txt
evidence/                          two product-path recordings + analysis
```

Page (`Index.ets`):

- `@State items: string[] = ['one','two','three']`
- keyed `ForEach` (key = the item) inside a `List`; `Text('ROW <item>')` with
  `.id('fr_row_<item>')`
- the item builder calls `rowFontSize(item)`, which emits
  `HAPSIM_FR_BUILDER key=<item>` (hilog tag `HAPSIM_FR`); ArkTS forbids a bare
  statement in the builder body, so the call is an attribute argument
- `Button('REORDER').id('fr_reorder')` whose real `onClick` sets
  `this.items = ['three','one','two']`

No router, no timers, no device module besides hilog.

## Build

Same DevEco/hvigor path as `tools/apps/components`; the debug profile needs
the running emulator's UDID:

```bash
HDC=/opt/command-line-tools/sdk/default/openharmony/toolchains/hdc
UDID=$($HDC shell bm get -u | grep -E '^[0-9A-Fa-f]{32,}$')
tools/apps/foreach-reorder/build.sh --device-id "$UDID"
```

`--unsigned` stops after hvigor. Outputs in `dist/`:
`entry-default-signed.hap` + `.sha256`, `build.log`, `o5-steps.txt`.

## Record

`dist/o5-steps.txt` has two captures around one click:

```text
capture 01-before-reorder
expect 01-before-reorder fr_row_one|Text|ROW one
...
click fr_reorder
capture 02-after-reorder
...
```

```bash
./target/debug/hapsim record --via-emulator --out /tmp/fr-ev/run1 \
  --bundle com.hapsim.foreachreorder \
  --hap tools/apps/foreach-reorder/dist/entry-default-signed.hap \
  --steps-file tools/apps/foreach-reorder/dist/o5-steps.txt \
  --hdc "$HDC" --profile config/profiles/phone.json --hilog-tag HAPSIM_FR
```

See `evidence/NOTES.md` for the device/toolchain identity, both runs, and the
per-row hashcode comparison.
