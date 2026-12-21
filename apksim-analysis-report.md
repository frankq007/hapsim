# apksim（droidsim）详尽分析报告

> 分析日期：2026-12-18
> 分析对象：Android CLI 扩展包 `apksim`（内部代号 `droidsim`），版本 `0.1.0-bazel`
> 安装路径：`~/.android/cli/packs/1.1.17205650/apksim/`（706 MB）
> 构建来源：AOSP `android-17.0.0_r1`，`lunch aosp_cf_x86_64_phone-cp2a-userdebug`，API 37
> 分析方法：REA 工件登记 + ELF 符号/反汇编 + DEX 反汇编 + 字符串取证 + 真实启动验证
> 证据分级：**[观测]** 运行时直接看到；**[静态]** 二进制/文件中的确定证据；**[推断]** 由符号、路径、字符串组合推导

---

## 0. 结论摘要

**apksim 不是模拟器，而是一个“单应用 Android 运行时”：**

> 在一台普通 Linux x86_64（或 macOS arm64）主机上，用一个普通进程、一个窗口，
> 直接运行**一个真实 APK**。没有 Android 内核、没有虚拟机、没有 zygote、
> 没有 system_server、没有 Home/SystemUI、没有 binder 驱动。
> 系统服务是应用进程内的“伪对象”，binder 是进程内别名。

一句话架构：

```
Rust CLI（安装/预检/生成配置）
  → C++ launcher（载入宿主 ART + libandroid_runtime，创建 JVM）
    → Java 伪框架（com.droidsim.*：服务注册、ActivityThread、WM、PM）
      → 真实 AOSP 框架代码（framework.jar / HWUI / ICU / Minikin）
        → 宿主原生库（EGL/GLES、SDL2、网络、音频）
```

关键数字：

| 指标 | 数值 | 证据 |
|---|---:|---|
| 扩展包总大小 | 706 MB | `du -sh` |
| 平台/API | Android 17 / API 37 | `DIST` |
| Rust CLI | 2,641,392 B，stripped PIE | `file` / `readelf` |
| C++ launcher | 259,512 B，**未 strip** | `readelf -s` |
| 宿主框架 JNI 库 | `libandroid_runtime.so` 6,226,552 B / 4,354 个导出符号 | `nm -D` |
| 宿主库 | 86 个顶层 `.so` + 18 个 NDK 垫片 + 1 个 runtime = 105 文件 | `find` |
| sysroot | 245 MB；29 个 APEX 目录，226 个文件 | `find/du` |
| boot classpath | 52 个 jar | `bootclasspath.list` |
| Java 伪框架 | 1,094 个 class（其中 1,093 个 `com.droidsim.*`） | `dexdump` |
| 伪系统服务 | 264 个（53 个手写 + 210 个空壳） | 运行日志 |
| 机器可读事件 | 82 个 `DROIDSIM-RUN` 字符串（约 60+ 种事件） | dex strings |
| WebView | `webview.apk` 319 MB（Chromium 145） | 文件/运行日志 |
| 首帧（实测） | 约 0.44–0.7 s 到 idle | 本次复跑日志 |

**核心工程判断：** apksim 的杠杆不是“重写 Android”，而是**把 AOSP 尽量原样编译到宿主**，
只重写“设备相关”的薄层。它复用了真实 `framework.jar`、`libart.so`、HWUI、ICU、Minikin、
SQLite、Conscrypt，自己只写：

1. 进程内系统服务伪实现（Java）；
2. 宿主 JNI 运行时（C++，6.2 MB）；
3. 窗口/输入/vsync（C++ + SDL2）；
4. 安装与预检（Rust）；
5. 控制面与 adb 端点（Rust + Java）。

这直接决定了鸿蒙版 `hapsim` 的正确复刻路线：**宿主编译的方舟运行时 + ArkUI + AbilityRuntime，
加一层进程内伪 SA，而不是重写一个“鸿蒙模拟器”。**

---

## 1. 分析对象与方法

### 1.1 包结构指纹

`DIST` 文件：

```ini
version=0.1.0-bazel
commit=bazel
aosp_tag=android-17.0.0_r1
lunch=aosp_cf_x86_64_phone-cp2a-userdebug
android_release=17
api=37
```

`sysroot/droidsim/build-vars.sh` 进一步给出产品配置：
`PRODUCT_OUT=out/target/product/vsoc_x86_64`、`PLATFORM_SDK_VERSION=37`、
`PLATFORM_VERSION_CODENAME=REL`，以及 14 个平台 boot jar + 38 个 APEX boot jar 的清单。

`libandroid_runtime.so` 内部残留 Bazel runfiles 路径：

```
.../tools/vendor/google/apksim/native/hostegl/.../libhwui_droidsim_linux_import...
.../apksim_sdk/droidsim_aosp_sdk/... libbinder_imp ... libinput_imp ...
```

说明产品树位于 AOSP 内的 `tools/vendor/google/apksim`，用 Bazel 打包为 `//:apksim_dist`；
Rust 工具链全部 vendored（`zip`、`sha256`、`regex`、`json`、`shlex` 均有自带实现），
因此 CLI 是静态、无外部依赖、便于分发的。

### 1.2 方法

- **REA**：`open_binary` 登记工件，得到 SHA-256
  `00d17ac409de7503bfc5788a95ff41da5d3ea364bd5e074eb61e0a2604e69241`。
  本机未安装 Ghidra/Hopper，REA 深度 provider 不可用；因此反编译级结论改用
  `readelf`/`nm`/`objdump`/`dexdump`/`strings` 的等效静态取证，并用真实启动交叉验证。
- **ELF 静态分析**：`bin/apksim`（Rust CLI）、`host/bin/apksim_engine`（C++ launcher）、
  `host/lib64/droidsim/libandroid_runtime.so`、18 个 bionic 垫片。
- **DEX 反汇编**：`droidsim-bootstrap.jar/classes.dex`（DEX 039，1094 class，9691 method，
  21,381 string），用 Android SDK `dexdump` 导出类/方法/调用序列。
- **运行验证**：`android apksim -- run dev.maestrorunner.sample --instance droidsim-5584 --headless --timeout 8`，
  成功走完 install/bind/launch/resume/idle/timeout 全链路（见 §2.12）。
- **历史运行证据**：`~/.apksim/logs/*.log` 中的 `DROIDSIM-RUN` 事件流。

---

## 2. 功能详尽探索

### 2.1 产品定位（CLI 自述，逐字）

```
droidsim: run an Android app on Linux, natively, as one process with one window.

droidsim installs the APK if it is missing or changed (the app's data is kept), starts its
entry activity, and exits when the app does. No home screen, no system UI: just the app.
```

它明确不是设备模拟：没有 Home、没有 SystemUI、没有多应用、没有内核。

### 2.2 运行控制

入口有两种：

```bash
droidsim <apk> [options] [-- extras]
droidsim run <package> [options] [-- extras]
```

主要选项（来自 `--help` 与二进制字符串，二者一致）：

| 选项 | 作用 | 证据 |
|---|---|---|
| `--profile NAME\|FILE` | 设备形态：phone/phone-small/foldable/tablet/tv/wear/auto/自定义 JSON | help + `config/profiles/*.json` |
| `--device-type TYPE` | 设备类别：phone/tablet/tv/wear/auto | help |
| `--instance NAME` | 数据沙箱 `~/.apksim/run/NAME` | help + launcher.conf |
| `--fresh` | 清空应用数据后启动 | help |
| `--headless` / `--window` | 无窗口 / 强制窗口 | help |
| `--scale F\|dp\|auto` | 窗口缩放：物理像素×F；`dp` 表示 1dp=1px | help |
| `--activity NAME` | 指定入口 Activity | help |
| `--system-bars` | 伪造状态栏/导航栏（默认 edge-to-edge） | help |
| `--timeout SEC` | 超时退出，退出码 124 | help + 实测 |
| `--debug[=suspend]` | JDWP，默认 `127.0.0.1:8700` | help |
| `--trace-services[=FILE]` | 记录系统服务调用轨迹 + UNIMPL 报告 | help |
| `--anr-timeout SEC` | 主线程 ANR 看门狗，默认 5 秒，0 关闭 | help |
| `--renderer auto\|gpu\|software` | 渲染后端 | help |
| `--audio auto\|host\|null` | 音频后端 | help |
| `--fixed-size` | 固定窗口大小 | help |
| `--boot-broadcasts` | 补发 BOOT_COMPLETED 等启动广播 | help |
| `--deny-permissions[=P,...]` | 默认全授予；按需拒绝（全部或指定） | help |
| `--desktop-notifications` | 通知桥接到宿主桌面 | help |
| `--no-webview` | 不安装 WebView provider | help |
| `-- --es/--ei/--ez` | 向启动 Intent 传 extras | help |

