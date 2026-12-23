# native/wm — P5-D2 local window facade

A same-SONAME `libwm.z.so` that implements exactly the window surface the
P5-D2 caller uses, so `--with-wm` can drive the D1 frame sink through a
real `OHOS::Rosen::Window` object without the image window stack.

## Scope (read this first)

- The caller is **our own** native facade (`facade.cpp` → runtime shim →
  engine), built from the same headers as the local `Window` object.
- There is **no promise** that image-prebuilt ACE/AbilityRuntime can
  virtual-call this object.  The image `window.h` differs: `SetPrivacyMode`
  is vtable slot 108 there and 88 in the source tree used here (measured;
  see `surface/vtable_image_baseline.txt` and DESIGN §18.3).
- The real image `libwm.z.so` is never dlopened, and only the main sysroot
  is used (`DT_NEEDED` is exactly `libc++.so`, `libutils.z.so`, `libc.so`;
  no p06 closure).

## Build

```sh
native/wm/build.sh          # -> native/shims/out/x86_64/libwm.z.so + wm_probe
```

The build needs `OHOS_SRC` (default `/home/frankq/openharmony`) for
`window.h`/`window_option.h`/`context.h` and the SDK clang.  The shadow
`shadow/__config_site` changes only `_LIBCPP_ABI_NAMESPACE` to `__h` and
must be the first include path.

## Exports and fail-closed loading

`surface/wm.map` (version node `1.0`, `local: *`) exports only:

- `WindowOption::{C1,C2,SetWindowName,SetWindowType,SetWindowMode}`,
- `hapsim_wm_create` / `hapsim_wm_show` / `hapsim_wm_destroy` /
  `hapsim_wm_version`.

There is **no `Window::Create` export** (PM 2026-12-24 decision A): the
facade calls it inside this same DSO, so the call binds at link time and
never enters the dynamic table.  `WindowOption` alone cannot construct a
`Window`.  Every other `Window` entry is absent, so a consumer that expects
it fails at load time instead of binding to a half-object.

## Behaviour

- `Window::Create` returns a `HapsimLocalWindow` whose `Show` invokes the
  registered D1 sink callback (`hapsim_frame_sink_write`) and returns its
  frame number and hash.  `Destroy` releases the window.
- `GetSurfaceNode()` returns null and prints
  `HAPSIM-WM-SURFACE surface=none detail=rs-surface-not-provided`: the
  surface is the frame-sink handle, not an `RSSurfaceNode`.
- The nine other overridden `Window` methods the D2 path never calls
  (`Hide`/`MoveTo`/`Resize`/`RequestFocus`/`Maximize`/`Minimize`/`Restore`/
  `SetFullScreen`/`GetUIContent`) print
  `HAPSIM-WM-UNIMPL method=… result=unsupported` and return
  `WM_ERROR_DEVICE_NOT_SUPPORT`.  This is a closed list, not a general
  property: every `Window` virtual not overridden keeps the base class
  default (some return `WM_OK`), a known D2 deviation the D2 call path
  never reaches.  The probe calls `Hide`/`Resize` directly to pin it.
- `context_stub.*` is a minimal `AbilityRuntime::Context` (safe empty values,
  bundle name `com.hapsim.bootstrap`) used only to satisfy the `Create`
  signature.

## Checks

```sh
python3 -I native/wm/vtable_check.py --obj native/shims/out/x86_64/local_window.o
tests/integration/p5d2.sh
```

`vtable_check.py` locks the local object (506 entries / 503 function
entries, named slots 0/54/57/88/162) and the committed image baseline
(`WindowSceneSessionImpl` main group 692, `SetPrivacyMode` 108 vs source 88).
`--image-so`/`HAPSIM_WM_IMAGE_LIBWM` is an optional extra check for machines
that have a copy of the image library; the gate never needs p06.
