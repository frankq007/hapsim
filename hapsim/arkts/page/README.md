# arkts/page — P5-D0 minimal page (default off)

The first ArkUI-shaped page `hapsim_engine` can execute on the image's **1.1
ArkTS runtime** (`libark_jsruntime.so`, panda `JSNApi`).  It is a decision-gate
artifact, not a renderer: it proves `@Component`-equivalent code → node tree →
host frame sink, with `appStarted=false`.  Pixels are P5-D1.

Reached only through `hapsim run --with-arkui` (conf keys `arkui_page_*`).
Without the switch neither this directory nor the facade participates in a run.

## Why this is hand-written, not decorator syntax

`es2abc` (the only compiler in this workspace) rejects decorators:

```text
$ es2abc --module --merge-abc --record-name com/hapsim/Hello hello.js
SyntaxError: Decorators are not valid here. [hello.js:1:1]
```

`hello.js` is therefore the form the ArkUI compiler would have generated for

```ts
@Component
struct Hello {
  build() { Column() { Text("hello") } }
}
```

— a `ViewPU` subclass whose `initialRender()` calls `observeComponentCreation2`
with the `Column`/`Text` component builders.  Nothing is fabricated: the same
`es2abc` compiles it and the facade supplies the globals.

## Two runtime facts that shape the artifact

1. **One abc per VM.**  A second `JSNApi::ExecuteModuleBufferSecure` on the
   same `EcmaVM` fails (`ok=false`, pending exception) for *any* buffer,
   including a plain `print()` script; `Execute`, `ExecuteModuleBuffer`,
   `ExecuteModuleFromBuffer`, `ExecuteSecureWithOhmUrl` and
   `SetModuleName`/`SetModuleInfo` do not change that.  The image really runs
   one merged `modules.abc` per app.  So `arkuiRender` cannot live in a
   separate page abc executed after the bootstrap: `build.sh` merges
   `bootstrap.js` + `hello.js` into the single record `com.hapsim.Bootstrap`,
   which then exports both `main` and `arkuiRender`.
2. **Facade ordering.**  The facade globals are installed by `Bootstrap.main`
   at runtime, i.e. *after* the module record is instantiated.  A top-level
   `class Hello extends ViewPU` would throw during instantiation, so the class
   is created inside `arkuiRender()`.

## Build and verify

```bash
arkts/page/build.sh [OUT]        # default .work/sysroot/system/framework/hapsim-arkui.abc
# or the engine's own run:
hapsim run com.hapsim.bootstrap --with-arkui --config-only ...
```

`build.sh` concatenates the two sources into one module record and then runs
`ark_disasm` on the output, failing the build unless the record exports both
`main` and `arkuiRender`.  A reproducible manual check:

```bash
es2abc --module --merge-abc --target-api-version 26 \
  --record-name com/hapsim/Bootstrap --output /tmp/arkui.abc combined.js
ark_disasm /tmp/arkui.abc /tmp/arkui.pa
grep 'local_name: \(main\|arkuiRender\),' /tmp/arkui.pa
```

## Globals this page needs (the D0 facade minimum)

`arkts/page/hello.js` loads exactly three globals (verify with
`ark_disasm` + `grep tryldglobalbyname`): **`ViewPU`, `Column`, `Text`**.
`arkts/bootstrap/bootstrap.js` installs them (plus `__hapsim_frameSink` and
`__hapsim_arkui`) only when the engine passes `--hapsim-arkui`.

## What the real image HAP needs (ams census)

`ark_disasm` on the image's `ams` HAP (`ets/modules.abc`) lists these
`tryldglobalbyname` names, by frequency:

| count | global | D0 |
|---|---|---|
| 318 | `ViewStackProcessor` | deferred |
| 212 | `Text` | **implemented** |
| 151 | `Flex` | deferred |
| 121 | `console` | runtime-provided (`print` used instead) |
| 100 | `Image` | deferred |
| 79 | `Button` | deferred |
| 63 | `JSON` | runtime-provided |
| 45 | `If` | deferred |
| 44 | `ViewPU` | **implemented** |
| 41 | `Row` | deferred |
| 37 | `Column` | **implemented** |
| 36 | `ItemAlign` | deferred |
| 34 | `ListItem` | deferred |
| 30 | `ObservedPropertySimplePU` | deferred |
| 24 | `FontWeight` | deferred |
| 23 | `FlexAlign` | deferred |
| 18 | `ObservedPropertyObjectPU` | deferred |
| 18 | `FlexDirection` | deferred |
| 17 | `LocalStorage` | deferred |
| 16 | `TextAlign`, `Scroll`, `Math` | deferred / runtime |
| 15 | `loadDocument`, `ForEach` | deferred |
| 14 | `Number`, `SubscriberManager`, `Reflect` | runtime / deferred |
| 13 | `SubscriberManager`, `TextOverflow` | deferred |
| 12 | `TextOverflow` | deferred |
| 11 | `Stack` | deferred |
| 9 | `Grid`, `Panel` | deferred |
| 8 | `ButtonType`, `Alignment` | deferred |
| 7 | `UIExtensionComponent`, `Swiper`, `DialogAlignment`, `Checkbox`, `AppStorage` | deferred |
| 6 | `registerNamedRoute`, `RelativeContainer`, `DialogButtonStyle` | deferred |
| 5 | `GridItem` | deferred |
| 4 | `__Common__` | deferred |
| 3 | `getContext`, `VerticalAlign`, `List`, `ImageFit` | deferred |
| 2 | `Visibility`, `SynchedPropertySimpleOneWayPU`, `String`, `Map`, `LazyForEach`, `HorizontalAlign`, `EdgeEffect`, `DialogButtonDirection`, `Color`, `Boolean` | deferred |
| 1 | `SynchedPropertyObjectTwoWayPU`, `Scroller`, `ScrollDirection`, `Promise`, `PanelType`, `PanelHeight`, `ObservedObject`, `CustomDialogController`, `Context`, `BarState`, `AlertDialog` | deferred |

The D0 facade is intentionally the hello-page minimum, not this list.  A page
that needs a deferred global fails at execution (`ReferenceError` → typed
`arkui-page-failed`), never silently.

## Facade deviations from real ArkUI

1. Not ArkUI: a ~120-line declarative node recorder, `scope=simulated`.
2. `observeComponentCreation2` calls the update function once with
   `isInitialRender=true`; no reactivity, no re-render, no partial update.
3. Component builders support only `create()`/`pop()` and `Text.create(value)`;
   no attributes, modifiers, layout, styles, or child access.
4. `ViewPU` is a plain constructor with `observeComponentCreation2` and
   `aboutToBeDeleted`; no state variables, `LocalStorage`, `AppStorage`, or
   lifecycle beyond `initialRender`.
5. No `ViewStackProcessor`, `If`/`ForEach`/`LazyForEach`, state classes, or
   enums; they are deferred to P5-D1/D3.
6. The frame sink is a log sink (`HAPSIM-FRAME-SINK-CALL`); no pixels, no
   surface, no render service (P5-D1).
7. The page class is created inside `arkuiRender()` rather than at module
   top level (facade ordering, above).
8. Bootstrap and page share one module record (one-abc rule), whereas a real
   app abc holds many records.