`__launch` 内部还支持：
`--device FILE`、`--sysroot-dir D`、`--config-only`、`--set 'sysprop = k=v'`、
`--exit-after-launch`、`--exit-after-bind`、`--no-activity`、`--activity NAME`、
`--jdwp-port N`、`--vm-option`、`--getprop`、`--list-native-classes`、`--dry-run`。

### 2.3 设备形态（7 个内建 profile）

`config/device.json -> profiles/phone.json`。每个 profile 是纯 JSON：

| profile | 分辨率 | dpi | dp 尺寸 | locale/night | 传感器/GPS | 备注 |
|---|---|---|---|---|---|---|
| phone（默认） | 1080×2400 | 420 | 411×914 | en-US / light | 有 | 默认手机 |
| phone-small | 720×1280 | 320 | 360×640 | en-US / light | 有 | 小屏手机 |
| foldable | 2208×1840 | 420 | 841×700 | en-US / light | 有 | 展开态折叠屏 |
| tablet | 2560×1600 | 320 | 1280×800 | en-US / light | 有 | 横屏平板 |
| tv | 1920×1080 | 320 | 960×540 | en-US / dark | 无 | D-pad |
| auto | 1408×792 | 160 | 1408×792 | en-US / dark | 有 | 车机横屏 |
| wear | 454×454 | 320 | 227×227 | en-US / dark | 有 | 圆形表盘 |

字段包括：
`width/height/densityDpi/locale/night/fontScale/refreshRate/model/characteristics/
systemBars/statusBarHeight/navigationBarHeight/sensors{accelerometer,gyroscope,light}/
location{enabled,latitude,longitude,altitude,accuracy}/camera/round/deviceType`。
这些字段在启动时被翻译成 `ro.droidsim.*` / `ro.sf.lcd_density` 等 sysprop，
**运行时可通过 `ctl` 动态修改**（night/sensor/location/rotate/resize）。

### 2.4 实例沙箱与包管理

实例目录 `~/.apksim/run/<instance>/`：

```
launcher.conf            启动配置（每次启动重写）
.lock                    实例独占锁
control.sock             Unix socket 控制端点
data/                    Android 数据分区布局
  app/<pkg>-<rand>/base.apk
  data/<pkg>/...
  user/0, user_de/0, system, system_ce, system_de,
  misc, misc_ce, misc_de, dalvik-cache, property/persistent_properties
sdcard/                  Download/DCIM/... 外部存储
storage/emulated/0, storage/self/primary
mnt/expand
cache/
```

安装管线（Rust `apkinfo` + Java `pm.ApkInstaller` 双层）：

1. **Rust 预检**（`axml` 模块解析二进制 AndroidManifest）：
   ZIP 合法性、`AndroidManifest.xml` 是否为 binary XML、`<manifest package>`、
   `minSdk/targetSdk/versionCode`、入口 Activity、split 依赖、ABI 列表；
   识别 `.apks/.xapk/.apkm` 与 `.aab` 并给出可操作报错。
2. **兼容性门禁**：`minSdk > 37`、纯 arm64/32 位 so、`isSplitRequired` 缺 split、
   split versionCode 不一致、包名非法等，错误码尽量与真机一致
   （`INSTALL_FAILED_NO_MATCHING_ABIS`、`INSTALL_FAILED_OLDER_SDK` 等）。
3. **Rust 侧**：SHA-256 去重（`install skipped (same SHA-256)`）、降级 `-d`、
   解包/复制到 `data/app/<pkg>-<random>/`，写 `packages.json`。
4. **Java 侧**：复用真实 framework 的 `PackageParser`/`ApkLite`/`SigningDetails`
   （日志：“parsed by the framework on host ART”），写包数据库、组件状态、运行时权限。
5. **原生库**：把 `lib/<abi>/*.so` 解压/软链到代码目录
   （`extractNativeLibs` / `ensureSharedNativeLibs`），由 `ElfFixup` 处理
   Android 打包的 REL/RELA/RELR 重定位，再 `dlopen`。

支持 `install/uninstall/list(--json)/reset/instances/path`；
`instances` 输出实例大小与 running 状态（control.sock 是否存活）。

### 2.5 运行时控制面（另一进程经 control.sock）

`ctl <instance> <command>`，命令集从 dex 常量确认：

```
ping help dump-views windows window layers vsync gpu back screenshot input
rotate resize display night sensor location am dumpsys logcat quit
```

| 命令 | 行为 | 输出 |
|---|---|---|
| `dump-views` | 在所有窗口的 UI 线程上遍历 View 树 | JSON：class/text/hint/desc/bounds/enabled/focused/checked/selected/password/visibility/children |
| `windows` / `window` | 窗口状态 / 宿主窗口信息 | JSON |
| `layers` / `vsync` / `gpu` | 合成层、vsync 模型、GPU 计数器 | 文本/JSON |
| `back` | 在 resumed Activity 上注入 BACK | 事件回显 |
| `screenshot` | 当前显示内容 | PNG（可写 stdout `-`） |
| `input` | tap/swipe/down/move/up/cancel/state/key/keydown/keyup/text/compose/finish-compose/delete/ime/scroll/pinch/dpad/gamepad | JSON/事件回显 |
| `rotate` / `resize` / `display` | 旋转/改窗口/显示配置 | 文本 |
| `night` / `sensor` / `location` | 运行时改夜间模式/传感器值/GPS（含 route 轨迹） | 文本 |
| `am` | `start -W` / `broadcast`（有序，回显结果）/ `force-stop` / `instrument` | am 风格文本/流式 `INSTRUMENTATION_*` |
| `dumpsys` | activity/window/package/settings/alarm/jobscheduler/power/connectivity/notification/audio 等 | adb shell dumpsys 风格文本 |
| `logcat` | 进程内日志环形缓冲，支持 `TAG:P`、`-t`、`-f` follow | 文本流 |
| `quit` | finish 所有 Activity，退出码 0 | — |

协议本身是文本行 + `OK ` / `ERR ` 前缀（`ControlServer.RESULT_PREFIX`、`ok()`/`err()`），
命令在 UI 线程执行（`onUiThread`，默认超时 `UI_TIMEOUT_MS`），
所以 `dump-views`/`input` 与真实 UI 状态一致，而不是读缓存快照。

### 2.6 输入与 IME

- 触摸：tap/swipe/down/move/up/cancel/scroll/pinch。
- 按键：`BACK`、`DEL`、`ENTER`、`CTRL+A`、数字 keycode、dpad、gamepad、`KEYCODE_SYSRQ`。
- 文本：host IME 的 `commitText`（`input text`）、组合输入
  `compose/finish-compose/delete`，并能查询 `input ime` 的 JSON 状态
  （composing、selection、requestedVisible 等）。
- 宿主键盘/剪贴板：C++ `presenter` 通过 `HostWindow` JNI 回调
  `onKeyboardEvents/onPointerEvents/onHostClipboardChanged` 注入。

### 2.7 系统服务：264 个伪实现

运行日志逐字：

```
service registry installed: 264 services
(53 hand-written [accessibility, account, activity, activity_task, alarm, anomaly_detector,
appops, appwidget, audio, autofill, batteryproperties, batterystats, clipboard, connectivity,
content, content_capture, country_detector, deviceidle, display, font, graphicsstats, input,
input_method, jobscheduler, locale, location, media_metrics, media_router, media_session,
mount, netstats, network_management, notification, package, package_native,
permission_checker, permissionmgr, power, protolog_configuration, search, shortcut, statusbar,
textservices, thermalservice, tv_input, uimode, usagestats, user, vibrator_manager,
voiceinteraction, webviewupdate, wifi, window], 210 empty)
```

实现方式：

- `com.droidsim.services.ServiceRegistry` 实现 `android.os.IServiceManager`
  （方法：`addService/checkService/getService/checkServiceAccess/...`），
  把服务名映射到进程内 `IBinder` 对象；`BinderProxy` 只是本地对象别名。
- `FakeServices.install()` 注册 53 个手写服务 + 210 个空壳（`SystemStubServices`），
  每个服务由 `FakeServiceFactory`/各 `*Service` 类实现。
- `ServiceTrace` 记录 `interface/method/kind/args/result`，
  `--trace-services` 退出时写 TSV + UNIMPL 报告。
- 未实现的方法返回默认值，并在 native 层统一打 `DROIDSIM-UNIMPL` 日志
  （runtime 字符串：`DROIDSIM-UNIMPL %s`、`DROIDSIM-UNIMPL-JNI %s (stub: returns 0/null)`）。

### 2.8 属性系统与身份伪装

`sysroot/droidsim.prop` 明确写道：

```properties
ro.product.vendor.brand=droidsim
ro.product.vendor.device=droidsim
ro.product.vendor.manufacturer=droidsim
ro.product.vendor.model=droidsim
ro.product.board=droidsim
ro.boot.hardware=droidsim
ro.kernel.qemu=0        # 明确“不是模拟器”
ro.boot.qemu=0
ro.debuggable=1
ro.system.product.cpu.abilist=x86_64
ro.system.product.cpu.abilist64=x86_64
ro.system.product.cpu.abilist32=
ro.dalvik.vm.native.bridge=0
ro.droidsim=1
ro.droidsim.webview.single_process=1
```

launcher 启动时按 init 语义加载：
`system/build.prop` → `droidsim.prop` → `launcher.conf` 的 `sysprop` 行 →
实例 `data/property/persistent_properties`，再推导计算属性：

- `ro.product.model`
- `ro.build.fingerprint`
- `ro.product.cpu.abilist`
- `ro.droidsim.display.size / ro.sf.lcd_density / ro.product.locale`
- `ro.droidsim.device.{night,font_scale,profile,profile_file}`
- `ro.droidsim.sensors.* / ro.droidsim.location.* / ro.droidsim.camera`

`abilist=x86_64` 是刻意收窄，防止 PackageManager 选中宿主无法运行的 ABI。

### 2.9 图形、音频、网络、WebView

- **图形**：HWUI 编译为 `libhwui_droidsim.so`（27.7 MB），
  54 个 `android.graphics.*` native 类在启动时注册
  （`launcher/graphics-native-classes.txt`，源自 HWUI `gRegJNIMap`）。
  EGL/GLES 走宿主 GPU 或 Mesa llvmpipe，surfaceless 读回，
  最终由 SDL2 窗口呈现（`droidsim::presenter`）。
  实测日志：`renderer=gpu gl_renderer=D3D12_(Intel UHD 770)`；
  本次复跑：`DROIDSIM-GPU first frame 1080x2400 (readback 159.18 ms)`。
- **vsync**：C++ `VsyncTracker` 用 timerfd 网格或 SDL 呈现时间拟合刷新率，
  日志：`vsync: host timerfd grid at 60.000 Hz`。
- **音频**：`droidsim::audio`、`HostAudio`、OpenSLES/AAudio 垫片；
  `--audio auto|host|null`，支持 MP3/AAC 解码（`parseMp3Header`、FDK AAC 符号）。
- **网络**：`HostNetwork` 直接使用宿主网络。`dumpsys connectivity` 显示宿主网卡 IP、
  SSID 伪为 “apksim”；应用可以真实 bind/connect（历史实测：LocalSend 监听宿主 53317）。
- **WebView**：捆绑 Chromium `webview.apk`（`com.android.webview` 145.0.7632.218），
  单进程模式，注入 `--jitless`、`--force-prefers-reduced-motion`、`--disable-webgl`；
  `--no-webview` 可模拟无 WebView 设备。
- **剪贴板/通知/打开 URL**：宿主桥接；通知可桥到桌面，`open-url` 用宿主 opener。

### 2.10 调试、ADB、插桩

- **JDWP**：`--debug[=suspend]`、`--jdwp-port`，默认 `127.0.0.1:8700`；
  launcher.conf 里 `jdwp = off`，由 CLI 覆盖。
- **adbd**：`droidsim adbd` 是一个**真 adb 兼容端点**：
  - 默认在 127.0.0.1 的 5555–5585 中找第一个“奇数端口且 PORT-1 也空闲”的端口，
    注册为 `emulator-<PORT-1>`；
  - 实现 `shell_v2`、`sync`、`cmd` 服务；
  - 支持 `adb install`、`push/pull`、`logcat`、`shell am start|instrument`；
  - `--instance` 把包、插桩、settings、同步传输固定到某个实例；
  - 有 `/data/local/tmp`、`/sdcard` 沙箱与路径穿越防护。
- **am instrument**：启动插桩 VM，跑 `InstrumentationRunner`，
  `-w/-r` 流式输出 `INSTRUMENTATION_*` 状态；Espresso/UIAutomator 可复用。

### 2.11 Agent-first 设计（最重要的产品特征）

apksim 的“第一用户”不是人，而是 agent/CI/CLI：

1. **结构化事件流**：82 个 `DROIDSIM-RUN` 字符串（约 60+ 种事件），覆盖
   `bound/launched/resumed/paused/stopped/idle/destroyed/relaunched/
   window-frame/window-closed/back/force-stopped/quit/crash/anr/timeout/
   exit status=/broadcast/broadcast-finished/service-*/job-*/alarm-*/
   notification-*/permission-request/clipboard-*/open-url/display-changed/
   config-changed/uimode-changed/audio-*/webview-*/renderer=...` 等。
2. **确定性退出码**：

   | 退出码 | 语义 |
   |---:|---|
   | 0 | 应用正常结束、窗口关闭或 `ctl quit` |
   | 1 | 崩溃（未捕获异常或致命信号） |
   | 2 | 起不来（非 APK、ABI 不支持、minSdk 过高、无入口、安装失败、坏参数、无显示） |
   | 3 | ANR（主线程无响应） |
   | 124 | `--timeout` 到期 |

3. **JSON 优先观测面**：`dump-views`、`windows`、`input state`、`input ime`、
   `list --json`，比截图便宜、比 accessibility 轻，正好是 UI agent 做 grounding 的最小集。
4. **能力边界自披露**：`--trace-services` 的逐调用轨迹 + UNIMPL 报告，
   让 agent 知道“哪些系统调用是真实现、哪些是默认值”。
5. **零交互 headless**：无 X11/Wayland、无 adb、无 AVD 管理也能跑。
6. **可操作的错误**：例如纯 arm64 APK 的报错会直接给出
   “Use an x86_64 or universal build … Gradle: abiFilters” 这类修复指令。

### 2.12 本次复跑验证（2026-12-18）

命令：

```bash
android apksim -- run dev.maestrorunner.sample --instance droidsim-5584 \
  --headless --timeout 8
```

关键输出（节选）：

```
12-18 15:13:20.861 I droidsim-svc: service registry installed: 264 services (53 hand-written..., 210 empty)
12-18 15:13:20.862 I droidsim-am: Start proc 1:dev.maestrorunner.sample/u0a1 for pre-top-activity
12-18 15:13:21.294 I droidsim-vsync: vsync: host timerfd grid at 60.000 Hz
12-18 15:13:21.294 I droidsim-am: Bound ... bindApplication -> finishAttachApplication 426 ms
DROIDSIM-RUN bound pkg=dev.maestrorunner.sample process=... uid=10001 pid=699085
12-18 15:13:21.295 I droidsim-atm: START u0 {act=MAIN cat={LAUNCHER} cmp=.../.MainActivity} from uid 2000
DROIDSIM-RUN launched component=dev.maestrorunner.sample/.MainActivity task=1
DROIDSIM-RUN resumed component=... launch_ms=56
12-18 15:13:21.500 I droidsim-egl: DROIDSIM-GPU window surface 1080x2400 on surfaceless
12-18 15:13:21.734 I droidsim-egl: DROIDSIM-GPU first frame 1080x2400 (readback 159.18 ms)
DROIDSIM-RUN idle component=... state=RESUMED idle_ms=442
12-18 15:13:27.367 W droidsim-am: --timeout 8s reached; exiting 124
DROIDSIM-RUN exit status=124
```

结论：安装复用、ActivityThread 绑定、config 下发、窗口 add/relayout、
EGL 首帧、idle、ANR 看门狗、超时退出码全部按设计工作。

### 2.13 能力边界（实测 + 取证）

**能跑**：纯 Java/Kotlin、Flutter（Impeller-GLES）、Rust/C NDK（x86_64）、
Jetpack（Room/SQLite、Glide、WorkManager/JobScheduler）、Chromium WebView、
Conscrypt/Keystore、有序广播、ContentProvider、前台服务、通知、剪贴板、IME 组合输入。

**不能/边界**：

1. ARM-only 或 32 位 so 的 APK（无 CPU 翻译，预检直接 exit 2）。
2. GMS/Play 服务、Play 计费、FCM 推送。
3. 跨应用交互仅限 `am start` exported Activity（caller=shell），无真实多应用生态。
4. 未实现的服务方法静默返回默认值；Vulkan `dlopen` 为 UNIMPL；
   相机为 “none”；电话/NFC/蓝牙/UWB 只有 framework jar，无真实功能。
5. 网络是宿主直通，无虚拟网卡/NAT 语义。
6. 无内核机制：ashmem 不可用（HWUI 告警降级）、无 SELinux 强制、
   uid 仅进程内伪装、无法测真实权限隔离/沙箱逃逸。
7. API 面固定 API 37（userdebug），不能测低版本行为差异。
8. 单显示器、单实例单应用；`--system-bars` 的 insets 是伪装的。
9. 无 dex2oat/AOT，性能数字不代表真机。

---

## 3. 目录结构与文件作用

### 3.1 扩展包全树

```
apksim/                                  706 MB
├── bin/apksim -> ../lib/apksim/tools/apksim        (符号链接)
└── lib/apksim/
    ├── DIST                                         版本/构建指纹
    ├── bin/?                    (无；bin 在包根)
    ├── config/
    │   ├── device.json -> profiles/phone.json       默认设备
    │   └── profiles/                                7 个内建 profile
    │       ├── phone.json / phone-small.json / foldable.json
    │       ├── tablet.json / tv.json / wear.json / auto.json
    ├── host/                                        宿主侧运行时（110 MB）
    │   ├── bin/apksim_engine                         C++ launcher（260 KB，未 strip）
    │   ├── lib64/                                    86 个宿主 .so
    │   │   ├── libart.so (18.3 MB)
    │   │   ├── libhwui_droidsim.so (27.7 MB)
    │   │   ├── libSDL2-2.0.so.0 (1.6 MB)
    │   │   ├── libbinder.so / libbinder_ndk.so
    │   │   ├── libicuuc-host / libicui18n-host / libft2 / libharfbuzz / libminikin
    │   │   ├── libsqlite / libconscrypt_openjdk_jni / libjavacore / libjavacrypto
    │   │   ├── libjdwp / libdt_socket / libart-disassembler
    │   │   └── ...（ART/图形/文本/数据库/加密/JDWP/日志）
    │   ├── lib64/droidsim/
    │   │   ├── libandroid_runtime.so (6.2 MB)        droidsim 版 framework JNI
    │   │   └── bionic/                               18 个 NDK ABI 垫片
    │   │       ├── libc.so / libm.so / libdl.so / libstdc++.so
    │   │       ├── libEGL.so / libGLESv1_CM / libGLESv2 / libGLESv3
    │   │       ├── libandroid.so / libnativewindow.so / libsync.so
    │   │       ├── libaaudio.so / libOpenSLES.so / libmediandk.so
    │   │       ├── libcamera2ndk.so / libjnigraphics.so / libamidi.so
    │   │       └── libz.so
    │   ├── com.android.i18n/etc/icu/icudt78l.dat     ICU 数据（30 MB）
    │   └── usr/share/zoneinfo/tzdata                 时区数据
    ├── launcher/graphics-native-classes.txt          54 个 HWUI 注册类
    ├── licenses/SDL2-LICENSE.txt
    ├── sysroot/                                      宿主可用的“系统镜像”裁剪（245 MB）
    │   ├── apex/                                     29 个 APEX，226 个文件（28 MB）
    │   │   └── com.android.art/javalib/              core-oj/core-libart/okhttp/bouncycastle/apache-xml
    │   │   └── com.android.i18n/javalib/core-icu4j.jar
    │   │   └── ... 其余 framework-*.jar
    │   ├── system/
    │   │   ├── framework/                            59 个文件（126 MB）
    │   │   │   ├── framework.jar (48.7 MB)           真实 Android framework 类
    │   │   │   ├── framework-res.apk (38 MB)         系统资源
    │   │   │   ├── droidsim-bootstrap.jar (873 KB)    伪框架 classes.dex
    │   │   │   ├── boot.art / boot-*.art/.oat/.vdex  ART boot image
    │   │   │   ├── ext.jar / telephony-common.jar / voip-common.jar / ims-common.jar
    │   │   │   └── x86_64/                           （boot image 的架构目录）
    │   │   ├── fonts/                                206 个字体（92 MB，Noto 全套）
    │   │   ├── etc/
    │   │   │   ├── fonts.xml / font_fallback.xml
    │   │   │   ├── compatconfig/all_compat_config.xml  393 条兼容规则
    │   │   │   └── classpaths/bootclasspath.pb
    │   │   └── usr/keychars/{Generic,Virtual}.kcm
    │   ├── droidsim/
    │   │   ├── build-vars.sh                         产品构建变量
    │   │   ├── classpath                             BOOTCLASSPATH/DEX2OATBOOTCLASSPATH
    │   │   ├── bootclasspath.list                    52 个 boot jar
    │   │   ├── boot-image.location                   system/framework/boot.art:...
    │   │   └── classpath-skipped.txt                  （空）
    │   ├── build.prop                                AOSP userdebug 系统属性
    │   └── droidsim.prop                             设备身份/宿主覆盖属性
    ├── tools/apksim                                  Rust CLI（2.6 MB，stripped）
    └── webview/webview.apk                           Chromium WebView（319 MB）
```

### 3.2 各文件/目录的职责

| 路径 | 职责 | 关键证据 |
|---|---|---|
| `bin/apksim` | 对外入口，仅指向 `tools/apksim` | 符号链接 |
| `tools/apksim` | 安装预检、配置生成、实例管理、ctl/adbd 客户端、CLI 解析 | Rust 源路径：`droidsim/src/{cli,run,plan,pm,instances}.rs`、`launch/src/conf.rs`、`apkinfo/*`、`axml/src/lib.rs`、`ctl/*`、`adbd/*` |
| `host/bin/apksim_engine` | 解析 launcher.conf、建实例、灌属性、载 ART、起 JVM、调 Java main、控制 socket、崩溃看门狗 | 符号：`launcher::createInstance/seedProperties/openRuntime/controlLoop`、`logbuf::*`、`presenter::*` |
| `host/lib64/libart.so` | 真实 AOSP ART（宿主编译） | ART 日志 `heap.cc:451 Using generational CollectorTypeCC GC` |
| `host/lib64/libhwui_droidsim.so` | HWUI + Skia 图形栈（宿主编译） | 54 个注册类；`DROIDSIM-GPU` 日志 |
| `host/lib64/droidsim/libandroid_runtime.so` | framework JNI + 图形/音频/输入/窗口/Conscrypt 等 native 注册 | 导出 `droidsim_runtime_start`、`droidsim_props_*`、`registerDroidsim*Natives` |
| `host/lib64/droidsim/bionic/*` | NDK ABI 垫片：让 APK 里的 x86_64 so 以为自己在 Android 上 | 未实现入口统一 `DROIDSIM-UNIMPL` |
| `host/lib64/libbinder.so` | 伪 binder（进程内），不是内核驱动 | 与 `ServiceRegistry` 配合 |
| `sysroot/apex/*` | APEX 拆包后的 framework 类与数据 | `build-vars.sh` 的 38 个 APEX boot jar |
| `sysroot/system/framework/framework.jar` | 真实 Android framework 类 | Java 伪框架直接调用 |
| `sysroot/system/framework/droidsim-bootstrap.jar` | 伪框架实现（1 个 classes.dex，1.99 MB） | 1094 class |
| `sysroot/system/framework/framework-res.apk` | 系统资源（主题、字符串、drawable） | `SystemAssets` 加载 |
| `sysroot/system/fonts/*` | 字体与 fallback | `SystemFontMap` 日志：35 个 typeface 缓存 |
| `sysroot/system/etc/compatconfig/*` | 393 条兼容规则 | `ZygotePreload.compatRules()` |
| `sysroot/droidsim/*` | 构建/启动元数据（classpath、boot image） | launcher.conf 引用 |
| `sysroot/droidsim.prop` | 设备身份、非模拟器、ABI 收窄 | 逐行注释明确设计意图 |
| `webview/webview.apk` | Chromium WebView provider | 运行日志 `webview-experimental version=145.0.7632.218` |
| `config/profiles/*.json` | 设备形态数据 | profile 表 |

### 3.3 运行时实例目录（`~/.apksim/run/<instance>`）

| 路径 | 作用 |
|---|---|
| `launcher.conf` | 每次启动由 CLI 生成：路径变量、env、boot classpath、image、classpath、main_class、JNI 类、sysprop、profile 派生属性 |
| `.lock` | 实例独占锁（防止并发启动/重置） |
| `control.sock` | Unix socket；ctl/adbd 经它操纵运行中的应用 |
| `data/` | `ANDROID_DATA`；`data/app` 是安装后的 base.apk 与 split；`data/data/<pkg>` 是应用私有数据；`data/property/persistent_properties` 是 `persist.*` |
| `sdcard/` | `EXTERNAL_STORAGE`；预建 Download/DCIM/Music/Pictures 等 |
| `storage/emulated/0`、`storage/self/primary` | 外部存储别名 |
| `mnt/expand` | 可扩展存储挂载点 |
| `cache/` | 应用/图形缓存（Mesa shader cache 在 `~/.apksim/cache`） |

### 3.4 关键文件内容（摘录与解读）

**launcher.conf**（节选）：

```ini
var.H = .../apksim/host
var.SYSROOT = .../apksim/sysroot
art_lib = ${H}/lib64/libart.so
runtime_lib = ${H}/lib64/droidsim/libandroid_runtime.so

instance_root = /home/frankq/.apksim/run
instance = default

env = ANDROID_ROOT=${H}
env = ANDROID_ART_ROOT=${H}/com.android.art
env = ANDROID_I18N_ROOT=${H}/com.android.i18n
env = ANDROID_TZDATA_ROOT=${SYSROOT}/apex/com.android.tzdata
env = DROIDSIM_SYSROOT=${SYSROOT}
env = LD_LIBRARY_PATH=${H}/lib64
env = ANDROID_LOG_TAGS=*:w

boot_classpath = ${SYSROOT}/apex/...:${SYSROOT}/system/framework/framework.jar:...
image = ${SYSROOT}/system/framework/boot.art:...
classpath = ${SYSROOT}/system/framework/droidsim-bootstrap.jar
main_class = com.droidsim.Bootstrap
hidden_api = off
check_jni = false
jdwp = off

native_classes = *
graphics_native_classes = android.graphics.Bitmap,...（54 个）

sysprop_file = ${SYSROOT}/system/build.prop
sysprop_file = ${SYSROOT}/droidsim.prop
sysprop = ro.droidsim.launcher=1
sysprop = ro.droidsim.display.size=1080x2400
sysprop = ro.sf.lcd_density=420
sysprop = ro.product.locale=en-US
sysprop = ro.droidsim.device.night=0
sysprop = ro.droidsim.device.font_scale=1.0
sysprop = ro.droidsim.device.profile=phone
sysprop = ro.droidsim.sensors=accelerometer,gyroscope,light
sysprop = ro.droidsim.sensor.accelerometer=0,9.80665,0
sysprop = ro.droidsim.location.fix=37.4220,-122.0841,10,5
sysprop = ro.droidsim.camera=none
```

解读：
- `var.*` 是配置内变量替换；
- `art_lib`/`runtime_lib` 是引擎 dlopen 的目标；
- `boot_classpath`/`image` 决定 ART 的启动类与 boot image；
- `classpath` 是伪框架 dex；
- `main_class` 是 Java 入口；
- `native_classes=*` 表示注册 `libandroid_runtime` 知道的全部类；
- `sysprop_file` 的顺序就是 init 的属性优先级；
- profile 的每个字段最终都落到 `ro.droidsim.*`。

**`droidsim.prop`**：刻意把 vendor 分区身份写成 `droidsim`，
把 qemu 标志置 0，把 ABI 收窄为 x86_64，把 `ro.debuggable` 置 1。
这是“反模拟器检测 + 可调试 + 只能跑宿主 ABI”的三重设计。

**`build-vars.sh`**：记录了 `lunch` 目标与 boot jar 清单，
说明 sysroot 不是手工拼的，而是从 AOSP 产品配置裁剪出来的。

---

## 4. 代码架构推导

### 4.1 五层栈

```
┌─────────────────────────────────────────────────────────────────────┐
│ ① android CLI（Kotlin/JVM）                                          │
│    ~/.android/bin/android-cli（本机 64 MB，单文件启动器）            │
│    命令框架 flagflinger；apksim 子命令是薄包装：                      │
│    校验平台 → 定位 pack → ProcessBuilder.inheritIO() exec apksim     │
├─────────────────────────────────────────────────────────────────────┤
│ ② apksim CLI（Rust，2.6 MB，stripped，零外部依赖）                    │
│    crates：droidsim(cli/run/plan/pm/instances)、launch(conf)、        │
│    apkinfo(preflight/check/unpack/cache/target)、axml(二进制 XML)、   │
│    ctl(client/cmds)、adbd(daemon/transport/shell/sync/cmd/logcat/     │
│    instrument/pm/settings/sandbox/clock)、profile、instrument、       │
│    dscore(layout/process/term/humansize/sys)、json、zip、sha256、     │
│    regex、shlex                                                       │
├─────────────────────────────────────────────────────────────────────┤
│ ③ apksim_engine（C++，260 KB，Bazel 构建，未 strip）                  │
│    launcher.cc：解析 conf、实例树、属性存储、控制 socket、            │
│    dlopen libart/libandroid_runtime、JNI 创建 JVM、调用 Java main、   │
│    re-exec、崩溃看门狗、日志环形缓冲（2 万行）、服务调用 trace        │
│    presenter.cc：SDL2 窗口、输入、剪贴板、vsync 跟踪                  │
│    logbuf.cc：logcat 环形缓冲 / crash report / liblog 重定向          │
├─────────────────────────────────────────────────────────────────────┤
│ ④ droidsim-bootstrap.dex（Java 伪框架，1.99 MB）                      │
│    com.droidsim.Bootstrap 入口；1094 个 class：                       │
│    am(ActivityTasks/AppRunner/AppProcess/EntryActivity/AnrWatchdog/   │
│       ZygotePreload/JobRunner/BroadcastQueue/AlarmScheduler/Quit)     │
│    wm(WindowManagerState/WindowSession/WindowState/InputDispatcher/   │
│       Keyboard/SystemBars/DisplayController)                          │
│    pm(ApkInstaller/PackageDb/InstalledPackages/ComponentStates/       │
│       ElfFixup/PermissionDefs/RuntimePermissions/SystemFeatures)      │
│    services(ServiceRegistry/FakeServices + 53 个 *Service)            │
│    ctl(ControlServer/ViewDumper/Dumpsys/Screenshot/WmProtoDump/       │
│        AmCommand/KeyInjector)                                         │
│    ime(HostIme)、net(HostNetwork)、audio(HostAudio)、sensors、        │
│    location、providers(FakeSettingsProvider/SystemProviders)          │
├─────────────────────────────────────────────────────────────────────┤
│ ⑤ 原生层                                                             │
│    libandroid_runtime.so（6.2 MB，droidsim 版 framework JNI）         │
│    host/lib64：86 个宿主库（libart 18 MB、libhwui 27.7 MB、SDL2、     │
│    ICU、Minikin、SQLite、Conscrypt、JDWP、libbinder 伪实现）          │
│    host/lib64/droidsim/bionic：18 个 NDK ABI 垫片                     │
│    （libc/libm/libdl/libEGL/libGLESv2/libandroid/libaaudio/           │
│     libcamera2ndk/libnativewindow/libsync/…）                         │
│    未实现入口统一打 DROIDSIM-UNIMPL                                    │
└─────────────────────────────────────────────────────────────────────┘
```

### 4.2 引导链（精确到文件与符号）

**Step 0 — 外层包装**
`android CLI` 的 `Apksim.runApksim` 用 `ProcessBuilder.inheritIO()` 直接 exec
pack 内的 `bin/apksim`（`ANDROID_CLI_APKSIM` 门控是否注册该子命令）。

**Step 1 — Rust CLI 解析与预检**
`droidsim/src/cli.rs` 解析命令；`run` 路径进入 `droidsim/src/run.rs`。
`apkinfo` 先用 `axml` 解析 binary `AndroidManifest.xml`，做兼容性门禁；
必要时走 `apkinfo/unpack.rs` 解包 split。

**Step 2 — 生成 launcher.conf**
`launch/src/conf.rs` 按模板写出 `~/.apksim/run/<instance>/launcher.conf`。
模板中的 `var.H`、`var.SYSROOT`、boot classpath、image、classpath、main_class、
native_classes、sysprop 行都由 CLI 计算。`__launch` 随后 exec：
`$H/bin/apksim_engine --config <conf> ...`。

**Step 3 — C++ launcher 预处理**
`apksim_engine` 的 `main`（0xefb0，约 31 KB 内联）先 `initProcessSignals`，
再用 `DROIDSIM_LAUNCHER_REEXEC` 做一次自 re-exec（清环境、确保 LD_LIBRARY_PATH
等由配置接管）。`launcher::getExecutablePath/openLoadedLibrary` 负责定位库。

**Step 4 — 实例与属性**
`launcher::createInstance` 建 `data/sdcard/storage/mnt/cache` 与符号链接；
`launcher::seedProperties` 按 `sysprop_file` → `sysprop` → persist 文件的顺序
灌入进程内属性存储，并推导 `ro.product.model`、`ro.build.fingerprint`、
`ro.product.cpu.abilist` 等计算属性。日志逐条打印 `sysprop k=v`。

**Step 5 — 载入 ART 与 runtime**
`launcher::openRuntime` 先 `dlopen(libart.so)` 与
`dlopen(droidsim/libandroid_runtime.so)`，解析 `droidsim_runtime_start`
（runtime 导出：`droidsim_runtime_api_version`/`droidsim_runtime_start`/
`droidsim_runtime_known_core_classes`/`droidsim_runtime_set_property`）。
launcher 把 boot classpath、boot image、classpath、main class、native class 列表、
VM options、JDWP 配置传给 runtime。

**Step 6 — JVM 创建**
runtime 内部 `JNI_CreateJavaVM`（字符串在 libandroid_runtime 中），
用宿主编译的 ART 创建 JavaVM；`check_jni=false`、`hidden_api=off`。
ART 日志 `Using generational CollectorTypeCC GC` 证明是真实 ART。

**Step 7 — JNI 注册**
launcher 调 `registerNatives` 系列：
`com.droidsim.LogBuffer`（`logbuf::registerNatives`）、
`com.droidsim.ui.HostWindow`（`presenter::registerNatives`）、
`libhwui` 的 54 个 graphics 类、`libandroid_runtime` 的
`registerDroidsim*Natives`（audio/camera/conscrypt/debug/graphics/input/opengl/
overlay/sensor/surface/window/localSocket/…）。
未实现的 JNI 入口由 `droidsimStubNatives` 兜底，打 `DROIDSIM-UNIMPL-JNI`。

**Step 8 — Java 入口**
runtime 调 `com.droidsim.Bootstrap.main(args)`。
`Bootstrap.mainImpl`（dexdump 可见）分派：

```
if PmCommand.isPmMode(args)      → installServices(); PmCommand.run(args); exit
if AppRunner.isRunMode(args)     → installServices(); AppRunner.run(args, runnable); exit
if AmInstrumentation.isInstrumentMode(args) → AppRunner.runInstrument(...)
if runTestMode(args)             → 内建测试
else                             → 打印调试信息，可选 --exit/--throw
```

**Step 9 — 伪服务安装**
`Bootstrap.installServices()` → `FakeServices.install()` →
`ServiceRegistry.install()`：把自己伪装成 `IServiceManager`，
注册 53 个手写服务 + 210 个空壳。此后 framework 里任何
`ServiceManager.getService("activity")` 都拿到进程内对象，
`BinderProxy` 只是本地别名，不经过 binder 驱动。

**Step 10 — AppRunner 启动应用**
`AppRunner.run`：
1. `resolvePackageAndEntry` 解析包与入口（`EntryActivity.resolve`：
   MAIN/LAUNCHER，LEANBACK 回退）；
2. `installInProcess` 调 `pm.ApkInstaller.install`（真实 framework 解析器）；
3. `bootProcess` 建 `ActivityThread`、`Application`、`LoadedApk`，
   发 `bindApplication`（日志：`ActivityThread.attach(false, 1)`、
   `bindApplication ... onCreate=true`）；
4. `ActivityTasks.startEntry` 发 `LaunchActivityItem + ResumeActivityItem`
   （日志：`scheduleTransaction launch+resume`）。

**Step 11 — 窗口与首帧**
`wm.WindowManagerState`/`WindowSession` 接收 framework 的
`addToDisplay/relayout/finishDrawing`，创建 `WindowState`；
`InputDispatcher` 建立输入通道；`DisplayController` 发配置。
`libhwui` 把绘制命令交给 EGL；`droidsim::presenter` 在 SDL2 窗口呈现；
`VsyncTracker` 产生 60 Hz 网格。日志：
`DROIDSIM-GPU window surface ...`、`first frame ...`、`finishDrawing ... -> shown`。

**Step 12 — 事件流与退出**
`ActivityTasks`/`AppRunner` 打印 `DROIDSIM-RUN` 事件；
`AppRunner.startTimeout` 到点后 `exitNow(124)`；
ANR 看门狗 `AnrWatchdog` 到点 exit 3；未捕获异常 exit 1；
`ctl quit` → `finishAllForQuit` → exit 0。

### 4.3 进程与线程模型

- **单进程**：一个 APK = 一个宿主进程。没有 zygote fork、没有 system_server。
- **线程**：
  - main：Java 主线程 + Looper（Activity/Window/Choreographer）；
  - presenter：SDL2 事件/呈现线程（`presenterThread`）；
  - control：Unix socket accept/read（`controlLoop`）；
  - logbuf：日志写入由 liblog 重定向，crash watchdog 独立线程；
  - 应用自己的线程池（OkHttp/Flutter engine 等）正常创建。
- **UID**：进程内伪装（如 10001/10000），不是真实 Linux uid。
- **Binder**：`libbinder.so` 是伪实现，`BinderProxy` 指向同进程对象；
  `ServiceRegistry` 就是 `IServiceManager` 的本地实现。

### 4.4 Rust CLI 模块（由 panic 路径还原）

| 源路径 | 职责 |
|---|---|
| `droidsim/src/cli.rs` | 顶层命令解析、帮助、选项 |
| `droidsim/src/run.rs` | `run <apk\|package>`：预检→安装→生成 conf→exec engine |
| `droidsim/src/plan.rs` | 启动计划（profile、profile 文件、实例名、entry、extras） |
| `droidsim/src/pm.rs` | install/uninstall/list/reset 的 CLI 侧 |
| `droidsim/src/instances.rs` | 实例枚举、大小、running 判定（control.sock） |
| `droidsim/src/text.rs` | 终端文本/表格 |
| `launch/src/conf.rs` | launcher.conf 模板与变量替换 |
| `launch/src/lib.rs` | 启动参数、env、exec |
| `apkinfo/src/preflight.rs` | APK 预检与错误建议 |
| `apkinfo/src/check.rs` | ABI/minSdk/split 兼容性检查 |
| `apkinfo/src/unpack.rs` | .apks/.xapk/.apkm/.aab 识别与解包 |
| `apkinfo/src/cache.rs` | SHA-256 安装缓存 |
| `apkinfo/src/target.rs` | 目标 APK/包路径解析 |
| `axml/src/lib.rs` | 二进制 AndroidManifest 解析 |
| `ctl/src/client.rs` | control.sock 客户端 |
| `ctl/src/cmds.rs` | ctl 子命令与输出格式化 |
| `adbd/src/daemon.rs` | adb 端点主循环 |
| `adbd/src/transport.rs` | adb 传输协议（CNXN/AUTH/OPEN/WRTE/CLSE） |
| `adbd/src/shell.rs` | shell_v2、shell 命令 |
| `adbd/src/sync.rs` | push/pull sync 协议 |
| `adbd/src/cmd.rs` | `cmd` 服务（am/pm/settings 等） |
| `adbd/src/logcat.rs` | logcat 服务 |
| `adbd/src/instrument.rs` | `am instrument` 代理 |
| `adbd/src/pm.rs` | adb install/uninstall |
| `adbd/src/settings.rs` | settings get/put/delete/list |
| `adbd/src/sandbox.rs` | /data/local/tmp、/sdcard 沙箱 |
| `adbd/src/clock.rs` / `pyos.rs` | 时间/OS 适配 |
| `profile/src/{list,props,resolve,text}.rs` | profile 枚举/解析/属性生成 |
| `instrument/src/lib.rs` | 插桩启动参数 |
| `dscore/src/{layout,process,term,humansize,sys}.rs` | 终端/进程/格式化基础库 |
| `json/*`、`zip/*`、`sha256/*`、`regex/*`、`shlex/*` | vendored 基础库（零外部依赖） |

### 4.5 C++ engine 模块（由符号还原）

| 符号/模块 | 职责 |
|---|---|
| `droidsim::launcher::createInstance` | 建实例目录树与符号链接 |
| `droidsim::launcher::seedProperties` | 按 init 语义灌 sysprop，读 persist 文件 |
| `droidsim::launcher::openRuntime` | dlopen libart/runtime，准备 JVM 参数 |
| `droidsim::launcher::bindCtlSocket/connectCtlSocket/unlinkCtlSocket` | control.sock 生命周期 |
| `droidsim::launcher::controlLoop` | 接受 ctl 连接并转发给 Java ControlServer |
| `droidsim::launcher::initProcessSignals/forkInSignalHandler` | 信号与崩溃处理 |
| `droidsim::launcher::getExecutablePath/openLoadedLibrary` | 路径/库定位 |
| `droidsim::logbuf::init/installCrashHandlers/javaWrite/logcatRequest` | 进程内 logcat 环形缓冲、crash report、liblog 重定向 |
| `droidsim::presenter::open/presentFrame/runMainThreadLoop` | SDL2 窗口、帧呈现、主线程泵 |
| `droidsim::presenter::VsyncTracker` | vsync 校准/拟合（timerfd 或呈现时间） |
| `droidsim::presenter::injectKeyEvent/injectTextEvent` | 宿主键盘/文本注入 |
| `droidsim::presenter::getClipboardText/setClipboardText` | 宿主剪贴板桥 |
| `HostWindow_native*` | Java `com.droidsim.ui.HostWindow` 的 JNI 实现 |

### 4.6 Java 伪框架（包结构与方法证据）

`dexdump` 统计（1093 个 `com.droidsim.*` class）：

| 包 | class 数 | 代表类 | 职责 |
|---|---:|---|---|
| `com.droidsim`（根） | 400 | `Bootstrap`, `SystemAssets`, `DroidsimNatives`, `ProcessIdentity`, `LogBuffer` | 入口、资源、native、测试 |
| `com.droidsim.services` | 379 | `ServiceRegistry`, `FakeServices`, 53 个 `*Service` | 伪系统服务 |
| `com.droidsim.am` | 142 | `ActivityTasks`, `AppRunner`, `AppProcess`, `EntryActivity`, `AnrWatchdog`, `ZygotePreload`, `JobRunner`, `BroadcastQueue`, `AlarmScheduler` | 进程/Activity/广播/任务/ANR/Job |
| `com.droidsim.wm` | 51 | `WindowManagerState`, `WindowSession`, `WindowState`, `InputDispatcher`, `Keyboard`, `SystemBars`, `DisplayController` | 窗口/输入/显示 |
| `com.droidsim.pm` | 44 | `ApkInstaller`, `PackageDb`, `InstalledPackages`, `ComponentStates`, `ElfFixup`, `PermissionDefs`, `RuntimePermissions` | 包管理/安装/ELF 修复/权限 |
| `com.droidsim.providers` | 20 | `FakeSettingsProvider`, `SystemProviders`, `FakeDownloadProvider` | Settings/Download 等 provider |
| `com.droidsim.ctl` | 17 | `ControlServer`, `ViewDumper`, `Dumpsys`, `Screenshot`, `AmCommand`, `KeyInjector`, `WmProtoDump` | 控制面 |
| `com.droidsim.ime` | 12 | `HostIme` | 宿主 IME 桥 |
| `com.droidsim.binder` | 10 | `ITestService`, `TestPoint` | binder 测试/伪实现 |
| `com.droidsim.graphics` | 6 | `HardwareBitmapHelper`, `LooperAnimationEndRef` | 图形辅助 |
| `com.droidsim.ui` | 5 | `HostWindow` | 宿主窗口 JNI 桥 |
| `com.droidsim.location` | 3 | `LocationModel` | GPS/轨迹 |
| `com.droidsim.net` | 2 | `HostNetwork` | 宿主网络 |
| `com.droidsim.sensors` | 1 | `HostSensors` | 传感器 |
| `com.droidsim.audio` | 1 | `HostAudio` | 音频 |

关键方法证据：

- `Bootstrap.mainImpl` 的 IL 序列显示：
  `PmCommand.isPmMode` → `AppRunner.isRunMode` → `AmInstrumentation.isInstrumentMode`
  → `runTestMode` 的分派顺序。
- `AppRunner` 方法：
  `resolvePackageAndEntry`, `installInProcess`, `bootProcess`, `mainLikeActivityThread`,
  `startTimeout`, `dispatchUncaught`, `anr`, `forceStop`, `exitNow`, `appLabel`。
- `ActivityTasks` 方法：
  `startEntry`, `startActivity`, `startFromShell`, `schedule`, `resumeTop`,
  `startPausing`, `finishActivity`, `finishAllForQuit`, `onIdleTimeout`,
  `openOnHost`, `setTopResumed`, `activityResumed/Idle/Paused/Stopped/Destroyed`。
- `WindowManagerState` 方法：
  `openSession`, `addWindow`, `relayout`, `finishDrawing`, `remove`, `setInsets`,
  `stackingOrder`, `registerTaskFpsCallback`, `syncApplicationLayers`。
- `ApkInstaller` 方法：
  `install`, `parseFull`, `parseLite`, `checkUpdate`, `computeBundleSha256`,
  `certDigests`, `extractNativeLibs`, `ensureSharedNativeLibs`, `components`,
  `instrumentations`, `uninstall`。
- `ElfFixup` 常量：
  `DT_ANDROID_REL/RELA/RELR`、`RELRENT`、`GROUPED_BY_INFO/OFFSET_DELTA/ADDEND`，
  说明它要把 Android 打包的 so 重定位格式“修复”成宿主可 dlopen 的形式。
- `ControlServer` 方法：
  `handle`, `onUiThread`, `ok/err`, `windowsJson`, `quit`, `afterReply`。
- `ServiceRegistry` 方法：
  `install`, `addService`, `getService`, `checkService`, `waitForService`,
  `registerForNotifications`, `notify`, `asInterface`。
- `ZygotePreload` 方法：
  `caCerts`, `compatRules`, `ensureTzdir`, `mimeMap`, `mutableTmpdir`，
  对应“zygote 预加载系统 CA、兼容规则、时区、MIME、临时目录”的语义。

### 4.7 原生运行时与 JNI

`libandroid_runtime.so` 的导出（4,354 个）可分为：

- **runtime 入口**：`droidsim_runtime_start`、`droidsim_runtime_api_version`、
  `droidsim_runtime_known_core_classes`、`droidsim_runtime_set_property`；
- **属性**：`droidsim_props_boot_set`、`droidsim_props_load_file`、
  `droidsim_props_load_persist_file`、`droidsim_props_finish_boot`、
  `droidsim_props_add_listener`；
- **native 注册**：`registerDroidsim{OpenGl,Sensor,Window,Surface,Overlay,Input,
  Camera,Audio,Debug,Graphics,Conscrypt,MediaPlayer,MediaCodec,AudioEffect,
  SoundPool,ImageReader,LocalSocket}Natives`；
- **兜底**：`droidsimStubNatives`（未实现入口统一打 `DROIDSIM-UNIMPL-JNI`）；
- **音频**：`droidsim::audio::*`（MP3/AAC 解码、Stream/Capture）；
- **图形**：`droidsim::opengl::*`（EGL/GLES 生成代码、ETC 编解码）；
- **窗口/合成**：`droidsim::surface::*`、`droidsimPresentFrame`、
  `droidsimVsyncGrid`、`droidsimSetVsyncTiming`。

`host/lib64/droidsim/bionic` 的 18 个 `.so` 是 NDK ABI 垫片：
它们导出 Android NDK 常用符号，但内部转调宿主库或直接返回默认值。
这让 APK 内 `lib/x86_64/*.so` 的 `DT_NEEDED libc.so/libEGL.so/...` 能解析。

### 4.8 伪服务与 Binder 别名

这是 apksim 最关键的“假系统”设计：

```
framework 代码
  ServiceManager.getService("window")
        ↓
  ServiceRegistry（实现 IServiceManager）
        ↓  name → IBinder
  进程内 WindowService 对象
        ↓  BinderProxy 只是这个对象的别名
  WindowManagerService 的真实 framework 调用路径
```

因此：
- framework 的 `IWindowManager`/`IActivityManager`/`IPackageManager` 等 AIDL
  代理调用能“原样”工作；
- 没有 binder 驱动、没有 parcel 跨进程、没有权限检查；
- 服务方法未实现时返回默认值，而不是抛异常（尽量让应用继续跑）；
- `ServiceTrace` 记录每次调用，形成能力边界报告。

### 4.9 图形与输入数据面

```
App (framework Canvas/HWUI)
  → libhwui_droidsim (Skia/OpenGL)
    → libEGL/libGLESv2 (bionic 垫片 → 宿主 Mesa/GPU)
      → surfaceless EGL surface
        → readback (BGRA)
          → droidsim::presenter
            → SDL2 窗口 (X11/Wayland)
```

- `--headless` 时 presenter 不建窗口，但仍走离屏渲染/读回；
- 截图由离屏软件 Canvas 合成，不依赖窗口系统；
- 输入从 SDL2 事件 → `presenter::injectKeyEvent/injectTextEvent` →
  `HostWindow.onKeyboardEvents/onPointerEvents` → `InputDispatcher` →
  应用 View/Choreographer；
- `ctl input` 走同一条输入管线，但由 ControlServer 在 UI 线程注入。

### 4.10 安装与 ELF fixup

安装不是简单解压：

1. Rust 侧先验证 ZIP/Manifest/split/ABI；
2. Java 侧 `ApkInstaller.parseFull/parseLite` 用真实 framework 解析器
   得到 `PackageInfo`、签名、组件；
3. `extractNativeLibs` 把 `lib/<abi>/*.so` 放到代码目录；
4. `ElfFixup` 处理 Android 的 packed relocations
   （`DT_ANDROID_REL/RELA/RELR`），否则宿主 `dlopen` 会失败；
5. `ensureSharedNativeLibs` 处理共享库依赖；
6. 写 `packages.json`/包数据库；
7. 启动时 `libdroidsim_nativeloader.so` 按 `DT_NEEDED` 解析到
   `host/lib64/droidsim/bionic` 或应用自己的库目录。

### 4.11 控制面协议

- 传输：Unix domain socket（`control.sock`），文本行命令。
- 响应：`OK <payload>` 或 `ERR <message>`（`ControlServer.ok/err`）。
- 执行：Java 侧 `ControlServer.handle` 把命令切词（`argv`），
  对需要 UI 状态的命令用 `onUiThread(Callable)` 投递到主线程，
  默认超时 `UI_TIMEOUT_MS`。
- `dump-views` 由 `ViewDumper` 反射/遍历 View 树，输出 JSON；
  `screenshot` 由 `Screenshot` 读显示缓冲并编码 PNG；
  `am/dumpsys/logcat` 分别转给 `AmCommand`/`Dumpsys`/日志缓冲。
- 客户端是 Rust `ctl` crate；`adbd` 也复用同一控制面启动/停止应用。

### 4.12 ADB 端点

`droidsim adbd` 是独立 Rust 进程：

```
adb client ──TCP──> adbd (Rust)
                     ├── transport: CNXN/AUTH/OPEN/WRTE/CLSE
                     ├── services: shell_v2, sync, cmd, logcat
                     ├── shell: am/pm/settings/input/...
                     ├── pm: install/uninstall（委托 CLI/control.sock）
                     └── sandbox: /data/local/tmp, /sdcard
```

它注册为 `emulator-<PORT-1>`，让现成 adb 工具链零改造复用。
`--instance` 把包、插桩、settings、sync 固定到某个实例。

### 4.13 构建与分发

- 源码树：AOSP `tools/vendor/google/apksim`；
- 构建：Bazel `//:apksim_dist`；`DIST` 记录 aosp_tag/lunch/api；
- Rust 工具 vendored 基础库，产物静态、无外部依赖；
- 宿主库由 AOSP Soong/Bazel 的 host 变体编译（`libart`、`hwui`、ICU、
  Minikin、SQLite、Conscrypt、JDWP 等）；
- Java 伪框架编译成单个 `classes.dex`，打进 `droidsim-bootstrap.jar`；
- sysroot 从 `out/target/product/vsoc_x86_64` 裁剪（framework jars、
  APEX javalib、fonts、framework-res、build.prop）；
- WebView 单独打包 `webview.apk`；
- 通过 Android CLI packs 机制分发（版本锁定、SHA-256、锁文件并发保护）。

### 4.14 架构评价

**为什么成立：**

1. **复用真实框架**：framework.jar、ART、HWUI、ICU、Minikin、SQLite 全部原样，
   应用看到的是真实 API 语义，不是重写接口。
2. **只重写薄层**：6.2 MB runtime + 260 KB launcher + 2 MB Java 伪框架，
   相比 48.7 MB framework.jar + 18.3 MB libart 是很小的工程量。
3. **进程内伪服务**：绕开 binder/内核/多进程，直接获得“单进程可调试”的巨大简化。
4. **预检与可操作报错**：把不支持的 ABI/API 挡在启动前，减少 agent 试错。
5. **事件流 + JSON 观测面**：把“运行时”变成 agent 可编排的服务。

**代价与风险：**

1. 只支持宿主 ABI，无法跑 ARM/32 位应用；
2. 伪服务未实现方法静默返回默认值，行为可能与真机不同；
3. 无内核/SELinux，安全与权限结论不可迁移；
4. 无 dex2oat，性能不代表真机；
5. 每个 API 版本都要重新编译宿主框架，维护成本高；
6. 单应用模型无法验证跨应用/多用户/系统 UI 行为。

---

## 5. 证据索引

| 证据 | 位置/命令 |
|---|---|
| 版本/构建指纹 | `lib/apksim/DIST` |
| 产品构建变量 | `sysroot/droidsim/build-vars.sh` |
| 52 个 boot jar | `sysroot/droidsim/bootclasspath.list` |
| 29 个 APEX / 226 文件 | `find sysroot/apex` |
| 设备属性 | `sysroot/droidsim.prop` |
| 默认 profile | `config/device.json -> profiles/phone.json` |
| Rust 源模块 | `strings tools/apksim` 中的 `apksim/rust/*` 路径 |
| C++ 符号 | `nm -C host/bin/apksim_engine` |
| runtime 导出 | `nm -D host/lib64/droidsim/libandroid_runtime.so` |
| 54 个 graphics 类 | `launcher/graphics-native-classes.txt` |
| Java 类/方法 | `dexdump sysroot/system/framework/droidsim-bootstrap.jar` |
| 264 服务 | 运行日志 `service registry installed: 264 services` |
| 82 个事件字符串 | dex strings `DROIDSIM-RUN` |
| 本次运行 | 2026-12-18 15:13 `android apksim -- run dev.maestrorunner.sample ...` |
| SHA-256 | `00d17ac409de7503bfc5788a95ff41da5d3ea364bd5e074eb61e0a2604e69241` |

---

## 6. 对 hapsim 的一句话结论

apksim 证明了“**把桌面宿主当成一种新设备**”是可行的：
只要能把框架运行时编译到宿主，再用进程内伪服务替代系统服务，
就能在秒级启动、无虚拟化的条件下运行真实应用。

鸿蒙的对应物不是“写一个鸿蒙模拟器”，而是：

> **宿主编译的方舟运行时 + ArkUI + AbilityRuntime
> + 进程内伪 System Ability + HAP bootstrap + 同构的控制面/事件流。**

补充（本机源码树证据）：OpenHarmony 源码树中已经存在
`foundation/ability/ability_runtime/frameworks/simulator`（AbilitySimulator，
负责加载 `modules.abc`、创建 `WindowScene`、分发 UIAbility 生命周期）和
`foundation/window/window_manager/previewer`（Linux 可构建的窗口 mock）。
DevEco 预览器正是用它们渲染 HAP 页面。因此 hapsim 的正确起点是
**把这套 simulator 从 mingw/mac 移植到 Linux，再包一层伪 SA 与自动化控制面**，
而不是从零写一个 AbilityRuntime。

详细设计见 `hapsim/DESIGN.md`。
