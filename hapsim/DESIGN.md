# hapsim 设计规格

> 版本：0.1 设计稿
> 日期：2026-12-18
> 依据：`../apksim-analysis-report.md`
> 定位：HarmonyOS / OpenHarmony 的 **单 HAP、单进程、无 VM 的应用运行时**
> 目标平台：Linux x86_64（后续 macOS arm64）

---

## 0. 一页纸总结

hapsim 复刻 apksim 的产品形态，但把 Android 技术栈替换为 OpenHarmony 技术栈：

| apksim | hapsim |
|---|---|
| Rust CLI + `apksim_engine`（C++） | Rust CLI + `hapsim_engine`（C++） |
| 宿主 ART（`libart.so`） | 宿主方舟运行时（`libark_jsruntime.so`） |
| `framework.jar` + `droidsim-bootstrap.jar` | OpenHarmony SDK 的 ets/abc + `hapsim-bootstrap.abc` |
| HWUI + Skia → EGL → SDL2 | ArkUI（ace_engine）+ RenderService → EGL → SDL2 |
| 进程内伪 Android 系统服务（264 个） | 进程内伪 System Ability（SA） |
| `IServiceManager` / `BinderProxy` 别名 | `SystemAbilityManager` / 本地 `IRemoteObject` |
| ActivityThread / ActivityTasks | AbilityRuntime / `AbilityHost`（UIAbility 生命周期） |
| PackageManager / ApkInstaller | BundleManager / `HapInstaller` |
| `DROIDSIM-RUN` 事件 | `HAPSIM-RUN` 事件 |
| `adbd` | `hdc` 兼容守护进程 |
| `~/.apksim/run/<instance>` | `~/.hapsim/run/<instance>` |
| 706 MB pack | 预计 400–900 MB pack（取决于宿主 sysroot 与 ArkWeb） |

术语：下文的 **ArkTS 运行时** 指镜像自带的
`/system/lib64/platformsdk/libark_jsruntime.so`（panda VM），嵌入 API 为
`panda::JSNApi`（`CreateJSVM`/`DestroyJSVM`），与 Android 的 V8/ART 无关；
项目复用镜像的 `.so`，不含 Android 组件。`reason=jsvm-create` 是兼容保留的
历史命名，值不改。

**核心原则：不写“鸿蒙模拟器”，只写“宿主运行时 + 伪系统 + HAP 引导”。**

---

## 1. 目标与非目标

### 1.1 目标

1. 在无 KVM、无 OpenHarmony 内核、无设备的 Linux x86_64 主机上，
   直接用**一个进程**运行一个真实 HAP（Stage 模型、ArkTS/ArkUI）。
2. 启动到首帧为秒级；支持 headless；支持 CI/agent 零交互。
3. 提供确定性的退出码、结构化事件流、JSON UI 树、截图、输入注入。
4. 支持安装/卸载/多实例沙箱/设备 profile/运行时环境注入。
5. 对 agent 暴露能力边界（哪些 SA 是真实现、哪些是空壳、哪些调用未实现）。
6. 让现成 HarmonyOS 工具链尽量零改造复用：
   `hdc shell aa start`、`hdc install`、`hdc file send/recv`、
   `uitest dumpLayout`、`uitest uiInput`（分阶段）。

### 1.2 非目标

1. 不是 OpenHarmony 模拟器/虚拟机，不运行内核、init、systemd、appspawn 全链路。
2. 不提供桌面（Launcher）、SystemUI、多应用/多任务生态。
3. 不提供真实分布式软总线、跨设备流转、真实 HMS/AGC 云服务。
4. 不提供真实 SELinux/权限隔离/设备认证/安全启动。
5. 不支持 ARM/32 位 HAP（除非宿主 ABI 匹配）。
6. 不支持设备驱动级能力（真实相机、电话、NFC、蓝牙、UWB 等）。
7. 不承诺性能/功耗/安全结论可迁移到真机。

---

## 2. 设计原则

1. **最大化复用真实框架**
   - 复用宿主编译的 ArkCompiler/ArkTS 运行时、ArkUI/ace_engine、
     AbilityRuntime、BundleFramework、RenderService、Minikin/Skia、ICU、hilog。
   - 只重写“设备相关”的薄层：伪 SA、窗口宿主、输入宿主、安装器、控制面。
2. **进程内伪系统**
   - 不启动 samgr 守护进程；用 `SamgrHost` 在进程内注册 SA 代理。
   - 不实现真实 IPC 传输；`IRemoteObject::SendRequest` 直接分派到本地 stub。
3. **配置驱动的引导**
   - CLI 生成 `launcher.conf`；C++ engine 只做“读配置 → 建实例 → 载运行时 → 调入口”。
   - 与 apksim 的 launcher.conf 同构，便于对照与排障。
4. **agent-first 接口**
   - 事件流、退出码、JSON 观测面、能力报告从第一版就设计进去，而不是事后加。
5. **边界诚实**
   - 所有未实现入口统一打 `HAPSIM-UNIMPL`；
   - `capabilities`/`--trace-sa` 明确列出空壳服务与默认返回值。
6. **可分发**
   - Rust CLI 外部依赖全部 vendored（`zip` + `flate2`，见 §11.1），可离线构建；宿主库/abc/sysroot 打包为版本化 pack；
   - 通过 DevEco/ohpm/CLI 按需下载，SHA-256 校验。

---

## 3. 与 apksim 的功能映射

| apksim 能力 | hapsim 实现 | 复用方式 | 置信度 |
|---|---|---|---|
| `droidsim <apk>` 直接跑 | `hapsim <hap>` | HAP 预检 + 安装 + 引导 | 高 |
| 入口 Activity 解析 | `module.json5` 的 `mainElement`/`abilities`/`skills` 解析 | Rust 解析 | 高 |
| 设备 profile | JSON profile → `const.product.*`/`const.hapsim.*` 参数 | 同构 | 高 |
| 实例沙箱 | `~/.hapsim/run/<instance>` | 同构 | 高 |
| 进程内伪服务 | `SamgrHost` + 本地 `IRemoteObject` | 新实现，模式同构 | 中高 |
| ART 直接跑 dex | ArkVM 直接跑 abc | 宿主 ArkVM | 高（前提是 host 构建） |
| 原生 so `dlopen` | 宿主 x86_64 HAP 的 `libs/x86_64/*.so` | NDK 垫片 | 中 |
| HWUI → EGL → SDL2 | ArkUI/RenderService → EGL → SDL2 | host ace_engine | 中高 |
| `ctl dump-views` | ArkUI Inspector JSON | 新实现 + 可选 uitest | 中高 |
| `ctl input` | WindowManager 输入注入 / uitest uiInput | 新实现 | 高 |
| `adbd` | `hdc` 兼容端点 | 复用 OpenHarmony hdc 协议/源码 | 中 |
| `DROIDSIM-RUN` | `HAPSIM-RUN` | 同构 | 高 |
| `--trace-services` | `--trace-sa` + UNIMPL 报告 | 同构 | 高 |
| WebView | ArkWeb（可选大包） | host ArkWeb | 中低 |
| 插桩 `am instrument` | `uitest` / `aa test` 兼容 | 分阶段 | 中 |

---

## 4. 总体架构

```
┌──────────────────────────────────────────────────────────────────────┐
│ ① DevEco CLI / ohpm / 独立二进制                                       │
│    薄包装：定位 pack → 校验平台 → exec lib/hapsim/tools/hapsim        │
├──────────────────────────────────────────────────────────────────────┤
│ ② hapsim CLI（Rust，依赖 vendored）                                   │
│    crates: hapsim(cli/run/plan/pm/instances)、launch(conf)、           │
│    hapinfo(module.json5/pack.info/preflight/unpack)、zip、json5、      │
│    sha256、regex、shlex、ctl(client/cmds)、hdc(daemon/transport/       │
│    shell/sync/cmd)、profile、instrument、dscore                       │
├──────────────────────────────────────────────────────────────────────┤
│ ③ hapsim_engine（C++）                                                │
│    launcher.c：解析 conf、实例树、参数存储、控制 socket、              │
│    dlopen 宿主运行时、创建 ArkVM、调用 Bootstrap.main(args)、trace    │
│    （P1–P3 只做 conf/实例/param/socket 与 ArkVM bootstrap）           │
│    presenter.cc：SDL2 窗口、输入、剪贴板、vsync                       │
├──────────────────────────────────────────────────────────────────────┤
│ ④ hapsim-bootstrap.abc（ArkTS 伪框架）                                │
│    com.hapsim.Bootstrap：安装伪 SA、BundleDb、ParamStore、            │
│    AbilityHost、WindowHost、InputHost、ImeHost、NetHost、AudioHost、  │
│    ControlServer、Inspector、AppRunner                               │
├──────────────────────────────────────────────────────────────────────┤
│ ⑤ 宿主运行时层（取自 HarmonyOS 模拟器镜像，OHOS musl x86_64）          │
│    libark_jsruntime.so（方舟 VM，platformsdk）                         │
│    libace_compatible.z.so（ArkUI；libace_ndk.z.so / libace_napi）      │
│    libruntime.z.so + libappkit_native.z.so + libabilityms.z.so         │
│    （AbilityRuntime / 应用框架；ndk/libability_runtime.so 仅 NDK 面）  │
│    libappexecfwk_{base,core}.z.so（BundleManager 客户端/数据库）       │
│    libwm.z.so / librender_service_client.z.so（窗口/渲染）             │
│    libipc_single.z.so（libipc_core.z.so 是其别名）/ libsamgr_proxy.z.so│
│    libhilog.so / libbegetutil.z.so（param）/ libresourcemanager.z.so   │
│    lib2d_graphics + Skia（CPU 光栅，P0.6 已验证）                      │
│    libEGL.so / libGLESv3.so（镜像 GLES 依赖模拟器专用设备，可选）       │
└──────────────────────────────────────────────────────────────────────┘
```

数据面：

```
HAP (zip)
 ├── module.json5 / pack.info
 ├── ets/modules.abc          → ArkVM
 ├── resources.index          → ResourceManager
 ├── resources/…              → 资源
 └── libs/x86_64/*.so         → dlopen（NDK 垫片）
```

实例面：

```
~/.hapsim/run/<instance>/{launcher.conf,.lock,control.sock,cache,files,
                          data/{app,bundles,param},storage/emulated/0,
                          sdcard,mnt}
```

---

## 5. 引导链

### Step 0 — 入口

```bash
hapsim <hap> [options] [-- want-params]
hapsim run <bundleName> [options] [-- want-params]
```

CLI 定位 pack（`~/.hapsim/packs/<version>/hapsim` 或 `HAPSIM_HOME`），
校验平台（Linux x86_64 / macOS arm64），然后进入 Rust 逻辑。

### Step 1 — HAP 预检（Rust）

**P4-A 已实现（owner 2026-12-22，`crates/hapsim-hap`）**：只做“预检 +
元数据校验”，**不安装、不解包资源、不生成 bundle.json/launcher.conf、
不写 data root、不 exec、不校验签名**。范围如下（数值与拒绝判据由
`p4.sh` 的 fixture 与 crate 单测锁定）：

- **ZIP**：条目解析与 DEFLATE 由 vendored `zip` 2.4.2（内部 `flate2`
  1.1.11）完成；本 crate 只做 EOCD 最小预扫（签名、多盘、ZIP64
  locator/哨兵、条目数与 central directory 大小上限）与安全策略，不做
  条目级自解析。支持 stored(0) 与 deflate(8)；ZIP64、多盘、加密条目、
  其它压缩方法 → `hap-zip-unsupported`；结构损坏/截断/CRC-32 不符/重复
  元数据条目 → `hap-zip-invalid`；没有 EOCD → `hap-not-zip`；EOCD 带非空
  archive comment → `hap-zip-comment`（设备对任何非空 EOCD 注释一律拒绝，
  预检作为可安装性预测与设备对齐；识别动机是注释从不回显、无注入面，但
  作为可安装性预测必须一致。该 token 只看注释是否存在，结构问题仍归
  `hap-zip-invalid`）。
- **inflate**：解压由 `flate2` 完成；只读 `module.json`/`config.json`，
  用 `Read::take(声明大小 + 1)` 封顶（另受 1 MiB 上限约束），输出超过
  声明 → `hap-entry-too-large`，不无限解压；任何非法/截断流 → 明确
  reason，不 panic、不越界。
- **路径安全**：拒绝空名、NUL、绝对路径（`/` 开头或盘符）、反斜杠、
  任一 `.`/`..` 组件；拒绝符号链接条目（external attrs 的 `S_IFLNK`）；
  目录条目可存在但被忽略。全部 → `hap-zip-unsafe`。
- **大小/资源上限**：HAP 文件 ≤ 64 MiB；条目数 ≤ 4096；central
  directory ≤ 4 MiB；只读取 `module.json`/`config.json` 两个条目，各未
  压缩 ≤ 1 MiB；全部条目声明的未压缩总量 ≤ 64 MiB（`p4.sh` 的
  `total-too-large.hap` 用元数据合法 + 65 MiB 非元数据条目单独锁定）；
  inflate 输出超过声明或上限立即失败（`hap-entry-too-large`）。
- **条目计数**：EOCD 预扫先做 crate 构造前的上限检查（ZIP64/多盘/
  4096 条目/声明目录 4 MiB），crate 构造后再从
  `ZipArchive::central_directory_start()`（crate 已按前置字节重定位）
  遍历到**真实 EOCD 位置**；必须恰好落在 EOCD，且真实条目数等于
  `entries_disk`/`entries_total`，少报与多报都 `hap-zip-invalid`。
  不使用 EOCD 的 `cd_size` 作为遍历终点（同源未验证字段，缩短即可隐藏
  尾部记录），也不使用未重定位的 `cd_offset`（前置字节会导致起点落在
  文件数据里）。4 MiB central directory 上限按**实际遍历区间**
  `eocd - start` 判定（`hap-entry-too-large`），而不是只信 EOCD 的
  `cd_size`：谎报小值不能绕过 crate 实际解析/遍历的资源上限。条目之后
  允许一条恰好结束于 EOCD 的 central-directory digital signature record，
  其余多余字节拒绝。遍历起点取自 crate 的 `central_directory_start()`，
  已包含 crate 对前置数据的 archive-offset 重定位。前置数据 + 相对
  `cd_offset`（python zipfile 写法）可用；绝对 `cd_offset` 形态本实现
  不额外拒绝、也不承诺支持，接受与否完全以 crate 为准：若各中央记录的
  local header offset 也按绝对位置自洽，crate 重定位为 0 后照常接受；若
  local header offset 仍是相对值，crate 解析本地头失败并报
  `hap-zip-invalid`（`Could not find EOCD`）。`lib.rs` 里
  `ZipArchive::len()` 的二次核对是冗余防御：
  不一致已被遍历拒绝，行为测试无法单独命中，由代码审查确认。
- **元数据**：构建后的 HAP 携带编译后的 `module.json`（**`module.json5`
  是源码形态**；P4-A 不解析 JSON5/源码，也不读 `pack.info`）。stage 模型
  取 `app.bundleName`、`module.name`、`module.abilities[].name`、
  `module.mainElement`、`module.type`、`module.dependencies[].moduleName`；
  没有 `module.json` 时用 FA 模型的
  `config.json`（`app.bundleName`、`module.name`、`module.abilities[].name`、
  `module.mainAbility`，`moduleType` 报告为 `fa`）。两者都在时以
  `module.json` 为准；config.json 存在时其 bundleName 先过
  `validate_bundle_name`（非法 → `hap-metadata-invalid`），合法但不同 →
  `hap-metadata-mismatch`。都缺失 → `hap-entry-missing`；JSON 语法错误 →
  `hap-json-invalid`。P4-B 另提取 `app.versionName`（字符串）、
  `app.versionCode`（非负整数）与完整 `abilities[]` 列表供安装使用；
  它们**不进入** P4-A 的文本行或 `--json` 既有字段。
- **校验**：bundleName、module.name、mainElement/mainAbility、**全部**
  `abilities[].name` 以及 `module.dependencies[].moduleName` 逐项调用
  `hapsim_plan::hap_meta` 的 helper，并再调用
  一次聚合的 `validate_metadata`；任一失败 → `hap-metadata-invalid`
  （message 带字段位置）。聚合调用是 §12“P4 前置验收”要求接线的项，但
  其行为是三个逐字段 helper 的合取，行为测试无法区分，接线由代码审查
  确认；拒绝行为由逐字段路径与 fixture 覆盖。这是**纵深冗余**：聚合的
  `validate_metadata` 末尾会把同批字段再过一遍，删掉任一逐字段调用点仍有
  聚合门兜底（复核实测：删 `validate_module_name(module)` 调用，P6-H 109
  例全绿），所以名称字段用例守的是整体拒绝、不是单个调用点；单点定位
  由代码审查确认。module.json 存在时
  config.json 只参与 bundleName 比较，该值也先过
  `validate_bundle_name`（不合语法是 `hap-metadata-invalid`，不再进入
  mismatch detail）；JSON 解析拒绝重复对象键（同值/异值都算
  `hap-json-invalid`），并受 P6-H 的深度/值/字符串上限约束（见下）。
- **输出**：文本
  `HAPSIM-HAP-PREFLIGHT-OK bundle=... module=... ability=<name|-> entry=module.json|config.json`；
  `--json` 为 `{schemaVersion, hap:{bundleName,module,ability,moduleType,entry}, preflight:"ok"}`。
  `run` 的位置 bundleName 与 HAP 不一致 → `hap-bundle-mismatch`。
  预检先于 profile/plan/data root/engine 文件检查，任何路径都不创建 data
  root；`--dry-run`/`--config-only` 与 `--hap` 同用时同样只预检。
- **仍不做**：签名校验（`--verify-signature` 继续 `HAPSIM-UNIMPL
  hap-signature`）、ABI/API/deviceTypes/资源检查、AppRunner。安装布局已由
  P4-B 第 1 轮实现（见 Step 2），但预检本身仍不写任何文件。

以下为后续轮次（hapinfo/ABI/签名）的完整目标（尚未实现；安装见
Step 2，入口见 Step 6）：

`hapinfo` 解析 ZIP 中的：

- `module.json5`：`app.bundleName`、`module.name`、`module.type`、
  `deviceTypes`、`abilities[]`、`extensionAbilities[]`、`mainElement`、
  `srcEntry`、`requestPermissions`、`apiVersion/targetAPIVersion/minAPIVersion`、
  `compileSdkVersion`、`dependencies`、`libs`；
- `pack.info`（如有）：`summary.app.bundleName`、`modules[].distro.moduleName`；
- `resources.index`：资源表头与版本；
- `libs/<abi>/*.so`：ABI 列表、`DT_NEEDED` 依赖；
- 签名块（可选校验）：`HapSignature`/profile 摘要。

预检输出结构化 `PreflightReport`，对错误给出**可操作的修复建议**
（例如 “HAP 只包含 arm64-v8a，请构建 x86_64 版本”）。

**信任边界（P1–P3 现状，P4 计划）**：

- 签名：**当前完全不校验** HAP 签名。`--verify-signature` 在解析阶段就被
  显式拒绝（`HAPSIM-UNIMPL hap-signature`，exit 2，`--json` 下给
  `{schemaVersion,error:{code:"unsupported",message}}` 文档），不存在
  “接受但 no-op”的路径。P4 实现签名校验之前，该 flag 保持拒绝；实现后
  才允许接受。
- HAP 元数据：P4 从 `module.json5`/`pack.info` 取得的 `bundleName`、
  `module.name`、`abilities[].name` 在写入 `Plan`/conf 之前**必须**经过
  `hapsim_plan::hap_meta::validate_metadata`（白名单字符集、255 字节上限、
  拒绝控制字符/换行/反斜杠与 `=`/空白，见 §5 Step 3）。
- 镜像与宿主 so：`tools/image/extract_sysroot.py manifest` 能生成 SHA-256
  闭包清单，`verify-runtime.sh` 用清单校验；但 hapsim 的安装/启动路径
  **当前不校验** sysroot、host 或 so 的 SHA/来源。见 §15。
- engine exec 目标：**只**对回退推导出的最终目标
  `<host>/bin/hapsim_engine` 做文件级检查（§18.1 第 17 项），在 `execute`
  入口、**任何写入之前**且仅在 `Mode::Launch` 时拒绝：符号链接或非规则
  文件 fail-closed（`engine-not-regular`）；
  `mode & 0o022 != 0`（组或他人写位，不区分 owner）拒绝
  （`world-writable-file`）。exit 2，stderr 带路径与 mode 证据。**不查
  属主**，**不遍历**依赖库/sysroot，父目录判据仍由上面的目录检查负责；
  显式 `--engine`/`$HAPSIM_ENGINE` 按用户意图豁免（与
  `--host`/`--sysroot`/`HAPSIM_PROFILES` 同谱系）。
- profile 来源：只把两类目录当来源——显式 `HAPSIM_PROFILES`、
  `HAPSIM_HOME` 下的 packs/profiles，以及**带标记**的可执行文件祖先
  （开发树 `Cargo.toml`+`config/profiles`，或 pack `host/`+`sysroot/`）。
  无标记祖先里植入的 `config/profiles` 不会参与搜索；世界可写
  （`S_IWOTH`，**不区分 owner**）的祖先即使带标记也不接受；effective uid
  读不到时按 `uid-unknown` 拒绝（fail-closed，不用可执行文件 owner 顶替）。
  `HAPSIM_HOME` 下的 packs/profiles 是隐式来源，其目录（`packs/*`、
  `<version>/hapsim`、候选 `config/profiles` 或 `profiles`）世界可写时同样
  拒绝并告警；不仅如此，每个来源的**祖先链**都逐级 stat 到文件系统根，
  世界可写且**无 sticky** 的祖先同样拒绝（`world-writable-ancestor`），
  而 `/tmp` 等世界可写**带 sticky** 的祖先放行（sticky 禁止非 owner
  rename/unlink 他人条目）。显式 `HAPSIM_PROFILES` 按用户意图信任（世界
  可写也照用，与 `--host`/`--sysroot` 同口径）。
  见 §9.1。但标记只用于排除误命中，**不**构成对同机低权限用户的防线：
  标记文件与 profile 数据同处一个目录，能写该目录的对手也能伪造标记。
  不要把可执行文件放在 `/tmp`、`/var/tmp`、`/dev/shm` 等世界可写目录下
  运行。profile 内容本身没有签名/来源摘要，因此仍不应把 profile 当作
  可信输入。

**P6-D：HAP 预检的确定性变异模糊（`tests/integration/p6d-fuzz.sh` +
`p6d_fuzz.py`，owner 2026-12-24）**。把“坏包被误判 OK / panic / 非类型化
失败”做成可门禁的测试网，只作用于 P4-A 预检，不改 engine/模拟器路径：

- **变异器与种子**：Python 3 标准库（无第三方依赖）按**固定种子列表**与
  **固定算子列表**工作；种子档案 = `tests/hap/*.hap` 的 good fixture
  （deflate/stored/FA/stage/前置字节/带 payload）+ 运行时用 stored 方式
  生成的“最小合法 HAP”。每 case 的字节修改由 `(base, operator, seed)`
  唯一决定（算子内的偏移/掩码/谎言值只由整数 seed 选取），不读系统随机、
  时钟或目录枚举顺序；变异体写入 `tempfile.mkdtemp`，不入库。算子覆盖：
  单/多字节翻转（本地头、中央目录、EOCD、数据区）；name/extra/comment
  长度与 compressed/uncompressed size 篡改（超上限、超声明、欠声明）；
  EOCD offset/size/条目数/注释长度、非空 EOCD 注释、追加与截断（头/中央
  目录/EOCD 中途）；
  非 UTF-8/超长/绝对路径/`..`/反斜杠/盘符/NUL 名；符号链接标志；ZIP64
  哨兵、多盘、加密标志、未知压缩；以及非空 EOCD 注释（良性/伪造事件行，
  一律 `hap-zip-comment`）。
- **断言**：共用真实 CLI 子进程作为 oracle（文本 + `--json` 两种）。任何
  case 的 rc 只能是 0 或 2（不是 101/信号），stderr/stdout 不含
  `panicked at`/`RUST_BACKTRACE`/`stack backtrace`；失败必须 exit 2、
  stderr 单行、`--json` 的 `error.code` 属于已知 `hap-*` 集合（限额类
  另断言具体 token，如 `hap-entry-too-large`/`hap-zip-unsafe`）；成功只
  允许出现在**显式 allowed-OK 表**（翻转预检从不读取的非元数据 payload），
  其它任何 `preflight=ok` 即失败；非空 EOCD 注释必须 exit 2
  `hap-zip-comment` 且不得回显注释文本。
  另有一张“已知坏类 fixture 必须失败”的固定表（zip-slip/符号链接/坏名/
  缺 entry/坏 metadata/zip64 与多盘/size 谎报等按现有 token），保证既有防护不回退。
- **限额不可绕过**：`超上限声明`（元数据 1 MiB、总量 64 MiB）与
  “4 MiB 中央目录附近”（声明 `cd_size` 超限 + 既有 `big-cd-lie` 实际
  遍历超限）都断言既有类型化 token。
- **规模与时间**：108 例（7 baseline + 25 known-bad + 76 变异），fuzz 体
  ≤60s 硬预算（`timeout`，实测 ~0.3s）；`run-all.sh` 在 P4 之后接入。
  同一提交两次运行用例输出逐字节一致（仅 wrapper 的 `elapsed=` 行）。
  变异抽查：去掉符号链接拒绝、去掉 `validate_name` 白名单，各自使对应
  case 变红（红—还原）。
- **不覆盖及原因**：真实解压炸弹（几十 MB 全零压缩块）会耗尽测试机资源，
  只测“声明解压尺寸超上限”的头部谎言且不解压；签名验证语义不在 P4-A
  （预检不校验签名），设备侧行为不在进程内可测。
- **同族未覆盖/候选（只记录，未实现）**：① 重复 `module.json`/
  `config.json` 的拒绝（lib.rs:278/:287）；② `archive.len()` 与真实遍历
  条目数的交叉核对（lib.rs:162）；③ 安装侧 `validate_bundle_name`
  （`crates/hapsim-install/src/lib.rs:65`）的独立黑盒。三者都是同族
  fail-closed 看守，当前没有专门用例。
- **`extract_to` 纵深与层叠点清单（P6-D follow-up）**：`HapPackage::open`
  先 `read_and_verify` + `preflight_bytes`；预检只对 `module.json`/
  `config.json` 做声明尺寸检查（`check_declared_metadata_size`，
  lib.rs:261-267 只走 `target.is_some()` 分支），不检查其它条目的声明
  尺寸。因此名称/符号链接的 `extract_to` 重检查（`validate_name`
  lib.rs:399 / `is_symlink` lib.rs:400）在 CLI
  安装路径上到不了（`hapsim tests/hap/symlink.hap` 在预检即
  `hap-zip-unsafe`），只能由直接构造 `HapPackage { path, data }` 的原生
  单测看守；而 `copied != declared`（`copied`/`declared` lib.rs:442）对非元数据条目是**唯一**
  看守且 CLI 可达，由 P4-B 黑盒覆盖。每项的内层检查、外层看守与用例
  （下表行号以 `4f6845b` 之后（含本批）的 HEAD 为准）：

| 层叠点 | 内层（函数/行） | 外层看守 | 现有用例 / 结论 |
|---|---|---|---|
| 结构上限（EOCD/条目数/4 MiB 遍历/ZIP64/多盘） | `read_and_verify` lib.rs:139 | 无更外层（CLI 入口） | p4 `big-cd-lie`/`under-cdsize`/`entry-count`（fixture `too-many-entries.hap`）；`eocd.rs` 单测 |
| `take(declared+1)` 尺寸重查 | `read_text` lib.rs:637 | `check_declared_metadata_size` lib.rs:117（1 MiB） | 单测 `oversize_metadata_entry_is_too_large_before_inflating`；p4 `huge`/`bomb`（fixture `huge-entry.hap`/`zip-bomb.hap`）；p6d `lie_usize_*` |
| 64 MiB 总量（声明） | `preflight_bytes`：累加语句 `total_uncompressed` lib.rs:245（`checked_add` 到 `total_uncompressed`）；上限判据 `MAX_TOTAL_UNCOMPRESSED_BYTES` lib.rs:254（`if total_uncompressed > MAX_TOTAL_UNCOMPRESSED_BYTES`） | 无 | p4 `total`（fixture `total-too-large.hap`）；p6d `total_sum_lie` |
| 64 MiB 总量（实际写出） | `extract_to` 内上限判据 `produced_total` lib.rs:460（`if produced_total > MAX_TOTAL_UNCOMPRESSED_BYTES`） | 预检声明总量上限（判据 `MAX_TOTAL_UNCOMPRESSED_BYTES` lib.rs:254；拷贝长度必须等于声明，实际=声明） | **依赖 `copied`/`declared` lib.rs:442（原 :431）的 `copied != declared` 唯一等式**：拷贝长度必须等于声明，故实际写出总量=声明总量；若该等式失效，本“按构造不可达”结论同时失效。构造需真写 64 MiB，未加用例（记录）。P6-H（4f6845b）只改 metadata 解析，未改 `extract_to`，该依赖仍成立 |
| `enclosed_name()` 逃逸重查 | `enclosed_name` preflight lib.rs:227 / `extract_to` 内 `enclosed_name` lib.rs:410 | `validate_name` lib.rs:695 先拒 `..`/绝对/盘符/反斜杠/NUL/空 | p4 `zip-slip`/`absolute`（fixture `absolute-path.hap`）/`empty-name`（detail 断言）；extract_to 侧按构造不可达（`validate_name` 判据覆盖同一输入） |
| 名称/符号链接重检查 | `validate_name` lib.rs:399 / `is_symlink` lib.rs:400 | `validate_name` lib.rs:226 / `is_symlink` lib.rs:234 | 新增单测 `package_extraction_rechecks_unsafe_names_without_preflight`、`package_extraction_rechecks_symlink_entries`；P4-B `symlink` 安装用例（两层文本相同，不能钉层；零残留） |
| 复制长度 `copied != declared` | `extract_to` 内 `copied`/`declared` lib.rs:442（唯一看守） | 预检**不**检查非元数据条目的声明尺寸（lib.rs:261-267 仅 `module.json`/`config.json`） | 单测 `package_extraction_rejects_an_over_declared_size`；P4-B `installable-v1-size-lie`（exit 2、`hap-zip-invalid`、`produced 26 bytes but declares 27`、未激活版本、无 `.tmp-*`/`.old-*`）；CLI 可达。Err 时 dest 内容未定义（可能是已复制前缀），调用方必须丢弃；install 侧 `remove_dir_all` 丢弃临时树（`crates/hapsim-install/src/lib.rs:80/:95`） |
| 0700/0600 与 umask | `create_private_parents` lib.rs:422（调用）/ `create_private_parents` lib.rs:551（定义）；文件侧 `OpenOptions::mode` | 无（显式 mode + `set_permissions`） | 单测 `package_extracts_every_file_with_private_modes`；p4 P4-B 权限断言 |
| 二次 `ZipArchive::new`（TOCTOU） | `extract_to` 内 `ZipArchive` lib.rs:390 | 同一 `self.data` 内存字节，`open()` 只读盘一次 | 无 TOCTOU；代码审查 |

**P6-E：engine conf/参数解析的确定性变异模糊（`tests/integration/p6e-fuzz.sh`
+ `p6e_fuzz.py`，owner 2026-12-24）**。把“手改 conf / 畸形参数”历史注入面
做成可门禁的测试网，不改已裁口径与默认行为（off 路径 golden 仍逐字节一致），
不碰 `--via-emulator`/hdc：

- **解析面定位**：`launcher.conf` 由 Rust `hapsim-launch`
  （`crates/hapsim-launch`，`render` 生成、`escape_value` 把 CR/LF/控制符
  转义）产生，但真正读取/解析它的是引擎 C 侧 `native/engine/conf.c`
  （`conf_load`/`parse`：`key = value`、缩进续行、`#` 注释、`${NAME}`）；
  param 合并与 CLI 开关在 `native/engine/launcher.c`
  （`seed_params`：`param_file` → conf `param` → `persist.para`；`parse_args`）；
  Rust CLI 的开关解析在 `crates/hapsim-cli/src/main.rs`（`parse_run`、
  `validate_emulator_flags`、`parse_want`）。oracle 因此是**宿主 engine**
  （`native/engine/build.sh`，`cc -DHAPSIM_NO_RUNTIME`；与镜像 engine 共用
  conf.c/launcher.c，纯解析语义相同）**加真实 CLI**，`--check` 路径只读，
  不需要模拟器/KVM/网络。
- **变异器与种子**：Python 3 标准库，固定种子清单 `[0,1,2,7,13]` 与固定
  算子；每 case 的变异由 `(base conf, operator, seed)` 唯一决定，无随机/
  时钟/目录枚举；变异体写入 `tempfile.mkdtemp`，打印时把临时前缀归一为
  `<TMP>`。算子覆盖：值内原始 LF（结构注入）、值内 CR、键内 CR、NUL、
  非法 UTF-8、BOM、`${` 未闭合/未知变量、重复键/未知键/保留键、续行无键、
  缺必需键、空 `main_module`/`main_function`、引号、字面 `\n`、超长行
  （8–48 KiB，上限边界由 P6-F 用例单独锁）、多键（64–700）、注释注入、
  CRLF、param 文件坏行、`persist.para` 坏行/保留键/只读性、engine argv
  重复/缺值/`--` 值/超长/换行注入、CLI 重复开关/缺值/非 UTF-8 argv/互斥
  组合正反顺序。P6-F 另加 25 例上限用例（22 个两侧 + 2 个 FIFO
  非规则流 + 1 个 CLI→engine 端到端，见下表）。
- **断言**：rc 只能 0 或 2（不是信号）；无 `panicked at`/`RUST_BACKTRACE`/
  abort 标记；失败必须一处 `HAPSIM-ENGINE-START-FAILED` 且
  `appStarted=false`，`reason` ∈ {`config-error`,`usage-error`}（宿主 live
  为 `runtime-stub`），绝不 `internal-error`；成功恰一处
  `HAPSIM-ENGINE-CONFIG-OK`；**物理行不可注入**——用严格
  `str.splitlines()`（同时切 CR/VT/FF/FS/GS/RS/NEL/LS/PS）解析 stdout/stderr，
  任何 `HAPSIM-` 行必须是该流允许的前缀，`HAPSIM-ENGINE-READY`/
  `HAPSIM-UNIMPL` 永不作行首，注入 token 不得进入事件行；`appStarted=true`
  不得出现；param 层序按 `HAPSIM-ENGINE-PARAM` 精确比对，`persist.para`
  运行前后 SHA-256 与权限不变。
- **已修（fail-closed）**：① Rust CLI 用 `std::env::args()`，非 UTF-8 argv
  会 panic（rc 101）；改为 `args_os` + `collect_utf8_args`，类型化
  `usage`/exit 2，且在任何文件系统副作用前返回（回归：`run_contract.rs`
  新增 1 例）。② 引擎 stderr 诊断原样 `fprintf` 未消毒值：`engine: want`
  回显 argv、`hapsim_die` 回显 conf 键/值、`engine: param`/
  `HAPSIM-ENGINE-PARAM` 回显 param 值，均可被内嵌 LF/CR 切成新物理行，
  伪造 `HAPSIM-*` 事件；新增 `hapsim_line_safe_copy`（仅去掉 Unicode 行
  终止符，保留空格/`=`/非法字节；与 `hapsim_sanitize_event_value` 的
  “安全集外换 `_`”不同，以免破坏 `Persisted Model` 这类合法 param 值）。
  投影只覆盖实际走它的诊断：launcher 的 `note()`（`engine: want`/
  `engine: param` 回显）与递进失败 `die_v`、conf 打印 `conf_print` 都经
  `hapsim_line_safe_copy` 变成单物理行；runtime_shim 的 frame/ETSSTDLIB
  事件行不走 `note()`，由 `hapsim_sanitize_event_path` 按安全集外换 `_`
  看守（空格/`=`/CR/LF 不能伪造字段或第二行，见 §7.13）；
  `note()`/`conf_print` 的展示缓冲为 2048 B（`launcher.c` / `conf.c`）：
  ≤2047 B 的诊断逐字节不变；≥2048 B 在缓冲处截断（保留前 2047 B），且
  **不追加** `...`。这只是展示上限，解析判定不依赖它；`selftest.sh` 与
  golden 仍绿。
- **解析上限（P6-F，fail-closed）**：conf/param 由 `getline` 动态增长，
  P6-E 复核时确认为空项。现在在解析前/解析中给出确定上限；“超限”是类型化
  exit 2，**不截断、不忽略**（不是把输入裁到上限继续跑）。文件大小先
  `fstat` 拒绝，避免 `getline` 为超大文件分配；**有行终止符的**非规则流
  由循环内的字节计数器兜底，**无终止符的非规则流不受此约**（`getline`
  只在返回一行后计数，`/dev/zero` 之类会持续增长到缺键/资源上限）。
  诊断回显走 `hapsim_line_safe_copy`
  （`die_v` 既有路径），不会伪造第二行/事件。阈值**恰好等于时通过**，多 1
  字节拒绝（两侧用例见 `tests/integration/p6e_fuzz.py` 的 `limits.*`）。
  默认行为不变：正常 conf/param 的 off 路径 golden 逐字节一致；模拟器路径
  （`emulator.rs`/`--via-emulator`）零改动。

  | 输入 | 上限 | 依据 | 超限行为 |
  |---|---|---|---|
  | `launcher.conf` 单行 | 64 KiB（内容，不含行终止符） | 实测正常生成的最长行 **464 B**（complex/multi-module 的 config-only 与 arkui/wm/frame/want 组合；`LD_LIBRARY_PATH` 行），留 140× 余量；**注释行同样受此上限**（实测 65,537 B 纯注释行 → `conf-line-too-long`） | `conf-line-too-long`，exit 2 |
  | `launcher.conf` 文件 | 1 MiB | 正常生成文件 ≥3.4 KiB（复核测量 3436 B/59 条目；带 `--ability` 为 3545 B/61 条目；P4-B 真实安装 conf 为 3.0 KiB/51 条目），下限余量 ≥280×；测量：`hapsim run … --config-only` 后 `wc -c` | `conf-too-large`，exit 2；先 `fstat` |
  | `launcher.conf` 条目数（键行 + 续行） | 1024 | 正常最多 ≥59 条（复核 3436 B/59；带 `--ability` 61 条；P4-B 51 条），下限余量 ≥16×；**只计解析后的键/续行，注释/空行不计**（实测 1,025 条注释/空行 → rc=0，不触发 `conf-too-many-keys`） | `conf-too-many-keys`，exit 2 |
  | `param_file`/`persist.para` 单行 | 64 KiB | 与 conf 对齐；dev sysroot 的 `system.para`/`hapsim.para` 远小于此 | `param-line-too-long`，exit 2 |
  | `param_file`/`persist.para` 文件 | 1 MiB | 与 conf 对齐，正常 param 文件为 KB 级 | `param-too-large`，exit 2；先 `fstat` |
  | `param_file`/`persist.para` 行数 | 4096 | 与 conf 对齐；正常 param 文件数百行以内。**注释行/空行也计入**（实测 `#`×4097 与空行×4097 均触发）；conf 条目数只计解析后的键/续行，不计注释/空行 | `param-too-many-lines`，exit 2 |
  | CLI argv 单个元素（含 `--key=value` 整体） | 64 KiB | 正常 bundle/路径/值远小于此；在任何 profile/HAP/data-root/hdc 读取之前由 `collect_utf8_args` 统一检查，覆盖 `parse_run`/`validate_emulator_flags`/`parse_want`/`json_requested_os` 的输入 | `usage`，exit 2；`--json` 仍是单文档错误 |

  `persist.para` 仍是只读用户状态：上限检查不写回、不改权限口径。

  **两个 64 KiB 不是同一道防线**：CLI 上限检查的是**单个 argv 元素**
  （含 `--key=value` 整体），收下后由 `--ps`/`--pi` 等写进
  `launcher.conf`；engine 上限检查的是**生成后的 conf 行**。端到端用例
  `limits.cli_generated_conf_line` 的溢出点不是 `--ps` 键行，而是一条
  want 注释行 `#   --{tag} {key} {value}`
  （`crates/hapsim-launch/src/lib.rs:717-723`，产超长行为 :720；13 字节前缀 +
  `escape_value` 展开）：`#   --ps big ppp…` 共 65,549 B（该 conf 第 63
  行），超过 64 KiB。因此一个恰好 64 KiB 的 argv 加上前缀/转义后仍可能
  超限，被 engine 延迟拒绝为 `conf-line-too-long`（不是安全缺陷，是两道
  不同量纲的检查）；用例钉住 CLI rc=0 写出 conf、engine `--check` rc=2。
- **规模与时间**：165 例（P6-E 140 + P6-F 25：22 个上限两侧 + 2 个
  FIFO 非规则流 + 1 个 CLI→engine 端到端），fuzz 体 ≤60 s 硬预算（实测
  ~0.4 s）；门禁内把变异器跑两遍并 `cmp`，同一提交逐字节一致；
  `run-all.sh` 在 P6-D 之后接入。变异抽查：把 `hapsim_line_safe_copy` 改成
  直通 → 21 个注入 case 红；把 `collect_utf8_args` 改成 lossy → 4 个非
  UTF-8 case 红；P6-F 三个上限突变（conf 单行、param 单行、CLI argv）分别
  使 `limits.conf_line_over`、`limits.param_line_over` + `limits.persist_line_over`、
  `limits.cli_arg_{over,inline_over,json_over}` 变红；五处 `>`→`>=` 的
  突变→用例映射（at 用例断言 rc==0，不是只看“没有 expected_reason”）：
  conf 单行 → `limits.conf_line_at`；conf 条目数 → `limits.conf_keys_at`；
  CLI argv → `limits.cli_arg_at` + `limits.cli_generated_conf_line`（后者
  也传恰好 64 KiB argv，CLI 会在写出 conf 前拒绝）；param 侧两处都经
  `param_load_file_layer`（launcher.c:419），各红 2 个用例——param 单行 →
  `limits.param_line_at` + `limits.persist_line_at`，param 行数 →
  `limits.param_lines_at` + `limits.persist_lines_at`。摘掉 fstat 只使钉
  fstat detail 的 size_over 变红，关掉字节计数只使 FIFO 用例变红，两层
  不会互相掩盖。
- **不覆盖及原因**：资源耗尽压测（GB 级文件、百万行）仍不做——上限不等于
  压测，且会拖死测试机/超 60 s；本面只证明“超限 fail-closed”。**非规则
  文件/无终止符流**（如 `/dev/zero`）不受字节计数约束，会增长到缺键或
  资源上限才失败，不在本面的时间预算内。签名/CRC/
  设备行为不在本面（P6-D/p5d3e 负责）；`persist.para` 是用户状态，只断言
  只读，不给它特权。

**P6-H：HAP metadata JSON 解析面的确定性变异模糊与加固
（`tests/integration/p6h-fuzz.sh` + `p6h_fuzz.py`，owner 2026-12-24）**。
P6-D 打 ZIP 字节层、P6-E 打 conf/argv，本批补控制流最复杂的
`module.json`/`config.json`：递归 JSON、字段白名单与 module/config
交叉校验。不改默认路径，不碰模拟器/HSP 路径，off golden 不变：

- **解析面定位**：预检在 `crates/hapsim-hap` 里读 `module.json`（stage）
  或 `config.json`（FA），用 `hapsim_profile::json` 解析，再用
  `hapsim_plan::hap_meta` 校验；ZIP/DEFLATE 之外没有第二套 JSON 实现。
  oracle 因此是同一条真实 CLI（`hapsim <hap>` 与
  `hapsim <hap> --json`），无网络、无引擎、无模拟器。
- **语料与重建**：语料 = committed `tests/hap` good fixture 内的
  `module.json`/`config.json`（`good-stored`/`good-config-only`/
  `good-both`/`installable-v1`）；启动时打印 5 行语料来源（fixture 与每个
  entry 的 SHA-256），用例行只含 `(op, base, seed, result)`。变异体一律用
  固定头字段、零 DOS 时间戳、stored 方式**重建 ZIP**，
  容器逐字节确定，只有 JSON payload 变；临时树不入库，输出不含临时路径。
- **算子**（固定 `(base, operator, seed)`，种子列表 `[0,1,2,7,13]`，无
  随机/时钟/目录枚举）：深度嵌套（数组/对象各一，128 通过、129 拒绝）；值计数
  （262144 两侧）；单键/单值长度（256 KiB 两侧）；重复键（同名同值/异
  值）；类型错位（数字当字符串、对象当数组、字符串当布尔、null 当对象、
  abilities 元素非对象、dependencies 非数组）；缺 `app`/`module`/
  `bundleName`/`module.name`/`module.type`；多余未知字段；非法 UTF-8
  （结构位/字符串内）；UTF-8 BOM、UTF-16LE/BE BOM；裸 `NaN`/
  `Infinity`/`-Infinity` 与字符串形态；超长数组；孤立高/低代理、合法
  代理对、`\u0000`、`\u2028`/`\u2029`（转义与原始字节，值内与未知字段）；
  bundleName 6/7/8/128/129 字节与首字符数字/`_`/`.`、`-`；module/ability
  255/256；versionName 64/65（见下）；versionCode 0/u32 max/负数/小数/
  2^64±/`1e400`；config.json bundleName 的 LF/CR/U+2028/NUL 注入。
- **断言**：rc 只能 0 或 2（不是 101/信号，无 `panicked at`/
  `RUST_BACKTRACE`/`stack backtrace`）；失败必须 exit 2 且 `--json` 的
  `error.code` 属于已知 `hap-*` 集合；限额/重复键用例同时钉 `error.message`
  的 parser 子串（`nesting too deep`/`too many values`/`string too long`/
  `duplicate object key`），超大输入还钉报错字节位（`at byte N`）锚在上限
  附近而非 EOF（见下“位置锁定”）；成功只允许
  出现在显式 allowed-OK 表；**输出不可注入**——失败 stderr 必须恰为一个
  物理行，成功 stderr 为空，任何 `HAPSIM-` 行只能是
  `HAPSIM-HAP-PREFLIGHT-OK`，注入标记不得成为行首（`str.splitlines()`
  同时切 CR/VT/FF/FS/GS/RS/NEL/U+2028/U+2029，原始 U+2028 无法藏第二
  行）；单次 CLI 调用 ≤500 ms（正常 <5 ms，最慢的“值计数恰好达上限”
  用例实测 ~28 ms；500 ms 约 18× 实测、10× 的 50 ms 目标，指数退化会在
  撞到 subprocess 超时前先变红），两遍各 ≤60 s，事后合计超 60 s 即红
  （正常整器 ~1 s；异常最坏约 2×60 s 后才失败）。
- **解析上限（P6-H，fail-closed）**：共享解析器的上限对 HAP metadata、
  profile 与设备 UI 树一视同仁；超出即普通解析错误，由各调用方映射为既有
  token（metadata → `hap-json-invalid`，profile → `profile`）。阈值两侧
  都有用例（恰好等于通过，+1 拒绝）：

  | 检查 | 上限 | 依据 | 超限行为 |
  |---|---|---|---|
  | 容器嵌套深度 | 128 层（最外层容器 = 1，标量根 = 0） | 真实 metadata/profile <10 层；1 MiB 的 `[[[[…` 原本可达 ~100 万层，足以栈溢出 | `hap-json-invalid` |
  | 值计数 | 262144 | 1 MiB 最多约 524k 个单字节值，上限可达且可测；正常 metadata 数十到数千 | `hap-json-invalid` |
  | 单字符串（键或值） | 256 KiB（解码后字节） | 正常字段远小于此；转义按解码字节计 | `hap-json-invalid` |
  | 重复对象键 | 0（一律拒绝） | first-wins/last-wins 歧义；编译产物无合法用途 | `hap-json-invalid` |
  | `app.bundleName` | 7–128 字节、首字节 ASCII 字母、字母/数字/`.`/`_`、无 `-` | P6-G 设备 bundle manager 实测 | `hap-metadata-invalid` |
  | `module.name`/`abilities[].name` | ≤255 字节、同一字符集 | 既有 `hap_meta` 规则 | `hap-metadata-invalid` |
  | `app.versionName` | ≤64 字节、单一路径组件 | 安装目录组件；**预检不判**（P4-A 只提取） | 安装写前门 `install-version-invalid`，exit 2，零写 |

  versionName 的 64/65 两侧由 `run <bundle> --hap` 的**写前**门禁证明：
  65 字节 → `install-version-invalid`；64 字节通过版本校验后刻意停在不存在
  的 `--profile` 上（code `profile`），两条路径都不写 data root、不碰
  engine。预检对两者本身都报 OK，这是已裁口径（P4-A 不判 version）。
- **位置锁定（复核补强，零行为变化）**：+1 形状只比上限多 1、输入又在
  边界附近结束，无法区分“读到越界处就拒”与“读满再拒”。P6-H 另有三档
  锚在**上限本身**的用例（都在 1 MiB metadata 上限内）：① `x` 值放
  300 KiB/600 KiB 单个字符串（payload 307342/614542 B），pristine 两档都
  报 `string too long at byte 262285`（跟踪上限而非串长），断言
  `N ≤ 262144+4096`；② 300000 个 `0` 后再接 ~330 KiB 尾巴（payload
  938032 B），pristine 报 `too many values at byte 524373`，断言
  `N ≤ 2×262144+4096`；③ 100000 层数组（payload 200141 B），断言 rc=2、
  `hap-json-invalid`、`nesting too deep`（pristine 报 byte 267，即在
  `enter()` 递归前拒绝）。容差取 4096：越界位只由前缀决定，实测最小
  HAP 文档 262231、p6h 真实生成器 262285、profile 路径（5,000,201 B 的
  `HAPSIM_PROFILES` 值）262344，都可覆盖。复核实测突变：串检查移到循环
  后 → 两档报 307341/614541，红；深度检查移到容器关闭处 → 同一 `.hap`
  栈溢出 rc=134（Python 侧 -6）abort，红。
- **共享解析器收紧的连带面（记录，不改口径）**：同一份 `json.rs` 也解析
  profile 与 `--via-emulator` 的 UITree。profile 列表把坏文件降级为
  `ProfileWarning`（`HAPSIM-WARN profile-source-unreadable`），所以含重复
  键的 profile 由原先的 last-wins 变为警告并跳过；直接加载该 profile 仍是
  `profile` 错误。UITree 解析失败走既有 `collect-failed`
  （`uitree JSON invalid`），不新增 token。正常运行时 <10 层、数十到数千
  值，远低于上限。名称字段（`module.name`/`mainElement`/
  `abilities[].name`）的错误 detail 也靠 `{value:?}` 转义：U+000A、原始/
  转义 U+2028 都有用例，钉在 `hap-metadata-invalid` 且 stderr 单物理行。
  `{:?}` 的转义由工具链保证，不是手写消毒器；真正的防线是**先校验**
  （`validate_bundle_name`/`validate_name`），非法值根本进不了 detail。
- **已修（真问题，带回归）**：① JSON 解析器原先无深度/值/字符串上限，
  深嵌套 1 MiB metadata 可耗尽栈（abort/rc≠2）；现在 `json.rs` 在读满前
  fail-closed，阈值两侧由 `json.rs` 单测锁定，“读满前就拒绝”的位置由
  P6-H 的超大输入用例（深度/串/值数）锁定。② 重复对象键原先由 `BTreeMap`
  静默 last-wins，不同读取方可能取不同值；现在一律拒绝。③
  module.json 存在时 config.json 的 bundleName 只比较、不校验，原样插进
  `hap-metadata-mismatch` 的 detail；一个 JSON `\u000a` 就能在 stderr
  伪造第二行（可复现：`config.json:bundleName =
  "com.example.app\u000aHAPSIM-… appStarted=true"`）。现在该值先过
  `validate_bundle_name`（不合语法 → `hap-metadata-invalid`），mismatch
  detail 也用 `{:?}` 投影；回归单测
  `config_json_bundle_is_validated_before_the_mismatch_detail` 钉住
  “error 不含原始换行”。④ `run <bundle>` 的位置参数也是不受信 argv，
  原先用 `'{}'` 直接插进 `hap-bundle-mismatch` detail；现改用 `{:?}`，
  `p4.sh` 用一个含 `\n` 的 bundle 断言 stderr 仍只有一个物理行。仓库内
  没有测试依赖旧引号格式，已按新文本核对。
- **规模与时间**：**109 例** = 4 baseline + 4 known-bad + 101 变异（其中
  24 例为显式 allowed-OK 的两侧/忽略字段用例），门禁内跑两遍并 `cmp`，
  同一提交逐字节一致；fuzz 体实测 ~0.9 s；两遍各 ≤60 s，事后合计超 60 s
  即红。`run-all.sh` 在 P6-E 之后接入，并用 `env -u HAPSIM_P6H_TIMEOUT`
  防止外部环境放大预算。变异抽查（红—还原）：关掉深度检查 →
  `deep_array_over` 红；关掉重复键拒绝 → `dup_bundle_same` 红；关掉
  bundleName 长度上限 → `known:bad-metadata-long`（并会到
  `bundle_len_129`）红；去掉 config bundle 校验并恢复原始字符串插值 →
  `config_bundle_newline` 在“stderr 回显注入标记”处红；**串检查移到循环
  后** → `long_value_huge` 在位置上限处红（300/600 KiB 报 307341/614541，
  而 +1 的 `long_value_over` 仍绿）；**深度检查移到容器关闭处** →
  `deep_array_huge` 以 rc=-6/abort（shell 134）红。还原后 109 例全绿。
- **不覆盖及原因**：P4-A 只读编译后的 `module.json`/`config.json`，
  不读 `module.json5`（JSON5 源码形态）、`pack.info`、`resources.index`、
  `requestPermissions`（除 `module.dependencies[].moduleName` 外）、
  `compileSdkVersion`/`apiVersion`——这些字段在预检面根本不存在，本批
  只把 `compileSdkVersion` 作为“未知字段被忽略”的 allowed-OK 用例。
  **alias/十亿笑声不适用**：JSON 没有引用/锚点，解析器每个输入节点只建
  一个值，重复键又被拒绝，所以 1 MiB 输入对应的树规模有界；不存在展开
  放大。设备端对这些 metadata 形态的行为不在本批（P6-G 是另一套手动词料
  且不接门禁）；P6-H 不启动模拟器。共享上限对设备 UI 树也生效，但正常树
  远低于 262144 个值/128 层；若未来出现超大真实树，会以现有
  `COLLECT_FAILED` 类型化失败而不是栈溢出，这属于模拟器面的已知边界，
  本批不测。

### Step 2 — 安装/暂存

**P4-B 第 1 轮已实现（owner 2026-12-22 裁决，`crates/hapsim-install`）**：
真实 `run <bundle> --hap FILE` 在预检与版本门禁之后、持有实例锁时执行本
步骤；`--dry-run`/`--config-only` 与 `--hap` 同用仍在 Step 1 结束（零写、
不安装）。`hapsim <hap>` 永远只预检。

- **布局**：`<data-root>/data/bundles/<bundleName>/<versionName>/`。
  `<versionName>` 取自 HAP 的 `app.versionName`（stage 的 `module.json`
  优先，FA 的 `config.json` 同名字段；缺失 → `install-version-missing`）。
  该值必须是单一安全路径组件：ASCII 字母数字加 `.`/`_`/`-`，≤64 字节，
  非 `.`/`..`、不含分隔符（`hap_meta::validate_version_name`；失败 →
  `install-version-invalid`）。两者都在任何写入之前拒绝。旧设计里的
  `<moduleName>-<hash>` 目录名不再使用。
- **目录内容**：HAP 的全部文件条目解压到版本根（目录条目忽略，父目录
  0700、文件 0600）；另写 `bundle.json`（0600，schemaVersion 1：
  bundleName/versionName/versionCode/moduleName/moduleType/abilities/
  mainAbility/hapSha256/entryCount）与 `base.hap`（原始归档副本，0600）。
  解压复用 P4-A 的路径/符号链接/单条目与 64 MiB 总量上限，逐项
  `take(declared+1)` 且 produced 必须等于 declared。**不写**
  `data/app`、`data/storage`、`data/param`。
- **原子性**：在 `<bundle>/.tmp-<version>-<pid>-<n>`（同文件系统）构建整棵
  树，再 `rename` 到版本目录；目标已存在时先把旧目录改名为
  `.old-<version>-<pid>-<n>`，新树激活后再删除。构建失败删除临时树；
  激活失败把旧目录改回；回滚本身失败 → `install-atomic`，错误文本注明
  旧安装留在何处。第三个结局是**新树已激活、删除旧树失败**：新版本保持
  active，返回 `install-atomic`，错误文本给出残留的 `.old-*` 路径，且
  **不打印** `HAPSIM-BUNDLE-INSTALLED`（重试仍是幂等的）。版本目录本身
  从不是半安装状态；唯一的失败残留是上述 `.old-*` 树。
- **幂等**：同 bundle+version 重装产生内容与权限等价（0600/0700）的目录，
  可重复；不同版本共存。锁被其它进程占用时不触碰 bundle 目录，exit 2
  `install-locked`；I/O/权限失败 → `install-io`。
- **输出**：安装成功后事件流打印
  `HAPSIM-BUNDLE-INSTALLED bundle=... version=... path=...`，然后才生成
  launcher.conf 并 exec engine。host engine 仍是 stub
  （`runtime=stub appStarted=false`，exit 2），安装成功不得被报告为应用
  启动成功。
- **仍不做**：`started` 事件（等 owner A/B/C 裁决）、AppRunner；原生库
  解压到 `data/app/<bundle>-<hash>/lib/
  x86_64/` 与可选 `ElfFixup`（RELR/RELA）；签名验证
  （`--verify-signature` 继续拒绝，见 Step 1/§8）。`Bootstrap.main(args)`
  入口已在第 2 轮实现（Step 6）。

### Step 3 — 生成 launcher.conf

`launch/conf.rs` 写出：

**conf 输入校验**：`bundle`/`module`/`ability` 等来自 HAP 的字段在进入
`Plan` 之前必须通过 `hapsim_plan::hap_meta::validate_metadata`：

| 字段 | 允许字符 | 首字符 | 长度 |
|---|---|---|---|
| `bundleName` | ASCII 字母数字 `.` `_`（无 `-`） | ASCII 字母 | 7–128 字节 |
| `module.name` | ASCII 字母数字 `.` `_` `-` `$` | 字母数字/`_`/`$` | ≤255 字节 |
| `ability.name` | 同 `module.name` | 同 `module.name` | ≤255 字节 |

空串、`.`/`..`、控制字符、换行、空格、反斜杠（因此 `\n`/`\r`/`\x0a`
这类“已转义注入”文本）、引号、`=`、`;` 一律拒绝（`usage`，exit 2）。
`escape_value` 的 CR/LF 转义（§7.1）是最后一道防线，不能替代白名单。
P1–P3 还没有 HAP 解析，CLI 自带的 bundleName 参数暂沿用转义路径；P4 的
HAP 预检必须调用上述函数。

`bundleName` 的 7–128 字节、首字母、无 `-` 规则不是凭空收紧：P6-G 用
23 个样本对照模拟器 `hdc install` 实测，设备对 `1com.example.app`、
`abcdef`、129 字节名和 `com.ex-ample.app` 都以 `install parse profile
prop check error` 拒绝，而旧白名单会放行；因此预检改为与设备一致
（证据与复现见 [docs/P6-DIFFERENTIAL.md](docs/P6-DIFFERENTIAL.md)）。
`module.name`/`ability.name` 维持 255 字节的通用白名单（设备对其中若干
形态更宽松，收紧它们没有差分证据支持）。

```ini
var.H = .../hapsim/host
var.SYSROOT = .../hapsim/sysroot

ark_lib        = ${H}/lib64/platformsdk/libark_jsruntime.so
ui_lib         = ${H}/lib64/platformsdk/libace_compatible.z.so
ability_lib    = ${H}/lib64/platformsdk/libruntime.z.so
                 ${H}/lib64/platformsdk/libappkit_native.z.so
                 ${H}/lib64/platformsdk/libabilityms.z.so
bundle_lib     = ${H}/lib64/platformsdk/libappexecfwk_core.z.so
window_lib     = ${H}/lib64/libwm.z.so
                 ${H}/lib64/librender_service_client.z.so
samgr_lib      = ${H}/lib64/hapsim/shims/x86_64/libsamgr_proxy.z.so  # 同 SONAME shim

instance_root = /home/<user>/.hapsim/run
instance      = <name>

env = OHOS_SYSROOT=${SYSROOT}
# LD_LIBRARY_PATH 是 RUNTIME-FROM-IMAGE.md §2.1 的完整设备顺序（18 项，
# 不含 ndk），由 hapsim-launch 在 exec 前整段写入；P5 起最前面再前置
# shim 目录（见 §18.1 第 10 项、§7.3.2）；此处只示首尾。
# env 条目只被 engine 打印，engine 自己不做 setenv；唯一注入点是 launch
# 的 exec 之前。
env = LD_LIBRARY_PATH=${H}/lib64:${H}/../vendor/lib64:...:${H}/lib64/module/ani
env = HAPSIM_LOG_TAGS=*:w

# boot_abc: 不设置。镜像的 etsstdlib.abc 是 ArkTS 静态 1.2，1.1 运行时拒绝；
# 1.1 内建对象已编译在 libark_jsruntime.so 内（见 RUNTIME-FROM-IMAGE.md §4.5）。
classpath_abc  = ${SYSROOT}/system/framework/hapsim-bootstrap.abc
main_module    = com.hapsim.Bootstrap
main_function  = main

native_modules = com.hapsim.HostWindow,com.hapsim.HostIme,com.hapsim.HostAudio,
                 com.hapsim.HostNetwork,com.hapsim.LogBuffer,com.hapsim.ControlServer

param_file = ${SYSROOT}/system/etc/param/system.para
param_file = ${SYSROOT}/etc/hapsim.para
param = const.product.devicetype=phone
param = const.product.model=hapsim Phone
param = const.ohos.apiversion=<sdk-api>
param = const.product.cpu.abilist=x86_64
param = const.hapsim=1
param = const.hapsim.instance=<name>
param = const.hapsim.display.size=1080x2400
param = const.hapsim.display.density=420
param = const.hapsim.locale=en-US
param = const.hapsim.colorMode=light
param = const.hapsim.fontScale=1.0
param = const.hapsim.sensors=accelerometer,gyroscope,light
param = const.hapsim.location.fix=37.4220,-122.0841,10,5
param = const.hapsim.camera=none

jdwp = off
trace_sa = off
```

### Step 4 — engine 初始化

`hapsim_engine`（**P1–P3 现状**）：

1. 解析 argv 与 conf（`var.*` 替换、`param`、路径）；`env` 条目只被
   `conf_require`/`conf_count`/`conf_print` 处理并打印，engine **没有**
   任何 `setenv`/`putenv`。因此要区分两件事：**conf 里声明的顺序**
   （RUNTIME-FROM-IMAGE.md §2.1 的 18 项）与**运行时实际生效的搜索
   路径**——dev 里仍由调用方设置 `LD_LIBRARY_PATH`（`p3.sh` 如此做）；
   P5 起由 `hapsim-launch` 在 exec 前注入（shim 目录前置，见 §7.3.2
   与 §18.1 第 10 项）。
   `p3.sh` 的 libffrt host overlay 仅在 dev sysroot 缺少
   `lib64/libffrt.so` 时激活（把 `lib64/ndk/libffrt.so` 补到临时
   `lib64/`，并向 stderr 打印一行
   `p3: dev-sysroot libffrt host overlay active: ...`）；真实镜像的
   `lib64` 自带该文件，该分支不会触发，所以它
   纯属测试环境细节，不是产品 conf 需要 `ndk` 的理由；
2. `createInstance()`：先建 `<instance_root>/<instance>` 目录，随即打开
   `<instance>/.lock` 取 `flock(LOCK_EX | LOCK_NB)` 并写入 PID——加锁
   发生在任何子目录创建、数据删除、param 写入或 socket 绑定之前；
3. `--fresh`：**在持锁之后**删除 `data/app`、`data/storage` 整棵树与
   `cache`（CLI 不做 check-then-delete）；`data/bundles`、
   `data/param/persist.para`、`files`、`mnt`、`storage/emulated/0` 与
   `sdcard` 链接保留。删除**不是原子事务**（§18.1 第 15 项）：三个子树
   逐个尝试、逐个记录；只有**验证为完全不存在**的子树算 `deleted`，部分
   删除（哪怕只剩空目录）算 `remaining`。任一失败就**不建目录树、不跑
   bootstrap**，fd 3 报 `reason=fresh-partial`（exit 2），并把两个清单写进
   状态行（§7.13）；
4. 建目录树（`cache/`、`files/`、`data/{app,bundles,param}`、
   `data/storage/el1/bundle`、`data/storage/el2/base`、
   `storage/emulated/0`、`mnt/expand`），并建**绝对目标**的
   `sdcard -> <instance>/storage/emulated/0` 符号链接；`storage/emulated/0`
   本身是真实目录；
5. `seedParams()`：按 `system.para` → `hapsim.para`（两者都来自 conf 的
   `param_file`，按 conf 顺序）→ conf 的 `param` → `persist.para` 合并，
   后写覆盖先写。`persist.para` 通常最高，但**保留键例外**（§7.10）：
   `ro.*` 与除 `const.product.model`/`const.product.devicetype` 外的所有
   `const.*`（含 `const.hapsim.instance`、`const.ohos.apiversion`）只读；
   persist 层遇到保留键时忽略该行，并向 stderr 打印一条命名该键的
   warning，非 `const.*` 用户键仍可覆盖。`persist.para` 只保存用户显式
   设置过的键，合并/派生结果**绝不回写**；全新实例没有 `persist.para`。
   `engine --check` 把合并表以 `HAPSIM-ENGINE-PARAM key=value` 打到
   stderr，便于验证；
6. 绑定 `control.sock`（只 `bind`，P1–P3 不 `listen`、不 accept、不服务
   命令；存活判定是 `.lock` 的 flock，不是这个 socket）；
7. 可选 `dlopen` `ark_lib` 并执行 `classpath_abc`（仅 OHOS 构建）。
   OHOS 版报告 `runtime=arkvm`；host 构建（`HAPSIM_NO_RUNTIME`）打印
   `HAPSIM-UNIMPL runtime-stub` 与
   `runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub`，
   并以 **exit 2** 结束——无法启动不能被当成正常退出。engine 在每条退出
   路径都向私有 fd 3 写一行终态状态（见 §7.13）。

尚未实现（P4+）：`initProcessSignals()`、自 re-exec
（`HAPSIM_ENGINE_REEXEC=1`）、`controlLoop`、hilog 环形缓冲。
本设计不含 ANR：hapsim 面向 OpenHarmony，不是 Android；退出码 3 只表示
ArkTS 运行时初始化失败（panda::JSNApi）（见 §7.13）。

### Step 5 — 载入宿主运行时

**P1–P3 现状**：OHOS 版 engine 只 `dlopen` `ark_lib`
（`libark_jsruntime.so`）来执行 bootstrap；下面的 `ui_lib`、`ability_lib`、
`bundle_lib`、`window_lib`、`samgr_lib` 都还**没有**被加载（P5/P6 目标）。
以下清单是设计目标：

- `libark_jsruntime.so`（ArkVM，`platformsdk/`）；
- `libace_compatible.z.so`（ArkUI；`libace_ndk.z.so` / `libace_napi.z.so` 为 NAPI 面）；
- `libruntime.z.so` + `libappkit_native.z.so` + `libabilityms.z.so`
  （AbilityRuntime / 应用框架；`ndk/libability_runtime.so` 只是 NDK 封装）；
- `libappexecfwk_base.z.so` / `libappexecfwk_core.z.so`（BundleManager）；
- `libwm.z.so` / `librender_service_client.z.so`（窗口/渲染）；
- `libsamgr_proxy.z.so` / `libipc_single.z.so`（**同 SONAME 的 native shim**，
  返回本地 SA/IPC）。`LD_LIBRARY_PATH` 中 shim 目录必须排在镜像目录之前
  （前置注入，见 §18.1 第 10 项）。

注意：`libruntime.z.so` 直接依赖 `libsamgr_proxy.z.so`、`libipc_single.z.so`；
`libappkit_native.z.so` 直接依赖 `libabilityms.z.so`、`libapp_manager.z.so`。
这些调用发生在 native 层，纯 ArkTS 的 `com.hapsim.SamgrHost` 无法拦到。
因此 shim 必须先于运行时注入。注入方式统一为 **`LD_LIBRARY_PATH` 前置**：
`hapsim-launch` 在 exec engine 之前把 shim 目录
（`<layer>/host/lib64/hapsim/shims/<arch>/`，即 `${H}/lib64/hapsim/shims/<arch>/`，
见 §7.3.2）放到引擎进程 `LD_LIBRARY_PATH` 的最前面；动态链接器按
**「shim 目录 → 镜像 RUNTIME-FROM-IMAGE.md §2.1 的 18 项顺序」**搜索，
同名 SONAME 先命中 shim。注入只通过搜索顺序完成：不采用进程级符号
预加载，也不重链 ELF（两方案已否决，理由见 §18.1 第 10 项）。P3/P5 的
第一步就是这条注入链。

engine 解析导出符号（`dlsym`）：
`OHOS::ArkCompiler::JSNApi::CreateJsVM`、
`OHOS::AbilityRuntime::AbilityRuntime` 初始化入口、
`OHOS::Ace::Platform::AcePlatform` 初始化入口、
`OHOS::Rosen::WindowManager` 初始化入口。
具体符号随 host 构建版本变化，需在 `runtime-shim/runtime_api.h` 中做 ABI 适配层。

### Step 6 — 创建 ArkVM 并调用 bootstrap 入口

- ArkVM 标准库：**不加载**镜像的 `etsstdlib.abc`（静态 1.2 格式，1.1 运行时拒绝）；
  1.1 内建对象已编译在 `libark_jsruntime.so` 内；
- **第 2 轮前（历史，已删除）**：旧实现以 `classpath_abc` 为入口，用
  `JSNApi::Execute` 执行整个 abc；`bootstrap.js` 是一个 IIFE，没有
  `main(args)` 入口，`main_module` / `main_function` 只出现在 conf 中并被
  `conf_require` 检查存在性，engine 不据此查找模块或函数。第 2 轮起该
  路径已删除，下面的实现是唯一入口；
- **P4 已实现（第 2 轮，owner 2026-12-22 裁决，见 §18.1 第 11 项）**：调用 conf 中
  `main_module` / `main_function` 指定的入口 `com.hapsim.Bootstrap.main(args)`，
  启动参数以字符串数组 argv 传入。加载与传参路径：
  1. engine 从 conf 读 `main_module`（模块名）与 `main_function`（导出函数名）。
     两个键都是必填；缺失或空串仍是 `config-error`、exit 2（与 P1–P3 的
     `conf_require` 同一 reason，区别是 P4 会真正解析它们）；
  2. engine 把 `classpath_abc`、两个键与 argv 交给 runtime-shim
     （`HapsimRuntimeConfig` 的 `main_module`/`main_function`/`argv`/`argc`，
     由 `hapsim_runtime_start` 消费，§7.3）。runtime-shim 在已创建的
     ArkVM 上实例化 `main_module` 对应的模块记录，取出 `main_function`
     指定的导出，确认它是可调用函数，再以**单个 `string[]` 参数**调用；
     模块记录实例化、导出获取与函数调用的具体 JSNApi 序列封闭在
     runtime-shim 内，实际符号见 `docs/RUNTIME-FROM-IMAGE.md` §4.7；
  3. 模块或导出不存在、或导出不是函数 → `bootstrap-entry-missing`、
     exit 2，`bootstrapOnly=false`（bootstrap 没有真正开始）；`main` 调用
     期间抛未捕获异常 → `bootstrap-failed`、exit 1，`bootstrapOnly=true`；
  4. 已验证的成功仍打印 `HAPSIM-BOOTSTRAP-OK ...`，fd 3 终态仍是
     `reason=ok`、`appStarted=false bootstrapOnly=true`（§7.13），与 P1–P3
     的成功契约一致；缺 `pending` 时同样降级为
     `reason=bootstrap-unverified` 且不打印 `HAPSIM-BOOTSTRAP-OK`；
     `appStarted` 要到 P5 的 AppRunner 才可能为 true；
  5. **已知镜像限制**：本镜像的 `GetExportObjectFromOhmUrl` 对缺失具名导出
     也返回可调用对象，真镜像无法证明 entry-missing；该路径由
     `native/engine/tests/stub_runtime.c` 的 fake ArkVM 注入并覆盖
     （`HAPSIM_STUB_ENTRY_MISSING` / `HAPSIM_STUB_ENTRY_NOT_FUNCTION`）；
- **`args`（argv）契约**：argv 是 CLI `hapsim <hap> [options] [-- want-params]`
  的规范化重放，每个元素一个字符串，顺序固定：
  - `argv[0]`：bundle 名（`<hap>` / `run <bundleName>` 解析出的 bundleName，
    **不是**宿主文件路径；装入位置由 BundleDb 解析，避免把宿主路径带进
    ArkTS 沙箱）；
  - `--instance <instanceName>`；
  - `--module <moduleName>`；
  - 可选 `--ability <abilityName>`（缺省时整对省略，不发空占位）；
  - 可选 `--headless`；
  - `--` 分隔符；**即使没有任何 want 也输出**（PM 2026-12-22 确认），
    因此它是无 want 时的最后一个元素；
  - 每个 want 参数展开为三个元素：`--ps|--pi|--pb|--psn|--pp`、`<key>`、
    `<value>`（与 `launcher.conf` 的注释、`hapsim-plan` 的 `engine_args`
    同形），按 CLI 出现顺序排列。
  引擎与运行时不对元素做拼接、转义或重排；
- CLI 传给 engine 的 argv 是：`--instance`、`--bundle`、`--module`、
  `[--ability]`、`[--headless]`、`[--fresh]`、`[--hap]`（真实 `run --hap`
  会传 `--hap` 源文件路径；engine 解析但目前忽略，安装由 CLI 完成）
  以及 want 参数；这是 engine 的 argv，与上面传给 Bootstrap 的 argv 是
  **两份不同的契约**（`--fresh`/`--hap` 等 engine 私有项不进入 Bootstrap
  argv）；
  `--timeout` 由 CLI 自己计时（到点杀 engine），`--renderer`/`--audio`
  只写进 conf 的 `param`，都不作为 engine argv；
- `HostWindow`/`HostIme`/`HostAudio`/`HostNetwork`/`LogBuffer`/`ControlServer`
  的 NAPI 模块在这一步注册（P1–P3 尚未实现）。

### Step 7 — Bootstrap 安装伪系统

`com.hapsim.Bootstrap.main(args)` 顺序（`args` 即 Step 6 的 argv；P4 只
建立入口与 argv 透传，下面第 5–12 步的 Host 初始化仍按各阶段落地）：

```
1. ParamStore.init()
2. SamgrHost.install()        // 注册 SystemAbilityManager 的本地实现
3. FakeSAs.install()          // P3: 53 个注册项 = 2 个手写 + 51 个空壳
4. BundleDb.open()            // 读/写 bundle.json
5. AbilityHost.init()         // 初始化 AbilityRuntime 的宿主钩子
6. WindowHost.init()          // 创建宿主 Surface / DisplayInfo
7. InputHost.init()           // 输入通道
8. ImeHost.init()             // 宿主 IME
9. NetHost/AudioHost.init()   // 宿主网络/音频
10. ControlServer.start()     // 控制 socket 命令分发
11. Inspector.init()          // ArkUI 树导出
12. AppRunner.run(args)       // 用 argv 解析入口 → 加载 HAP abc → 启动 UIAbility
```

### Step 8 — AppRunner 启动 HAP

1. 从 `bundle.json`/`module.json5` 解析 `mainElement`、`abilities[]`、
   `srcEntry`、`pages`；
2. 用 ArkVM 的模块加载器加载 `ets/modules.abc`，注册
   `@bundle:<bundleName>/<moduleName>/...` 模块记录；
3. 创建 `AbilityStage`（`module.json5.srcEntry` 对应类）；
4. 找到入口 `UIAbility`（`mainElement` 或 `--ability`），
   构造 `Want`（bundleName/abilityName/parameters）；
5. 通过宿主 `AbilityHost` 调用：
   `onCreate(want, launchParam)` →
   `onWindowStageCreate(windowStage)` →
   `windowStage.loadContent(page)` →
   `onForeground()`；
6. 事件：`HAPSIM-RUN ability-launched`/`ability-resumed`。

### Step 9 — 窗口、布局、首帧

```
UIAbility.loadContent(page)
  → ArkUI 声明式组件树（ace_engine）
    → 布局（FlushBuild/FlushLayout）
      → 绘制录制（RSRecordCmdUtils/RecordingCanvas）
        → CPU Skia surface（P0.6 已验证）
          → PNG / dump-views（headless 控制面）
          → 可选：EGL surface → 窗口 presenter
```

`WindowHost` 提供：
- `DisplayInfo`（width/height/density/refreshRate/rotation/insets）；
- `WindowState`（frame、visibility、focused、systemBars）；
- `Surface`（默认 CPU Skia 离屏；EGL/GLES 仅在模拟器设备存在时可选）；
- `vsync`（timerfd 60Hz；无窗口时不呈现）；
- 输入通道（pointer/key/IME）。

事件：`HAPSIM-RUN window-first-frame width= height= frame_ms=`。

### Step 10 — 控制面与退出

- `control.sock` 命令由 `ControlServer` 在 UI 线程执行（P1–P3 不可用）；
- `--timeout` 到点由 CLI 杀掉 engine 的整个进程组（SIGTERM，短暂宽限后
  SIGKILL）→ 124；
- 未捕获异常/ArkVM crash → exit 1；
- `ctl quit` → finish 所有 ability → exit 0（控制面未实现前不可用）；
- 预检/安装/启动失败 → exit 2；
- ArkTS 运行时初始化失败（panda::JSNApi）（缺符号、`CreateJSVM` 失败）→ exit 3，是 exit 2
  的诊断子码：agent 一律按“无法启动”处理。

---

## 6. 目录结构

### 6.1 源码仓库

```
hapsim/
├── Cargo.toml                         workspace
├── crates/
│   ├── hapsim-cli/                    CLI 解析、help、completion
│   ├── hapsim-run/                    run 流程编排
│   ├── hapsim-plan/                   启动计划（profile/instance/ability）
│   ├── hapsim-pm/                     install/uninstall/list/reset
│   ├── hapsim-instances/              实例枚举/锁/大小/running
│   ├── hapsim-hap/                    P4-A：ZIP/DEFLATE + module.json/config.json 预检
│   ├── hapsim-install/                P4-B 第 1 轮：原子安装/版本门禁/bundle.json
│   ├── hapsim-hapinfo/                P4-B 第 2 轮+：pack.info/签名块/ABI/解包
│   ├── hapsim-launch/                 launcher.conf 生成
│   ├── hapsim-profile/                profile 解析/参数生成
│   ├── hapsim-ctl/                    control.sock 客户端
│   ├── hapsim-hdc/                    hdc 兼容端点
│   ├── hapsim-instrument/             uitest/aa test 兼容
│   ├── hapsim-json5/                  JSON5 解析（module.json5）
│   ├── hapsim-zip/                    HAP 解包
│   ├── hapsim-sha256/
│   ├── hapsim-regex/                  预检用轻量正则
│   ├── hapsim-shlex/
│   └── hapsim-dscore/                 终端/进程/格式化基础库
├── native/
│   ├── engine/                        hapsim_engine（launcher.cc）
│   ├── ability-host/                  AbilityRuntime 宿主钩子（镜像运行时）
│   ├── presenter/                     离屏 CPU 帧/输入/vsync（窗口后端可选）
│   ├── logbuf/                        hilog 环形缓冲/crash report
│   ├── runtime-shim/                  ABI 适配层 + host runtime 初始化
│   ├── samgr-shim/                    libsamgr_proxy.z.so（同 SONAME，本地 SA 注册）
│   ├── nativeloader/                  HAP so 加载/符号解析
│   ├── param/                         param store（host）
│   └── inspector/                     ArkUI 树导出 NAPI
├── arkts/
│   ├── bootstrap/                     com.hapsim.Bootstrap（bootstrap.js + selftest.js）
│   ├── fakesa/                        伪 SA 实现
│   ├── ability-host/                  AbilityRuntime 宿主钩子
│   ├── bundle-host/                   BundleDb/HapInstaller
│   ├── window-host/                   WindowHost/Display/Surface
│   ├── input-host/                    Pointer/Key/IME
│   ├── net-host/                      宿主网络
│   ├── audio-host/                    宿主音频
│   ├── control-server/                ControlServer/ViewDumper/Dumpsys
│   └── inspector/                     ArkUI Inspector JSON
├── sysroot/                           宿主可用的 OpenHarmony 最小系统
│   ├── system/ark/                    （空；1.1 内建对象在 libark_jsruntime）
│   ├── system/framework/              hapsim-bootstrap.abc、资源
│   ├── system/fonts/                  字体
│   ├── system/etc/param/              系统参数
│   └── etc/hapsim.para                设备身份/宿主覆盖
├── config/profiles/                   设备 profile
├── webview/                           ArkWeb（可选大包）
├── launcher/                          graphics/UI native 注册清单
├── docs/
│   ├── USAGE.md
│   ├── ARCHITECTURE.md
│   ├── CONTROL.md
│   ├── FILESYSTEM.md
│   ├── PROPERTIES.md
│   ├── HDC.md
│   ├── ABILITIES.md
│   ├── ARKUI.md
│   └── LIMITS.md
└── tests/
    ├── unit/
    ├── integration/
    └── fixtures/                      最小 HAP
```

**P1–P3 已落地（2026-12-21；2026-12-24 复核）**：
`crates/hapsim-{dscore,profile,plan,launch,run,cli}` 六个 crate、
`native/engine/`（conf 解析、实例/param、host/OHOS 双构建）、
`arkts/bootstrap/`（53 个注册项：2 个手写 SA + 51 个空壳）、
`config/profiles/`、
`tests/integration/{p1,p3,run-all}.sh`。P0–P0.6 的验证代码存放在
`spikes/{p0,p06}/`，不参与产品构建；其余 crate（`pm`、`instances`、
`hapinfo`、`ctl`、`hdc`、`instrument` 等）、`sysroot/` 与 native
samgr/ipc shim 仍为 P4+ 目标。这里的“落地”只表示代码存在且自检脚本可跑，
不代表 HAP 预检/安装、AbilityRuntime、ArkUI 等能力已实现。

### 6.2 分发包（pack）

```
hapsim/                                总大小目标 ≤ 900 MB
├── bin/hapsim -> ../lib/hapsim/tools/hapsim
└── lib/hapsim/
    ├── DIST                           version/tag/api/sdk
    ├── config/
    │   ├── device.json -> profiles/phone.json
    │   └── profiles/{phone,phone-small,foldable,tablet,tv,wear,car,2in1}.json
    ├── host/
    │   ├── bin/hapsim_engine
    │   ├── lib64/                     宿主运行时库（实际镜像名）
    │   │   ├── libark_jsruntime.so（platformsdk）
    │   │   ├── libace_compatible.z.so / libace_ndk.z.so / libace_napi.z.so
    │   │   ├── libruntime.z.so / libappkit_native.z.so / libabilityms.z.so
    │   │   ├── libappexecfwk_base.z.so / libappexecfwk_core.z.so
    │   │   ├── libwm.z.so / librender_service_client.z.so
    │   │   ├── libdrawing_*.so / libpixelmap*.so / libimage_*.so
    │   │   ├── libhilog.so / libbegetutil.z.so / libresourcemanager.z.so
    │   │   ├── libicu* / libskia_canvaskit.z.so / libsqlite.z.so
    │   │   └── libSDL2-2.0.so.0（OHOS musl 交叉编译）
    │   │   # 以上按 family 列示意；实际清单由闭包生成 manifest（见下），
    │   │   # 并保留镜像目录结构，不能扁平化：ArkUI 闭包 440 文件中有
    │   │   # 51 组重复 basename，扁平打包会破坏 soname/符号链接语义。
    │   ├── lib64/hapsim/
    │   │   ├── libhap_runtime.so      runtime 初始化/NAPI 注册
    │   │   ├── libhapsim_props.so     param store
    │   │   ├── shims/x86_64/          LD_LIBRARY_PATH 前置的 shim 目录（§7.3.2）
    │   │   │   ├── libsamgr_proxy.z.so    同 SONAME shim：本地 SA 注册
    │   │   │   └── libipc_single.z.so     同 SONAME shim：本地 IPC
    │   │   └── ndk/                   OHOS NDK 垫片
    │   │       ├── libc.so / libm.so / libdl.so / libpthread.so
    │   │       ├── libEGL.so / libGLESv3.so / libnative_window.so
    │   │       ├── libace_napi.z.so / libace_ndk.z.so
    │   │       ├── libhilog_ndk.z.so / libohaudio.so
    │   │       └── libvulkan.so（stub）
    │   └── usr/share/zoneinfo
    ├── sysroot/
    │   ├── system/ark/                 （空；1.1 不加载镜像 etsstdlib）
    │   ├── system/framework/{hapsim-bootstrap.abc, resources.index,...}
    │   ├── system/fonts/
    │   ├── system/etc/{param/, fonts/, ...}
    │   └── etc/hapsim.para
    ├── launcher/ui-native-classes.txt
    ├── tools/hapsim                   Rust CLI
    └── webview/arkweb.hap             可选
```

**安装布局的两种深度**：`installed_pack_root`（运行期由可执行文件布局推导）
同时接受本节布局（`host/`、`sysroot/` 在 `<pack>/lib/hapsim/` 下）和早期的
扁平布局（直接放在 `<pack>/` 下）。`bin/hapsim -> ../lib/hapsim/tools/hapsim`
会先规范化，再按 `bin/` 或 `lib/hapsim/tools/` 定位 pack 根。返回的“基路径”
是**实际带 `host/`+`sysroot/` 的那一层**：本节布局为 `<pack>/lib/hapsim`，
扁平布局为 `<pack>`；两层同时带标记时扁平层优先（早期布局，避免植入的
嵌套层遮住已安装的扁平 pack）。`hapsim` 的 launch 回退（未给
`--host`/`--sysroot`、未设 `HAPSIM_HOST`/`HAPSIM_SYSROOT` 时）在这一层上
join `host`、`sysroot` 和默认 engine `host/bin/hapsim_engine`（§6.1），
因此 §6.2 安装无需任何环境变量即可启动。**回退同样执行信任检查**：pack
根、嵌套层 `<pack>/lib/hapsim`，以及实际被 exec/绑定的 `<layer>/host`、
`<layer>/sysroot`（含 `<layer>/host/bin`）世界可写（`S_IWOTH`，不区分
owner）时该候选被丢弃；开发树（`Cargo.toml` + `config/profiles`）也按
运行期 pack 对待，同样检查其 `host/`、`sysroot/`、`host/bin/`——标记只
证明“这是开发树”，不能证明这些将被 exec/绑定的目录安全。**祖先链**也
逐级 stat 到文件系统根：pack 根/开发树根之上任一级世界可写且**无
sticky** 时整体丢弃该候选（`reason="world-writable-ancestor"`）；
`/tmp`、`/var/tmp`、`/dev/shm` 这类世界可写**带 sticky** 的祖先放行
（sticky 禁止非 owner 重命名/删除他人条目）。候选/来源目录自身世界可写
则一律拒绝，**不**豁免 sticky。euid 不可得时同样 fail-closed。被拒候选
绝不用于推导 `var.H`/`var.SYSROOT` 或执行其 `host/bin/hapsim_engine`；
只检查到 pack 根不够——`host/` 或 `sysroot/` 单独世界可写同样可让本地
用户替换 engine/镜像。只有回退真正被采用时才向 stderr 发
`HAPSIM-WARN pack-source-skipped dir="<path>" reason="world-writable"`（这里
`dir` 是来源自身的世界可写成员，如 pack 根、`host/`、`sysroot/`、
`host/bin`；`reason="world-writable-ancestor"` 时 `dir` 是祖先链上肇事的
祖先目录，`reason="uid-unknown"` 时是来源根）；显式
`--host`/`--sysroot` 或对应环境变量指名的来源不受此检查影响，也不打印
该行。
所有候选都被拒时按既有错误失败：exit 2 +
`cannot locate the host pack: pass --host or set HAPSIM_HOST`，绝不静默
执行别人放好的二进制。只有一层标记（只有 `host/` 或只有 `sysroot/`）不算
pack。

### 6.3 运行时实例

**P1–P3 实际布局**（engine 的 `create_instance` + CLI 写 conf）：

```
~/.hapsim/run/<instance>/
├── launcher.conf                           （CLI 生成并写入，0600）
├── .lock                                   （flock 持有 + PID，0600；退出自动释放）
├── control.sock                            （bind；P1–P3 不 listen/accept）
├── cache/
├── files/                                  （创建，不写入）
├── data/
│   ├── app/
│   ├── bundles/
│   ├── param/                              （persist.para 由用户/后续阶段维护）
│   └── storage/
│       ├── el1/bundle/                     （SetAssetPath 需要的真实前缀）
│       └── el2/base/
├── storage/emulated/0/                     （真实目录）
├── sdcard -> <instance>/storage/emulated/0 （绝对目标符号链接）
└── mnt/expand/                             （创建，不写入；无挂载实现）
```

权限原则：**只收紧 hapsim 自己新建的目录**。缺失的 data root 与 `run/` 以
0700 创建；已存在的 data root 通过专用目录校验（§18.1 第 14 项）后**不再
chmod**，已存在的 `run/` 同样保留其 mode。实例目录是唯一例外：新实例由
CLI 以 0700 创建；engine 启动时仍把实例目录收敛到 0700，因为它是 hapsim
沙箱而不是用户目录（`--config-only`/`--dry-run` 不触发 engine，不会收紧）。
`.lock`、`launcher.conf`、`control.sock` 是 0600。`persist.para` 不在 engine 启动时
创建，也不由 engine 写入（见 §7.10）；它由用户维护，engine 只读，但会把
`data/param` 下已存在的常规文件（含 `persist.para`）收敛为 0600（见 §18.1
第 7 项；owner 2026-12-22 批准的既定行为，旧的「engine 不改用户文件权限」
口径作废）。

**P4-B 第 1 轮的安装树在数据根，不在实例树**：
`<data-root>/data/bundles/<bundleName>/<versionName>/`（见 §5 Step 2），
与 `run/` 平级。上面的实例树里仍有 engine 创建的 `data/bundles/` 沙箱
目录，但 CLI 的安装步骤不写实例目录。`data/app/<bundle>-<hash>/lib/
x86_64/*.so`、`data/app/el2/...`、`data/log/`、`storage/self/primary` 等
仍属 P4+ 目标。`files/` 与 `mnt/expand/` 目前只创建目录，没有挂载或
路径映射实现。

关于 `sdcard`：`storage/emulated/0` 是真实目录，`sdcard` 是指向它的
符号链接，目标是绝对路径（即使 `--data-root` 是相对路径也会先解析成
绝对路径），方向与设备一致；早先设计稿里“`storage/emulated/0` 指向
`../sdcard`”的写法作废。

**`--fresh` 的顺序**：CLI 先探测 `.lock` 的 flock；不存活时再以非阻塞
flock 持有整个 launcher.conf 写路径（关闭 probe→write 的 TOCTOU），写完后
释放并 spawn engine。删除应用数据的是 engine，且发生在它取得 `.lock` 的
flock 之后。因此第二个启动（或并发的 `--fresh`）看到活锁时，launch 以
exit 2 退出，不会删除活实例的数据；config-only/dry-run 只打印。清理范围是
`data/app`、`data/storage` 整棵树、`cache`；`data/bundles`、
`data/param/persist.para`、`files`、`mnt`、
`storage/emulated/0`/`sdcard` 保留。全新实例没有 `persist.para`。
三个子树不是原子事务（§18.1 第 15 项）：逐个删除、逐个报告，只有验证为
完全消失的子树算已删；任一失败即 `reason=fresh-partial`、exit 2，且不建
目录树、不启动 bootstrap。

与 apksim 的差异：
- 用 `bundles/` 而不是 `app/<pkg>-<hash>/base.apk`，符合 HAP/module 语义；
- 用 `el2`（HarmonyOS 应用沙箱目录）语义映射应用私有数据（P4+）；
- `persist.para` 代替 `data/property/persistent_properties`。

---

## 7. 模块设计

### 7.1 Rust CLI

| crate | 职责 |
|---|---|
| `hapsim-cli` | 顶层命令、help、completion、版本 |
| `hapsim-run` | 预检→安装→生成 conf→exec engine→等待退出→转发事件 |
| `hapsim-plan` | profile/instance/ability/want 参数解析，生成启动计划 |
| `hapsim-pm` | install/uninstall/list/reset/path |
| `hapsim-instances` | 实例枚举、锁、大小、running（`.lock` 的 flock 存活） |
| `hapsim-hap` | **P4-A 已实现**：`zip` crate（central directory + DEFLATE）读取，读 `module.json`/`config.json` 并调用 `hap_meta` 校验；P4-B 复用同一份已校验字节提供受限解压（`HapPackage`，不写预检路径） |
| `hapsim-install` | **P4-B 第 1 轮已实现**：版本名门禁、`data/bundles/<bundle>/<version>/` 原子安装、`bundle.json`/`base.hap`、0600/0700、失败回滚；无第三方依赖（自带 SHA-256） |
| `hapsim-hapinfo` | P4-B 第 2 轮及以后目标：`pack.info`、签名块、ABI/API 检查、解包 |
| `hapsim-launch` | launcher.conf 模板/变量替换/env/param 生成 |
| `hapsim-profile` | 内建 profile、用户 profile、参数派生 |
| `hapsim-ctl` | Unix socket 客户端、命令格式化、JSON 输出 |
| `hapsim-hdc` | hdc 端点（transport/shell/sync/install/log） |
| `hapsim-instrument` | `uitest`/`aa test` 兼容 |
| 基础库 | `json5`、`zip`、`sha256`、`regex`、`shlex`、`dscore` |

**P1–P3 + P4-A + P4-B 第 1 轮现状**：workspace 包含 `hapsim-cli`、
`hapsim-run`、`hapsim-plan`、`hapsim-launch`、`hapsim-profile`、
`hapsim-dscore`、`hapsim-hap` 与 `hapsim-install` 八个 crate；上表其余
crate 是 P4-B 第 2 轮及以后的目标。
`instances`/`path`/`profiles` 目前直接实现在 `hapsim-cli` 中；
`hapsim-hap` 做 HAP 预检并提供受限解压；`hapsim-install` 在 `hapsim-run`
持有实例锁时执行安装，`hapsim-run` 的顺序是“预检（CLI）→data root/锁→
安装→写 conf→exec engine→转发退出码/超时”。

CLI 设计要点：
- 所有输出默认人类可读；`--json` 输出单个 JSON 文档，且 stdout 只含这一个
  文档，不夹带事件或日志。文档顶层带 `schemaVersion`（字段名
  `schemaVersion`，当前整数值 `1`），但**字段集合不承诺跨版本稳定**；
  字段契约以序列化实现与本文档文字为准，`schemas/` 仅供设计参考；
- 所有失败给可操作建议；
- `--instance` 缺省为 bundleName；若同名实例正在运行，则自动派生
  `<bundleName>-2`、`-3`…（避免共享 launcher.conf/control.sock/.lock）；
  显式 `--instance` 不派生：launch 模式指向存活实例时 exit 2，
  `--config-only`/`--dry-run` 只打印、exit 0，且绝不覆盖存活实例的
  launcher.conf；
- 非 `--json`：engine 事件写 stdout，engine 日志写 stderr；
  `--json`：engine 事件与所有诊断写 stderr，stdout 只有最终 JSON；
- `launcher.conf` 的值会转义 CR/LF 与其它 C0（TAB 除外）控制字符为
  `\n`/`\r`/`\xNN`，防止 bundle 名等外部输入注入新的 `key = value` 行；
  engine 不做反转义，只是永远看不到第二行。
- profiles 的位置在**运行期**解析，不使用编译期仓库路径
  （`env!("CARGO_MANIFEST_DIR")` 不参与）。顺序见 §9.1；安装布局
  `<HAPSIM_HOME>/packs/<version>/hapsim` 与开发树的 `config/profiles`
  都能工作。祖先目录必须带开发树/pack 标记才参与搜索（§9.1），否则发
  `HAPSIM-WARN profile-source-skipped`；`HAPSIM_HOME` 下的 packs/profiles
  为隐式来源，目录世界可写时同样拒绝并告警，其祖先链中世界可写且无
  sticky 的目录同样拒绝（`world-writable-ancestor`；sticky 祖先放行）。
  显式 `HAPSIM_PROFILES` 不受此限。多个 pack 版本共存时**最高版本胜出**
  （数字点分比较，`0.10.0` > `0.9.0`；不可解析的名字排最后；同版本按
  字典序，小者在前）。单个坏文件降级为
  `HAPSIM-WARN profile-source-unreadable` + `--json` 的 `warnings`，健康
  来源照常列出；请求的 profile 本身坏了仍是硬错误。一个可读 profile 都
  没有时 `profiles` 以非零退出并给出 `profiles-missing`/
  `profiles-unreadable`，**绝不**返回空列表 + rc 0。

### 7.2 C++ engine

| 模块 | 职责 |
|---|---|
| `launcher.c` | 配置解析、实例创建、参数灌入、Bootstrap argv 构造、runtime 结果到 reason/exit 的映射；不再直接使用 ArkVM ABI（P4 起按 conf 的 `main_module`/`main_function` 经 `runtime-shim` 调用 `Bootstrap.main(args)`） |
| `controlLoop` | Unix socket、命令转发、响应回写（P7 目标；P1–P3 只 bind，不 listen/accept） |
| `logbuf` | hilog 环形缓冲（默认 2 万行）、crash report、`logcat` 请求（P4+） |
| `presenter` | 离屏 CPU 帧（Rosen 录制 + Skia 回放，P0.6 已验证）、输入、剪贴板、vsync；窗口后端可选（SDL2 需 musl 交叉编译） |
| `runtime-shim` | **P4 已实现**：`native/runtime-shim/runtime_shim.{h,c}`，仓内唯一使用 ArkVM JSNApi ABI 的代码；实例化 `main_module`、取 `main_function`、校验可调用、以单个 `string[]` 调用 |
| `inspector` | ArkUI 树遍历的 native 侧辅助（Node 指针/属性读取） |

设计约束：
- engine 不直接理解 HAP；只理解 `launcher.conf` 与 `args`；
- 所有平台差异集中到 `runtime-shim`；
- 所有未实现/版本不匹配统一 `die(2, ...)` 并输出可操作错误。

### 7.3 host runtime 初始化（runtime-shim）

`runtime_shim.h` 定义一组稳定接口（P4 实现的最小面；后续字段随
presenter/logbuf 扩展）：

```cpp
struct HapsimRuntimeConfig {
  const char* ark_lib;          /* libark_jsruntime.so 路径 */
  const char* classpath_abc;
  const char* main_module;
  const char* main_function;
  const char* const* argv;      /* 传给 main 的 string[]，逐元素原样 */
  int         argc;
  const char* instance_dir;
  /* 后续阶段：sysroot/native_modules/vm_options/jit/api_version/
     display/callbacks（P5+ 再落） */
};

HapsimRuntimeResult hapsim_runtime_start(const HapsimRuntimeConfig*);
int hapsim_runtime_started(HapsimRuntimeResult);  /* bootstrapOnly 事实 */
```

（更早的 `sysroot`/`native_modules`/`vm_options`/`jit`/`api_version`/
`display`/`callbacks` 字段是目标形态；当前实现不消费它们。）

`main_module`/`main_function` 在第 2 轮前的 P1–P3 只是从 conf 拷进结构体，
`hapsim_runtime_start` 不读它们，而是用 `JSNApi::Execute` 跑整个
`classpath_abc`（IIFE）；该 IIFE 路径已删除，P1–P3 现与 P4 走同一模块入口。
**P4 已实现**：`hapsim_runtime_start` 在
实例化 `classpath_abc` 后按这两个键定位模块与导出，并以配置里的
`argv`/`argc` 构造单个 `string[]` 调用 `main`；导出不存在或不是函数时
返回 `HAPSIM_RUNTIME_ENTRY_MISSING`（engine 映射为
`bootstrap-entry-missing`、exit 2，`bootstrapOnly=false`），调用期未捕获
异常返回 `HAPSIM_RUNTIME_BOOTSTRAP_FAILED`（engine 映射为
`bootstrap-failed`、exit 1，`bootstrapOnly=true`）。模块记录实例化、导出
获取与函数调用的 JSNApi 符号序列只出现在
这一层，不泄漏到 `launcher.c`；实际符号见
`docs/RUNTIME-FROM-IMAGE.md` §4.7。argv 的元素内容与顺序见 Step 6。

实现策略（按工程量从低到高）：

0. **模拟器镜像运行时（当前选型，P0/P0.5 已验证）**
   直接使用 Huawei HarmonyOS 模拟器镜像里的 x86_64 用户态作为宿主运行时：
   `system.img`/`vendor.img`/`sys_prod.img` 中的 `libark_jsruntime.so`、
   ArkUI、AbilityRuntime、字体、资源与系统 abc，与目标设备同源。
   - 镜像为 OHOS musl x86_64，用 `debugfs` 无 root 提取（`tools/image/extract_sysroot.py`）；
   - `hapsim_engine` 用 OHOS SDK 的 `x86_64-unknown-linux-ohos-clang` 编译，
     以镜像的 `/system/lib/ld-musl-x86_64.so.1` 为解释器；
   - 库搜索顺序必须严格采用镜像
     `/etc/ld-musl-namespace-x86_64.ini` 的 `namespace.default.lib.paths`；
     完整 18 项、单一规范在
     [docs/RUNTIME-FROM-IMAGE.md](docs/RUNTIME-FROM-IMAGE.md) §2.1，
     `launcher.conf` 整段照抄，**不含 ndk**。顺序错了会拿到同名不同 ABI
     的库；
   - 已验证：`dlopen(libark_jsruntime.so)`、`CreateJSVM`、执行 `.abc`
     （`print` 输出、死循环超时、未捕获异常 → exit 1）、`DestroyJSVM`；
     按 `@bundle:` 记录执行 HAP 的 `ets/modules.abc`（fixture 干净通过；
     真实 HAP 记录执行成功，但缺少 ArkNativeEngine 注入的 `console` 等全局，
     未捕获异常按设计上报 exit 1），见 `spikes/p0/hap_host.c`、
     `spikes/p0/selftest-p05.sh`；
   - 细节与 ABI（`RuntimeOption` 偏移、`std::__h` 字符串布局）见
     [docs/RUNTIME-FROM-IMAGE.md](docs/RUNTIME-FROM-IMAGE.md)。
   优点：运行时与真机一致、无须构建 OpenHarmony host；
   缺点：需要 native shim 补齐 param/hilog/samgr，镜像版本强绑定。

1. **AbilitySimulator-first（预览器路线，降级为对照）**
   OpenHarmony 源码树中已经存在一套“宿主上跑 HAP abc + 模拟 Ability 生命周期”的
   实现：`foundation/ability/ability_runtime/frameworks/simulator/`。
   它包含：
   - `ability_simulator/src/simulator.cpp`：`SimulatorImpl::Initialize/StartAbility/
     LoadScript/DispatchStartLifecycle/CreateJsWindowStage`；
   - `ability_simulator/src/js_runtime.cpp`：ArkVM 初始化、`modules.abc` 加载；
   - `ability_simulator/src/bundle_parser/*`：`module.json`/`hap_module_info` 解析；
   - `napi_module/uiability/ability.js`：UIAbility 的 JS 侧桥；
   - `common/include/options.h`：bundle/module/resource/device/configuration 参数。
   预览器组件 `ide/tools/previewer` 正是通过这套 simulator 渲染页面。
   （方案 A）若复用这套 simulator：把它从 `is_mingw || is_mac` 扩展到 Linux，
   再在外面包一层 hapsim_engine + 伪 SA 层。
   优点：不需要从零实现 Ability 生命周期与 abc 加载；
   缺点：simulator 目前只覆盖“页面预览”所需的最小 Ability 语义，
   需要补 Want 分发、生命周期完整性、控制面、伪 SA。
   **当前选型是方案 0（镜像运行时），本路线只作行为对照，不在启动链上。**

2. **Previewer window 复用**
   `foundation/window/window_manager/previewer` 已经支持 Linux
   （`BUILD.gn`：`if (is_mingw || is_mac || is_linux) ispreview = true`），
   提供 `WindowImpl`/`WindowScene`/`WindowDisplay`/`VsyncStation` 等 mock。
   hapsim 的 `WindowHost` 直接复用这套 mock，而不是重写一套窗口系统。
   `ide/tools/previewer` 的命令行/命名管道/JSON 控制协议也可作为
   `ControlServer` 的参考实现。

3. **Full host sysroot（长期）**
   从 OpenHarmony 源码用 host toolchain 构建
   `arkcompiler/ets_runtime`、`foundation/arkui/ace_engine`、
   `foundation/ability/ability_runtime`、`foundation/bundlemanager/bundle_framework`、
   `foundation/graphic/graphic_2d`、`foundation/window/window_manager`、
   `base/startup/init`（param）、`base/hiviewdfx/hilog`、
   `foundation/systemabilitymgr/samgr`。
   优点：生命周期/SA 完整；缺点：工程量大、SDK/abc 版本绑定。

4. 路线收敛：P0–P2 直接基于镜像运行时（方案 0）；P3 起在同一运行时上
   补 native shim 与伪 SA；AbilitySimulator/previewer（方案 A）只作行为
   对照，不再位于启动链上。

#### 7.3.1 可复用源码清单（以本机源码树 `/home/frankq/openharmony` 为准）

本机 `build/version.gni` 为：

```gn
sdk_version = "26.0.0.21"
api_version = "26"
release_type = "Beta"
```

因此 hapsim 的 `DIST` 分两套版本：`sdk=26.0.0.21`、`api=26`（构建工具，
以 `build/version.gni` 为唯一源）；运行时版本以镜像 manifest 为唯一源
（`version=7.0.0.130`、`api=26`、`abi=x86_64`、各 image 的 SHA-256）。
两者必须分别记录，不能互相推导。

| 源路径 | 作用 | Linux 可构建性 | hapsim 用法 |
|---|---|---|---|
| `arkcompiler/ets_runtime` | 方舟 VM（`libark_jsruntime`） | 是 | 直接作为运行时 |
| `arkcompiler/ets_frontend` | `es2abc`/`ark_disasm` | 是（host 工具） | 编译 bootstrap.abc / 校验 app abc |
| `foundation/arkui/ace_engine` | ArkUI 声明式 UI/布局/绘制 | 是（adapter/preview） | 直接复用 |
| `foundation/ability/ability_runtime/frameworks/simulator` | Ability 模拟器、abc 加载、JSAbilityContext | **目前仅 mingw/mac** | 方案 A 的移植参考；当前启动链不用 |
| `foundation/window/window_manager/previewer` | Window/WindowScene/Display/Vsync mock | **是**（`is_mingw \|\| is_mac \|\| is_linux`） | WindowHost 行为参考 |
| `foundation/graphic/graphic_2d` | Rosen/RenderService/Drawing/PixelMap | 是 | 渲染/截图 |
| `foundation/bundlemanager/bundle_framework` | BundleManager 服务/数据库 | 部分 | 参考 bundle_parser；主要用 simulator 自带解析 |
| `base/startup/init` | param（`libbegetutil`） | 是 | ParamStore 参考/复用 |
| `base/hiviewdfx/hilog` | `libhilog` | 是 | 日志环形缓冲 |
| `foundation/systemabilitymgr/samgr` | SA 管理/IPC | 是（可替换） | `libsamgr_proxy.z.so` 同 SONAME shim |
| `foundation/communication/ipc` | `IRemoteObject`/`MessageParcel` | 是 | 本地 IPC 语义 |
| `developtools/hdc` | hdc 客户端/服务端 | 是 | P10 的 hdc 端点 |
| `test/uitest` | dumpLayout/uiInput | 是（设备侧） | P14 的兼容后端 |
| `ide/tools/previewer` | 预览器组件（命名管道/JSON/帧输出） | 是（Linux window mock） | ControlServer/呈现参考 |

关键证据：

- `ability_simulator/BUILD.gn`：
  `if (is_mingw || is_mac)` 才构建 `ability_simulator_inner`；
  其 `external_deps` 已包含 `ets_runtime:libark_jsruntime`、
  `napi:ace_napi`、`previewer:ide_extension`、
  `resource_management:resmgr_napi_core_preview`、
  `ace_engine:ace_uicontent`、`window_manager:previewer_window`。
  **移植到 Linux 的主要工作：** 增加 `is_linux` 分支、
  提供 Linux `resmgr` 目标、替换 `ARK_DEBUGGER_LIB_PATH` 的平台分支
  （当前 `#error "Unsupported platform"`）、适配 `postTask`/uv 事件循环。
- `window_manager/previewer/BUILD.gn`：Linux 已进入 preview 分支，
  输出 `previewer_window` / `previewer_window_napi`。
- `simulator.cpp` 的入口参数（`Options`）已经覆盖：
  `modulePath/resourcePath/assetPath/systemResourcePath/appResourcePath/
  containerSdkPath/url/language/region/script/themeId/deviceWidth/deviceHeight/
  isRound/previewPath/configuration/moduleJsonBuffer`，
  与 hapsim 的 profile/launcher.conf 字段高度同构。
- `simulator.cpp` 的 `StartAbility` 已经做：
  `LoadScript(modules.abc)` → `CreateJsWindowStage(windowScene)` →
  `DispatchStartLifecycle`。hap 的 `AbilityHost` 可以直接包在它外面。

**结论：** 当前第一阶段（方案 0）直接使用模拟器镜像运行时，自身只写
engine、native shim 与伪 SA 的薄层；Previewer/AbilitySimulator 保留为
行为对照与差分测试的实现，不再作为“首要移植对象”或启动链的一环。

#### 7.3.2 P5 native shim 注入（spike 设计）

注入语义与 §5 Step 5、§18.1 第 10 项一致：**shim 目录 → 镜像
RUNTIME-FROM-IMAGE.md §2.1 的 18 项顺序**，由 `hapsim-launch` 在 exec
前前置。P5 spike 先只做 `libsamgr_proxy.z.so` / `libipc_single.z.so`
两个同 SONAME shim。

**shim 目录**：`<layer>/host/lib64/hapsim/shims/<arch>/`（安装布局里即
`${H}/lib64/hapsim/shims/x86_64/`，见 §6.2）。`<layer>` 是实际带
`host/` + `sysroot/` 的 pack 基路径，`<arch>` 取 engine 的目标 ABI（当前
`x86_64`）。目录由 pack 提供、随 pack 只读发布；**不放进 `sysroot/`**，
也不写进任何从镜像解出的 `system/lib64`、`vendor/lib64` 目录——那些目录
属于镜像运行时，注入只改变搜索顺序，不改镜像内容。

**与镜像顺序共存**：引擎进程的 `LD_LIBRARY_PATH` 只有一个，形如

```
<shim 目录>:<system/lib64>:<vendor/lib64>:...:platformsdk:priv-platformsdk:
priv-module:module:...:llndk:chipset-sdk-sp:module/ani
```

即 shim 目录排最前，之后才是镜像的 `platformsdk` / `priv-platformsdk` /
`priv-module` / `module` / `llndk` / `chipset-sdk-sp` / `module/ani`
等 18 项（完整顺序的唯一规范仍是 RUNTIME-FROM-IMAGE.md §2.1），
**不引入 `ndk`**。显式给了 `LD_LIBRARY_PATH` 的调用方（如 dev 的
`p3.sh`）保留其顺序，launch 只在最前面加 shim 目录，不重排其余项。

**SONAME 覆盖**：shim 以真实 SONAME 命名并写入同名 `DT_SONAME`；框架的
`DT_NEEDED` 与 `dlopen("libsamgr_proxy.z.so")` 都由链接器按上面的顺序
搜索，先命中 shim。shim 需要调真实实现时**不能**用裸 SONAME 再
`dlopen`（会命中自己，形成自递归）：按镜像顺序**跳过 shim 目录**取第一
个存在的真实文件，用**绝对路径** `dlopen(path, RTLD_LAZY | RTLD_LOCAL)`，
再 `dlsym` 转发。不使用 `dlmopen`——运行时是 musl，没有可用的命名空间
隔离；也不用 `RTLD_GLOBAL` 打开真实库，避免真实符号进入全局作用域、
反过来压过 shim。

**环境变量设置点**：只有 launch 的 exec 之前。engine 进程内 `setenv`
不可行：musl loader 在 `main` 之前就读定了搜索路径，运行时再改无效
（§18.1 第 3 项）。P1–P3 的 engine 也不做自 re-exec；即便将来 re-exec，
仍由父进程（launch）设置 envp。

**实例隔离**：shim 目录按实例解析（该实例所用 pack 层 + 目标 ABI），只
写进这一次 spawn 的引擎 envp；不导出到全局、不写共享配置文件、不改
`sysroot`。不同实例（或不同 pack 版本）各自得到自己的路径，互不继承。

**可回退**：`HAPSIM_SHIM_MODE=off`（spike 开关，默认 `prepend`）时
launch 不加前置，引擎按调用方/镜像的原顺序启动，行为与 P3 完全相同。
回退只改环境字符串，不需要撤销任何 ELF 修改。

**可观测**：engine 在解析 conf 之后、`dlopen` 之前向 stderr 打印一行
生效顺序：`HAPSIM-LDPATH mode=prepend shim="<绝对路径>" order="<完整
冒号分隔列表>"`；shim 第一次转发时打印
`HAPSIM-SHIM-HIT soname=<name> caller=<engine|soname>`。两者都走 stderr，
不进入控制面协议。

**spike 验收**：

1. 按前置顺序 `dlopen` `libruntime.z.so`（P0.6 闭包），
   `HAPSIM-LDPATH` 的第一个分量必须是 shim 目录，否则 spike 脚本失败；
2. 真实 framework 调用：`BundleMgrHelper::PreConnect`（P0.6 可解析）
   在初始化路径上调用 `SystemAbilityManagerClient::GetInstance()` /
   `IPCSkeleton::ResetCallingIdentity`——空 shim 实验里正是这两个符号
   缺失或 SIGSEGV（RUNTIME-FROM-IMAGE.md §4.6）。P5 shim 实现这两个
   入口并转发到 registry-local SA 后，应看到
   `HAPSIM-SHIM-HIT soname=libsamgr_proxy.z.so`，且 §7.5.3 的 SA trace
   （`--trace-sa`）出现 `saId=401`（bundle_manager）的 SendRequest
   记录，即 framework 请求真的到达手写 SA；
3. 失败行为：shim 缺符号 / 真实库绝对路径打不开 → 沿用既有 `symbols`
   失败原因与 **exit 3**（ArkTS 运行时初始化失败（panda::JSNApi）），不新增退出码；顺序行
   缺失或首分量不对 → spike 脚本以非 0 失败。spike 成功时脚本 rc=0。
   **P5-B 现状：已达成**（shim 写状态 → engine 映射 `symbols`/exit 3，见
   `p5.sh` I/J）；**P5-C 已补上 framework 经 `GetSystemAbilityManager`
   的路径**（本地代理 + stub，`p5.sh` B/B2）。

P5 只做 samgr/ipc（以及 AbilityRuntime 初始化所需的符号子集）；param/
hilog 等 shim 仍按 §8 的后续步骤补，目录与注入方式不变。

**P5-D2 窗口 shim（同 SONAME `libwm.z.so`）复用同一注入点。** 产物在
`native/wm/`，输出 `native/shims/out/<arch>/libwm.z.so`，安装后位于
`${H}/lib64/hapsim/shims/<arch>/`，由同一 `LD_LIBRARY_PATH` 前缀命中；
它与 §7.3.2 的 samgr/ipc shim 一起构成 P5 的注入目录。与 samgr/ipc
不同，它**不转发真实库**：版本脚本只导出 `WindowOption` 的 5 个成员
（C1/C2/`SetWindowName`/`SetWindowType`/`SetWindowMode`）与
`hapsim_wm_*` 门面，**不导出任何 `Window::Create` 重载**——facade 的
Create 调用是同库内部绑定，不进动态表（同签名 Create 也已移除，
PM 2026-12-24 裁决 A）；`WindowOption` 单独不能构造 `Window`。其余
符号在加载期缺失即失败（fail-closed，绝不 dlopen 镜像 libwm）。契约与
四条硬约束见 §18.3，验收在 `tests/integration/p5d2.sh`。

**P5-A spike 结果（2026-12-23，代码在 `native/shims/`）：**

- **落地**：两库同 SONAME shim 放在 `native/shims/`，构建产物按
  `out/<arch>/` 布局；`hapsim-launch` 解析
  `${H}/lib64/hapsim/shims/<arch>/`（`<arch>` 取 engine ELF 的
  `e_machine`，当前 `x86_64`），存在时前置到子进程 `LD_LIBRARY_PATH`，
  否则/`HAPSIM_SHIM_MODE=off` 时不注入并移除 `HAPSIM_SHIM_*`。engine 只读
  环境，在 dlopen 前打印 §7.3.2 约定的 `HAPSIM-LDPATH ... match=<0|1>`。
- **符号面**：对 `.work/sysroot-p06` 的闭包做
  `nm -D --defined-only`（真实库导出）与 `nm -D --undefined-only`（闭包
  导入）求交，去掉版本后缀后得到 **8 个** `libsamgr_proxy` 符号与
  **104 个** `libipc_single` 符号；两库真实导出分别有 183 / 701 个，其余
  不在闭包里，spike **不提供**。两个真实库都用 `1.0` 版本，shim 用同名
  版本脚本导出，避免版本化导入匹配失败。
- **覆盖**：25 个入口手写（`SystemAbilityManagerClient::GetInstance`/
  `GetSystemAbilityManager`、`ServiceRegistry::GetInstance`、
  `IPCSkeleton` 的 identity/pid/token 入口、`StatusChangeStub` 等），1 个
  转发（`IPCPayloadStatistics::GetTotalCount` 走绝对路径真实库），85 个
  通用 trap（记录后返回 0），1 个 VTT 数据符号按 160 字节零填充。完整表在
  `native/shims/surface/*_coverage.md`。
- **证据**：真实镜像下 `p3.sh` 的 bootstrap 在 shim 注入后仍
  `HAPSIM-BOOTSTRAP-OK`（exit 0），`LD_BIND_NOW=1` 也无缺符号；探针
  `p5_probe` 加载 `libruntime.z.so` 并调用
  `BundleMgrHelper::PreConnect()`，命中 `GetInstance` /
  `GetSystemAbilityManager` 各 1 次、`BrokerRegistration::Register` 44 次
  （libruntime 静态初始化），`HAPSIM-SHIM-HIT` 与每实例
  `hapsim-shim.log` 一致。空 shim 时 P0.6 的缺符号/SIGSEGV 不再出现。
- **P5-A 时未达成的验收项**（P5-B 复核）：
  1. §7.3.2 验收 2：**探针/shim 层已达成，framework 路径 P5-C 已达成**
     （`p5.sh` B：PreConnect 经 `GetSystemAbilityManager` 拿到 401 stub；
     B2：`p5c_probe` 走镜像 vtable）。P5-B 当时 `GetSystemAbilityManager`
     仍返回 NULL，是这条“服务不可用”分支的最后一块；MessageParcel/IPC
     wire 仍未实现。
  2. §7.3.2 验收 3 的“真实库打不开 → `symbols` / exit 3”：**P5-B 已实现
     并验证**。转发入口拿不到真实符号时写
     `$HAPSIM_SHIM_STATUS`（`HAPSIM-SHIM-REAL-FAIL ...`），engine 在
     bootstrap 之后、报 READY 之前读取并映射为 `reason=symbols`、exit 3；
     `p5.sh` J 在**同一进程内**由 shim 真实写、engine 真实读，J2/J3 验证
     同实例重跑与 `--fresh` 后重跑成功（spawn 前清理陈旧状态）。
- **行为边界**：shim 只拦截不实现。未拦截的真实导出缺失会在加载期报缺
  符号。通用 trap 只保证控制流进入并返回，**不保证返回 ABI 或返回值
  合法**：sret 返回、浮点返回、需要初始化对象的返回可能让调用方崩溃或
  误判（例如 sret 缓冲区未初始化，调用方析构时崩溃）；只有 P5-A 实际
  exercised 的路径（`p5.sh` A/B/A2 覆盖的入口）已知安全，其余 trap 入口
  属于 P5-B。全局 `LD_LIBRARY_PATH` 会影响 engine 进程内的每次 `dlopen`，
  只是当前只有这两个 SONAME 命中 shim；shim 与真实库不是 ABI/wire 兼容
  实现。
- **可回退**：`HAPSIM_SHIM_MODE=off` 时 launch 不注入、移除三个
  `HAPSIM_SHIM_*` 变量，engine 不打印 `HAPSIM-LDPATH`；conf 逐字节不变，
  加载与输出与 P5 之前一致。未知取值按配置错误 exit 2，不静默降级。
- **防自递归**：真实库按 `LD_LIBRARY_PATH` 顺序、跳过
  `HAPSIM_SHIM_DIR` 与自身文件（`dladdr` + `realpath`）取第一个**可加载的
  常规文件**：目录/非普通文件跳过，`dlopen` 失败的常规文件记录
  `status=fail` 后继续下一个分量，只有成功句柄才缓存（否定结果在全部
  分量耗尽后才缓存）；按候选路径（分量为绝对路径时即绝对路径）
  `dlopen(RTLD_LAZY | RTLD_LOCAL)`；不使用裸 SONAME、`RTLD_GLOBAL` 或
  `dlmopen`。`resolve_probe` 要求
  `from_shim`/`from_real` 均非空、`same_handle=0 same_symbol=0`，并断言
  真实路径指向 p06 真库（有/无 `HAPSIM_SHIM_DIR` 两种）。
- **实例隔离**：shim 目录按实例所用 pack 层 + ABI 解析，只写入本次
  spawn 的 envp；日志写 `<instance>/hapsim-shim.log`（0600），不写共享
  全局位置。字段：
  `HAPSIM-SHIM-HIT soname=... symbol=... caller=engine via=entry|stub|forward count=N`。
- **测试**：`tests/integration/p5.sh` 覆盖前置顺序、P3 bootstrap、eager
  binding、入口拦截、off 回退、防自递归；P1–P4 门禁（`cargo test`、
  `p1.sh`、`p3.sh`、`p4.sh`、`run-all.sh`、engine selftest、bootstrap
  selftest、离线空 `CARGO_HOME` 构建）保持全绿。

**P5-B 语义结果（2026-12-23，代码在 `native/shims/semantics.c` 与
`ipc_single.c`/`samgr_proxy.c`）：**

- **分层**：把不需要真实框架的部分抽成可移植的语义核心
  （`semantics.c/h`，libc+pthread，宿主单测可直接编译），C++ ABI 的
  翻译留在两个 shim 源文件里。ipc 的 104 个导出仍是 42 个手写 + 62 个
  trap；手写部分再分为 `forward`（透明转发真实库）与 `local`（本地语义），
  完整分类见 `native/shims/surface/ipc_single_coverage.md`。
- **MessageParcel**：ctor（含 Allocator 重载）/dtor/Append/
  `ReadRawData`/`WriteRawData`/`GetRawDataSize`/`GetRawDataCapacity`/
  `Read|WriteInterfaceToken` 转发真实库；`MessageParcel` 继续继承
  `libutils.z.so` 的真实 `Parcel`，buffer 字节流是真实实现。
  `Write/ReadRemoteObject`、`Write/ReadFileDescriptor`、`Write/ReadAshmem`、
  `ContainFileDescriptors` 用本地表：对象句柄保存 `RefBase*`（put 时
  `IncStrongRef(objectId=id)`，parcel 析构 `DecStrongRef` 同一 id），fd
  用 `F_DUPFD_CLOEXEC` 复制并由 parcel 拥有副本，Ashmem 与 remote 用
  `kind` 区分。句柄 id = `(generation<<32)|(slot+1)`：伪造、越界、跨
  kind、double-release 都返回负 errno 并记 `HAPSIM-SHIM-FAIL
  reason=...`，不崩溃、不复用旧引用；读出的 `sptr` 由调用方自己
  `IncStrongRef`。**Append 携带本地句柄表**：真实 Append 复制原始字节后，
  语义核心把源 parcel 的对象/fd 所有权合并进目标（对象 `owners` 计数、每个
  parcel 各 retain/release 一次；fd 按全局唯一 id 复制），因此目标可读、
  源先析构也不失效。fd id 因此是进程全局而非 parcel 内序号。合并可能
  失败（目标表满 `-ENOMEM(-12)`、fd dup 失败/源 parcel 未注册返回
  `-EINVAL/-EBADF`）；wrapper 此时返回 **false(0)**，但必须说明**真实
  Append 已把 raw buffer 复制进目标**，只有本地句柄表没合并——调用方不能
  假设失败后目标字节流未变，后续 `ReadRemoteObject`/`ReadFileDescriptor`
  会读不到对应 handle；已合并的部分由目标 parcel 析构时释放。
  **不伪造 binder/ashmem 内核对象**：没有 wire，句柄只在本进程内有意义。
- **分发**：`IPCObjectStub::{SendRequest,OnRemoteRequest,ProcessProto}`
  按 stub 指针查本地 SA 注册表，返回 `-EINVAL(-22)`（data/reply 为 NULL
  或未注册的 parcel）、`-ENOENT(-2)`（未知 stub）、`-ENOSYS(-38)`
  （handler 为 NULL），handler 的返回值原样返回（负值/自定义正值都不被
  吞成 0）；成功/失败都写 `HAPSIM-SHIM-DISPATCH via=... saId=... code=...
  result=... rc=...`。注册表 64 项、`saId` 重复返回 `-EEXIST(-17)`。
  当前生产侧没有注册者；探针通过导出的 `hapsim_sa_register`（仅在 ipc
  版本脚本里，HAPSIM-only 名字）注册 fake SA，P5-C 的 AbilityHost 将
  复用同一入口。
- **BrokerRegistration**：`Get/Register/Unregister/NewInstance` 转发真实
  注册表（`NewInstance` 的语义由真实库保证），额外记录本地
  name→delegator 索引（256 项）+ 观察计数，日志
  `HAPSIM-SHIM-BROKER-REGISTER name=... index=N result=N count=N`。本地项
  只在真实 `Register` 返回成功时记录，`Unregister` 删除同名字项；`Get`
  在真实库不可用时返回 NULL（并已写 fatal 状态），不返回伪造单例。
  **调用方约束**：`Get` 返回 NULL 时调用方**不得解引用**；真实 framework
  若在失败路径上解引用 `BrokerRegistration::Get()`，会在 engine 读 status
  之前 SIGSEGV，失去 `symbols`/exit 3 的可见失败。P5 探针在 real=0 时显式
  断言 NULL 且只比较指针（不 deref）；P5-C 的 framework 路径需要在使用前
  判空并走服务不可用分支。线程安全：真实调用点都在启动期单线程静态
  初始化，本地表用一把 `pthread_mutex` 保护读写；若将来多线程注册，只需
  保持该锁。
- **身份**：pid/uid 取真实值；token 固定规则
  `0x48415053_00000000 | uid`（高 32 位 "HAPS" 标记），同一 uid 每次
  运行相同，非随机。gid/sid 等其它字段仍走空字符串/零值受控结果。
- **坏真实库契约（P5-A 遗留 4a）**：转发入口在有 sink 时不再返回假 0——
  `hapsim_shim_fatal` 写 `$HAPSIM_SHIM_STATUS`（实例目录下的
  `hapsim-shim-status`，`O_TRUNC|O_NOFOLLOW|O_NONBLOCK`、`fchmod(0600)`、
  `S_ISREG` 校验）：`HAPSIM-SHIM-REAL-FAIL soname=... symbol=...
  reason=real-unavailable`。只有**成功写入**后才置“已写”标志；**open/
  fstat/chmod/write 任一失败都不允许继续当成功**：记
  `status-open-failed`/`status-not-regular`/`status-chmod-failed`/
  `status-write-failed` 后 `_exit(3)`（engine 进程退出码 3；atexit 状态行
  不再运行，所以不会打印 READY/`HAPSIM-BOOTSTRAP-OK`）。预创建的空文件
  无法区分“没有失败”和“失败但写不进去”，硬退出是这条通道的最后兜底：
  任何“写不进去”都以 exit 3 结束，而不是 exit 0。`HAPSIM_SHIM_STATUS`
  未设置属于“没有通道”（独立/手工加载），只记 `status-path-unset` 并让
  调用方返回受控错误；launch 注入时一定设置它。
  launch 在**持有实例锁、写完 conf、spawn 之前**删除上一轮的状态文件（off
  模式也删残留），注入 shim 时再预创建空 0600 并可写文件；engine 用
  `open(O_NOFOLLOW)`+`fstat(S_ISREG)` 读取（不再 `fopen`），区分“不存在”
  与“存在但读不了/不是常规文件/内容不是我们的标记”：**注入态下不存在
  （含被外部删除）视为无失败**，后者本身即 `reason=symbols`、exit 3。
  状态通道只在 launch 注入了 shim
  （`HAPSIM_SHIM_DIR` 存在）时生效，单独设置 `HAPSIM_SHIM_STATUS` 不足以
  强制造失败。该 `HAPSIM_SHIM_*` 通道是 engine 与 shim 的**内部契约**，
  不是用户接口。命中状态时 stderr 同时保留 bootstrap 原 reason，不再静默
  覆盖。off 模式删除该变量、不创建文件，输出不变。
  `p5.sh` I/I2/I4 直接在没有真实库的 `LD_LIBRARY_PATH` 下验证 shim 写文件
  （0600）；目录/不可写目录使 open 失败、`RLIMIT_FSIZE=0`+忽略 `SIGXFSZ`
  使 open 成功而 write 失败且文件保持为空——两者都必须硬退出 3。J 在
  **同一进程内**让 shim 真实写状态、engine 真实读并映射 `symbols`/exit 3；
  J2/J3 验证同实例重跑与 `--fresh` 后重跑成功。J4–J7 是**直接给 engine**
  的场景（不经过 CLI）：目录/符号链接/不可读状态→exit 3，无
  `HAPSIM_SHIM_DIR` 时忽略该文件。CLI 的 `prepare_shim_status` 遇到目录
  status 时按**配置错误**拒绝启动（`hapsim-launch` config error），这是
  launch 配置失败而非 engine 的 `symbols` 失败；两者行为不同、各自由本层
  负责。
- **SA trace（P5-A 遗留 4b）**：`--trace-sa[=off|all|saId=N|<file>]`
  由 plan/launch/run 传递为 `HAPSIM_TRACE_SA`/`HAPSIM_TRACE_SA_FILE`；
  命中的分发写 `HAPSIM-SA-TRACE saId=... saName=... command=...
  result=<ok|invalid-parcel|invalid-handle|unimplemented|unknown-object|error>
  layer=shim-native` 到 stderr 与实例日志，给文件时追加 TSV（`fchmod`
  0600, `O_APPEND|O_NOFOLLOW`；open 失败向实例日志记一次
  `reason=trace-open-failed`，不静默）。`--trace-sa` 的 `saId=` 值在
  inline 与空格两种形式下统一校验（仅数字、非空、≤ u32 上限），
  `--trace-sa=saId=abc` 是 usage error。**只有 shim 层可观测**：没有真实
  wire，“到达的 SA 请求”指经过 shim 分发入口的调用；不假装记录
  kernel/binder 层。默认 off，且 run 会移除继承的 `HAPSIM_TRACE_SA*`。
- **未实现/边界**：真实 IPC wire、binder 线程与事务、DBinder、
  `OnRemoteDump`、死亡/刷新 recipient 仍为 trap；`GetSystemAbilityManager`
  在 P5-B 时返回 NULL 并记 `result=null reason=no-proxy-impl`（**已被
  P5-C 取代**：现在返回本地代理 sptr，见下）；`BrokerRegistration::Register`
  的真实 `std::function` 只转发不复制（避免在 C 里管理 C++ 可调用对象）；
  句柄表不跨进程。
- **测试**：宿主 `native/shims/tests/run.sh`（现 198 checks；P5-C 追加
  unregister/dispatch-by-id。原有覆盖：生命周期、
  世代/伪造/越界/double-release、fd dup、Append 表合并（源释放后目标仍可读、
  双析构各释放一次）+ 合并失败（表满 `-ENOMEM`、fork 内 `RLIMIT_NOFILE`
  使 fd dup 失败，均无部分合并/泄漏）+ wrapper 合并失败返回 false、
  Broker 失败不记录/Unregister 删除（含链接进 host 测试的 `ipc_single.c`
  真实接线 + fake real 库）、SA id 范围、注册表、分发错误码、身份稳定性、
  trace 过滤/0600/open 失败日志、状态通道可写时 0644→0600 且写失败/坏路径
  `_exit(3)`（fork 子进程 + `RLIMIT_FSIZE=0` 忽略 `SIGXFSZ`，文件保持空）、
  缺省通道只记录不退出）；镜像
  `p5.sh` 新增 G（parcel/句柄/fd/Append/分发/身份/broker/SA id 边界）、
  H1–H3（trace 三态与预置 0644→0600）、I/I2/I4（坏真实库状态文件、0600、
  目录/不可写目录→硬退出 3、open 成功 write 失败→硬退出 3 且文件为空）、
  J（同进程 shim 写→engine `symbols`/exit 3）、
  J2/J3（同实例与 `--fresh` 重跑成功）、J4–J7（engine 读目录/符号链接/
  不可读状态→exit 3，无 shim 注入时忽略），原 A/A2/B/A3/A4/C/D/E1/E2 保持绿。

**P5-C 本地 SA 代理/注册/AbilityHost 骨架（2026-12-23，代码在
`native/shims/local_sa.cpp`、`semantics.c`、`samgr_proxy.c`、`ipc_single.c`、
`arkts/bootstrap/bootstrap.js`）：**

- **framework 路径真正可达**：`SystemAbilityManagerClient::
  GetSystemAbilityManager` 不再写 NULL，而是把本地 `ISystemAbilityManager`
  的 sptr 写进 sret（进程永久引用 + 本次调用者引用）；日志
  `HAPSIM-SHIM-SA-MANAGER result=local object=<ptr>`。工厂符号缺失时仍
  返回 NULL 并记 `reason=local-factory-missing`（fail-closed，不伪造）。
  `BundleMgrHelper::PreConnect` 因此走到 `GetSystemAbility(401)` 并拿到
  本地 stub；这是 `p5.sh` B/B2 的断言。
- **代理 ABI**：`local_sa.cpp` 用 SDK clang++ 按 `-std=c++17
  -fno-exceptions -fno-rtti` 编译，头文件只借 `IRemoteBroker`/`RefBase`
  的声明，不 odr-use 任何 libc++ 类型（`nm -u local_sa.o` 无
  `std::__n1`）。`LocalSAM : IRemoteBroker` 按镜像
  `_ZTVN4OHOS25SystemAbilityManagerProxyE` 的 complete-object 组
  （group A）手写 40 个界面槽（加 D1/D0 与 AsObject 共 43 个 vtable
  表项；List +0x18、Get +0x20、Check +0x28、Remove +0x30、
  SetSamgrIpcPrior 最后），sptr 返回走一指针 sret，vector 返回用 24
  字节 POD 清零，其余引用参数一律不透明指针。**源码头文件的声明顺序与
  镜像的 group A 不一致**（它对齐的是接口子对象组 group B，槽为
  `_ZThn112_` thunk，两组只在尾部 9 槽错位一位），所以不能用
  `ISystemAbilityManager` 生成 vtable。
  - `CheckSystemAbility(int32_t, bool& isExist)`（镜像 vtable +0x60）与
    一参版本返回同一 stub，并按镜像契约（`if_system_ability_manager.h:154`，
    true 表示成功）只在调用者指针非空时写
    `isExist = (stub != NULL)`：命中 1、未命中清 0。`p5c_probe` 的
    `CHECK-EXIST saId=401 nonnull=1 isExist=1 same=1` 与
    `CHECK-EXIST-MISS saId=999999 nonnull=0 isExist=0` 锁住这条契约
    （改回恒 false 或恒 true 都会变红）。
  - `LocalSAM::AsObject()` 返回 NULL：本地 manager 没有 wire 身份，不能被
    framework 当作 `IRemoteObject` 包装/保留/分发；虚表槽仍然存在以保持
    镜像的 `IRemoteBroker` 形状，但需要 `IRemoteObject` 的调用者必须按
    “不可用”处理而不是解包它。
  - **P5-D vtable 比对**（2026-12-23 落地）：`native/shims/vtable_check.py`
    直接解析镜像 `.so` 的 `_ZTV...`（108 qword，按 offset-to-top 分成
    group A=0 / group B=-112），与两份**独立提交**的基线逐槽比对：
    `surface/vtable_group_a.txt` 是 `local_sa.cpp` 的声明顺序
    （complete-object 视图），`surface/vtable_group_b.txt` 是
    `if_system_ability_manager.h` 的声明顺序（接口子对象视图）；两份都是
    手抄的、不是脚本生成的，脚本也不解析 OHOS 源码树。比对窗口是绝对
    vptr +0x18…+0x150 的 40 槽（不从“第一个具名槽”推断起点，否则 group A
    的私有槽会整体错位）；vptr+0x00/+0x08 两组都是无 dynsym 名的裸 0、
    +0x10 是本地 AsObject，这些前导槽不可比、不断言。结论：**两组各
    40/40 匹配的是声明顺序本身**；探针实走的仍只有 5 槽（List +0x18、
    Get +0x20、Check +0x28、Remove +0x30、Check(id,bool&) +0x60，两组
    一致）。尾部 9 槽两组错位一位，而这些实现都返回单行 `-38`
    unimplemented，所以错位的后果是报错里的方法名不同，不是内存破坏。
    `_ZTC...ISystemAbilityManagerE` construction vtable **不可用**作命名
    来源：它含 32 个 `__cxa_pure_virtual` + 5 个 RefBase 槽，没有任何
    命名的 `SystemAbilityManagerProxy` override。篡改任一基线必须 exit 1
    （`p5.sh` A0 场景的负向证明）。
    - **本地表也各比一次**（2026-12-23 补）：只比 image vs 基线会漏掉
      `local_sa.cpp` 自己声明的漂移（例如把末尾
      `OnUserStateChanged`/`SetSamgrIpcPrior` 对调后，镜像仍 MATCH-OK）。
      同一脚本的 `--local-obj` 读 `local_sa.o` 的 `.rela.data.rel.ro`，
      取 `_ZTV8LocalSAM` +0x30…+0x168 的 40 个具名槽，按脚本已有的
      demangle+normalize 归一后与基线 A 逐槽比对（`P5-VTABLE-LOCAL-OK
      slots=40`）。local_sa 的引用参数是刻意的 opaque 替身（`void*`、
      int32 型别 id），且为镜像重载起了独立名字（`...Remote`/`...Cb`/
      `...Device`/`...Exist`），所以本地比较固定的是**声明顺序**：方法名
      （经脚本内 alias 表回到镜像重载族）加“值/引用”参数形状，而不是 wire 类型
      拼写。`p5.sh` A0 同时断言两个 marker；`--local-swap 0x160,0x168`
      把末尾两槽对调，必须 exit 1 并报 `P5-VTABLE-LOCAL-SLOT … MISMATCH`
      （A0 的自动化负例，等价于对调声明后重编）。
- **本地 stub 与引用计数**：每个注册 id 一个 `LocalStub`，派生
  `virtual Parcelable, virtual RefBase`——这正是 `IRemoteObject` 的两个
  虚基形状，镜像内联 `sptr` 代码用 `vptr[-0x20]` 求 `RefBase*`（管理器是
  单虚基，用 `-0x18`）。用 `IRemoteBroker` 冒充 `IRemoteObject` 会在
  `RefBase::IncStrongRef` 里解引用垃圾偏移并 SIGSEGV（已实测），
  `p5c_probe` 的 `refs=1->2->3` 与释放回 1 就是这条边界的回归锁。
  每个 stub 取一次永久强引用：同一 id 两次 Get 返回同一指针、身份不漂移；
  Get/Check 返回真实 sptr、未注册/非法 id 返回 NULL。
- **注册/注销**：`hapsim_sa_register`（P5-B 已有）在首次使用管理器时惰性
  注册默认项 `180 ability_manager`、`401 bundle_manager`
  （`HAPSIM-SHIM-SA-DEFAULT`）；重复 id 返回 `-EEXIST(-17)` 且**不替换**
  旧 stub；`hapsim_sa_unregister` 成功返回 0、未知 id 返回
  `-ENOENT(-2)`，计数减一，之后 `GetSystemAbility` 回到 NULL；
  `hapsim_sa_count`/`hapsim_sa_lookup` 与分发共用同一把锁。默认 stub
  的生命周期是进程级，注销不释放对象（避免悬空身份）。`hapsim_sa_*`
  是 HAPSIM-only 导出，镜像不导入。
- **分发**：`hapsim_sa_dispatch_id` 供本地 stub 按 id 分发，校验顺序与
  P5-B 的按 stub 分发一致：坏 parcel `-22`、未知 id `-2`、无 handler
  `-38`、handler 返回值原样。`IPCObjectStub::SendRequest` 的 stub 指针
  路径保持不变。
- **Broker**：`BrokerRegistration::NewInstance` 遇到本地 stub 时**不复制
  真实的 libc++ `std::function` creator**、也不让镜像注册表把 stub 包成
  客户端代理，而是返回类型化空 sptr 并记
  `HAPSIM-SHIM-BROKER new-instance result=none
  reason=local-stub-unsupported rc=-38`；非本地对象仍透明转发。原因：
  creator 是镜像 libc++（`__h`）对象，且本地 stub 的虚表只有引用计数/
  身份形状，不是完整 `IRemoteObject`。`Get/Register/Unregister` 维持
  P5-B 的“真实成功才记录、Unregister 删除”语义。
- **libutils 依赖**：本地 stub 使用真实 `RefBase`（框架的 sptr 必须能对
  它计数），因此 ipc shim 像真实 `libipc_single` 一样带
  `DT_NEEDED libutils.z.so`；`p5.sh` 的受限路径场景（I/I2/I4）额外提供
  libutils 及其 3 个依赖的只读目录（不含真实 ipc/samgr 库），保证“shim
  能加载、被转发的真实库不可达”的语义不变。
- **AbilityHost 最小骨架**：`arkts/bootstrap/bootstrap.js` 内的
  `AbilityHost`（不是独立模块，DESIGN 表中的 `com.hapsim.AbilityHost`
  仍待拆分）提供 `init/register/launch/destroy`，即 AppRunner 将来要调的
  生命周期入口；**没有** HAP/abc 加载、ArkUI、窗口或首帧。事件
  `HAPSIM-ABILITY-HOST init=ok samgr=180 ... presentation=none
  appStarted=false`、`HAPSIM-ABILITY-CREATE/DESTROY ability=...
  phase=...`，失败为 `HAPSIM-ABILITY-FAIL reason=missing-ability|
  unregistered|callback-throw|missing-callback|not-created|duplicate-ability
  ability=...`。bootstrap 自检创建/销毁一个合成 ability
  （`HAPSIM-ABILITY-SELFTEST-OK`），typed 失败路径由 Node selftest 驱动。
  `appStarted` **仍为 false**，这是既定口径，P5-C 不改。
- **测试**：`p5.sh` 新增 B2（`p5c_probe`，37 checks：管理器非空、
  Get/Check 同一对象、refs 1→2→3 与释放回 1、`CheckSystemAbility(id,bool&)`
  命中 `isExist=1`/未命中清 0（+0x60 槽）、未注册/负数 id NULL、
  List 空 vector、402 注册/重复 -17/分发 -22/-38/Remove/计数、manager
  永久引用）；B 追加“PreConnect 到达 401 stub + broker -38”断言。宿主
  `native/shims/tests/run.sh` 增至 198 checks（新增 unregister 与
  dispatch-by-id）；bootstrap selftest 断言 AbilityHost 事件与
  `appStarted=false`/失败原因不泄漏回调错误文本，并断言带空格/等号/引号的
  伪造 ability 名不能向事件行注入第二份 `appStarted=`/`phase=` 字段。
- **仍未实现（诚实边界）**：真实 IPC wire/DBinder/OnRemoteDump/死亡与
  刷新 recipient；stub 只有 RefBase/身份形状，**不是**完整
  `IRemoteObject`（对 stub 的虚调用是错的；broker guard 挡住了现实路径，
  但没有通用防线）；180/401 及其它 SA 仍是 stub，没有真实服务实现
  （分发只会到类型化 `-38`）；无 AppRunner/HAP 加载/窗口/ArkUI 首帧；
  `appStarted=true` 是独立裁决点；多线程注册未验证，stub 表 64 项。
  P5-D 建议：真实 AppRunner + 窗口/首帧 + `appStarted` 裁决（届时再决定
  是否需要完整 `IRemoteObject` 虚表或真实 wire）。

### 7.4 ArkTS 伪框架（hapsim-bootstrap.abc）

模块划分：

| 模块 | 职责 |
|---|---|
| `com.hapsim.Bootstrap` | 入口；按顺序初始化各 Host |
| `com.hapsim.ParamStore` | 参数读写/监听/persist |
| `com.hapsim.SamgrHost` | `SystemAbilityManager` 本地实现；SA 注册/查询 |
| `com.hapsim.FakeSAs` | 2 个手写 SA + 51 个空壳（共 53 个注册项） |
| `com.hapsim.BundleDb` | bundle.json 读写、组件查询 |
| `com.hapsim.HapInstaller` | HAP 解压/校验/原生库布局（与 Rust 预检互补） |
| `com.hapsim.AbilityHost` | `AbilityStage`/`UIAbility` 生命周期调度 |
| `com.hapsim.AppRunner` | 入口解析、Want 构造、启动、退出码 |
| `com.hapsim.WindowHost` | WindowStage/WindowState/Surface/DisplayInfo |
| `com.hapsim.InputHost` | Pointer/Key 注入、焦点、触摸模式 |
| `com.hapsim.ImeHost` | 宿主 IME 组合输入 |
| `com.hapsim.NetHost` | 宿主网络/HostNetwork |
| `com.hapsim.AudioHost` | 宿主音频 |
| `com.hapsim.ControlServer` | ctl 命令分发、UI 线程执行 |
| `com.hapsim.Inspector` | ArkUI 树导出、组件属性读取 |
| `com.hapsim.LogBuffer` | hilog 环形缓冲桥 |
| `com.hapsim.Quit` | finish-all / exit |

实现语言：ArkTS；编译成 `.abc` 与 app 的 abc 同版本。
如果 ArkTS 无法直接实现某些系统接口，用 NAPI（C++）实现
（`HostWindow`/`HostIme`/`HostAudio`/`HostNetwork`/`ControlServer`/`Inspector`）。

**P3/P4/P5-C 现状**：`bootstrap.js` 实际有
`Bootstrap`/`SamgrHost`/`FakeSAs`，以及 **P5-C 的 AbilityHost 最小骨架**
（同一文件内，尚未拆成独立 `com.hapsim.AbilityHost` 模块；只有
init/register/launch/destroy 生命周期与事件，无 HAP/ArkUI/窗口）。
**P4 已落地**（§18.1 第 11 项）：文件已改成 ES module 并导出
`main(args: string[])`，用 SDK `es2abc`
`--module --merge-abc --record-name com/hapsim/Bootstrap` 编译，conf 的
`main_module`（`com.hapsim.Bootstrap`）与 `main_function`（`main`）是真正的
入口契约（Step 6）；同一构建只有这一种入口，IIFE 路径已删除。上表其余
模块（`ParamStore`、`BundleDb`、`AppRunner`、`WindowHost`、
`ControlServer` 等）都还不存在。
53 个注册项中：

- **2 个手写 SA**：`ability_manager`（真实 id 180）与 `bundle_manager`
  （401），描述符分别是 `ohos.aafwk.AbilityManager` 与
  `ohos.appexecfwk.BundleMgr`（取自真实接口头文件）。方法名是语义化
  shim，**不是 wire-compatible**，且只在 bootstrap 注册表内可见；真实
  framework 要等 P5 的 native shim 才能调到。
- **51 个空壳 stub**：只有 `queryInterface` 和逐方法返回 `UNIMPL` 的
  `call`；id 落在保留区间 9000–9099，永远 `stub:true`。

调用方提供的 id/name/method 会进入日志与事件行，所以先经
`sanitizeToken`：去掉 C0/C1 控制字符（含 CR/LF）与 U+2028/U+2029，并截到
64 个 UTF-16 code unit 后追加 `...`；`samgr.register` 的错误消息也走同一函数。

上表“2 个手写 + 51 个空壳”就是当前实现，SA 集合是**按需增长**的，不是
固定的 53 项契约（见 §18.1 第 2 项）。

### 7.5 伪 System Ability（核心）

#### 7.5.1 注册模型

```
framework 代码
  SystemAbilityManagerClient.getInstance().getSystemAbilityManager()
        ↓
  SamgrHost（host 实现，替换 libsamgr_proxy）
        ↓  saId/name → IRemoteObject
  LocalRemoteObject（实现 IRemoteObject::SendRequest）
        ↓  MessageParcel 反序列化
  FakeSA stub（ArkTS 或 C++）
        ↓  返回结果写入 reply parcel
  framework 继续执行
```

关键点：
- **保留 MessageParcel 编解码**，让 framework 的代理/桩代码路径保持真实；
- **不跨进程**：`SendRequest` 直接调用本地 stub；
- **不做权限检查**，但记录调用者（用于 trace）；
- **未实现方法**：返回默认值 + `HAPSIM-UNIMPL sa=<id> method=<n>`。

#### 7.5.2 P3 的 SA 集合（按需，不是固定 53 项契约）

SA 集合是**按需驱动**的：需要哪个服务才加哪个，不承诺一个固定数量。
P3 的 bootstrap 注册表共 53 项，分两类：

| 类别 | 数量 | id | 说明 |
|---|---:|---|---|
| 手写（semantic） | 2 | `ability_manager`=180，`bundle_manager`=401 | 描述符 `ohos.aafwk.AbilityManager` / `ohos.appexecfwk.BundleMgr`，取自真实接口头文件 |
| 空壳 stub | 51 | 保留区间 9000–9099 | 占位 id，与 `system_ability_definition.h` 的真实常量不相交，恒 `stub:true` |

这 2 个手写 SA 的性质必须说清楚：

- **semantic hand-written，不是 wire-compatible**：方法名（`GetName`、
  `GetSystemAbilityId`、`GetDescriptor`、`GetAbilityRunningInfos`、
  `GetAllBundleNames` 等）是这个注册表的语义 shim，不做 IPC 编解码；
- **registry-local**：能在 bootstrap 注册表里按真实 id/name 查到，但真实
  framework 还**调不到**它们，因为 `libsamgr_proxy`/`libipc_single` 同
  SONAME native shim 要到 P5 才存在；
- bootstrap 打印 `HAPSIM-SA-HANDWRITTEN-OK id=<id> name=<name>
  scope=registry-local methods="semantic hand-written, not wire-compatible"`；
  事件名是 `HAPSIM-SA-HANDWRITTEN-OK`，不是 `...-REAL-OK`。

51 个 stub 的占位 id **不是** OpenHarmony id，只是 P3 占位；等对应 SA 真正
实现时再换成真实 id（见 §18.2 第 1 项）。stub 的 `queryInterface` 接受
name 或合成描述符 `hapsim.stub.<name>`，`call` 逐方法返回 UNIMPL；
`HAPSIM-SA-CAPS real=2 stub=51` 汇总两者。`p3.sh` 对 `window_manager`
同时断言 `id=9000` 与 `name=window_manager`，防止占位 id 漂移。

**bootstrap selftest（batch I）**：`arkts/bootstrap/selftest.js` 用 Node
在独立 vm context 里加载 `bootstrap.js`，对照独立 manifest 校验 53 项、
占位 id 范围与真实 id 不相交、stub 可按 name/描述符查询，并覆盖
`samgr.register`/UNIMPL 消息的净化与截断。`HAPSIM_SA_DEFINITION` 只在
显式设置时读取：显式但不可读 = 失败；可读时它的 id 集合必须与内置
fallback 表完全一致（缺失/多余分别报告）；未设置时打印使用 fallback。
`tests/integration/run-all.sh` 在 engine selftest 之后运行它，找不到 node
时 exit 2。

`--trace-sa`、`capabilities`、native `SendRequest` trace 都尚未实现；
它们属于 P4+ 的观测面。

#### 7.5.3 SA trace 与 UNIMPL

- 每次 `SendRequest` 记录：saId、saName、interface、method、调用者、
  耗时、结果（ok/default/unimpl）；P5-C 的本地 stub 按 id 分发
  （`hapsim_sa_dispatch_id`）走同一条 trace/日志路径，`via=local-stub`；
- `--trace-sa[=FILE]` 退出时写 TSV + 汇总报告；
- `HAPSIM-UNIMPL` 日志行由 native 层统一格式；
- `capabilities --json` 输出每个 SA 的 `hand-written|empty` 与已实现方法数。

### 7.6 Bundle 管理与安装

**P4-A 现状（2026-12-22）**：HAP **预检**已实现（`hapsim-hap`，见 §5
Step 1）：`hapsim <hap>` 与 `run <bundle> --hap FILE` 用 vendored
`zip` crate 读取 ZIP 的
`module.json`/`config.json`，校验元数据后以
`HAPSIM-HAP-PREFLIGHT-OK` 结束。

**P4-B 第 1 轮现状（2026-12-22）**：真实 `run --hap` 的**安装**已实现
（`hapsim-install`，见 §5 Step 2 与 7.6.3）：版本名门禁、解压树、
`bundle.json`、`base.hap`、原子换入/回滚与实例锁检查。engine 仍不读
HAP，`Bootstrap.main(args)`/`started`、AppRunner 与 ABI/API/签名门禁仍
未实现。`--dry-run`/`--config-only` 与 `--hap` 同用只预检。以下未标注
“已实现”的部分为 P4-B 第 2 轮及以后的设计目标。

#### 7.6.1 输入格式

- `.hap`（单个 module）
- `.app`/多 HAP 目录（entry + feature）
- 未来支持 `.har`/`.hsp`（共享包）——先标记为 unsupported。

#### 7.6.2 解析

`module.json5`（JSON5）关键字段：

```json5
{
  "app": {
    "bundleName": "com.example.app",
    "vendor": "example",
    "versionCode": 1000000,
    "versionName": "1.0.0",
    "minAPIVersion": 12,
    "targetAPIVersion": 26,
    "apiReleaseType": "Release"
  },
  "module": {
    "name": "entry",
    "type": "entry",
    "deviceTypes": ["phone", "tablet", "2in1"],
    "mainElement": "EntryAbility",
    "srcEntry": "./ets/entryability/EntryAbility.ets",
    "pages": "$profile:main_pages",
    "abilities": [{
      "name": "EntryAbility",
      "srcEntry": "./ets/entryability/EntryAbility.ets",
      "exported": true,
      "skills": [{ "actions": ["action.system.home"], "entities": ["entity.system.home"] }]
    }],
    "requestPermissions": [{ "name": "ohos.permission.INTERNET" }]
  }
}
```

#### 7.6.3 安装

**P4-B 第 1 轮已实现**（`hapsim-install`，owner 2026-12-22 裁决）：

```
<data-root>/data/bundles/<bundleName>/<versionName>/
├── base.hap                 # 原始归档，0600
├── bundle.json              # schemaVersion 1，0600
└── <HAP 的全部文件条目>      # 解压到版本根，0600；目录 0700
```

`<versionName>` 来自 `app.versionName`（缺失 → `install-version-missing`；
不是单一安全路径组件 → `install-version-invalid`）。目录名不再使用
`<module>-<sha8>`。`bundle.json` 当前字段：`schemaVersion`（1）、
`bundleName`、`versionName`、`versionCode`（缺失为 null）、`moduleName`、
`moduleType`、`abilities`、`mainAbility`、`hapSha256`（原始归档摘要）、
`entryCount`（写出的文件条目数）。安装先在同文件系统的
`.tmp-<version>-<pid>-<n>` 构建整棵树再 `rename`；已有版本先改名为
`.old-<version>-<pid>-<n>`，新树激活后删除，激活失败则改回
（`install-atomic` 报告失败状态）。`install-io` 覆盖创建/写入/权限失败，
`install-locked` 覆盖实例锁被其它进程持有。若新树已激活但删除旧树失败，
返回 `install-atomic`：新版本保持 active，错误文本给出残留的 `.old-*`
路径，且不打印 `HAPSIM-BUNDLE-INSTALLED`；重试幂等。安装只写
`data/bundles`，不写 `data/app`、`data/storage`、`data/param`。

已知边界（诚实限制）：

- 安装锁是**实例级**的：两个不同实例名并发安装同一 bundle 到同一 data
  root 会竞争；最后写入者胜，失败的一方可能报 `install-atomic` 并留下
  `.old-*` 残留树。
- 归档内重复条目名时后一个覆盖前一个；两个条目都计入 `entryCount`。
- HAP 自身含顶层 `bundle.json` 或 `base.hap` 时以 `install-io` 拒绝
  （清单与原始归档副本不会被覆盖）。
- `ensure_bundle_dir` 接受已存在的 `data/bundles/<bundle>` 且不做符号
  链接检查；前提是 data root 可写，同用户访问不在当前信任边界内。

以下仍属 P4-B 第 2 轮及以后目标：

```
data/app/<bundle>-<sha8>/lib/x86_64/*.so
```

`bundle.json` 的后续扩展字段：extension、targetAPIVersion、deviceTypes、
permissions、installTime、signatureDigest。签名与 ABI/API 门禁见 7.6.4。

#### 7.6.4 兼容性门禁

- `deviceTypes` 与 profile 的 deviceType 不匹配 → exit 2，给允许值；
- `minAPIVersion` > SDK API → exit 2；
- ABI：HAP 只含 `arm64-v8a` 且宿主 x86_64 → exit 2，
  提示构建 x86_64 HAP / 使用 `libs/x86_64`；
- `module.type` 非 entry 且无 entry → exit 2；
- `mainElement` 不存在于 `abilities` → exit 2；
- 签名：当前不校验，P4 前 `--verify-signature` 直接拒绝（exit 2，
  `HAPSIM-UNIMPL hap-signature`）；实现后默认不强制，仅在显式
  `--verify-signature` 时调用 `hap-sign-tool` 或内置校验。
- 元数据白名单：`bundleName`/`module.name`/`ability.name` 必须通过
  `hapsim_plan::hap_meta::validate_metadata`（§5 Step 3）。

### 7.7 窗口 / ArkUI / Inspector

#### 7.7.1 窗口模型

`WindowHost` 维护：

```ts
interface DisplayInfo {
  id: number;
  width: number; height: number;        // px
  densityDpi: number;
  refreshRate: number;
  rotation: 0 | 90 | 180 | 270;
  locale: string;
  colorMode: 'light' | 'dark';
  fontScale: number;
  statusBarHeight: number;
  navigationBarHeight: number;
}

interface WindowState {
  id: number;
  bundleName: string;
  abilityName: string;
  bounds: Rect;
  visible: boolean;
  focused: boolean;
  systemBars: boolean;
}
```

与 ArkUI/RenderService 的对接：
- 创建 host `RSurface`/`Window`；
- `windowStage.loadContent(page)` 后，ArkUI 的 root node 挂到 surface；
- presenter 每帧读取 surface 并呈现；
- `--headless` 时仍渲染到离屏 surface，截图可用。

#### 7.7.2 Inspector

`Inspector.dumpTree()` 输出：

```json
{
  "schemaVersion": 1,
  "display": { "width": 1080, "height": 2400, "densityDpi": 420, "rotation": 0 },
  "windows": [{
    "id": 1,
    "bundleName": "com.example.app",
    "abilityName": "EntryAbility",
    "bounds": { "left": 0, "top": 0, "right": 1080, "bottom": 2400 },
    "focused": true,
    "nodes": [{
      "id": "node-1",
      "type": "Button",
      "resourceId": "submit_button",
      "text": "Submit",
      "description": "",
      "bounds": { "left": 100, "top": 200, "right": 500, "bottom": 300 },
      "visible": true,
      "enabled": true,
      "clickable": true,
      "focused": false,
      "checked": false,
      "selected": false,
      "password": false,
      "children": []
    }]
  }]
}
```

实现路径优先级：
1. ArkUI Inspector/ace_engine 的调试接口（若可用）；
2. 从 root node 遍历 `FrameNode`，读取 layout/props；
3. 可选接入 OpenHarmony `uitest` 的 `dumpLayout` 作为兼容后端。

#### 7.7.3 截图

- 从 RenderService/PixelMap 读回 BGRA；
- 编码 PNG（Rust 侧或 native 侧）；
- `screenshot -` 写 stdout；
- headless 下仍可用。

### 7.8 输入与 IME

- 触摸：tap/swipe/down/move/up/cancel/scroll/pinch；
- 按键：BACK/HOME（模拟）、DPAD、ENTER、DEL、字母数字、组合键；
- 文本：宿主 IME `commitText`、`setComposingText`、`finishComposingText`、
  `deleteSurroundingText`；
- 输入注入路径：
  `presenter`（SDL2）或 `ControlServer` →
  `InputHost` → `WindowManager`/`MultimodalInput` 本地代理 → ArkUI。
- `input state`/`input ime` 返回 JSON，供 agent grounding。

### 7.9 媒体 / 网络 / Web

- **音频**：`AudioHost` 基于宿主 SDL2/ALSA/PulseAudio；支持 `auto|host|null`；
  先实现 PCM 输出与音频焦点，编解码后置。
- **网络**：`NetHost` 直接使用宿主 socket；`@ohos.net.http`/`socket` 走宿主；
  `netmanager` SA 返回宿主网卡信息；不做 NAT/虚拟网卡。
- **Web**：`ArkWeb`（Chromium）作为可选 pack（类似 `webview.apk`）；
  默认 `--no-webview` 可用；提供 `WebHost` 适配层；
  单进程、`--jitless` 等参数按需注入。
- **相机/电话/NFC/蓝牙/UWB**：默认 `none`/空壳；capabilities 明确标记 unsupported。

### 7.10 参数系统

`ParamStore`：

- 加载顺序（后写覆盖先写）：`system.para` → `hapsim.para`（这两个是
  conf 里的两个 `param_file`，按 conf 顺序）→ `launcher.conf` 的
  `param` → `persist.para`。P1–P3 的 engine 已按此顺序合并；
- `persist.para` 不是无条件最高：**保留键按命名空间只读**（owner 决策）：
  - `ro.*`：所有键只读；
  - `const.*`：除 `const.product.model` 与 `const.product.devicetype`
    外全部只读，包括 `const.hapsim.instance`、`const.ohos.apiversion`
    及其余派生 `const.*`。
  persist 层遇到保留键时忽略该行，并向 stderr 打印
  `engine: warning: reserved param <key> ignored ...`（warning 命名具体
  键）；非 `const.*` 的用户键与上述两个 product 键仍可覆盖；
- `persist.para` 只保存**用户显式设置过**的键，合并结果与派生值绝不回写；
  全新实例没有该文件。这样用户覆盖不会被下一次启动的派生值冲掉；
  engine 只读该文件，不创建、不写入；启动时会把它在 `data/param` 下看到
  的常规文件（含 `persist.para`）收敛为 0600，但不会替用户创建文件
  （见 §18.1 第 7 项；owner 2026-12-22 批准，既定行为）；
- `engine --check` 不建实例、不写任何文件，把合并表以
  `HAPSIM-ENGINE-PARAM key=value` 打到 stderr，用于验证层序；
- `ro.*` 只读语义在 persist 层已实现（见上）；运行期写入失败/忽略与
  监听（`@ohos.systemParameter`/`param`）仍是目标能力；
- 派生：
  - `const.product.devicetype`（profile）
  - `const.product.model`（profile）
  - `const.ohos.apiversion`（SDK）
  - `const.product.cpu.abilist=x86_64`
  - `const.hapsim.*`（实例、显示、locale、colorMode、fontScale、sensors、location）
- 与 apksim 一样刻意声明“不是模拟器”：
  - `const.hapsim=1`
  - 不伪造 `const.product.devicetype=emulator`。

### 7.11 控制面

协议与 apksim 同构：

```
请求：  <command> [args...]\n
响应：  OK <payload>\n              或
        ERR <message>\n

`payload` 为单行 JSON（不嵌入换行），与 apksim 的控制协议一致；
不做长度前缀，避免同一工具链出现两套 framing。
```

命令集：

```
ping
help
dump-views                  JSON ArkUI 树
windows                     JSON 窗口状态
window                      宿主窗口信息
layers / vsync / gpu        合成/vsync/GPU 计数
back
screenshot [FILE|-]
input tap|swipe|down|move|up|cancel|scroll|pinch|key|keydown|keyup|text|compose|finish-compose|delete|ime|state
rotate 0|90|180|270|left|right
resize W H
display
night on|off|auto
sensor list|get|set NAME VALUE
location set LAT LON | route FILE | clear
am start|broadcast|force-stop|instrument
dumpsys ability|window|bundle|param|power|connectivity|notification|audio|...
logcat [-s] [-t N] [-f] [TAG:P]
capabilities                JSON 能力边界
quit
```

执行模型：
- 命令在 ArkUI/UI 线程执行（`onUiThread`），保证视图状态一致；
- 默认 UI 超时 5 s，超时返回 ERR；
- 输出统一 UTF-8；JSON 文档顶层带 `schemaVersion`（当前为 `1`），但字段
  集合不承诺跨版本稳定，字段契约以代码与文档为准（§9.4）。

**P1–P3 现状**：上面的协议与命令集尚未实现。engine 只对
`control.sock` 只执行 `bind`（0600），为将来的 P7 控制循环占位；
P1–P3 **不调用 `listen`、没有 accept、没有 command loop**，也不分发任何
命令。实例存活判定完全靠 `.lock` 的 `flock`（非阻塞探测），与这个 socket
无关。
`hapsim ctl` 等子命令不存在，因此控制面在 P1–P3 不可用，`ctl quit`
也不是可用的退出路径（§7.13 的 exit 0 行据此标注）。

### 7.12 HDC 兼容端点

目标：让现有 `hdc` 客户端和脚本尽量零改造。

阶段 1（P9）：
- `hapsim hdc` 子命令，提供 `list targets`、`install`、`file send/recv`、
  `shell`、`hilog`；
- 内部复用 control.sock 与 CLI。

阶段 2（P10）：
- 基于 OpenHarmony `developtools/hdc` 的 host 构建，或 Rust 实现 hdc 传输协议，
  监听 TCP 端口，注册为 `hapsim-<port>`；
- 支持 `hdc shell aa start -a EntryAbility -b com.example.app`、
  `hdc shell uitest dumpLayout -p /data/local/tmp/tree.json`、
  `hdc install app.hap`；
- 沙箱路径：`/data/local/tmp`、`/sdcard`。

### 7.13 事件与退出码

事件前缀：`HAPSIM-RUN `，`key=value` 形式。**默认发到 stdout**；
`--json` 时 engine 事件与所有诊断改发 **stderr**，stdout 只留一个 JSON
文档。CLI 按字节逐行读取 engine stdout（`read_until(b'\n')`），每行单独
做 lossy UTF-8 解码：**每个事件行都会送达**，非法字节替换为 U+FFFD，
不会因一个坏字节丢掉后续事件；engine 未以换行结束最后一行时，tee 补一个
换行。

首批事件（P4+ 目标）：

```
HAPSIM-RUN bound bundle= process= pid= uid=
HAPSIM-RUN ability-launched bundle= module= ability=
HAPSIM-RUN ability-resumed bundle= ability= launch_ms=
HAPSIM-RUN ability-paused / stopped / destroyed
HAPSIM-RUN page-idle ability= state= idle_ms=
HAPSIM-RUN window-first-frame width= height= frame_ms=
HAPSIM-RUN window-closed how=
HAPSIM-RUN want-start bundle= ability= params=
HAPSIM-RUN want-result resultCode= 
HAPSIM-RUN common-event-publish action=
HAPSIM-RUN common-event-receive action=
HAPSIM-RUN service-connect component=
HAPSIM-RUN notification-posted bundle= id=
HAPSIM-RUN permission-request bundle= permission=
HAPSIM-RUN clipboard-set source=
HAPSIM-RUN open-url opener= url=
HAPSIM-RUN config-changed width= density= locale= colorMode=
HAPSIM-RUN uimode-changed colorMode=
HAPSIM-RUN renderer=gpu|software   （P1–P3 只会有 software；gpu 未实现）
HAPSIM-RUN webview=available|unavailable
HAPSIM-RUN crash thread= type=
HAPSIM-RUN timeout seconds=
HAPSIM-RUN exit status= instance= conf= runtime= appStarted= bootstrapOnly= [reason=]
```

退出码：

| 码 | 语义 |
|---:|---|
| 0 | 正常结束/窗口关闭/`ctl quit`（P1–P3 控制面不可用，`ctl quit` 不是可用路径）；**`exitCode=0` 也可能与 `runtime=unknown` 并存，那不是失败也不是干净成功的证明，见 §18.1 第 9 项**。P1–P3 的 `reason=bootstrap-unverified` 同样是 exit 0：只表示进程正常结束，bootstrap 成功未经证实（§7.13） |
| 1 | 应用崩溃（未捕获异常或致命信号） |
| 2 | 无法启动（坏 HAP/坏 ABI（host 运行时初始化失败见 3）/API/无入口/安装失败/坏参数/无显示；host 构建无运行时也走这里） |
| 3 | ArkTS 运行时初始化失败（panda::JSNApi）（缺 JSNApi 符号、`CreateJSVM` 失败）；是 **2 的诊断子码**，agent 一律按“无法启动”处理 |
| 124 | `--timeout` 到期 |

> O5 `record`/`replay` 是 CLI 子命令、不是 engine 路径：退出码见 §19
> 「O5 录制/回放」的 0/1/2，**exit 3 不复用**（上表的 3 仍专指 ArkTS
> 运行时初始化失败），**record/replay 也不使用 124**：record 的
> `--timeout` 是**逐条设备命令**的超时，超时按现有分类归 1 或 2。

**终态状态（P1–P3 已实现）**：CLI 建一根私有管道并把写端作为 fd 3 交给
engine；engine 在**每条退出路径**（含 `hapsim_die`）向 fd 3 写且只写一行：

```
status runtime=<stub|arkvm|none> appStarted=<true|false> bootstrapOnly=<true|false> reason=<token>
```

CLI 优先读这一行（读到 EOF 后最多再等 500 ms）；没收到时才回退到扫描
stdout 里**以 `HAPSIM-ENGINE-` 开头的最后一行**，普通应用输出永远不被
扫描。`runtime` 只接受 `stub|arkvm|none`，布尔值只接受字面量
`true|false`；任何一项不合法，整行作废并返回 `runtime=unknown`
（`appStarted=false`、`bootstrapOnly=false`）。**`unknown` 表示 CLI 没有
拿到可信终态**（engine 在报告前死亡、被信号杀死、fd 3 未接通，或状态行
不合法），不是“没有运行时”。**`exitCode=0` 与 `runtime=unknown` 并存是
合法组合**（owner 2026-12-22 裁决）：退出码始终原样转发，不因状态矛盾
归一；`unknown` 只说明状态字段不可信，不表示运行失败。`runtime=unknown`
可与任意 `exitCode`（包括 0）并存；此时 `appStarted`/`bootstrapOnly`/
`failureReason` 都不可信，调用方不得据此推断应用已启动。`--timeout` 的
124 与被 SIGKILL/abort 终止的 engine 不执行 atexit，没有 fd 3 终态行；回退扫描通常也没有可解析
的 `HAPSIM-ENGINE-` 终态行，所以这些运行报告 `runtime=unknown`，CLI 也
不会为 124 合成 reason。`unknown` 还有第二个来源：engine stdout 存储触顶
（8 MiB）后，事件行仍会逐行 tee 送达，但 `engineStdout` 在触顶处停止
存储，**没有 fd 3** 的 engine 的回退解析因此看不到被丢弃的终态行，同样
报告 `runtime=unknown`（不只是 engine 早死才会出现）。

**`--fresh` 失败的状态行扩展（向后兼容）**：仅当 `--fresh` 有子树未完全
删除时，status 行在 `reason=fresh-partial` 之后追加三个可选键：

```
status runtime=none appStarted=false bootstrapOnly=false reason=fresh-partial \
  freshDeleted=data/app,data/storage freshRemaining=cache \
  freshDetail=cache:permission-denied
```

- 值以逗号分隔、不含空格（状态行仍按空白切分 token）；`-` 表示空清单。
  子树名固定为 `data/app|data/storage|cache`；CLI 拒绝集合外的名字、
  重复项以及同时出现在两边的子树，防止伪装行把任意字符串注入 JSON。
- 判定口径是**文件系统事实**，不是顶层 errno：engine 在尝试后重新
  `lstat`，只有整棵子树确认不存在才进 `freshDeleted`；部分删除（哪怕只剩
  空目录）一律进 `freshRemaining`。
- `freshDetail` 是 `name:errno-token`（`strerror` 转小写、非字母数字变
  `-`，如 `permission-denied`）；它只做诊断，完整失败路径与 errno 文本由
  engine 写 **stderr**（`engine: fresh-partial: remaining <name>: <path>
  (<reason>)`）。
- **成功路径不追加任何键**：原有状态行逐字节不变，成功运行的 JSON 文档也
  不变。
- 兼容规则：消费者的 `key=value` 解析器**必须忽略未知键**。旧 CLI 读扩展
  行仍得到 `reason=fresh-partial`（其余键忽略）；新 CLI 读旧 engine 的行
  则没有清单信息，此时仍按 `fresh-partial` 报错，`deleted`/`remaining`
  为空数组并在 message 里注明 engine 未报告。`HAPSIM-ENGINE-START-FAILED`
  事件同样携带这三个键，供只读事件的消费者使用。

`--fresh` 失败的 `--json` 输出**不是** run 文档，而是与
`data-root-not-dedicated` 同形的错误文档：

```json
{"schemaVersion": 1, "error": {"code": "fresh-partial", "reason": "fresh-partial",
 "message": "fresh reset incomplete: deleted [data/app,data/storage] remaining [cache]; cache: permission-denied",
 "deleted": ["data/app", "data/storage"], "remaining": ["cache"]}}
```

退出码如实转发 engine 的 2。文本模式下 stdout 先发
`HAPSIM-RUN exit status=2 ... reason=fresh-partial`，stderr 有一行
`hapsim: fresh reset incomplete: deleted [...] remaining [...]`（含每个
未删子树的 errno token）。

进入 runtime/bootstrap 之后：进程正常结束只发 `HAPSIM-ENGINE-READY ...
runtime=<...> appStarted=<...> bootstrapOnly=<...>`，不发 START-FAILED。
READY 只表示引擎走到了这一步；**bootstrap 是否成功要看后续的
`HAPSIM-BOOTSTRAP-OK` 与 fd 3 的 `reason=ok`**。缺 `pending` 的降级运行
同样发 READY，但不发 `HAPSIM-BOOTSTRAP-OK`，fd 3 为
`reason=bootstrap-unverified`（exit 0）。
**每条致命路径都会发 `HAPSIM-ENGINE-START-FAILED ... reason=<token>`**，
包括 runtime 之前的 `hapsim_die`/conf/usage 错误（它们经 launcher 的 fail
hook 走同一个出口），并且不会发 READY。`appStarted`/`bootstrapOnly` 是
**事实而非模式常量**：

| appStarted | bootstrapOnly | 含义 |
|---|---|---|
| false | false | 什么都没启动：conf/usage/lock/socket 错误、abc 预检失败、`bootstrap-entry-missing`、host stub |
| false | true | 只跑了 bootstrap：P1–P3 的 `reason=ok`（已验证成功）或 `reason=bootstrap-unverified`（缺 `pending`，显式降级），以及 P4 成功跑完 `main`；`main(args)` 调用期未捕获异常且导出仍可解析为 exit 1（模块顶层 throw 归 `bootstrap-entry-missing`，见下行） |
| true | false | 应用真正启动（P4+） |
| true | true | 矛盾；CLI 归一化为 `runtime=unknown`、两个布尔均 false |

`bootstrapOnly` 只有在 bootstrap **实际开始执行**时才置 true；任何
bootstrap 之前的失败都报 false。因此 P4 成功跑完 `main` 时是
`appStarted=false bootstrapOnly=true`（`reason=ok`），缺 `pending` 的
降级成功同样如此，只是 `reason=bootstrap-unverified`；而 `abc-missing`、
`abc-invalid`、`runtime-lib`、`symbols`、`jsvm-create`、
`bootstrap-entry-missing` 等启动前失败是
`appStarted=false bootstrapOnly=false`。CLI 收到的状态行若同时给出
`appStarted=true` 与 `bootstrapOnly=true`，按上表归一化，不回显矛盾值。

reason token（fd 3 `status` 行与 START-FAILED 共用；除注明 P4 的项外，
P1–P3 已实现）：

| token | exit | 触发 |
|---|---:|---|
| `usage-error` | 2 | engine argv 用法错误/未知选项 |
| `config-error` | 2 | conf 解析/缺键/变量错误、实例名非法、`instance` 在 conf 里重复（`main` 的 `conf_count(&conf, "instance") > 1` 检查）、`--instance`/`--bundle` 不匹配 |
| `conf-line-too-long` | 2 | **P6-F**：`launcher.conf` 某行内容（不含 CR/LF）超过 64 KiB；不截断 |
| `conf-too-large` | 2 | **P6-F**：`launcher.conf` 超过 1 MiB（先 `fstat`；有行终止符的非规则流由字节计数兜底，无终止符流不受此约） |
| `conf-too-many-keys` | 2 | **P6-F**：`launcher.conf` 解析条目（键行 + 续行）超过 1024 |
| `param-line-too-long` | 2 | **P6-F**：`param_file`/`persist.para` 某行内容超过 64 KiB |
| `param-too-large` | 2 | **P6-F**：`param_file`/`persist.para` 超过 1 MiB（先 `fstat`；有行终止符的非规则流由字节计数兜底，无终止符流不受此约） |
| `param-too-many-lines` | 2 | **P6-F**：`param_file`/`persist.para` 超过 4096 行 |
| `data-root-not-dedicated` | 2 | `--data-root` 不是专用目录（CLI，在任何 mkdir/chmod/写文件之前；见 §18.1 第 14 项）；engine 的纵深防御也用它拒绝被符号链接替换的 `instance_root`/实例目录 |
| `fresh-partial` | 2 | `--fresh` 有子树未完全删除：逐个报告 `freshDeleted`/`freshRemaining`，不建目录树、不启动 bootstrap（§18.1 第 15 项）；成功路径不产生该 token |
| `world-writable-file` | 2 | 回退推导的最终 exec 目标（`<host>/bin/hapsim_engine`）`mode & 0022 != 0`：CLI 在 spawn 前拒绝，不 exec；stderr 打印路径与 mode 证据（§18.1 第 17 项）。显式 `--engine`/`$HAPSIM_ENGINE` 豁免 |
| `engine-not-regular` | 2 | 同一目标是符号链接或非规则文件（目录/FIFO/socket/设备）：fail-closed，不 exec（§18.1 第 17 项） |
| `instance-locked` | 2 | 实例 `.lock` 的 flock 已被占用 |
| `socket-error` | 2 | `control.sock` 路径过长、unlink/socket/bind 失败 |
| `abc-missing` | 2 | `classpath_abc` 不存在或不可读 |
| `abc-invalid` | 2 | `classpath_abc` 不是 panda abc |
| `runtime-lib` | 2 | `dlopen(ark_lib)` 失败 |
| `symbols` | 3 | ArkVM 缺 JSNApi 符号。**P4 起**（`native/runtime-shim`）必需 8 个：`CreateJSVM`、`ExecuteModuleBufferSecure`、`GetExportObjectFromOhmUrl`、`JSValueRef::IsFunction`、`StringRef::NewFromUtf8`、`ArrayRef::New`、`ArrayRef::SetValueAt`、`FunctionRef::Call`；缺任一即 exit 3。可选 5 个：`HasPendingException`、`EnableUserUncaughtErrorHandler`、`PrintExceptionInfo`、`GetAndClearUncaughtException`、`DestroyJSVM`，缺任一都在 stderr 发 `HAPSIM-WARN bootstrap-symbol-missing symbol=<name> <consequence>`（每个符号一行），不写 stdout。**可选 ≠ 可以假绿**：`ExecuteModuleBufferSecure` 返回的 bool 只表示 executor 是否报告失败，不能替代 `HasPendingException` 判定未捕获异常，也不提供异常详情。因此 `pending` 缺失时引擎无法证明 bootstrap 成功：即使调用正常返回，也不打印 `HAPSIM-BOOTSTRAP-OK`、不写 `reason=ok`，改报 `bootstrap-unverified`（见下行；exit 0）。`enable`（只注册用户未捕获错误处理器）、`print_ex`/`clear_ex`（只影响失败后的详情与清理）、`destroy`（只影响清理）缺失不改变成功判定，只保留 WARN |
| `bootstrap-unverified` | 0 | bootstrap 已执行但成功不可证明：`pending`（`HasPendingException`）缺失，引擎不能排除未捕获异常。stdout 仍有 `HAPSIM-ENGINE-READY`，但**没有** `HAPSIM-BOOTSTRAP-OK`；fd 3 终态为 `appStarted=false bootstrapOnly=true reason=bootstrap-unverified`。**exit 0 只表示进程正常结束，不表示 bootstrap 成功**；CLI 把它带进 `failureReason`（非 `ok`/`config-check`），agent 必须读该字段 |
| `jsvm-create` | 3 | `CreateJSVM` 返回空 |
| `bootstrap-failed` | 1 | `main(args)` 调用期未捕获异常且导出仍可解析（P4 起；模块顶层 throw 归 `bootstrap-entry-missing`，见下行） |
| `bootstrap-entry-missing` | 2 | **P4 起**：`main_module`/`main_function` 指向的模块或导出不存在，或导出不是函数；`bootstrapOnly=false`。P1–P3 与 P4 走同一入口；正常 P3 conf 有有效入口，因此正常验收不会产生该 token（entry-missing 由 fake VM 验收）。**真镜像限制**：`GetExportObjectFromOhmUrl` 对缺失具名导出会回退到默认/首个导出（实测 `main_function=main` 缺失时执行了 `other` 并报 `reason=ok`），所以该 token 只能由 fake VM 验收，`p3.sh` 只验证正常入口。**模块求值失败**（顶层 throw：Execute false + pending + 导出不可解析）与缺 record 在现有符号上不可区分，按先解析入口的优先级同样归此 token（exit 2、`bootstrapOnly=false`）；只有导出仍可解析而 Execute 返回失败才是 `bootstrap-failed` |
| `etsstdlib-unloadable` | 2 | **P5-D**：`--with-etsstdlib` 打开时，镜像 `/system/etc/etsstdlib.abc` 是 ArkTS static 1.2（`0x07000100`），1.1 运行时拒绝。engine 先读 panda 头再失败关闭，不把 1.2 文件交给 libpandafile（后者会 abort）；默认关闭的路径不产生该 token（§18.1 第 22 项） |
| `arkui-page-missing` | 2 | **P5-D0**：`--with-arkui` 的页面 abc 不存在/不可读（`arkui_page_abc`）；页面不执行，无 `PAGE-OK` |
| `arkui-page-invalid` | 2 | **P5-D0**：页面配置或 manifest 不可用：entry 预检的 `reason=page-invalid` 带 `detail=manifest-missing`（路径为空/不可读）或 `manifest-parse`（无可解析行）；两者 exit 2、绝不执行 |
| `arkui-page-entry-missing` | 2 | **P5-D0**：页面 entry 不在构建期 `LOCAL_EXPORT` manifest 里，或 manifest 与 abc 字符串表交叉核对不一致；manifest 是唯一导出真相源，不按字符串表猜测 |
| `arkui-page-failed` | 2 | **P5-D0**：页面执行期失败（例如 facade 缺页需要的全局导致 `ReferenceError`）或 D1 sink 调用失败；`appStarted=false`，失败不打印成功事件 |
| `runtime-stub` | 2 | host 构建无运行时 |
| `internal-error` | 2 | OOM、getcwd、mkdir/chmod/unlink/lstat/opendir/rmdir/truncate/write、意外 flock 等内部失败 |
| `frame-size-invalid` | 2 | **P5-D1**：`--frame-size`/conf `frame_size` 非法（非 `WxH`、任一边不在 `1..=4096`、`W*H > 2,097,152`）。CLI 与 launcher 各校验一次；launcher 输出 `HAPSIM-FRAME-FAIL reason=frame-size-invalid size=<raw> appStarted=false`，页面不执行（sink 侧的纵深防御分支带 `detail=size-out-of-range`） |
| `frame-sink-open-failed` | 2 | **P5-D1**：帧文件打开/写入失败。`detail` 是路径/打开类全集合：`empty-path`、`control-char-path`（路径含 LF 或 CR；实现只做这两个窄判据，ESC/TAB 等控制字符由事件行消毒层处理，不在路径层拒绝）、`parent-escape`（含 `..`）、`path-too-long`、`bad-basename`、`parent-unresolved`、`instance-unresolved`、`outside-instance`（realpath 不在实例目录内，含符号链接逃逸）、`exists`（已有文件且未 `--force`）、`open`、`chmod`、`write`、`close`。失败时已打开的文件被 unlink，成功路径才打印 `HAPSIM-FRAME-WRITE` |
| `raster-failed` | 2 | **P5-D1**：页面返回的 `draw` 串不可用（缺 `draw`、非字符串、超长、头/行解析失败、`size` 与请求尺寸不符、分配失败）。`detail` 全集：`null-argument`、`draw-symbol-missing`/`return-missing`/`draw-missing`/`draw-not-string`/`draw-pending`（runtime shim 在交给 sink 之前判）、`draw-too-large`、`draw-header`、`draw-line-too-long`、`draw-frame`、`draw-size`、`draw-bg`、`draw-oom`、`draw-too-many-prims`、`draw-rect`、`draw-rect-color`、`draw-rect-bounds`、`draw-text`、`draw-text-color`、`draw-text-size`、`draw-text-hex`、`draw-op`、`size-mismatch`、`raster-oom`、`unknown-format`、`header-too-long`、`write-oom`。页面不被当作成功，无 `PAGE-OK` |
| `png-encode-failed` | 2 | **P5-D1**：`--frame-format png` 编码后的**最终文件**（签名+IHDR+IDAT+IEND 全部 chunk）超过 2 MiB 上限（`HAPSIM_FRAME_MAX_PNG_BYTES`）；`detail` 为 `output-too-large` 或 `encode-oom`。失败发生在打开文件之前，不落盘 |
| `wm-without-frame` | 2 | **P5-D2**：conf 有 `wm_on = 1` 却没有 `frame_out`（CLI 侧 `--with-wm` 无 `--frame-out` 同样是参数错误）。launcher 打印 `HAPSIM-WM-FAIL reason=wm-without-frame appStarted=false` 并 exit 2，页面不执行；绝不静默退回无窗口路径 |
| `wm-create-failed` | 2 | **P5-D2**：窗口门面不可用。`detail`：`library-unavailable`（LD_LIBRARY_PATH 前缀里没有 `libwm.z.so` 或缺 `hapsim_wm_*` 符号；绝不回退到 D1 直写）、`null-config`、`window-name-invalid`、或 facade 的 `Window::Create` 返回空。事件 `HAPSIM-WM-FAIL reason=wm-create-failed detail=<d> appStarted=false`，无 `FRAME-WRITE`/`PAGE-OK` |
| `wm-show-failed` | 2 | **P5-D2**：本地 `Window::Show` 内的 D1 sink 失败（`detail` 即 §7.13 D1 的帧失败 detail 集合，如 `exists`/`outside-instance`/`write`）。事件 `HAPSIM-WM-FAIL reason=wm-show-failed detail=<d> appStarted=false`，之后仍 `Destroy` 清理；无 `FRAME-WRITE`/`PAGE-OK` |
| `surface-unavailable` | 2 | **P5-D2**：surface 是 D1 frame sink 句柄，不是 `RSSurfaceNode`。engine 未提供 sink 句柄（或 facade 拿不到 `HapsimFrameConfig`）时 fail-closed：`HAPSIM-WM-FAIL reason=surface-unavailable detail=sink-handle-missing appStarted=false`。`GetSurfaceNode()` 恒返回 null 并发 `HAPSIM-WM-SURFACE surface=none detail=rs-surface-not-provided`，绝不伪造 RS 对象；engine 路径正常不会触发（由 `wm_probe` 验收） |
| `wm-destroy-failed` | 2 | **P5-D2**：`Window::Destroy` 清理失败。当前本地实现不会产生（防御性类型化分支）；一旦出现仍然 exit 2、`appStarted=false` |
| `entry-abc-missing` | 2 | **P8-C**：`--entry-ohm` 要从 `--hap` 的 `ets/modules.abc` 提取记录 abc，但归档没有该成员（`hapsim run` 在写 conf 前失败，CLI 退出 2） |
| `entry-preload-missing` | 2 | **P8-C**：entry 模式的 facade 预载 abc 缺失/不可读（conf `entry_preload_abc` 为空或不存在）。engine 在 `runtime=none` 即失败，记录 abc 不执行 |
| `entry-preload-invalid` | 2 | **P8-C**：预载 abc 不是 panda abc（5 字节 magic 预检；不让 libpandafile abort） |
| `entry-preload-failed` | 1 | **P8-C**：预载脚本 `JSNApi::Execute` 返回失败或有未捕获异常（例如 facade 的 REQUIRED 自检抛错）。绝不继续执行记录 abc |
| `entry-record-missing` | 2 | **P8-C**：`@bundle:` ohm URL 在记录 abc 中解析不到（运行时 `Cannot find module ... which is application Entry Point`） |
| `entry-module-failed` | 1 | **P8-C**：记录 abc 求值失败（页面的 `ReferenceError` 等）或 `HasPendingException` 缺失而无法证明成功。`appStarted=false bootstrapOnly=false` |
| `entry-mocks-missing` | 2 | **P8-E**：`entry_mocks_abc` 缺失/不可读（launcher 预检或 shim 读取失败）；不执行 entry 记录 |
| `entry-mocks-invalid` | 2 | **P8-E**：`entry_mocks_abc` 不是 panda abc（5 字节 magic 预检） |
| `entry-mocks-failed` | 1 | **P8-E**：kit 注册或 mock 记录预执行失败（缺 JSNApi/helper 符号、bundle/module 非法、记录求值抛错）；entry 记录不执行 |
| `entry-chain-failed` | 1 | **P8-E**：entry 记录已执行，但 `__hapsimP8Step` 协议失败（缺步骤函数、非法回复、sibling 记录执行失败、类型化 event/nav 红、步数/导航上限）。`bootstrapOnly=false` |

**P8-C entry 模式**（`hapsim run --entry-ohm OHM --entry-preload-abc ABC --hap HAP`，
默认关闭）。这是 P8-B 真实 HAP 入口的产品化：不执行 bootstrap.js，而是
`CreateJSVM` → 可选 etsstdlib（entry 模式拒绝）→ `JSNApi::Execute` 预载
facade 脚本 → `ExecuteModuleBufferSecure(classpath=提取的 ets/modules.abc,
entry_ohm)`。**不要求也不调用 main 导出**：成功即“模块执行且无 pending”。
`classpath_abc` 由 `hapsim-run` 在实例目录下提取，`entry_ohm` 原样使用
（不做点转斜杠猜测）。成功事件是 `HAPSIM-ENTRY-OK`，fd 3 为
`reason=ok appStarted=false bootstrapOnly=false`；关闭时不写任何新 conf 键。

**P5-D/P5-D0 补充事件（不是 reason token）**。下面三个事件已由代码发射，
但不在上面的 reason 表或首批事件清单里；字段与触发如下（`path=` 均为
消毒后的单字段显示形式）：

| 事件 | 责任层 | 触发条件 | 退出/终态 |
|---|---|---|---|
| `HAPSIM-ETSSTDLIB-OK path=<display>` | `native/runtime-shim`（engine，stderr） | `etsstdlib_abc` 非空、panda 1.1 预检通过、`Execute` 返回 true 且无 pending | 继续 bootstrap；成功路径 exit 0、`appStarted=false bootstrapOnly=true`（`reason=ok` 或 `bootstrap-unverified`） |
| `HAPSIM-ETSSTDLIB-FAIL reason=<missing/not-panda/incompatible-version/execute-failed/missing-symbol> [format=0x…] [runtime=1.1] [symbol=Execute] [path=<display>]` | `native/runtime-shim`（engine，stderr） | 预检或 `Execute` 失败：文件不存在/不可读、非 panda、版本高字节非 0（1.1 运行时拒绝 static 1.2）、`Execute` 返回 false 或有 pending、`Execute` 符号缺失 | exit 2、fd 3 `reason=etsstdlib-unloadable`、`bootstrapOnly=false`；不打印 `HAPSIM-BOOTSTRAP-OK` |
| `HAPSIM-ARKUI-FAIL reason=<page-missing/page-invalid/page-entry-missing/page-unverified/page-failed/facade-init/unbalanced-pop/pop-mismatch/open-tree/empty-tree/sink-call> [detail=<d>] [path=…] [module=…] [entry=…] appStarted=false` | `native/engine/launcher.c`（入口预检）与 `native/runtime-shim`（页面执行）；`arkts/bootstrap/bootstrap.js`（bootstrap 内 facade/tree/sink） | `--with-arkui` 页面 abc 缺失/非法、entry 不在构建期 manifest、页面执行失败、facade 初始化或 sink 调用失败 | `page-*`（入口/页面执行）exit 2、fd 3 `reason=arkui-page-*`；`facade-init`/tree/`sink-call`（bootstrap 内）归 `bootstrap-failed` exit 1。均 `appStarted=false`，不发 `HAPSIM-ARKUI-PAGE-OK` |
| `HAPSIM-ENTRY-OK instance=… ohm=… abc=…` | `native/engine/launcher.c` | **P8-C** entry 模式记录 abc 执行成功且无 pending | exit 0，fd 3 `reason=ok appStarted=false bootstrapOnly=false`；不发 `HAPSIM-BOOTSTRAP-OK`（bootstrap 未运行）。`ohm` 字段按事件消毒规则显示（`&` 显示为 `_`），权威值在 conf |
| `HAPSIM-ENTRY-EXCEPTION name=<n> message="<m>"` | `native/runtime-shim`（engine，stderr） | **P8-C** entry 模式记录 abc 有未捕获异常；`message` 已消毒（控制字符替换、`"`→`'`） | 仅诊断；类型化裁决由返回码决定（`entry-record-missing` / `entry-module-failed`），gate 从 `message` 的 `X is not defined` 识别缺失全局 |
| `HAPSIM-P8-MOCKS-OK bundle=… module=… hilog=… router=… preexec=2 appStarted=false` | `native/runtime-shim`（engine，stdout） | **P8-E**：`SetBundleName` + `SetMockModuleList` 成功，两个 mock 记录已在同一 VM 预执行 | 继续 preload/entry；无文件映射、无符号拦截 |
| `HAPSIM-P8-MOCKS-FAIL reason=<symbols/register/preexec> [record=…] appStarted=false` | `native/runtime-shim`（engine，stdout） | **P8-E**：注册或预执行失败 | exit 2（missing/invalid）或 1（failed），不发 `HAPSIM-ENTRY-OK` |
| `HAPSIM-P8-CHAIN-OK steps=<calls> nav=<executed> appStarted=false` | `native/runtime-shim`（engine，stdout） | **P8-E**：`__hapsimP8Step` 返回 `done`，全部 sibling 记录执行成功 | 随后 launcher 发 `HAPSIM-ENTRY-OK`，exit 0 |
| `HAPSIM-P8-CHAIN-FAIL reason=<token> [step=<n>] [ohm=…] appStarted=false` | `native/runtime-shim`（engine，stdout） | **P8-E**：链协议失败（`step-missing`/`step-threw`/`step-reply`/`step-reply-invalid`/`nav-ohm`/`nav-limit`/`nav-record-failed`/`nav-missing`/`scroll-target-missing`/`event-failed`） | exit 1、fd 3 `reason=entry-chain-failed` |
| `HAPSIM-P8-CHAIN-EVENT-MISSING step=<n> appStarted=false` | `native/runtime-shim`（engine，stdout） | **P8-E**：注入的 tap 目标 elmtId 没有编译 handler | 类型化红，exit 1 |
| `HAPSIM-P8-CHAIN-EVENT-IMPORT-MISSING step=<n> appStarted=false` | `native/runtime-shim`（engine，stdout） | **P8-E**：handler 调用时 kit mock 未注册（模块求值标记缺失） | 类型化红，exit 1 |

**P5-D1 软件帧 sink 契约**（`--frame-out`，默认关闭；完整说明见
§18.1 第 24 项）：绘制数据由页面 `arkuiRender()` 在 flush 结果里以
`draw` 字符串返回（ArkTS 运行时无 fs，写盘只在 C 侧），格式

```
HAPSIMDRAW 1
frame=N
size=WxH
bg=RRGGBBAA
rect <x> <y> <w> <h> <RRGGBBAA>
text <x> <y> <px> <RRGGBBAA> <utf8-hex>
```

`native/framesink` 解析后按 CPU 光栅（实色矩形 + 8×8 ASCII 点阵字体；
非 ASCII 发 `HAPSIM-WARN frame-text-non-ascii codepoint=U+XXXX` 并画占位
块），写 RGBA8（明文头 `HAPSIMFRAME 1`/`format=rgba8`/`width`/`height`/
`stride`/`frame`/`ENDHDR`）、PAM（`P7` RGB_ALPHA）或 PNG（引擎侧
stored deflate，无新增依赖）。成功事件

```
HAPSIM-FRAME-WRITE path=<abs> w=<W> h=<H> format=<rgba8|pam|png> frame=<N> hash=<sha256> appStarted=false
```

`frame` 与同次 `HAPSIM-FRAME-SINK-CALL` 相同，`hash` 是整个文件的
SHA-256（两处可验）。`path=` 是**消毒后的展示形式**：与 bootstrap 的
`sanitizeToken` 同一规则（去掉 C0/C1 控制字符，含 CR/LF/ESC/TAB/BS，与
U+2028/U+2029；其余安全集 `[A-Za-z0-9._:@/+\-]` 之外的 code unit 替换为
`_`；截到 64 个 UTF-16 code unit 后加 `...`），因此空格/`=`/引号不能向
同一行再添 `appStarted=`/`hash=` 字段，消费方按空格分隔的**单字段**读取。
该消毒函数要求输出缓冲 `cap >= 4`（截断标记 `...` 加 NUL）。`cap == 0`
时不写任何字节（缓冲保持调用方原值）；`1 <= cap < 4` 时只写
`out[0] = '\0'`（空串），绝不越界。该小 cap 分支由
`tools/sanitize-event-path-asan/` 的精确尺寸 malloc + ASAN 驱动验证，
但**不进门禁**（runtime_shim 无测试目录，唯一调用点固定 `cap = 80`），
不要把该工具的存在当成门禁覆盖。`HAPSIM-FRAME-FAIL` 的 `path=` 同样消毒。

**P6-E 补充（2026-12-24）：诊断与 param 回显的单行投影**。上面的
`sanitizeToken` 规则（安全集外一律换 `_`）不适合 `engine: param` /
`HAPSIM-ENGINE-PARAM`，因为合法的 param 值含空格（`Persisted Model`），
换 `_` 会破坏已裁输出。引擎改用一个更窄的 `hapsim_line_safe_copy`：只去掉
Unicode 行终止符（LF/CR/VT/FF/FS/GS/RS/NEL/LS/PS），保留空格、`=`、引号与
非法 UTF-8 字节。`launcher.c` 的所有 stderr 诊断经 `note()` 先格式化再投影；
`conf.c` 的 `die_v` 与 `conf_print` 同样投影。这样手改 conf 的键/值或恶意
engine argv 里的 LF/CR 都不能提前结束一行、伪造 `HAPSIM-*` 事件；正常输入的
输出逐字节不变（`native/engine/selftest.sh`、off 路径 golden 仍绿）。权威值
仍是 conf/realpath/合并表原文，事件行只承担展示。`HAPSIM-ENGINE-PARAM` 是
原始校验通道（值可含空格），不是按空格分字段的状态行；状态结论只看
`HAPSIM-ENGINE-START-FAILED`/`HAPSIM-ENGINE-CONFIG-OK`。

**P6-F（2026-12-24）：conf/param/argv 解析上限**。P6-E 复核留下的“conf 无
行/键/数量上限”空项已补：`native/engine/conf.h` 集中定义
`HAPSIM_CONF_MAX_*`/`HAPSIM_PARAM_MAX_*`，`conf.c` 与 `launcher.c` 在解析前
（`fstat`）和解析中（字节/行/条目计数）执行，超限走 `hapsim_die_reason`
（`conf-*`/`param-*` token）exit 2，经既有 `die_v` 投影，不截断不忽略。
CLI 侧在 `collect_utf8_args` 统一检查单元素 ≤64 KiB（`--key=value` 计整体），
发生在 dispatch 之前。数值、依据与两侧用例见上方 P6-E“解析上限”表。
实际生成的 conf 仍逐字节不变（off 路径 golden），模拟器路径零改动。

真实落盘路径以 conf 的 `frame_out` 与 realpath 后的目标为准，事件行不承担
路径权威。文件
`O_WRONLY|O_CREAT|O_CLOEXEC|O_NOFOLLOW`、0600；
默认 `O_EXCL` 拒绝覆盖，`--frame-force` 才 `O_TRUNC`；输出路径按 realpath
必须位于实例目录内。四种失败 token 见上表，CLI 侧尺寸/格式非法是
参数错误（exit 2），`--frame-out` 无 `--with-arkui` 同理。成功与失败都
保持 `appStarted=false`。

`--data-root` 被拒时是 CLI 的参数错误，不是 engine 事件：exit 2，stderr
一行 `hapsim: data root <DIR> is not a dedicated hapsim directory: <detail>`；
`--json` 时 stdout 仍是单个文档，`error` 对象同时带 `code` 与 `reason`
（同为 `data-root-not-dedicated`）、`message` 和 `path`：

```json
{"schemaVersion": 1, "error": {"code": "data-root-not-dedicated",
 "message": "data root /srv/shared is not a dedicated hapsim directory: ...",
 "path": "/srv/shared", "reason": "data-root-not-dedicated"}}
```

拒绝路径**零副作用**：不创建 `run/` 或实例目录、不 chmod、不写
`launcher.conf`，也不跟随 `--data-root` 符号链接做任何写入。

engine 目标拒绝（`world-writable-file`/`engine-not-regular`）发生在
**`execute` 入口、任何写入之前**，且**只在 `Mode::Launch` 时**判定：
早于 `ensure_dedicated_data_root`、`ensure_private_dir` 与 conf 生成，因此
拒绝路径**零写入**——data root（原本不存在时）、`run/`、实例目录与
`launcher.conf` 都不会被创建，也不 exec、不产生 engine 事件。
`--config-only`/`--dry-run` 不 exec，因此不检查 engine 文件 mode，也不会
因一个 0777 的回退 engine 而失败。拒绝时 stderr 一行
`hapsim: engine target <path> cannot be executed: <detail> (reason=<token>)`，
`--json` 的 `error` 对象带 `code`/`reason`（同为该 token）、`message` 与
`path`。

HAP 预检拒绝（`hap-*`）也发生在任何写入或 exec 之前，且**早于**
profile 解析、plan、data root 检查与 engine 文件检查：`--data-root` 目录
（原本不存在时）、`run/`、实例目录、`launcher.conf` 都不会被创建。文本
错误为 `hapsim: hap <path>: <detail> (reason=<token>)`；`--json` 的
`error` 对象带 `code`/`reason`（同为该 token）、`message` 与 `path`：

```json
{"schemaVersion": 1, "error": {"code": "hap-zip-unsafe",
 "message": "hap /tmp/x.hap: entry name \"../evil\" is unsafe: '.' or '..' component (reason=hap-zip-unsafe)",
 "path": "/tmp/x.hap", "reason": "hap-zip-unsafe"}}
```

token 表：`hap-missing`（不存在/不可读/非普通文件）、`hap-not-zip`（无
EOCD）、`hap-entry-missing`（两个元数据条目都没有）、
`hap-entry-too-large`（文件/central directory/条目数/未压缩总量/inflate
输出超限）、`hap-zip-unsafe`（路径逃逸、NUL、反斜杠、绝对路径/盘符、
`.`/`..`、符号链接）、`hap-zip-unsupported`（ZIP64、多盘、加密、非
stored/deflate）、`hap-zip-invalid`（结构损坏/截断/CRC/重复条目）、
`hap-zip-comment`（EOCD 带非空 archive comment；设备对任何非空注释一律
拒绝，预检与设备对齐。只看注释是否存在，结构问题仍归 `hap-zip-invalid`）、
`hap-json-invalid`、`hap-metadata-invalid`（`hapsim_plan::hap_meta`
白名单）、`hap-metadata-mismatch`（config.json 的 bundleName 先过
`validate_bundle_name`：非法 → `hap-metadata-invalid`，合法但与
module.json 不同 → 本 token）、`hap-bundle-mismatch`（位置参数与 HAP 不一致，含
`--via-emulator` 列表内 bundle 不一致）、`hap-package-role`
（`--via-emulator` 包列表角色非法：0 个或多于 1 个非 shared 包；exit 2，
hdc/data root 之前）、
`hap-module-dependency`（`module.dependencies` 非空：单 HAP 路径拒绝需要
外部 HSP 的包；`--via-emulator` 多包列表由设备裁决）、`hap-shared-module`
（`module.type=shared`：HSP 不是可安装的 HAP，单 HAP 路径拒绝）。
以上 `hap-*` 拒绝全部 exit 2。

安装拒绝（`install-*`，P4-B 第 1 轮）：文本为
`hapsim: install <path>: <detail> (reason=<token>)`，`--json` 的 `error`
对象同样是 `code`/`reason`（同 token）、`message` 与 `path`；全部 exit 2。
`install-version-missing`/`install-version-invalid` 在创建 data root、
解析 profile 或加锁之前拒绝（零写）；`install-locked` 在 data root/实例
锁检查处拒绝，不触碰 bundle 目录；`install-io` 覆盖临时/版本目录创建、
写入与权限设置失败；`install-atomic` 覆盖换入/回滚失败（detail 说明旧
安装留在何处）。解压阶段的 ZIP 结构错误仍报 `hap-*`（同一份已校验字节，
预检未读取的数据条目 CRC 只会在解压时暴露）。成功安装在事件流打印
`HAPSIM-BUNDLE-INSTALLED bundle=<bundle> version=<version> path=<version dir>`
（文本 stdout；`--json` 时与其它事件一起到 stderr），随后才是
launcher.conf 与 engine 事件。

`--check` 成功的 fd 3 状态用 `config-check`，bootstrap **已验证**成功的用
`ok`（正常运行时两者都是 exit 0，且不发 START-FAILED）。**exit 0 本身不
代表 bootstrap 成功**：`bootstrap-unverified` 也是 exit 0，只是成功不可
证明。`ok` 与 `config-check` 是**内部** token：只要 engine 的最后状态
`reason` 是 `ok` 或
`config-check`，CLI 一律不把它们写进 `failureReason`，也不在
`HAPSIM-RUN exit` 事件里追加 `reason=`，**与退出码无关**。因此
`--timeout` 杀掉一个已报 `reason=ok` 的 engine 时没有任何 `failureReason`，
`124` 的退出码就是失败信号。`engine-error` 只是状态结构的默认初值，正常
运行不应出现。

**事件与输出的界**：单行事件上限 64 KiB，engine stdout 总捕获上限 8 MiB。
触顶时截断并在 stderr/stdout 事件流里发一条可见的
`HAPSIM-EVENT-TRUNCATED stream=stdout limit=line|total cap=<n>`。总捕获
上限只停止**存储**，不停止 tee：之后的事件仍逐行送达（终态 START-FAILED
不会丢）。截断标记与截断通知自身以换行结束，后续事件和 `HAPSIM-RUN
exit` 因此各占一行，不会被黏连。

`--timeout` 到点时 CLI 把 engine 放进自己的进程组（spawn 时
`process_group(0)`），先向整组发 SIGTERM，短暂宽限后再发 SIGKILL，避免
孙进程存活；然后返回 124。**没有 `--timeout` 时不建进程组**：
`process_group(0)` 只在设置了超时时才调用，engine 与 CLI 同组，CLI 被杀
不会连带清理 engine。`--timeout` 上限为 365 天（31536000 秒），
更大的值在参数解析阶段就是 usage error（exit 2），不会被静默当成“无
超时”；上限内的值按毫秒取整（0 也按 1 ms 看门狗处理），spawn 前若
deadline 仍无法表示则报错，绝不关闭看门狗。该毫秒值写进启动计划的
`timeoutMs` 字段，随 `--json` 文档对 agent 可见；没给 `--timeout` 时
`timeoutMs` 不出现。示例值：`0` = 1 ms 看门狗，`300000` = 5 分钟，
`31536000000` = 365 天上限。

**P1–P3 现状**：上面列出的生命周期事件都还没有发射。实际可见的行分
engine 行与 CLI 行两类。engine 行是：
`HAPSIM-ENGINE-CONFIG-OK`（`--check`，stdout）、
`HAPSIM-ENGINE-PARAM key=value`（`--check`，stderr）、
`HAPSIM-ENGINE-READY` 或 `HAPSIM-ENGINE-START-FAILED`、
`HAPSIM-BOOTSTRAP-OK`、`HAPSIM-SA-REGISTRY-OK`、`HAPSIM-SA-HANDWRITTEN-OK`、
`HAPSIM-SA-STUB-OK`、`HAPSIM-SA-CAPS`、`HAPSIM-SA-QUERY-OK`、
`HAPSIM-BOOTSTRAP-DONE`。CLI 还会向 stderr 打印
`HAPSIM-WARN option-inert headless|window`，以及在 engine 状态（fd 3 状态行
或回退扫描的 `HAPSIM-ENGINE-` 事件行）自相矛盾时打印
`HAPSIM-WARN status-contradictory instance=<instance> (appStarted=true with bootstrapOnly=true; status normalized to runtime=unknown appStarted=false bootstrapOnly=false)`
（`--json` 下同样只到 stderr，绝不进 JSON 文档）。来源类告警也各占一行、
只到 stderr：`HAPSIM-WARN profile-source-skipped dir="<path>" reason="unmarked|world-writable|world-writable-ancestor|uid-unknown"`（候选 profile 目录被拒；`dir` 对 `unmarked`/`uid-unknown` 指候选目录，对 `world-writable` 指来源自身的世界可写成员，对 `world-writable-ancestor` 指肇事祖先目录）、
`HAPSIM-WARN profile-source-unreadable dir="<path>" file="<name>|-" reason="<why>"`（来源可读但内容/目录读取降级）、
`HAPSIM-WARN sticky-listing-source dir="<source>" parent="<container>"`（枚举 `<home>/packs` 或 `<home>` 得到的来源被采用，但容器是 sticky world-writable 1777；仅观测，不改变 rc；`--json` 的 `warnings` 同样收录，`file` 为 `null`）、
`HAPSIM-WARN pack-source-skipped dir="<path>" reason="world-writable|world-writable-ancestor|uid-unknown"`（launch 回退候选被拒，仅在回退真正被采用时出现；`dir` 语义同上：`world-writable` 指来源成员、`world-writable-ancestor` 指祖先目录、`uid-unknown` 指来源根）。
engine 自身在可选
JSNApi 符号缺失时也只向 stderr 打印
`HAPSIM-WARN bootstrap-symbol-missing symbol=<name> <consequence>`（每个
缺失符号一行，见 §7.13 的 `symbols` 行），不写 stdout，也不改变退出码。
CLI 行里，`run --config-only` 与 `run --dry-run` 各以一条机器可读令牌收尾，
都写 **stdout**：`HAPSIM-CONFIG-OK <conf 路径>` 与
`HAPSIM-DRY-RUN-OK instance=<i> conf=<conf 路径>`。两者各有两种形态：
conf 写入时就是上面这样；落在存活实例上、conf 未落盘时分别变成
`HAPSIM-CONFIG-OK <conf 路径> not written (instance is running)` 与
`HAPSIM-DRY-RUN-OK instance=<i> conf=<conf 路径> not written (instance is running)`。
P4-A 的 `hapsim <hap>` 与 `run <bundle> --hap FILE` 只打印一条
`HAPSIM-HAP-PREFLIGHT-OK bundle=<bundleName> module=<moduleName> ability=<name|-> entry=<module.json|config.json>`
（stdout，字段顺序固定；`--json` 下不打印，只留文档）；它不产生
`HAPSIM-RUN`/`HAPSIM-CONFIG-OK`/`HAPSIM-DRY-RUN-OK`，因为预检不进入
plan/launch。
`--json` 下这两条都不打印（那时 stdout 只有 JSON 文档，计数为 0）；集成
脚本把 `HAPSIM-CONFIG-OK ` 前缀当机器可读契约，用
`sed -n 's/^HAPSIM-CONFIG-OK //p'` 从写入形态取 conf 路径（见
`tests/integration/p1.sh`、`p3.sh`）。
launch 模式结尾由 CLI
追加
`HAPSIM-RUN exit status=<code> instance=... conf=... runtime=...
appStarted=... bootstrapOnly=...`（engine 最后状态的 reason 是失败 token 时
追加 `reason=<token>`；为 `ok`/`config-check` 时一律不追加，与退出码无关，
fd 3 内部仍可能是它们；非 `--json` 写 stdout，`--json` 写 stderr，stdout 仍
只有 JSON 文档，退出码同时出现在文档的 `exitCode`）。host 构建报告
`runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub`
并以 exit 2 结束；OHOS 构建成功报告 `runtime=arkvm appStarted=false
bootstrapOnly=true`；config-only/dry-run 的 JSON 文档报告
`runtime="none"`、`appStarted=false bootstrapOnly=false`。

**CLI 侧 fail-fast 与 engine 受控失败的形状不同**：engine 的受控致命路径
发 `HAPSIM-ENGINE-START-FAILED ... reason=<token>` 并写 fd 3 状态行；
CLI 在 spawn 之前就失败的情况（未知选项、profile 解析、engine 文件
不存在、显式 `--instance` 指向存活实例等）只返回 `--json` 的
`error.code`（`usage|io|profile|profiles-missing|profiles-unreadable|config|unsupported|data-root-not-dedicated|fresh-partial`
或某个 `hap-*`/`install-*` token），没有 engine 事件，也没有 fd 3 状态。

**`--json` 契约**：成功时 stdout 恰好一个 JSON 文档，顶层
`schemaVersion=1`。错误时也是恰好一个文档：
`{"schemaVersion":1,"error":{"code":"<code>","message":"..."}}`，
`code` 取
`usage|io|profile|profiles-missing|profiles-unreadable|config|unsupported|data-root-not-dedicated|fresh-partial`
或任一 `hap-*`/`install-*` token 之一（全部 exit 2）。`data-root-not-dedicated`、
`hap-*`/`install-*` 与 `fresh-partial` 另带 `reason`（`hap-*`/`install-*`
的 `code` 与 `reason` 相同），`hap-*`/`install-*` 还带 `path`，
`fresh-partial` 还带
`deleted[]`/`remaining[]`。
`--names --json` 输出 `{schemaVersion,names:[...]}`；`run --json` 的
run 文档在计划字段之外含 `mode`、`exitCode`、`instanceRunning`、
`launcherConfWritten`、`launcherConf`（实例存活且未写时为 `null`）、
`runtime`、`appStarted`、`bootstrapOnly`、`failureReason`（engine 最后状态
的失败 `reason=` token；为 `ok`/`config-check` 时一律不出现，与退出码无关，
没有失败时为 `null`）、`engine`、`engineArgs`，launch 模式
再加 `engineStdout`，config-only/dry-run（或活实例未写）再加
`launcherConfText`。

`schemaVersion` 是运行时真实输出字段（当前恒为整数 `1`），但字段集合**不
承诺跨版本稳定**；字段契约以序列化实现与本文档文字为准。`schemas/*.json`
只是设计参考、不是校验契约，且已知与 `profile` 解析器漂移（§18.1 第 12 项）。

**三类 exit 2 的区分**：不能只看退出码，要看 `reason=`。host/sysroot 的
runtime stub 一定伴随 `runtime=stub appStarted=false bootstrapOnly=false
reason=runtime-stub` 与 START-FAILED；conf/usage/lock/socket 等失败发生在
runtime 选定之前，`runtime=none`，`reason` 为 `config-error`、
`usage-error`、`instance-locked`、`socket-error` 或 `internal-error`；
abc 预检失败已进入 `runtime=arkvm`，`reason` 为 `abc-missing`/
`abc-invalid`/`runtime-lib`。exit 3 的 `symbols`/`jsvm-create` 与 exit 1
的 `bootstrap-failed` 同样带 reason。`runtime=unknown` 表示 CLI 没有
拿到可信终态（engine 在报告前死亡/被信号杀死/fd 3 未接通，或状态行不
合法；没有 fd 3 时，engine stdout 存储触顶也会让回退解析丢失终态行），
且可与任意退出码（包括 0）并存（`exitCode=0` + `runtime=unknown` 是合法
组合，owner 2026-12-22 裁决）；退出码原样转发，此时所有状态字段都不可信，
也**不表示运行失败**。
是否拆分独立退出码，留到 P4 重新评估（见 §18.2 第 4 项）。

---

## 8. CLI 规格

```
hapsim <hap> [options] [-- want-params]
hapsim run <bundleName> [options] [-- want-params]

hapsim install [--instance X] [-d] [-v] <hap>
hapsim uninstall [--instance X] [-v] <bundle>
hapsim list [--instance X] [--json] [-v]
hapsim reset [--instance X] [bundle]
hapsim instances [--json]
hapsim path [--instance X]

hapsim ctl <instance> <command>
hapsim logcat [instance] [-s] [-t N] [-f] [TAG:P]
hapsim screenshot [instance] FILE|-
hapsim input [instance] ...
hapsim rotate [instance] ...
hapsim am [--instance X] start|broadcast|force-stop|instrument ...
hapsim dumpsys [--instance X] ...
hapsim hdc [--port N] [--instance X] ...

hapsim profiles [--names|NAME]
hapsim completion bash|zsh
hapsim capabilities <hap> [--json]
hapsim inspect <hap> [--json]
hapsim version
```

运行选项：

| 选项 | 说明 |
|---|---|
| `--profile NAME\|FILE` | phone（默认）/phone-small/foldable/tablet/tv/wear/car/2in1/JSON |
| `--device-type TYPE` | phone/tablet/2in1/tv/wear/car |
| `--instance NAME` | 数据沙箱 `~/.hapsim/run/NAME`。省略时用 bundleName；若该名已被运行中的实例占用，则派生 `<bundleName>-2`、`-3`…，避免多个实例争用同一 launcher.conf/control.sock/.lock。显式给出时不派生：launch 对存活实例 exit 2，`--config-only`/`--dry-run` 只打印、exit 0 |
| `--data-root DIR` | 数据根，默认 `$HAPSIM_HOME` 或 `~/.hapsim`。**必须是专用目录**：不存在则创建为 0700；已存在时必须为空，或只含 `data/`、`run/`、`packs/`、`profiles/` 且都是真实目录；其它情况 exit 2（`reason=data-root-not-dedicated`），拒绝前不写文件、不改权限、不跟随符号链接（§18.1 第 14 项） |
| `--hap FILE` | **P4-A 预检 + P4-B 安装**：先零写预检 `FILE` 的 ZIP/元数据；位置 bundleName 必须等于 HAP 的 `app.bundleName`，否则 `hap-bundle-mismatch`。真实 run 随后在实例锁内安装到 `<data-root>/data/bundles/<bundle>/<version>/`（`install-*` token），打印 `HAPSIM-BUNDLE-INSTALLED bundle=... version=... path=...`，再写 launcher.conf/exec。`--dry-run`/`--config-only` 与 `--hap` 同用仍只预检（零写、不安装、不 exec），成功打印 `HAPSIM-HAP-PREFLIGHT-OK ...`。失败 exit 2（`hap-*`/`install-*` token，见 §7.13） |
| `--fresh` | 只清 `data/app`、`data/storage`、`cache`；保留 `data/bundles`、`data/param/persist.para` 与外部存储（`files`、`mnt`、`storage/emulated/0`、`sdcard` 链接）。非原子：任一棵未完全删除则 `reason=fresh-partial`、exit 2，`--json` 的 `error` 带 `deleted[]`/`remaining[]`，bootstrap 不启动（§18.1 第 15 项） |
| `--headless` / `--window` | 无窗口/强制窗口（P1–P3 接受但 inert：只设 `const.hapsim.headless`，发 `HAPSIM-WARN option-inert`） |
| `--scale F\|dp\|auto` | 窗口缩放 |
| `--ability NAME` | 指定入口 UIAbility |
| `--system-bars` | 伪造状态栏/导航栏 |
| `--timeout SEC` | 超时，exit 124 |
| `--debug[=suspend]` | Ark 调试器/调试端口 |
| `--trace-sa[=FILE]` | SA 调用轨迹 + UNIMPL 报告 |
| `--renderer auto\|gpu\|software` | 渲染后端（P1–P3：`gpu` 拒绝 exit 2；`auto` 解析为 `software`，无 GPU 路径） |
| `--audio auto\|host\|null` | 音频后端（P1–P3：`host` 拒绝 exit 2；`auto`/`null` 接受） |
| `--fixed-size` | 固定窗口大小 |
| `--boot-events` | 补发 COMMON_EVENT_BOOT_COMPLETED 等 |
| `--deny-permissions[=P,...]` | 默认全授予；可全部/指定拒绝 |
| `--desktop-notifications` | 通知桥到宿主桌面 |
| `--no-webview` | 不加载 ArkWeb |
| `--verify-signature` | P4 前显式拒绝：exit 2（`HAPSIM-UNIMPL hap-signature`）；不存在 no-op |
| `--json` | 机器可读输出（stdout 只一个 JSON 文档，顶层 `schemaVersion=1`；engine 事件与诊断到 stderr） |

**P1–P3 + P4-A + P4-B 第 1 轮现状**：只有 `run`（`--config-only`、
`--dry-run`、真实 exec，以及 `--profile`、`--instance`、`--module`、
`--ability`、`--fresh`、`--headless/--window`、`--system-bars`、
`--timeout`、`--renderer`、`--audio`、`--json`、
`--host/--sysroot/--data-root/--engine`、`--hap` 预检 + 安装与 want
参数）、`hapsim <hap>` 预检、`profiles`、
`instances [--json]`、`path [--instance]`、`completion bash|zsh`、`version`
存在。上表其余选项（`--device-type`、`--scale`、`--debug`、`--trace-sa`、
`--fixed-size`、`--boot-events`、`--deny-permissions`、
`--desktop-notifications`、`--no-webview`、`--verify-signature`）尚未实现，
CLI 会以 unknown option 或 `HAPSIM-UNIMPL` 拒绝（exit 2）；其中
`--verify-signature` 有专门的 `HAPSIM-UNIMPL hap-signature` 行，不是
unknown option，也绝不是 no-op，并且**先于任何 HAP 读取**拒绝。多个
UNIMPL 选项同时出现时**只报告第一个**，顺序固定为 `--renderer gpu` →
`--audio host` → `--verify-signature`（`parse_run` 的检查顺序）；修正第一
个后重跑才会看到下一个。`--audio host` 在 CLI（`parse_run`）和 plan（`Options::plan`）各
拒绝一次，这是**有意双重校验**：两层各有测试锁定，删掉其中一处不会让
该值静默通过。

`--config-only` / `--dry-run` 落在**存活实例**上时是“只打印”模式：绝不
覆盖该实例的 `launcher.conf`，人类可读输出注明 `instance is running`（确切形状见 §7.13）。
落在非存活实例上时照常写入并打印。这是有意行为，不是失败（退出码 0）。
这是一处 **breaking change**：`--config-only --json` 与 `--dry-run --json`
的 `launcherConf` 从“总是字符串”变成**可能为 `null`**，消费者必须处理
`null`（conf 文本仍在 `launcherConfText`）；JSON 文档用 `instanceRunning` /
`launcherConfWritten` 表达状态，不把提示文字塞进 JSON。

CLI 写 launcher.conf 前会先探测再持有实例 flock，写完才释放并 spawn
engine，因此 probe→write 之间没有 TOCTOU。`--timeout` 到点时 CLI 杀掉
engine 的整个进程组并返回 124；上限 365 天，更大的值是 usage error
（exit 2），不会静默变成“无超时”。

Want 参数（`--` 之后）：

```
--ps KEY VALUE        string
--pi KEY N            int
--pb KEY true|false   boolean
--psn KEY V1,V2       string array
--pp KEY VALUE        parcelable（JSON）
```

---

## 9. 数据格式

### 9.1 profile JSON

见 `config/profiles/*.json`。字段：

```json
{
  "name": "phone",
  "description": "A phone in portrait",
  "deviceType": "phone",
  "width": 1080,
  "height": 2400,
  "densityDpi": 420,
  "locale": "en-US",
  "colorMode": "light",
  "fontScale": 1.0,
  "refreshRate": 60,
  "model": "hapsim Phone",
  "systemBars": false,
  "statusBarHeight": 0,
  "navigationBarHeight": 0,
  "round": false,
  "foldStatus": "unfolded",
  "sensors": {
    "accelerometer": [0, 9.80665, 0],
    "gyroscope": [0, 0, 0],
    "light": 300
  },
  "location": {
    "enabled": true,
    "latitude": 37.4220,
    "longitude": -122.0841,
    "altitude": 10,
    "accuracy": 5
  },
  "camera": "none"
}
```

**profile 查找顺序（运行期，DESIGN §7.1）**——`profiles` 与
`--profile NAME` 共用的目录列表，去重且保序：

1. `HAPSIM_PROFILES`（路径列表，最高优先级）；
2. 运行中二进制的**带标记**祖先目录（由近及远，最多 8 层）：
   `<dir>/config/profiles`、`<dir>/lib/hapsim/config/profiles`。只有带
   开发树标记（`Cargo.toml` + `config/profiles`）或 pack 标记
   （`host/` + `sysroot/`）的祖先才被接受，这覆盖开发树
   （`target/debug/hapsim` 向上找到 `config/profiles`）和安装树
   （`<pack>/bin/hapsim` 或 `<pack>/lib/hapsim/tools/hapsim`）。无标记
   祖先即使存在 `config/profiles` 也不会参与搜索，并向 stderr 发
   `HAPSIM-WARN profile-source-skipped dir="<path>" reason="unmarked"`（这条
   WARN 只在候选目录真实存在时出现）；祖先世界可写（`S_IWOTH`，**不区分
   owner**）时，先于标记判断直接跳过，`reason="world-writable"`，带标记也
   不接受；effective uid 读不到时同样先于标记判断跳过，
   `reason="uid-unknown"`（fail-closed，不用可执行文件 owner 顶替；Linux
   上 `/proc/self/status` 实际恒可读，该分支长期不可达，只有单测覆盖——
   O4 记录，无额外代码）。除
   祖先目录自身外，它到文件系统根的**整条祖先链**也逐级 stat：世界可写
   且**无 sticky** 的祖先同样拒绝该来源
   （`reason="world-writable-ancestor"`）；世界可写**带 sticky** 的祖先
   （`/tmp`、`/var/tmp`、
   `/dev/shm`）放行，因为 sticky 禁止非 owner rename/unlink 他人条目。
   该检查仅在 unix 上有意义（非 unix 平台没有这些 mode 位）；
3. `HAPSIM_HOME/packs/*/hapsim`（**最高版本优先**）：先
   `lib/hapsim/config/profiles`，再 `config/profiles`；`packs/*` 条目、
   pack 目录 (`<version>/hapsim`) 或候选目录世界可写时拒绝该来源并告警；
   从候选目录到文件系统根的整条链按同一 sticky 规则检查——既包括
   `<home>/packs`、`<home>` 及以上，也包括 pack 内部的 `config`、`lib`、
   `lib/hapsim` 等中间目录（世界可写且无 sticky 时为
   `world-writable-ancestor`）。
   `locate` 取第一个存在的文件，因此高版本 pack 优先于低版本。版本排序
   规则：解析开头的数字点分段（允许后缀，如 `0.1.0-rc1` 按 `0.1.0` 比较），
   逐段数值比较（`0.10.0` > `0.9.0`）；不可解析的名字（`latest`）排在所有
   可解析版本之后；数值相同或两者都不可解析时按目录名字典序，小者在前。
   例：`0.1.0` + `0.2.0` → `0.2.0`；`0.9.0` + `0.10.0` → `0.10.0`；
   `latest` + `0.1.0` → `0.1.0`；
4. `HAPSIM_HOME/profiles`，同样在世界可写时拒绝并告警，并检查
   `HAPSIM_HOME` 及其祖先链（sticky 规则同上）。
   这两类是**隐式**来源（用户没有指名），而第 1 项 `HAPSIM_PROFILES` 是
   **显式**来源，按用户意图信任，世界可写也照用（与 `--host`/`--sysroot`
   同口径）。
   两类 WARN 的 `dir` 语义必须区分：`profile-source-skipped` 的
   `world-writable` 指来源自身的世界可写成员（`packs/*` 条目、pack 目录或
   候选目录），`world-writable-ancestor` 指祖先链上的肇事祖先目录，
   `unmarked`/`uid-unknown` 指候选目录；`pack-source-skipped` 同理
   （来源成员 / 肇事祖先 / 来源根）。不要把这些 `dir` 一概当成“来源路径”。
   此外，**sticky 只防替换、不防新增**：1777 容器放行，但能写它的本地
   用户仍可新建条目。枚举入口只有两级——`<home>/packs`（来源是
   `<home>/packs/<version>`）与 `<home>`（来源是 `<home>/profiles`）；
   来源来自这种 1777 容器时发
   `HAPSIM-WARN sticky-listing-source dir="<source>" parent="<container>"`，
   仅观测、不改变 rc、来源照常采用。已知可新建路径是
   `<home>/packs/<新版本>`（O1 最高版本优先会放大风险）与
   `<home>/profiles`；`<version>/hapsim` 等内容不算本规则。`profiles/`
   自身是来源目录而非枚举容器：它自己 1777 时按来源自身的
   `world-writable` 拒绝，不产生本告警。owner 2026-12-22 裁决不收紧判据
   （理由与残余风险见 §18.1 第 16 项）。

标记校验只能**排除误命中**：把二进制复制到没有标记的临时目录、再在旁边
植入 `config/profiles/phone.json` 不会生效。它不是安全边界——标记文件与
profile 数据同处一个目录，能写该目录的对手同样能伪造标记，所以不要把它
当成对同机低权限用户的防线。世界可写（不区分 owner）的祖先会被跳过并
告警，euid 不可得时同样拒绝（`uid-unknown`）。sticky 口径：世界可写
**带 sticky** 的祖先（`/tmp`、`/var/tmp`、`/dev/shm`）放行，因为 sticky
禁止非 owner rename/unlink 他人条目；世界可写**无 sticky** 的祖先一律
拒绝（`world-writable-ancestor`）。但来源目录自身（pack 根、`host/`、
候选 profile 目录等）世界可写仍一律拒绝，**不**豁免 sticky——把来源目录
设为 0777 仍会被拒绝。标准安装（`$HOME` 下、`mkdir` 默认 0755）不受此
规则影响。显式 `HAPSIM_PROFILES` 仍是最高优先级的**显式**来源，不受标记
限制。

不使用编译期仓库路径。安装布局 `~/.hapsim/packs/<version>/hapsim` 下
`profiles --names`/`profiles --json` 必须返回真实 profile 列表。

**坏来源降级**：列目录时，某个来源里的 `.json` 读取或解析失败**不**使
整个列表失败；该来源被跳过并向 stderr 发
`HAPSIM-WARN profile-source-unreadable dir="<path>" file="<name>" reason="<...>"`，
其它健康来源照常列出。目录级问题（`read_dir`/权限失败、路径不是目录、
文件名非 UTF-8）同样降级为一条 warning，`file="-"`。WARN 的
`dir`/`file`/`reason` 值统一双引号包裹并转义内部引号/反斜杠，路径含空格
不会裂成额外 token；`--json` 不受影响。只有所有来源都拿不到可读 profile
时才整体 `profiles-unreadable`，错误 message 指认第一个坏来源。`--json`
的列表文档因此带 `warnings` 数组（字段 `dir`/`file`/`reason`，`file` 在
目录级问题上为 `null`），`schemaVersion` 仍为 1：

```json
{
  "schemaVersion": 1,
  "names": ["phone", "tablet"],
  "warnings": [
    {"dir": "/home/u/.hapsim/profiles", "file": "broken.json", "reason": "profile: ...: expected value"}
  ]
}
```

`profiles NAME` 与 `run --profile NAME` 仍按顺序取**第一个存在**的文件；
若该文件坏了，命令以 `profile` code 失败，绝不静默回退到低优先级来源。
“坏文件恰好是目标 profile”因此是硬错误，而不是降级。

**错误语义**（exit 2，`--json` 下为
`{schemaVersion,error:{code,message}}`）：

| code | 含义 | 触发 |
|---|---|---|
| `profiles-missing` | 没有 profile 数据（数据不存在） | 所有候选目录都不存在，或存在但没有任何 profile JSON |
| `profiles-unreadable` | 所有来源都拿不到可读 profile | 目录无法读取/不是目录、文件全部损坏/不可读；错误 message 指认第一个坏来源（单个坏来源只是 warning） |
| `profile` | 请求的单个 profile 取不到或不可读 | 目标 `NAME` 在最高优先级位置存在但读取/解析失败，或所有来源都没有它 |

列出时**单个坏文件或单个坏目录**不再是 `profiles-unreadable`：它降级为
warning（目录级 `file=null`）。只有“一个可读 profile 都没有”才回到
`profiles-unreadable`；任何情况下都
**不**允许退化成 `rc=0` + 空列表。`profiles NAME`（单个 profile）
找不到时用 `profile` code，与 `run --profile` 一致。

### 9.2 bundle.json（实例包数据库）

```json
{
  "schemaVersion": 1,
  "bundleName": "com.example.app",
  "versionCode": 1000000,
  "versionName": "1.0.0",
  "targetAPIVersion": 26,
  "minAPIVersion": 12,
  "deviceTypes": ["phone", "tablet"],
  "installTime": "2026-12-18T15:00:00Z",
  "sourceSha256": "3b1f9c0d4e5a6b7c8d9e0f1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e",
  "signatureDigest": "9f8e7d6c5b4a39281706f5e4d3c2b1a09f8e7d6c5b4a39281706f5e4d3c2b1a0",
  "modules": [{
    "name": "entry",
    "type": "entry",
    "mainElement": "EntryAbility",
    "abilities": [{
      "name": "EntryAbility",
      "srcEntry": "./ets/entryability/EntryAbility.ets",
      "exported": true
    }],
    "permissions": ["ohos.permission.INTERNET"]
  }]
}
```

**P4-B 第 1 轮现状**：实际写出的是上面 7.6.3 定义的精简 schemaVersion 1
（`bundleName`、`versionName`、`versionCode`、`moduleName`、`moduleType`、
`abilities`、`mainAbility`、`hapSha256`、`entryCount`），位置在
`<data-root>/data/bundles/<bundle>/<version>/bundle.json`，不是实例树。
`targetAPIVersion`/`minAPIVersion`/`deviceTypes`/`installTime`/
`signatureDigest`/多 module `modules[]` 等字段随第 2 轮的 ABI/API 门禁与
签名工作补齐。

### 9.3 capabilities JSON

示例（目标能力；P1–P3 还没有 `capabilities` 命令，且只有 software
渲染路径）：

```json
{
  "schemaVersion": 1,
  "tool": { "name": "hapsim", "version": "0.1.0" },
  "package": {
    "bundleName": "com.example.app",
    "module": "entry",
    "versionCode": 1000000,
    "targetAPIVersion": 26,
    "deviceTypes": ["phone"],
    "abis": ["x86_64"]
  },
  "backend": {
    "kind": "host-arkui",
    "renderer": "software",
    "arkApiVersion": 26,
    "hostAbi": "x86_64"
  },
  "supported": {
    "abilities": true,
    "arkui": true,
    "web": false,
    "nativeLibs": true,
    "hdc": true,
    "uitest": "partial",
    "audio": true,
    "network": true,
    "notifications": "partial"
  },
  "fakeSAs": [
    { "id": 401, "name": "bundle_manager", "level": "hand-written", "methods": 42 },
    { "id": 9000, "name": "window_manager", "level": "empty", "methods": 0 }
  ],
  "unsupported": [
    { "feature": "arm64 native libraries", "reason": "host ABI is x86_64" },
    { "feature": "distributed softbus", "reason": "single-device simulation" }
  ]
}
```

### 9.4 控制协议

见 §7.11。所有 JSON 输出带顶层 `schemaVersion`（字段名 `schemaVersion`，
当前整数值 `1`），便于 agent 做版本协商；但**字段集合不承诺跨版本稳定**，
字段契约以序列化实现与本文档文字为准。`schemas/*.json` 仅是设计参考，不具
约束力，且 `profile.schema.json` 与解析器存在已知偏差（§18.1 第 12 项）。

---

## 10. Agent-first 接口

1. **事件流**：`HAPSIM-RUN` 行流，agent 无需解析人类日志。
2. **退出码**：0/1/2/3/124 语义固定；3 是 2 的诊断子码，表示
   ArkTS 运行时初始化失败（panda::JSNApi），agent 按“无法启动”处理。
3. **JSON 观测面**：`dump-views`、`windows`、`input state`、`capabilities`、
   `list --json`。
4. **能力自披露**：`--trace-sa` + `HAPSIM-UNIMPL` + `capabilities.unsupported`。
5. **零交互**：`--headless --timeout --exit-after-launch` 无显示/无 hdc 也能跑。
6. **可操作错误**：预检错误包含修复建议（构建 x86_64、补 mainElement、
   提高 minAPIVersion 等）。
7. **MCP sidecar（后续）**：`hapsim mcp --stdio` 暴露
   `run/install/ctl/screenshot/dump_views` 等工具，供 IDE/agent 直接调用。

---

## 11. 构建与分发

### 11.1 构建

- **Rust CLI**：`cargo build --release`，vendored 依赖，静态链接。
  P4-A 起使用 `zip = 2.4.2`（`default-features = false`，只开
  `deflate`）及其 `flate2 = 1.1.11`（`rust_backend`）后端；`cargo vendor`
  生成的 [vendor/](vendor/) 与 [.cargo/config.toml](.cargo/config.toml)
  的 crates-io source replacement 一并提交，`CARGO_NET_OFFLINE=true
  cargo build --locked` 可离线构建。`zip` 2.4.2 要求 Rust 1.73，故
  workspace `rust-version = "1.73"`。
- **C++ engine/presenter**：CMake 或 GN；只依赖 libc/libdl/pthread。
  P0.6 已验证离屏首帧可以完全用镜像自带的 Rosen/Skia 完成
  （`RSRecordCmdUtils` 录制 + `SkiaSurface` CPU 回放 + PNG 编码），
  不依赖 SDL2/Mesa/EGL。若以后需要真实窗口，SDL2 必须用 OHOS musl
  工具链交叉编译——宿主 glibc 版不能被这个 musl 引擎加载；镜像的
  GLES 又依赖模拟器专用 `/dev/teleport_express`，所以窗口路线优先级低于
  离屏控制面（screenshot/dump-views）。
- **宿主运行时**（本机源码树：`/home/frankq/openharmony`，
  `build/version.gni`：sdk `26.0.0.21`、api `26`、Beta）：
  - 方案 0（当前，P0/P0.5 已验证）：从 HarmonyOS 模拟器镜像提取
    `system.img`/`vendor.img`/`sys_prod.img` 的 `/system/lib64` 运行时，
    用 OHOS SDK `x86_64-unknown-linux-ohos-clang` 构建引擎、镜像 musl loader
    启动；详见 [docs/RUNTIME-FROM-IMAGE.md](docs/RUNTIME-FROM-IMAGE.md)。
  - 方案 A（快）：复用 Previewer/AbilitySimulator 的 host 产物
    （`ide/tools/previewer` + `foundation/ability/ability_runtime/frameworks/simulator`），
    先补 Linux 构建分支；
  - 方案 B（全）：OpenHarmony 源码 + host toolchain 构建
    （GN/ninja，`target_os="linux"`、`target_cpu="x64"`），
    重点模块：`arkcompiler/ets_runtime`、`foundation/arkui/ace_engine`、
    `foundation/ability/ability_runtime`、`foundation/window/window_manager`、
    `foundation/graphic/graphic_2d`、`base/startup/init`、`base/hiviewdfx/hilog`。
- **ArkTS 伪框架**：用 SDK `es2abc` 编译为 `.abc`，与 app abc 同版本。
- **sysroot**：从 OpenHarmony `out/x86_64/hapsim` 裁剪：
  fonts、param、资源、系统库。**不含** `etsstdlib.abc`/boot abc——
  1.1 内建对象编译在 `libark_jsruntime` 内（镜像的同名文件是静态 1.2，
  1.1 运行时拒绝）。
  若改从模拟器镜像提取，则 DIST 只记录 `runtime-manifest.json` 的版本与
  SHA-256，由安装步骤在用户本机提取；镜像 so 默认不随包分发，直到确认
  Huawei 镜像的再分发许可。
- **打包**：`hapsim_dist` 目标生成 `hapsim-<version>-linux-x86_64.tar.zst`，
  写 `DIST`（version/tag/sdk/api/commit），计算 SHA-256。
  运行时库按 `extract_sysroot.py manifest` 生成的闭包清单打包：
  保留 `/system/lib64/...` 目录结构与符号链接，**不扁平化**
  （ArkUI 闭包有 51 组重复 basename）。

### 11.2 分发

- DevEco/ohpm/CLI 按需下载 pack；
- `~/.hapsim/packs/<version>/hapsim`；
- 版本锁定文件 + 并发锁（防止两个进程同时解包）；
- 校验 SHA-256；
- 可选 `hapsim doctor` 检查 SDK/显示/hdc/签名工具。

### 11.3 版本策略

- `DIST` 记录 OpenHarmony tag、SDK API、host ABI、abc 版本；
- HAP 预检拒绝 abc/API 不匹配的包，并给出版本要求；
- 宿主运行时与 bootstrap.abc 必须同版本发布。

### 11.4 验收清单

- HAP 预检的每条 reason 判据至少 1 个单测 + 1 个黑盒用例；确实无法
  黑盒的例外（64 MiB HAP 文件、ZIP64 哨兵/locator、多盘，以及暂无独立
  坏 JSON fixture 的 `hap-json-invalid`）必须在 README 的覆盖分层里注明
  “单测锁定”。central directory 4 MiB 已由 p4 黑盒锁定
  （`big-cd-lie.hap` 的实测区间支与运行期生成的诚实声明支），不在此列。
- 纯冗余防御（无法被行为测试区分，例如 `ZipArchive::len()` 二次核对、
  `read_text` 的 produced-vs-declared 与最终 1 MiB 复核）必须在代码
  注释与 README 标注“冗余防御，代码审查确认”。

---

## 12. 实施阶段（P0–P15）

| 阶段 | 目标 | 验收 |
|---|---|---|
| P0 | **镜像运行时**：提取模拟器镜像 sysroot + OHOS musl 引擎跑 hello abc（已完成）/ 备选：移植 `ability_simulator` | x86_64 上加载 abc、打印 hello、退出 0 ✅ |
| P0.5 | HAP 模块记录执行：按 `@bundle:` 记录运行 `ets/modules.abc`。注：镜像的 `etsstdlib.abc` 是 ArkTS 静态 1.2 格式，1.1 运行时会拒绝；1.1 内建对象已编译在 `libark_jsruntime` 内，故无需加载 | 能按 `@bundle:` 记录执行 entry abc：fixture 干净通过；真实 HAP 的记录执行到 `func_main_0`，未注入 `console`/`ViewPU` 前其未捕获异常按 exit 1 上报 ✅ |
| P0.6 | 运行时框架加载 + 离屏首帧：`libruntime.z.so` / `libace_compatible.z.so` 的 dlopen、同 SONAME shim 注入、镜像 Rosen/Skia 录制回放 | `libruntime`/ArkUI 闭包均可 dlopen（ArkUI 需导出 `GetHardwareModel`/`GetProductModel`）；`spikes/p06/first-frame.c` 用 `RSRecordCmdUtils` + CPU Skia 产出并校验 `out/first-frame.png` ✅；空 samgr/ipc shim 仍需初始化符号子集（P5）；RenderService/GPU 在无模拟器设备的 WSL2 不可用；声明式页面 layout 留到 P6 |
| P1 | engine + launcher.conf + 实例/param | `--config-only` 生成可读配置；`--dry-run` 通过 ✅；`hapsim_engine` 解析 argv/conf，先建实例目录并持 `.lock`，再建目录树、`control.sock`，按 system.para → hapsim.para → conf param → persist.para 灌参（persist 通常最高，保留键只读，不回写）；CLI exec engine 并转发退出码/`--timeout`（124）；host 构建报告 `runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub` 并以 exit 2 结束 |
| P2 | CLI run/plan/profile/instances | `hapsim profiles`、`instances`、`path`、`completion`、`run --headless`（含 `--fresh`、`--engine`）✅；HAP 预检/安装仍属 P4 |
| P3 | Bootstrap + SamgrHost + SA 注册表 | 53 个注册项（2 个手写 SA + 51 个空壳）注册并逐个查询通过，bootstrap 在镜像 ArkVM 上由 engine 执行 ✅；手写 SA 是 semantic/registry-local，native samgr/ipc 同 SONAME shim（拦截 framework 调用）留到 P5 |
| P4-A | HAP 预检：`zip` crate（central directory + DEFLATE）+ `module.json`/`config.json` 元数据校验 | ✅ 2026-12-22：`hapsim <hap>` 与 `run --hap` 只预检；ZIP64/多盘/加密/未知压缩/路径逃逸/符号链接/zip-bomb 全部 fail-closed；`validate_metadata` 已接线；不安装、不写 data root、不 exec。`cargo test` + `p4.sh` 覆盖（详见 §5 Step 1 与下方 P4 前置验收） |
| P4-B | BundleDb + 安装 + AppRunner + Bootstrap 入口改 `main(args)` | **第 1 轮 ✅ 2026-12-22**：真实 `run --hap` 原子安装到 `data/bundles/<bundle>/<version>/`（`bundle.json`/`base.hap`，0600/0700），同版本幂等、版本共存、`install-locked`/`install-io`/`install-atomic`/版本拒绝正确且零写，`--dry-run`/`--config-only` 只预检；`cargo test` + `p4.sh` 覆盖。**第 2 轮 ✅ 2026-12-22**：engine 经 `native/runtime-shim` 按 `main_module`/`main_function` 调用 `com.hapsim.Bootstrap.main(args)`；argv 契约（含无 want 的尾部 `--`）、entry-missing/exit 2/bootstrapOnly=false、bootstrap-failed/exit 1、成功事件（方案 A）、host stub 诚实；`selftest.sh` 的 fake ArkVM 逐元素断言。**仍待**：started 事件 owner 裁决 B/C、AppRunner、卸载/列表/去重 |
| P5 | AbilityHost + 入口解析（镜像运行时；`libruntime.z.so`/`libappkit_native.z.so`/`libabilityms.z.so`，samgr/ipc native shim 先行） | UIAbility onCreate/onForeground 被调用。**P5-A 2026-12-23**：samgr/ipc 同 SONAME shim + launch 注入 + 拦截/回退/防自递归已验证（`p5.sh`）；MessageParcel/SA 分发/AbilityHost 未做 |
| P6 | ArkUI（`libace_compatible.z.so`）+ 离屏 surface + 首帧 | 最小页面渲染，`window-first-frame` 事件 |
| P7 | 控制面 + dump-views + screenshot | JSON 树/PNG 可用；UI 线程一致 |
| P8 | 输入 + IME | tap/key/text 能改变 UI 状态 |
| P9 | 日志/事件/退出码/超时 | 0/2/3/124 可复现；3 是 2 的诊断子码（ArkTS 运行时初始化失败（panda::JSNApi））；1 由 fake-engine 转发验证，且 P4 起 `selftest.sh` 的 fake ArkVM（`HAPSIM_STUB_MAIN_THROW`）直接在 runtime 构建上复现 `bootstrap-failed` |
| P10 | hdc 兼容 + am + dumpsys | `hdc shell aa start`、`hdc install` |
| P11 | 通知/权限/音频/网络/剪贴板 | 宿主桥接；deny-permissions 生效 |
| P12 | 原生库 + NDK 垫片 + ElfFixup | x86_64 HAP 的 so 能 dlopen |
| P13 | Web（ArkWeb，可选） | `--no-webview` 与可用两种路径 |
| P14 | uitest/aa test 兼容 | `uitest dumpLayout`/`uiInput` |
| P15 | 打包/分发/doctor/文档 | pack + SHA-256 + CI 无显示运行 |

**P4 入口验收（`main_module`/`main_function` 契约；第 2 轮已实现，2026-12-22）**：

1. 调用的是 `main_module`/`main_function` 指定的 `main`：fake ArkVM 把收到的
   记录名/导出名写入 trace 文件，`selftest.sh` 断言
   `module @bundle:com/hapsim/Bootstrap` + `function main`，并断言改
   `main_module`/`main_function` 后 trace 随之变化——不是仅执行了文件；
2. argv 原样透传：逐元素断言内容与顺序（`argv[0]` bundle、
   `--instance`、`--module`、可选 `--ability`/`--headless`、`--`、want
   三元组），不拼接、不转义、不重排；**没有 want 时仍以 `--` 结尾**；
3. 缺键或指向不存在的模块/函数 → 非零退出 + 明确 reason（缺键/空串
   `config-error`、指向不存在/不可调用 `bootstrap-entry-missing` 且
   `bootstrapOnly=false`），不得静默成功；**但真镜像的
   `GetExportObjectFromOhmUrl` 对缺失具名导出会回退到默认/首个导出并可能
   报 `ok`（实测执行了 `other`），因此这条“不得静默成功”只能由 fake VM
   验收，`p3.sh` 只验证正常入口**；`main` 抛异常 → `bootstrap-failed`/
   exit 1/`bootstrapOnly=true`（仅当导出仍可解析；模块顶层 throw 与缺
   record 同形，归 `bootstrap-entry-missing`）；
4. 成功：`HAPSIM-BOOTSTRAP-OK` + fd 3 `reason=ok appStarted=false
   bootstrapOnly=true`（方案 A）；started 事件的 B/C 方案仅改
   `emit_bootstrap_success` 一处加文档/测试；
5. 与 P1–P3 互不干扰：P1–P3 与 P4 走同一条模块入口路径（经
   runtime-shim 调用 `Bootstrap.main(args)`，评估用 IIFE 入口已按裁决 12
   删除）；验收标准是 P1–P3 不互相干扰——`HAPSIM-P1-P3-OK` 继续通过，
   SA 注册表与状态行语义不变；
6. host（`HAPSIM_NO_RUNTIME`）构建不解析入口、不伪造运行：
   `runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub`、
   exit 2。

**P4 前置验收（HAP 元数据）**（与 P4 入口验收并列，二者都是 P4 的准入
门槛）：

1. P4 的 HAP 预检必须调用 `hapsim_plan::hap_meta::validate_metadata`
   （或等价的逐字段 helper）：从 `module.json5`/`pack.info` 取出的
   `app.bundleName`、`module.name`、`abilities[].name` 在构建 `Plan` 或写
   `launcher.conf`/`bundle.json` **之前**逐项校验；非法 name/ability
   （空串、`.`/`..`、超 255 字节、控制字符/换行、反斜杠、空白、`=`、
   `;`、引号、非法首字符）→ exit 2，**拒绝安装**，且不产生 conf/安装
   布局副作用；
2. 必须有测试固定这一拒绝：`hap_meta` 单测固定 helper 本体；P4 还要有
   黑盒/fixture HAP 用例，断言非法 `module.json5` 被预检拒绝、合法 HAP
   通过；
3. 状态：P4-A（2026-12-22）已把 `validate_metadata` **接线**——预检对
   bundleName、module.name、mainElement/mainAbility 与全部
   abilities[].name 逐项调用 `hap_meta` helper，并再调用一次聚合函数；
   聚合调用与逐字段 helper 行为等价，无法被行为测试区分，其接线由
   代码审查确认。非法值以 `hap-metadata-invalid` exit 2，逐字段路径有
   `hap_meta` 单测 + 提交的 HAP fixture 黑盒用例。P4-A 的预检在任何写入
   之前拒绝；P4-B 第 1 轮（2026-12-22）的安装入口再对 `app.versionName`
   调用 `hap_meta::validate_version_name`（缺失/不合规分别
   `install-version-missing`/`install-version-invalid`），并在 `bundle.json`
   写出前重新读取/校验同一份字节。CLI 自带的 bundleName 参数在非
   `--hap` 路径上仍沿用既有的转义路径。

每个阶段都必须有：
- 自动化测试（unit/integration/fixture HAP）；
- 一个 `docs/` 页面；
- 一个 `capabilities` 断言（新增/移除的能力必须显式记录）。

---

## 13. 风险与对策

| 风险 | 影响 | 对策 |
|---|---|---|
| samgr/ipc 在 native 层被直接调用 | 纯 ArkTS 伪 SA 拦不住，P3/P5 失败 | 先做同 SONAME ELF shim（`libsamgr_proxy.z.so`/`libipc_single.z.so`），由 launch 在 exec 前把 shim 目录以 `LD_LIBRARY_PATH` 前置注入（§7.3.2、§18.1 第 10 项）。**P5-A/P5-B 已实现**：两库同换、112 符号面、拦截日志、off 回退与防自递归已验证；MessageParcel 纯 buffer 转发、对象/fd/Ashmem 本地句柄表、`IPCObjectStub` 受控分发、BrokerRegistration 真实表 + 本地索引、稳定身份、SA trace 与坏真实库→`symbols`/exit 3 均已落地；P5-C 已补本地 `GetSystemAbilityManager` 代理、SA 注册/注销与 AbilityHost 骨架；真实 wire/DBinder/窗口/AppRunner 仍未实现 |
| shim 只拦截不实现 / ABI 近似 | framework 看到受控失败而非真实服务；未覆盖导出在加载期缺符号 | 入口返回 `NULL`/`0`/`-1`，62 个导出是返回 0 的 trap（15 forward + 27 local + 62 stub = 104，另有 8 个 samgr 符号）；未提供的真实导出（samgr 175、ipc 597）不假装存在；P5-B 按调用路径逐步实现并扩大符号面 |
| 本地 Window 与镜像 window.h 漂移（P5-D2） | 镜像预编译 ACE 若直接虚调用本地对象会踩错 slot | 镜像 `SetPrivacyMode` 主组 slot 108 vs 源码 88（实测，§18.3）；D2 的调用方只有我们自己的 facade（同一份头编译），契约明确不承诺 ACE/AbilityRuntime 兼容；版本脚本只导出白名单，vtable 基线检查（503 函数表项 + 镜像 692）在 `p5d2.sh` 里，镜像升级先红而不是运行时踩错 |
| 全局 `LD_LIBRARY_PATH` 影响进程内所有 dlopen | 同名 SONAME 被 shim 抢先；将来若有其它库复用这两个 SONAME 也会被拦 | 注入只加前缀、不重排镜像顺序；shim 目录只含这两个 SONAME；按实例解析、不写全局配置；用 `HAPSIM-LDPATH`/`HAPSIM-SHIM-HIT` 审计实际命中 |
| ArkUI/AbilityRuntime 初始化未验证 | 首帧延期 | P0.6 已打通 `libace_compatible.z.so` dlopen + `RSRecordCmdUtils` 离屏 CPU 首帧；剩余风险是声明式页面的 `RunPage/FlushBuild/FlushLayout` 依赖 `UIContent`/窗口/伪 SA，留到 P1/P6 验证 |
| 镜像 GLES 绑定模拟器设备 | GPU 渲染不可用 | `libdgles.z.so` 依赖 `/dev/teleport_express`；headless/WSL2 走 CPU Skia 录制回放，GPU/窗口仅作可选后端 |
| abc/API 版本强绑定 | HAP 不能跨 SDK | `DIST` 固定 SDK；预检拒绝不匹配；bootstrap 与 sysroot 同版发布 |
| musl/glibc ABI 差异 | 应用 so 无法加载 | host 运行时用 musl 构建；提供 OHOS NDK 垫片；只支持 x86_64 HAP |
| samgr/IPC 拦截不完整 | 某些框架路径崩溃 | 先覆盖 Ability/Bundle/Window/Input/Event 五个域；其余空壳 + UNIMPL |
| ArkUI Inspector 非公开 | dump-views 受限 | native FrameNode 遍历 + 可选 uitest 后端 |
| hdc 协议复杂 | 工具链兼容延期 | 先 CLI shim，再基于 OpenHarmony hdc 源码实现传输 |
| ArkWeb 体积大 | pack 过大 | 可选子包；默认 `--no-webview` |
| 窗口/GPU 依赖 | CI 无显示 | headless 离屏渲染；软件渲染 fallback |
| 伪服务行为与真机不同 | 结论不可迁移 | capabilities/UNIMPL 自披露；文档明确边界 |
| 分布式能力缺失 | 多设备场景不可测 | 先单设备；后续两个 hapsim 实例通过本地 socket 桥接软总线 |

---

## 14. 验证计划

### 14.1 最小 HAP fixture

P4-A/P4-B 的已提交 fixture 在 `tests/hap/`（由
`tests/hap/make_fixtures.py` 离线生成），读取的是构建后的
`module.json`/`config.json`，不是下面的源码形态。P4-B 新增
`installable-v1.hap`/`installable-v2.hap`（`com.example.app`，版本
1.0.0/2.0.0，带少量可比较的 payload 条目）、`version-missing.hap` 与
`version-invalid.hap`；既有 good fixture 也带 `versionName`/
`versionCode`。

```
com.hapsim.fixture/
├── module.json5
├── ets/
│   ├── entryability/EntryAbility.ets
│   └── pages/Index.ets
├── resources/
└── resources.index
```

页面包含：一个文本、一个按钮、一个输入框。
测试用例：

1. 启动 → `HAPSIM-RUN ability-launched/resumed/page-idle`；
2. `dump-views` 含文本/按钮/输入框；
3. `input tap` 按钮 → 文本变化；
4. `input text` → 输入框值变化；
5. `screenshot` 输出非空 PNG；
6. `--timeout 5` → exit 124；
7. 故意抛异常 → exit 1；
8. ArkTS 运行时初始化失败（panda::JSNApi）（缺 JSNApi 符号或 `CreateJSVM` 失败）→ exit 3
   （exit 2 的诊断子码）；
9. 坏 HAP/arm64 → exit 2；
10. `ctl quit` → exit 0（控制面实现后才可用）。

### 14.2 兼容性矩阵

| 场景 | 期望 |
|---|---|
| 纯 ArkTS/ArkUI 页面 | 通过 |
| 多页面 router/Navigation | 通过 |
| 后台任务/Worker | 通过（同进程） |
| 原生 x86_64 so | 通过 |
| arm64 so | exit 2 + 建议 |
| Web 页面 | 可选通过 |
| 权限拒绝 | 记录/返回 denied，不崩溃 |
| 多实例并行 | 数据隔离、control.sock 独立 |
| 无显示 CI | headless 通过 |
| 两个实例互连 | P15 后实验 |

### 14.3 证据与可观测性

- 每次运行输出 `HAPSIM-RUN` 事件；
- `--trace-sa` 产出 TSV + 汇总；
- `capabilities` 与实际 trace 对账；
- 日志保留 hilog 环形缓冲，崩溃时 dump 最近 N 行。

---

## 15. 能力边界声明（产品文案）

> hapsim 在宿主进程内运行**一个** HarmonyOS HAP，
> 使用宿主编译的方舟运行时、ArkUI 与 AbilityRuntime，
> 并用进程内伪 System Ability 替代真实系统服务。
> 它不是 OpenHarmony 模拟器，不提供内核、桌面、多应用、
> 分布式软总线、真实权限隔离或设备认证。
> 它的结论适用于 UI 逻辑、业务代码、ArkTS/ArkUI 行为与单应用集成；
> 性能、安全、分布式与硬件能力必须回到真机/模拟器验证。

`--trace-sa` / `capabilities` 必须如实列出：
- 手写 SA 与空壳 SA；
- 未实现方法；
- 不支持的 ABI/API/设备类型/特性；
- 渲染与音频后端。

**完整性/信任边界必须如实说明**（P1–P3）：

- **HAP 签名未校验**。`--verify-signature` 被显式拒绝（exit 2，
  `HAPSIM-UNIMPL hap-signature`）；没有“接受但忽略”的路径。
- **HAP 元数据校验是 P4 的前置条件**，不是当前已生效的运行时行为：
  `hapsim_plan::hap_meta::validate_metadata` 已提供并在单测中固定，P4 的
  HAP 预检必须调用它，之后才允许把 bundleName/ability 写进 conf。
- **镜像与 so 当前未在启动/安装时校验**（无 SHA/来源校验）。
  `tools/image/extract_sysroot.py manifest` 能生成 SHA-256 闭包清单，
  `spikes/p0/verify-runtime.sh` 能按清单校验，但这些是开发/打包工具，
  hapsim 自身不会在运行前执行它们。pack 分发时的 SHA-256 校验（§11.2）
  仍属分发计划，不是当前行为。**唯一例外**是回退推导的 engine 目标
  `<host>/bin/hapsim_engine`：它只做文件级 mode/类型检查
  （`world-writable-file`/`engine-not-regular`，§18.1 第 17 项），
  **不**校验内容 SHA，也不检查依赖库。
- 因此 hapsim **不适合**作为安全边界或签名/来源可信性证据；安全相关结论
  必须回到真机/模拟器。

---

## 16. 与 apksim 的目录/命名对照

| apksim | hapsim | 说明 |
|---|---|---|
| `bin/apksim` | `bin/hapsim` | 入口符号链接 |
| `tools/apksim` | `tools/hapsim` | Rust CLI |
| `host/bin/apksim_engine` | `host/bin/hapsim_engine` | C++ launcher |
| `host/lib64/droidsim/libandroid_runtime.so` | `host/lib64/hapsim/libhap_runtime.so` | runtime 初始化/NAPI |
| `host/lib64/droidsim/bionic` | `host/lib64/hapsim/ndk` | ABI 垫片 |
| `sysroot/system/framework/droidsim-bootstrap.jar` | `sysroot/system/framework/hapsim-bootstrap.abc` | 伪框架 |
| `sysroot/droidsim.prop` | `sysroot/etc/hapsim.para` | 设备身份/覆盖 |
| `config/profiles/*.json` | `config/profiles/*.json` | 同构 |
| `~/.apksim/run/<instance>` | `~/.hapsim/run/<instance>` | 实例沙箱 |
| `control.sock` | `control.sock` | 同协议 |
| `DROIDSIM-RUN` | `HAPSIM-RUN` | 事件流 |
| `adbd` | `hdc` | 工具链兼容 |
| `--trace-services` | `--trace-sa` | 能力边界 |

---

## 17. 交付物清单

1. 本设计文档（`DESIGN.md`）。
2. 设备 profile（`config/profiles/*.json`）。
3. 控制协议/能力/UI 树 schema 的**设计参考**（`schemas/*.json`；非运行时
   契约、非验收门禁，见 §18.1 第 12 项）。
4. CLI 规格（§8）与阶段计划（§12）。
5. 验证 fixture 设计（§14）。
6. 风险登记（§13）。

后续实现从 P0（host ArkVM hello abc）开始，
每通过一个阶段更新 `capabilities` 与 `docs/`。

---

## 18. 开放问题 / open questions

### 18.1 已裁决（owner 决策，代码已按此实现）

> 2026-12-22 owner 裁决关闭了本批三项：第 7 项（`data/param` 权限收敛）、
> 第 9 项（`exitCode=0` + `runtime=unknown` 组合）与第 11 项（bootstrap
> 入口 `main(args)`）。前两项是既定行为，第 11 项是 P4 目标契约；都不再
> 是开放项。第 10 项（P5 native shim 注入方式）与第 12 项（schemas 不作为
> 契约）也是同日裁决，一并追加在列表末尾。第 13 项（可选 JSNApi 符号缺失
> 不得报 ok）与第 14 项（`--data-root` 必须是专用目录）同样是 2026-12-22
> 裁决，追加在列表末尾。第 15 项（`--fresh` 非原子语义）同样是 2026-12-22
> 裁决，追加在列表末尾。第 16 项（sticky 只防替换不防新增）同样是
> 2026-12-22 裁决，追加在列表末尾。第 17 项（最终 exec 目标的文件级
> 检查）同样是 2026-12-22 裁决，追加在列表末尾。第 18 项（P4-A
> 只做 HAP 预检）同样是 2026-12-22 裁决，追加在列表末尾。

1. **参数优先级**：`system.para` → `hapsim.para` → conf `param` →
   `persist.para`，`persist.para` 通常最高；它只存用户显式设过的键，派生值
   不回写（全新实例没有该文件）。保留键按命名空间只读：`ro.*` 全部，
   `const.*` 中除 `const.product.model`/`const.product.devicetype` 外的
   所有键（含 `const.hapsim.instance`、`const.ohos.apiversion`）；
   persist 值被忽略并打印命名该键的 warning。理由：用户的覆盖必须跨
   profile/派生变化保留，派生值不能伪装成用户状态；但实例身份与只读
   `ro.*` 事实不能被用户数据伪造。`engine --check` 用
   `HAPSIM-ENGINE-PARAM`（stderr）暴露合并结果。
2. **SA 集合按需**：不是固定 53 项契约；P3 是 2 个手写 SA
   （AbilityManager 180、BundleManager 401，描述符取自真实头文件）+
   51 个空壳。占位 id 落在 9000–9099，与真实 `system_ability_definition.h`
   常量不相交且恒 `stub:true`。手写 SA 是 semantic/registry-local、
   非 wire-compatible，只能在 bootstrap 注册表按真实 id/name 找到，
   P5 native shim 前 framework 调不到；事件名 `HAPSIM-SA-HANDWRITTEN-OK`。
   理由：只用需要的服务，避免过早承诺一套假的 wire 契约。
3. **库搜索顺序**：`docs/RUNTIME-FROM-IMAGE.md` §2.1 是唯一规范，
   `launcher.conf` 携带完整 18 项，**不含 ndk**。要区分 **conf 声明的
   顺序**与**运行时实际生效的路径**：`env` 条目仍打印，但 engine 没有
   任何 `setenv`/`putenv`，调用方自己设 `LD_LIBRARY_PATH`。`p3.sh` 的
   libffrt host overlay 只在 dev sysroot 缺 `lib64/libffrt.so` 时激活，
   激活时向 stderr 打印一行
   `p3: dev-sysroot libffrt host overlay active: ...`；真实镜像自带该
   文件、不会触发，属测试环境细节。理由：顺序错了会加载
   同名不同 ABI 的库；engine 启动时 loader 已选定搜索路径，运行中
   setenv 也无效。
4. **sdcard 方向**：`storage/emulated/0` 是真实目录，`sdcard` 是指向它的
   符号链接，目标为绝对路径。理由：与设备一致，且相对 `--data-root`
   也不会产生断链。
5. **不设 Android 式 ANR**：hapsim 面向 OpenHarmony，不是 Android，
   删除了 UI 无响应看门狗、对应 CLI 选项与 `HAPSIM-RUN` 事件。退出码 3
   改为“ArkTS 运行时初始化失败（panda::JSNApi）”（缺符号、`CreateJSVM` 失败），是 exit 2
   的诊断子码，agent 按“无法启动”处理。理由：保留 Android 的 ANR 语义
   会误导调用方；3 仍需要一个与配置错误可区分的诊断位。
6. **stub 仍 exit 2**：host 无运行时构建以 exit 2 结束，并带
   `runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub`
   与 START-FAILED；用这些字段（尤其 `reason=`）与启动前的配置错误区分；
   是否把这三类 exit 2（`runtime=stub|none|arkvm`）拆成独立码，P4 再
   评估。理由：“什么都没启动”绝不能被当成正常退出；P1–P3 已有三类，但
   仍用 `reason=` 区分，暂不需要新码。
7. **沙箱权限**（owner 2026-12-22 批准，既定行为；第 14 项修订了 data
   root 部分）：实例目录、缺失时新建的 data root 与 `run/` 为 0700；已存在
   且通过专用目录校验的 data root 与 `run/` 不再 chmod；`.lock`、
   `launcher.conf`、`control.sock` 为 0600；
   **engine 启动时把 `data/param` 下已存在的普通文件（含用户提供的
   `persist.para`）收敛到 0600**（`launcher.c` 的 `tighten_param_files`）。
   这覆盖了旧的「engine 不改用户文件权限」口径，后者作废。engine 仍不
   创建、不写入 `persist.para`。理由：参数可能含用户数据，沙箱应与实例
   目录同为私有；不替用户创建文件则保持“persist 是用户状态”。
8. **超时进程组**：`--timeout` 在 spawn 时把 engine 放进独立进程组，到点
   先 SIGTERM 整组、短暂宽限后 SIGKILL 整组；孙进程不会因父进程退出而
   残留。
9. **`exitCode=0` + `runtime=unknown`**（owner 2026-12-22 裁决，既定行为）：
   这是**合法组合**。退出码保持原样转发，不因状态矛盾做归一；
   `runtime=unknown` 只表示状态字段不可信，**不表示运行失败**；
   `appStarted`/`bootstrapOnly`/`failureReason` 在 `unknown` 时不可据以
   推断。代码按此实现，不改。
10. **P5 native shim 注入方式**（owner 2026-12-22 裁决）：统一为
    **`LD_LIBRARY_PATH` 前置**。`hapsim-launch` 在 exec engine 之前把
    实例的 shim 目录（`<layer>/host/lib64/hapsim/shims/<arch>/`，见
    §7.3.2）放到引擎进程 `LD_LIBRARY_PATH` 的最前面；动态链接器按
    「shim 目录 → 镜像 `namespace.default.lib.paths` 的 18 项顺序」搜索，
    同名 SONAME 先命中 shim，且不引入 ndk。理由：与镜像
    `namespace.default.lib.paths` 的顺序模型一致（唯一可变注入点是搜索
    路径）；不需要改 ELF 重链，也不需要额外的 dlopen 语义覆盖（按
    SONAME 搜索本身就覆盖 dlopen）；可按实例覆盖，去掉前置即可回退。
    放弃的备选：`LD_PRELOAD`（会强插到所有进程，且绕过按 SONAME 的
    搜索语义，与镜像顺序模型冲突）；ELF 重链 / 改 RUNPATH（要改二进制、
    随镜像版本失效、没有干净的回退路径）。二者已被否决，文档不再保留
    「或 `LD_PRELOAD`」这类备选措辞。
    **P5-A 实施记录（2026-12-23，不改变本裁决）**：注入由
    `hapsim-launch` 在 `run_engine` 中完成，shim 目录取
    `${H}/lib64/hapsim/shims/<arch>`，`<arch>` 由 engine ELF 的
    `e_machine` 决定；调用方已有 `LD_LIBRARY_PATH` 时只前置、不重排，
    否则用 §2.1 的 18 项展开作基底。开关名为 `HAPSIM_SHIM_MODE`
    （`prepend` 默认 / `off`），不是 `--no-shim`；`off` 时 launch 移除
    `HAPSIM_SHIM_MODE`/`HAPSIM_SHIM_DIR`/`HAPSIM_SHIM_LOG`，engine 不打印
    `HAPSIM-LDPATH`，与 P3 行为逐字节一致（conf 不含任何 shim 信息）。
    未知取值按配置错误 exit 2。详细结论见 §7.3.2 的 P5-A/P5-B 段。
11. **bootstrap 入口 = `com.hapsim.Bootstrap.main(args)`**（owner 2026-12-22
    裁决，P4 目标；**P4-B 第 2 轮已落地**）：engine 按 conf 的
    `main_module`/`main_function`
    调用真正的 `main` 入口，启动参数以字符串数组 argv 传入（Step 6）。
    理由：与真实应用入口一致（框架最终也走 `main`）；argv 可测，可逐元素
    断言顺序与内容；避免 IIFE 包装层把“执行文件”与“调用入口”混为一谈
    造成语义漂移。代价：P1–P3 的 `bootstrap.js` 曾是 IIFE，P4 需要把包装
    重写成导出 `main(args)` 的模块；该改写与 `--merge-abc` 记录名
    `com/hapsim/Bootstrap` 已随第 2 轮完成，IIFE 路径已删除。
12. **schemas 不作为契约**（owner 2026-12-22 裁决）：`schemas/*.json` 降级为
    **设计参考 / 文档辅助**，不是运行时契约，也不是验收门禁；不接入任何
    测试或运行时校验。字段契约以代码（struct/序列化实现）与 DESIGN/README
    文字为准；两者冲突时以代码与文档为准，schema 不具约束力。已知偏差：
    `profile.schema.json` 与 `hapsim-profile` 的 `Profile::parse` 在 21 个
    顶层字段中有 19 个接受/拒绝判定相反（仅 `width`/`height` 一致），另有
    根级 `additionalProperties:false` 与「解析器忽略未知字段」相反；相反项
    集中在 `locale`/`colorMode` 必填、`deviceType:"default"` 与
    `foldStatus`/`foldStatuses`/`camera` 枚举、`densityDpi` 范围、
    `location` 经纬度范围、`input`/`sensors`/`location` 结构以及标量类型。
    该偏差登记为已知偏差，**不作为准入门禁**，本批不修、不接线。理由：
    schema 与实现已漂移，维护两套规则的成本高于收益；字段契约以代码与
    文档为准已足够。代价：第三方无法依赖机器可读 schema 做校验，只能读
    DESIGN/README 或代码。
13. **可选 JSNApi 符号缺失不得报 ok**（owner 2026-12-22 裁决）：`pending`/
    `enable`/`print_ex`/`clear_ex`/`destroy` 继续保持可选（缺失不 exit 3，
    与 `create`/`exec` 区分），但缺失时**不得假绿**。`pending`
    （`HasPendingException`）缺失时，引擎无法证明 bootstrap 成功：不打印
    `HAPSIM-BOOTSTRAP-OK`、不写 `reason=ok`，fd 3 报
    `reason=bootstrap-unverified`、`appStarted=false`，进程仍 exit 0。
    其余可选符号缺失只发 WARN、不改变成功判定（逐项后果见 §7.13 的
    `symbols` 行）。同时核实真实 `panda::JSNApi::Execute` 返回 `bool`（证据
    见 `docs/RUNTIME-FROM-IMAGE.md` §5.1）：`pending` 存在时引擎读取该返回
    值，`false` 视为 `bootstrap-failed`；但它不能替代
    `HasPendingException`——bool 不区分
    “未捕获 JS 异常”与其它 executor 失败，也没有异常详情，所以
    `pending` 缺失时仍按上面的显式降级处理。理由：只要引擎无法证明
    bootstrap 成功，就不能报 ok；宁可显式降级也不假绿。代价：无法用
    “缺符号”直接失败的用户会看到 exit 0 + `failureReason=bootstrap-unverified`
    而不是非零退出码，必须读字段才知道成功未经证实。
14. **`--data-root` 必须是专用目录**（owner 2026-12-22 裁决）：CLI 在写任何
   东西前判定一次（`hapsim-run` 的 `ensure_dedicated_data_root`，判据只有
   这一处）：
   - **不存在** → 创建（0700）。
   - **存在且为空** → 接受。
   - **存在且非空** → 只允许布局白名单 `run/`、`packs/`、`profiles/`，且
     每一项必须是真实目录（不是符号链接）。`run/` 放实例；`packs/` 与
     `profiles/` 是 `hapsim-profile` 的隐式 `HAPSIM_HOME` profile 来源。
     不引入额外的标记文件：布局条目本身就是标记。
   - `--data-root` 本身是符号链接、不是目录、或含任何白名单外条目 → exit 2，
     reason/code `data-root-not-dedicated`，`--json` 的 `error` 对象带
     `path`；**拒绝前零副作用**：不 mkdir、不 chmod、不写 `launcher.conf`、
     不跟随符号链接做写入。符号链接默认 fail-closed：把 `~/.hapsim` 软链到
     别处的用户必须改成真实目录，或显式指向目标的真实路径。
   已存在且通过校验的 data root 与 `run/` **不再 chmod**；只有 hapsim 新建
   的目录才是 0700。实例目录是唯一例外：engine 启动时仍把它收敛到 0700
   （hapsim 沙箱，不是用户共享目录；`--config-only`/`--dry-run` 不启动
   engine，不会收紧）。engine 侧只做纵深防御：不再对已存在的 data root/run
   chmod，并拒绝被符号链接替换的 `instance_root`/实例目录；专用性判定以
   CLI 为准（engine 只拿到 `instance_root`，不从 conf 反推用户数据根）。
   `path`/`instances` 是只读查询，不触发该判定。理由：旧实现会对用户用
   `--data-root` 指向的任意已存在目录（例如 `~/Documents`）静默
   `create_dir_all` + chmod 0700，这是对用户数据的破坏；fail-closed 比事后
   猜测安全。代价：`--data-root` 只能指向空目录或专用/布局目录；旧的
   自定义目录要迁移需手工清走外来文件；共享目录不能再当数据根。
15. **`--fresh` 非原子，但失败必须可见**（owner 2026-12-22 裁决）：
    `--fresh` **不要求跨子树原子删除**。三个子树逐个尝试并逐个记录，任一
    失败就**不建目录树、不启动 bootstrap**，exit 2、
    `reason=fresh-partial`；fd 3 状态行与 START-FAILED 事件追加
    `freshDeleted`/`freshRemaining`/`freshDetail`（§7.13），CLI 的
    `--json` 错误对象带 `deleted[]`/`remaining[]`，文本模式也列出两个清单。
    判定口径固定为**文件系统事实**：只有验证为完全消失的子树进 `deleted`，
    部分删除（哪怕只剩空目录）一律进 `remaining`，绝不静默半删。
    理由：让三棵树一起回滚需要把内容暂存再恢复，成本远高于收益；逐子树
    结果已足以让用户/agent 知道哪棵需要修权限后重试。代价：失败后实例树
    可能处于**半删状态**（例如 `data/app`、`data/storage` 已删而 `cache`
    尚存），引擎不做自动回滚；用户需按 `remaining[]` 修复权限后重跑
    `--fresh`，但**已删除的子树不会因重跑而恢复**（它们本就是要清空的
    应用数据）。成功路径行为不变：仍只清这三项，`data/bundles`、
    `persist.para`、`files`、`mnt` 与外部存储不动。
16. **sticky 只防替换、不防新增**（owner 2026-12-22 裁决）：**不收紧**
    `hapsim-dscore` 的 trust predicate 与 reason 词表，也不拒绝 sticky
    目录下靠枚举/新建发现的来源。理由：低成本、可观测优先；收紧判据会把
    `/tmp`、`/var/tmp` 等常见但合法的祖先连同枚举行为一起误伤，且真正
    的防护需要写权限模型（谁能在容器内新建条目），超出当前信任谓词。
    具体做法只有两件：
    - 文档写清 sticky 豁免（1777）只防替换：它能阻止非 owner
      rename/unlink 他人条目，但**不阻止新建**。已知可新建路径：
      `<home>/packs/<新版本>`（新建后按最高版本优先被采用，O1 会放大该
      风险）与 `<home>/profiles`。容器边界只有枚举入口的两级
      （`<home>/packs` 与 `<home>`；`profiles/` 自身是来源目录，1777 时按
      `world-writable` 拒绝，不是本告警）；`<version>/hapsim` 等内容仍属
      来源成员，由既有 `world-writable`/`world-writable-ancestor` 规则
      处理。
    - 当来源来自枚举发现且其父目录是 sticky world-writable（1777）时，
      输出 `HAPSIM-WARN sticky-listing-source dir="<source>"
      parent="<container>"`；**不得影响 rc**，来源照常采用，并同样进入
      `--json` 列表的 `warnings` 数组（`file=null`，带 `parent`）。
    残余风险：能写该 1777 容器的本地用户仍可新建来源（例如投放一个更高
    版本 pack 或新的 `<home>/profiles`），该告警只是让行为可观测，不是
    阻止。
17. **最终 exec 目标的文件级检查**（owner 2026-12-22 裁决）：只对
    **回退推导**的最终 exec 目标 `<host>/bin/hapsim_engine` 在 spawn 前
    取文件状态，检查范围**只有这一个文件**：
    - **判定位置**：`hapsim_run::execute` 入口、仅在 `Mode::Launch` 时，
      早于 `ensure_dedicated_data_root`/`ensure_private_dir`/conf 生成；
      拒绝路径**零写入**（data root、`run/`、实例目录、`launcher.conf`
      都不创建）。`--config-only`/`--dry-run` 不 exec，不检查。
    - `symlink_metadata` 判类型；符号链接或非规则文件（目录/FIFO/socket/
      设备）→ fail-closed 拒绝，reason `engine-not-regular`；
    - `mode & 0o022 != 0`（组或他人写位）→ 拒绝，reason
      `world-writable-file`；**不查属主**（早前的属主判据已被本条取代），
      sticky 对文件无意义；
    - exit 2（“无法启动”），不进入 exec；stderr 打印路径与 mode 证据。
    - **父目录判据不变**：`pack`/`host/`/`host/bin/` 等目录仍由既有
      `world-writable`/`world-writable-ancestor` 规则处理（本项只补
      “目录 0755 但文件本身 0777/0775”这一缺口）。
    - **不遍历依赖**：不查 `lib64`、sysroot 或任何被 exec 目标间接加载的
      文件；它们仍无 SHA/来源校验（§15）。
    - **显式 `--engine`/`$HAPSIM_ENGINE` 豁免**：与
      `--host`/`--sysroot`/`HAPSIM_PROFILES` 同谱系，按用户意图信任；
      文档化的“显式路径不做来源检查”不因本项改变。`p1.sh` 的显式
      engine 因此不受影响。
    - 缺失的回退目标**不**产生新 reason：仍走既有的 "engine not found"
      config 错误（未构建的开发 engine 保留原提示）。
    理由：目录判据看不见“0755 的 `host/bin` 里放一个 0777 的 engine”；
    组/他人可写的可执行文件可以被另一个账号替换（不需要 owner 身份），
    而 hapsim 正要 exec 它。只查最终目标、只在回退路径上查，成本固定且
    不误伤显式指定的开发/测试 engine。代价：用户自己 `chmod g+w` 的
    engine 也会被拒（需去掉组/他人写位，或用显式 `--engine`）；用符号
    链接指向 engine 的 pack 布局被 fail-closed 拒绝（显式 `--engine`
    可绕过）；检查排在 data root 校验之前，因此一个同时有坏 data root 的
    调用会先报 engine 目标错误。
    残余风险：属主/root 仍可替换该文件；检查与 `spawn` 之间存在 TOCTOU
    窗口（未用 `fexecve`）；依赖库、sysroot 与其它 pack 文件仍未按 mode
    或 SHA 检查。

18. **P4-A：只做 HAP 预检，不安装、不运行**（owner 2026-12-22 裁决）：
    P4 拆成两批。P4-A 范围固定为“ZIP 读取 + DEFLATE + 元数据校验 +
    预检输出”：
    - 第三方依赖只有 `zip` 2.4.2（`flate2` 1.1.11 后端），由 `cargo
      vendor` 落在 `vendor/` 并用 `.cargo/config.toml` 做 source
      replacement；`hapsim-hap` 只信任
      central directory 的压缩/未压缩大小与 local offset；只接受
      stored(0)/deflate(8)；ZIP64、多盘、加密条目、其它压缩方法以
      `hap-zip-unsupported` 拒绝；结构错误/CRC 不符为 `hap-zip-invalid`。
    - 路径拒绝判据：空名、NUL、以 `/` 开头或盘符、反斜杠、任一
      `.`/`..` 组件、符号链接条目；目录条目允许但忽略。
    - 上限：HAP ≤ 64 MiB、条目 ≤ 4096、central directory ≤ 4 MiB、
      每个元数据条目 ≤ 1 MiB 未压缩、声明未压缩总量 ≤ 64 MiB；inflate
      超过声明或上限立即失败，绝不“先解压再判断”。
    - 元数据：读编译后的 `module.json`（`module.json5` 是源码形态）；
      缺失时读 FA 的 `config.json`；两者都在时 `module.json` 为准，
      config.json 的 bundleName 先过 `validate_bundle_name`（非法 →
      `hap-metadata-invalid`），合法但不同 → `hap-metadata-mismatch`。
    - 预检先于一切写入与 exec（包括 profile 解析、plan、data root 与
      engine 文件检查）；`--dry-run`/`--config-only` 与 `--hap` 同用时
      只输出 OK 文档；`--verify-signature` 仍在读取 HAP 前拒绝。
    - 仍然不做：签名、ABI/API/deviceTypes/资源检查、安装布局、
      `bundle.json`、AppRunner。这些留给 P4-B+；P4-A 通过不等于 P4 完成。
    理由：先把不可信归档的解析与元数据边界做成可测试的 fail-closed
    闭环，再在它之上做任何写入/执行，避免“边解析边安装”。

19. **P4-B 第 1 轮：HAP 安装 + run 接线**（owner 2026-12-22 裁决）：
    真实 `run <bundle> --hap FILE` 在预检之后安装，engine 的
    `Bootstrap.main(args)` 与 `started` 事件留到第 2 轮。
    - 布局固定为 `<data-root>/data/bundles/<bundleName>/<versionName>/`
      （取代旧设计的 `<moduleName>-<hash>`）；`versionName` 取自
      `app.versionName`，白名单 `[0-9A-Za-z._-]`、≤64 字节、非
      `.`/`..`、不含分隔符。缺失 → `install-version-missing`，不合规 →
      `install-version-invalid`，二者都在创建 data root/加锁之前拒绝。
    - 版本根含 HAP 全部文件条目（复用 P4-A 路径/符号链接/大小上限）、
      `bundle.json`（0600，schemaVersion 1）与 `base.hap`（0600）；
      目录 0700、文件 0600；不写 `data/app`、`data/storage`、
      `data/param`。
    - 原子安装：同文件系统 `.tmp-<version>-<pid>-<n>` 构建后 `rename`；
      已有版本先改名为 `.old-...`，成功后删除；失败回滚，回滚失败报
      `install-atomic`。同版本重装幂等，不同版本共存。
    - 安装在实例锁内执行；锁被占用 → `install-locked`（不写 bundle
      目录）。I/O/权限失败 → `install-io`。全部 exit 2；`--json` 的
      `error.code` 即 reason。
    - `--dry-run`/`--config-only` 与 `--hap` 同用保持 P4-A 语义：
      只预检、零写、不安装。预检的文本/JSON 既有字段不变（版本字段只
      供安装使用）。host engine 仍是 stub（`runtime=stub
      appStarted=false`，exit 2），安装成功不得被报告为启动成功。
    - 仍然不做：engine `Bootstrap.main(args)`/`started`（第 2 轮，见第
      20 项）、AppRunner、原生库解包到 `data/app`、ABI/API/签名门禁。

20. **P4-B 第 2 轮：`main_module`/`main_function` 入口 + argv + 成功事件**
    （owner 2026-12-22 派发，2026-12-22 实现）：
    - engine 不再用 `Execute` 跑 IIFE，而是把 `classpath_abc` 与两个入口键
      交给 `native/runtime-shim`（`hapsim_runtime_start`），由后者完成
      模块实例化、导出获取、可调用校验与单个 `string[]` 调用；实际
      JSNApi 序列见 `docs/RUNTIME-FROM-IMAGE.md` §4.7。
    - Bootstrap argv 逐元素、零加工：`argv[0]` 是 bundle 名，然后
      `--instance`/`--module`、可选 `--ability` 对、可选 `--headless`、
      **总是** `--`、再按 CLI 顺序展开 want 三元组；无 want 时 `--` 是
      最后一个元素（PM 2026-12-22 确认）。engine 收集 want 而不是只打印。
    - 结果映射：`bootstrap-entry-missing` exit 2/`bootstrapOnly=false`；
      `bootstrap-failed` exit 1/`bootstrapOnly=true`；成功
      `HAPSIM-BOOTSTRAP-OK` + `reason=ok appStarted=false
      bootstrapOnly=true`；缺 `pending` 仍 `bootstrap-unverified`，绝不
      伪造 `ok`。
    - **started 事件 owner 裁决未定（A/B/C）**：当前实现**方案 A**——
      不新增 token，`HAPSIM-BOOTSTRAP-OK` + `reason=ok` 即成功事件，
      `appStarted=false`。若 owner 选 B（新增 `HAPSIM-APP-STARTED`，
      appStarted 仍 false）或 C（appStarted=true），改动集中在
      `emit_bootstrap_success()` 一处加文档/测试，不影响 argv 与结果映射。
    - 已知镜像限制：`GetExportObjectFromOhmUrl` 对缺失具名导出也返回可调
      用对象，entry-missing 只能由 fake ArkVM 注入验证。
    - host（`HAPSIM_NO_RUNTIME`）构建保持诚实：不解析入口、不伪造运行，
      `runtime=stub appStarted=false bootstrapOnly=false`、exit 2。
    - 仍然不做：`started` 事件 B/C、AppRunner、卸载/列表/去重。

21. **P5-C：本地 SA 代理/注册 + AbilityHost 最小骨架**（owner 2026-12-23
    派发，2026-12-23 实现）：
    - **代理**：`GetSystemAbilityManager` 返回本地 `ISystemAbilityManager`
      sptr（40 个界面槽、共 43 个 vtable 表项，按镜像 vtable 顺序手写；
      P5-D 起由 `vtable_check.py` 对两套独立基线逐槽比对），不再返回
      NULL；只有本地工厂缺失时才 NULL + `reason=local-factory-missing`。
      framework（`BundleMgrHelper::PreConnect`）因此真实到达
      `GetSystemAbility(401)`。代理只借用 `IRemoteBroker`/`RefBase`
      声明，无 libc++ `__n1`。
    - **stub 形状**：本地 SA stub 派生 `virtual Parcelable, virtual
      RefBase`，复现 `IRemoteObject` 的双虚基 vtable 头；镜像内联 sptr
      用 `vptr[-0x20]`（管理器单虚基用 `-0x18`）。stub **不是**完整
      `IRemoteObject`，其虚槽不可调用；这是 P5-C 的明确边界，不是缺陷。
    - **注册语义**：重复 id → `-17` 且不替换旧 stub；注销未知 id →
      `-2`；注销后 Get 回 NULL；默认 180/401 惰性注册、stub 生命周期为
      进程级（永久强引用，身份不漂移）；stub 表 64 项。
    - **Broker**：本地 stub 的 `NewInstance` 返回类型化空 sptr（日志
      `rc=-38`），不复制真实 libc++ `__h` 的 `std::function` creator，也
      不让镜像把非完整 `IRemoteObject` 包成客户端代理；其它对象保持
      P5-B 透明转发。
    - **libutils**：ipc shim 显式 `DT_NEEDED libutils.z.so`（与真实
      `libipc_single` 一致），因为本地 stub 使用真实 `RefBase`。`p5.sh`
      的受限路径场景补 libutils 的 3 文件闭包目录，保持“shim 可加载、
      转发目标不可达”的原语义。
    - **AbilityHost**：最小骨架放在 `bootstrap.js`（init/register/launch/
      destroy + `HAPSIM-ABILITY-*` 事件 + typed failure），只做生命周期；
      无 HAP/ArkUI/窗口/首帧，AppRunner 仍不存在。**`appStarted` 仍为
      false，本项不改变该口径**；`appStarted=true` 是独立裁决点。
    - **仍未做（P5-D 建议）**：真实 AppRunner、窗口/ArkUI 首帧、
      `appStarted` 裁决；如需真实服务语义，还要补 180/401 的实现、完整
      `IRemoteObject` 虚表或真实 IPC wire/DBinder/死亡与刷新 recipient。

22. **P5-D spike：etsstdlib / 窗口 / 首帧可行性**（owner 2026-12-23
    派发，spike 2026-12-23 完成；**只验证，不实现 P5-D**）：
    - **实验开关**：入口是 CLI `--with-etsstdlib`；它只把 conf 键
      `etsstdlib_abc` 写进 `launcher.conf`（engine 只读 conf），默认
      关闭；关闭时 conf 不含该键、engine 不打 `ETSSTDLIB` 行。
      engine 在 bootstrap 前把该 abc 交给同一 `JSNApi::Execute`；读
      panda 头预检，版本 > `0xff` 时以
      `reason=etsstdlib-unloadable` / exit 2 失败关闭，不把 1.2 文件交给
      1.1 libpandafile（后者会 abort）。
    - **硬结论 1（B1）**：镜像 `/system/etc/etsstdlib.abc` 是 ArkTS
      static 1.2（`0x07000100`，与 `etsstdlib_bootabc.abc` 同一文件，
      1,991,776 B），1.1 JSNApi 不能执行；真实消费者是 static VM /
      es2panda。按字面“加载 etsstdlib”=换运行时（large，推翻 1.1
      JSNApi 假设）；本 spike 不改运行时。
    - **硬结论 2（B3）**：`Rosen::WindowManager` 客户端存在，但
      `GetSystemAbility(4606)` 恒 `miss`（`GetWindowStyleType=0`）；
      `foundation.json` 的 4606 实现 `libwms.z.so` 在 system/sys_prod/
      vendor 全部分区不存在，镜像里只有 SceneBoard 的 ArkTS 应用包。
      真实 WMS 无法从本镜像拉起；local-SA/`libwm` 拦截是可行方向。
    - **硬结论 3（B4/B6）**：`render_service` 是独立 SA 进程
      （`graphic.cfg`，gid `composer_host`，bootevent
      `renderservice.ready`），需要 composer HDI/GPU；本机（WSL2）无
      `/dev/dri`、`/dev/mali0`。真实 RS 不作为本机验收路径；首帧需
      软件帧 sink，或接受 P0.6 式 CPU Skia 的边界。
    - **可加载性（非卡点）**：在镜像搜索顺序 + shim 注入契约下，
      `libruntime.z.so` 与 `libace_compatible.z.so` 均可 `RTLD_NOW`
      加载（390 对象）；`UIContent`/`AceContainer`/`JsAcePage` 符号在。
      手工搭环境必须同时设 `HAPSIM_SHIM_DIR`（否则 shim 可能把同
      SONAME 的另一份 shim 当真实库；spike 里表现为动态链接器自旋，
      见 `spikes/p5d/README.md` B7）。这是工具/契约问题，不是 UI 库
      卡点。
    - **口径不变**：`appStarted=false`；首帧事件与真实启动信号仍是
      独立裁决点，本 spike 不提交 `appStarted=true`。
    - **结论/建议：有条件 GO**——若“首帧”=软件渲染 + 假窗口 + 非
      etsstdlib 页面执行，则按 P5-D0（页面执行路线，新决策门）→
      P5-D1（帧 sink）→ P5-D2（`libwm` 拦截/本地 Window）→ P5-D3
      （UIContent 首帧）推进；若必须“真实 etsstdlib + 真实 WMS + 真实
      RS”，本镜像/本机 **no-go**（两处实现缺失 + 一处换引擎级工作）。
      卡点量级、证据命令与分期详见 `spikes/p5d/README.md`。

23. **P5-D0 页面执行路线决策门**（owner 已按 spike「有条件 GO」裁到
    D0→D3，`spikes/p5d/README.md` §8；2026-12-23 实现）：
    - **裁决路线**：保留 1.1 JSNApi，页面走 bootstrap 提供的 ArkUI
      facade；不加载镜像 `etsstdlib.abc`，不需要 static VM。首帧定义仍为
      「软件渲染 + 假窗口 + 非 etsstdlib 页面执行」。
    - **开关**：CLI `--with-arkui`（conf 键 `arkui_page_abc` /
      `arkui_page_exports` / `arkui_page_module` / `arkui_page_entry`），
      默认关闭。关闭时 conf 不含这四个键，bootstrap/engine 不打任何
      `ARKUI` 行，输出逐字节不变；`appStarted=false` 不变。
     `arkui_page_exports` 指向构建期 manifest（`<page abc>.exports`，
     由 `arkts/page/build.sh` 对 abc 跑 `ark_disasm` 解析 module record 的
      `LOCAL_EXPORT` 行生成，原子写；构建时要求非空且含 `main`、
      `arkuiRender`）。
    - **硬发现（D0 新增）**：1.1 `EcmaVM` 一个进程只执行一个 abc——第二次
      `ExecuteModuleBufferSecure`（以及 `Execute`/`ExecuteModuleBuffer`/
      `ExecuteModuleFromBuffer`/`ExecuteSecureWithOhmUrl`）对任何 buffer 都
      失败（可重跑探针：`spikes/p5d/two_abc_probe.c` +
      `run-two-abc-probe.sh`，默认不接门禁）。因此页面不能是 bootstrap
      之后另跑的 page abc；D0 按真实应用
      形态把 bootstrap + 页面合进同一 record（`hapsim-arkui.abc`，导出
      `main` + `arkuiRender`），只执行一次。facade 全局在 `main` 运行时装，
      晚于模块实例化，故页面类在 `arkuiRender()` 内创建（偏差已记录）。
    - **装饰器**：es2abc 拒编 `@Component`（`Decorators are not valid
      here`）；D0 用手写等价形式（`ViewPU` 子类 +
      `observeComponentCreation2` + `Column`/`Text`），生成与校验见
      `arkts/page/`（`build.sh` 用 `ark_disasm` 生成 `LOCAL_EXPORT`
      manifest 并断言 `main`/`arkuiRender` 在内，缺一即构建失败）。
    - **facade 最小集**：hello 页实际只加载 `ViewPU`/`Column`/`Text`；ams
      真实 HAP 的 `tryldglobalbyname` 清点为 68 个去重名字 / 1690 次调用
      （完整清单与复现命令见 `spikes/p5d/ams-globals.txt`），逐项「实现/
      延后」见 `arkts/page/README.md`。缺的全局在页面执行时报
      `ReferenceError` → `arkui-page-failed`，不静默。
    - **证据**：`HAPSIM-ARKUI-FACADE-OK` → `HAPSIM-VIEW-TREE n=2
      types=Column>Text text="hello"` → `HAPSIM-FRAME-SINK-CALL` →
      `HAPSIM-ARKUI-PAGE-OK`，`appStarted=false`。验收
      `tests/integration/p5d0.sh`；宿主语义测试在
      `arkts/bootstrap/selftest.js`。
    - **类型化失败**：`arkui-page-missing` / `arkui-page-invalid` /
      `arkui-page-entry-missing` / `arkui-page-failed`（exit 2），facade
      安装失败为 `bootstrap-failed`（exit 1），sink 失败为 `sink-call` →
      `arkui-page-failed`；全部 `appStarted=false`，失败不打印成功事件。
      entry 预检在 launcher 做，**构建期 `LOCAL_EXPORT` manifest 是唯一
      导出真相源**（未鉴真，边界见下）：
      1. manifest 路径为空/不可读 → `reason=page-invalid
         detail=manifest-missing`；manifest 无可解析行 →
         `detail=manifest-parse`；两者 exit 2，绝不执行；
      2. entry 不在 manifest（整行精确匹配，去 CR/首尾空白，UTF-8 原样）
         → `page-entry-missing`；
      3. 交叉核对：entry 还必须是 abc panda 字符串表的完整条目（ULEB128
         长度标签 + 精确字节 + NUL），否则同样 `page-entry-missing`——
         挡住 manifest 与 abc 不匹配。只作为其它名字子串出现的文本（如
         `Render` 在 `arkuiRender`/`initialRender` 内）不是完整条目，
         即使 manifest 有一行也必须拒绝（p5d0.sh 的第四个 mismatch 用例）。
      **限定（鉴真边界）**：manifest 是同目录、**未签名**的文本文件，权限
      与 abc 相同；能写 abc 的人也能伪造导出集。交叉核对只保证 manifest
      与 abc 同属，**不是鉴真**。D1/D2 若允许用户自带 page abc/entry，必须
      重评鉴真（签名或构建期绑定）。
      manifest 由 `arkts/page/build.sh` 用 `ark_disasm` 从 module record 的
      `LOCAL_EXPORT` 行生成，与 abc 同目录安装。**不再有「读字符串表猜
      导出」的路径**：字符串表只能证明「名字是表条目」，不能证明「是
      导出」——`initialRender`/`hello`/`ViewPU` 都是合法表条目但不是导出，
      旧实现会让镜像 `GetExportObjectFromOhmUrl` 对未知名字回退执行首个
      导出并打印完整假 `PAGE-OK`。上一批「按长度标签精确匹配才不会误报」
      的措辞随之作废。
    - **量级/边界**：D0 完成；P5-D1（CPU Skia + 自有帧 sink）约 1–2 周，
      不需要 static VM、不需要真实 WMS/RS。像素、窗口、`UIContent` 首帧
      仍属 D1–D3，本项不做。

24. **P5-D1 软件帧 sink**（owner 2026-12-23 派发；2026-12-23 实现）：
    - **开关**：CLI `--frame-out FILE`（必配 `--with-arkui`）、
      `--frame-size WxH`（默认 320x240）、`--frame-format rgba|pam|png`
      （默认 rgba）、`--frame-force`。只写 conf 键 `frame_out` /
      `frame_size` / `frame_format` / `frame_force`；关闭时 conf 与输出
      逐字节不变。`--frame-size`/`--frame-format`/`--frame-force` 无
      `--frame-out` 是参数错误；`--frame-out` 无 `--with-arkui` 也是参数
      错误，绝不静默忽略。`--with-arkui` 无 `--frame-out` 保持 D0。
    - **光栅后端裁决**：**自写最小光栅**（实色矩形 + 8×8 ASCII 点阵字体），
      不使用镜像的 `libskia_canvaskit.z.so`。证据（`spikes/p5d/README.md`
      §9）：Skia 的 CPU 路径实际可用（`SkSurfaces::WrapPixels` +
      `SkCanvas::drawRect` 在探针里画出正确像素，与 ArkTS 运行时同进程
      共载也成功），但该 so 只在 `.work/sysroot-p06`（273 MB graphics
      闭包），主 `.work/sysroot` 没有；采用它会把硬性的 P3/P5-D0 门禁
      绑到 p06 + EGL/GLESv3/ICU，并在 ArkTS 宿主进程里混用两个
      libc++；自写光栅无依赖、无字体文件、确定性可复现，约 300 行。
      字体表 `native/framesink/frame_font8x8.h` 由 Lat7 VGA8 PSF 生成；
      非 ASCII 码点发 WARN 并画占位块。
    - **数据通路**：`arkuiRender()` 在 flush 结果里返回 `draw` 字符串
      （见 §7.13 的 `HAPSIMDRAW 1` 格式）；runtime shim 用
      `ObjectRef::Get` → `StringRef::ToString/Utf8Length/WriteUtf8` 取出，
      `native/framesink` 在 C 侧解析/光栅/写盘。JS 不碰 fs。实现细节：
      页面用多次 `+=` 拼 draw 串，得到真的 ConsString（TreeString）rope。
      **本镜像运行时实测**：shim 的第一次调用 `Utf8Length` 内部走
      `EcmaString::Flatten`（反汇编可见），`WriteUtf8` 也通过
      `GetUtf8DataFlat`/`WriteToFlat` 完整序列化 TreeString；用固定大小
      缓冲、完全不调 `Utf8Length` 的诊断仍收到全部字节。也就是说
      “1.1 只写第一段”的旧说法对本运行时**不成立**。页面仍用
      `String.fromCharCode` 重建为扁平串，作为对旧/变体运行时的可移植
      防御；p5d1.sh 以该 rope 形状建页并断言整串到达（最后一行 `text`
      必须落到像素上）。把扁平化换成 `return text` 的突变在本镜像是
      **绿**（记录在案，不是门禁缺口：本运行时本来就完整序列化）。shim
      侧用 `calloc` 清零缓冲区，因为 `Utf8Length` 返回 length+1（为 NUL
      留位）且不同版本对 `WriteUtf8` 的终止符处理不一致；`calloc` 让
      终止符始终确定。以上行为实测并写入
      `arkts/bootstrap/selftest.js` 与 p5d1.sh 的回归。
    - **最小布局规则**：Column 纵向堆叠，默认 padding=8、space=4，
      `Column({space,padding})` 可覆盖；Text 默认 fontSize=16，以
      `fontSize` 的 8 像素整数倍绘制在 `(x+padding, y+padding)`，
      `Text(v,{fontSize})` 可覆盖。明确不是 ArkUI 布局。
    - **输出与可验证性**：RGBA8+明文头 / PAM / PNG（引擎侧 stored
      deflate，PNG 为可选格式，未采用“CLI 侧 Rust + flate2”的建议，理由：
      不加新依赖、与 PNG 失败 token 同处 C 侧）。PNG 的 2 MiB 上限判在
      **最终文件字节**（全部 chunk），不是裸 deflate 载荷。文件名/大小/
      帧号/哈希写在 `HAPSIM-FRAME-WRITE`；`hash` 是整个文件的 SHA-256，
      与 `sha256sum` 及两次运行的 `cmp` 一致。`path=` 经与 bootstrap
      `sanitizeToken` 同规则的消毒（控制字符去掉、安全集外替换 `_`、截到
      64 个 UTF-16 code unit），事件行按单字段读取；真实路径以 conf/
      realpath 为准（见 §7.13 契约）。
    - **安全面**：尺寸每边 `1..=4096`、总像素 `<=2,097,152`（RGBA 分配
      上限 8 MiB，乘法不溢出）；输出路径 realpath 必须落在实例目录内
      （拒绝 `..`、绝对路径、符号链接逃逸）；默认 `O_EXCL` 拒绝已有文件，
      `--frame-force` 才覆盖；`O_NOFOLLOW|O_CLOEXEC`、0600，失败清理。
    - **类型化失败**：`frame-size-invalid` / `frame-sink-open-failed` /
      `raster-failed` / `png-encode-failed`（exit 2、`appStarted=false`、
      无 `PAGE-OK`/`FRAME-WRITE`），见 §7.13 表。
    - **验收**：`tests/integration/p5d1.sh`（像素采样、字节确定性、开关
      关闭等价、四类失败、路径逃逸/覆盖/尺寸上限、PAM/PNG），已接入
      `run-all.sh` 于 P5-D0 之后；宿主语义在
      `arkts/bootstrap/selftest.js`，Rust 侧在 plan/launch/cli 单测。
    - **事件回显消毒（P5-D2 第 0 步，2026-12-23）**：消毒器从
      `runtime_shim.c` 提到共享的 `native/engine/event_sanitize.{c,h}`
      （`hapsim_sanitize_event_value`，规则与 `sanitizeToken` 相同：去
      C0/C1/U+2028/U+2029、安全集外替换 `_`、截到 64 个 UTF-16 code
      unit + `...`）。launcher 的 10 处 HAPSIM 事件回显（`instance=`/
      `dir=`/`abc=`/`conf=`/`size=`/`path=`/`module=`/`entry=`）与 runtime
      shim 的 `path=`/`module=`/`entry=` 都改用消毒值；schema/常量键不变，
      权威路径仍是 conf/realpath。`p5d0.sh`/`p5d1.sh` 逐字段手改 conf 注入
      ` appStarted=true`（entry/module/path/dir/abc/size），断言事件行
      `appStarted=` 恰一次且为 false（`abc=` 只在 `BOOTSTRAP-OK`，该行按契约
      无 appStarted 字段，断言其单字段且事件流无伪造键）。
    - **边界**：D1 只做 CPU 帧文件，不做窗口、`UIContent`、真实 RS
      （D2/D3），`appStarted` 仍 false。

25. **P5-D2 本地窗口 facade（路线 A）**（owner 2026-12-23 裁决；2026-12-23
    实现）：
    - **范围**：同 SONAME `libwm.z.so` + 本地 `Window` 派生对象，只服务
      **我们自己的** native facade；四条硬约束与“无 ACE 兼容承诺”见
      §18.3。`UIContent`、真实 RS、ACE/AbilityRuntime 调用方仍是 D3。
    - **开关**：CLI `--with-wm` 只写 conf 键 `wm_on = 1`（off 时 conf 与
      D1 逐字节相同）；**必须**同时有 `--frame-out`，缺任一侧都是显式
      参数/配置错误（`wm-without-frame`），绝不静默降级。`appStarted`
      仍恒 false。
    - **生命周期**：engine 在页面返回 draw 串后 `Window::Create`
      → `Show`（Show 内通过回调调用**同一个** `hapsim_frame_sink_write`，
      所以帧号/哈希与 `HAPSIM-FRAME-SINK-CALL`/`FRAME-WRITE` 一致）→
      `Destroy`。事件 `HAPSIM-WM-SURFACE`/`-CREATE`/`-SHOW`/`-DESTROY`
      各一次且有序（SURFACE→CREATE→SHOW→FRAME-WRITE→DESTROY→PAGE-OK），
      均带 `instance=`/`window=`（SHOW 另带 `frame=`）与
      `appStarted=false`；所有值经共享消毒器。消毒在这里是**纵深防御**：
      当前输入面不含自由文本——`instance` 走 launcher 白名单，
      `window_name=hapsim-<instance>`，失败 `detail` 为字面量——但 facade
      的 C ABI 不依赖调用方守规矩，`wm_probe` 用含空格/`=`/控制字符的
      敌意 instance、window 名与 sink detail 断言显示值被替换为 `_`、无
      伪造字段，且权威 `out->detail` 保持原值。
    - **surface 语义**：就是 D1 frame sink 句柄，不是 `RSSurfaceNode`；
      `GetSurfaceNode()` 返回 null + `HAPSIM-WM-SURFACE
      surface=none detail=rs-surface-not-provided`；engine 不会给它
      `RSUIContext`，也不构造任何 RS 对象。
    - **Context 桩**：`HapsimContext` 实现 `AbilityRuntime::Context` 的
      纯虚面（安全空值，bundleName 记录 `com.hapsim.bootstrap`，
      `GetProcessName()` 为 `hapsim`），只用于满足 `Window::Create` 的
      签名；不提供假 UI/系统能力，D3 再扩展。
    - **构建**：仓库内 shadow `__config_site`（`_LIBCPP_ABI_NAMESPACE=__h`）
      + `-nostdlib++` + 主 sysroot 的 `libc++.so`/`libutils.z.so`；
      DT_NEEDED 恰为 `{libc++.so, libutils.z.so, libc.so}`（`p5d2.sh`
      断言，绝无 p06）。动态导出面只有 `WindowOption` 的 5 个成员与
      `hapsim_wm_*`，**不含任何 `Window::Create` 重载**（见 §18.3 硬约束
      2）。本地对象只对它在 `native/wm/local_window.cpp` 里**实际
      override 的**那组 `Window` 虚方法显式失败
      （`WM_ERROR_DEVICE_NOT_SUPPORT` + `HAPSIM-WM-UNIMPL`）；其余未
      override 的 `Window` 虚方法沿用基类默认，属 D2 已知偏差，D2 调用
      路径不触及。`p5d2.sh` 断言正常路径不会调用它们，并用 `wm_probe`
      直接调 `Hide`/`Resize` 钉住显式失败。
    - **类型化失败**：`wm-create-failed` / `wm-show-failed` /
      `surface-unavailable`（+ 防御性的 `wm-destroy-failed`），exit 2、
      无 `PAGE-OK`/`FRAME-WRITE`，见 §7.13 表。
    - **验收**：`tests/integration/p5d2.sh`（DT_NEEDED、导出白名单、
      本地/镜像 vtable 基线 + 变异自测、开关校验、off 等价、Create/
      Show/Destroy 事件与像素、三类失败、`wm_probe`），已接入
      `run-all.sh` 于 P5-D1 之后；Rust 侧 plan/launch/CLI 单测与
      `run_contract.rs` 覆盖 `wm_on` 只写一次与 `--with-wm` 无
      `--frame-out` 的 exit 2。
    - **边界/偏差**：主 sysroot 没有镜像 `libwm.z.so`（只在
      `.work/sysroot-p06`），所以镜像侧 vtable 用**已提交的实测基线**
      （`native/wm/surface/vtable_image_baseline.txt`，见 §18.3）锁定；
      `vtable_check.py --image-so` 只是有镜像副本时的额外检查，不是门禁
      依赖（不引入 p06）。

### 18.2 仍未决

1. **51 个占位 SA id 与真实 id 对齐**：实现某个 SA 时改用
   `system_ability_definition.h` 的真实常量，并同步 `capabilities`。
2. **framework 可达的 SA**：等 P5 的 `libsamgr_proxy`/`libipc_single`
   同 SONAME native shim，把 registry-local 的手写 SA 接到真实调用路径。
3. **env/搜索顺序**：P5-A 已让“调用方没有 `LD_LIBRARY_PATH` 时”的 18 项
   镜像 fallback 顺序真正生效（launch 用它作基底，再前置 shim 目录）；
   调用方已有值时只前置、不重排（含非 UTF-8 分量按原字节保留）。仍开放：
   conf `env` 中除 `LD_LIBRARY_PATH` 以外的条目、调用方已有值时的顺序
   策略、以及非 shim 环境变量的落地方式。
4. **exit 2 是否拆分**：P4 有了 HAP 预检/安装失败等更多原因后重新评估
   （例如安装失败与无法启动是否分码）。
5. **started 事件的 A/B/C 方案**：P4-B 第 2 轮先按方案 A 落地（不新增
   token，`HAPSIM-BOOTSTRAP-OK` + `reason=ok` 即成功事件，
   `appStarted=false`）。owner 若选 B（`HAPSIM-APP-STARTED`，
   appStarted=false）或 C（appStarted=true），只需改
   `emit_bootstrap_success()` 一处并同步文档/测试；在此之前
   `appStarted=true` 仍只属于 P5 AppRunner。
6. ~~**P5-D 路线二选一（spike 后新增）**~~ **已裁决**：owner 选 (a) 保留
   JSNApi 1.1 + bootstrap ArkUI facade，按 P5-D0→D3 推进（见 §18.1 第 23
   项）。P5-D0 已实现；static VM（b）不采用。窗口/真实 RS 仍是 D2/D1 的
   独立卡点，证据见 `spikes/p5d/README.md`。
7. ~~**P5-D2 路线（A/B）待 owner 裁决**~~ **已裁决并实现**：owner 选 A
   （同 SONAME `libwm.z.so` + 本地 `Window` 派生对象），P5-D2 已落地，
   契约见 §18.3、决策见 §18.1 第 25 项。评估证据在
   `spikes/p5d/README.md` §10。镜像头漂移实测为 `SetPrivacyMode` 主组
   slot **108** vs 源码 **88**（§10.2 早期写的 103 是重复减去 address
   point 的算术笔误；`vtable_check.py` 实测 108，基线已按 108 锁定）。
   B（4606 本地 stub）不采用：不能免掉真实 libwm 与 p06 闭包。

### 18.3 P5-D2 窗口契约（本地 libwm facade）

**适用范围（先说边界）**：本节只描述 `native/wm/` 的本地
`libwm.z.so` 与其唯一调用方——我们自己的 native window facade
（`facade.cpp` → runtime shim → engine）。调用方与本地 `Window` 用
**同一份头文件、同一次构建**，ABI 自洽仅在此范围内成立。

**四条硬约束**（owner 派发，D2 实现必须逐条满足）：

1. **只对我们的调用方自洽**：不承诺镜像预编译的 ACE/AbilityRuntime
   能直接虚调用本地 `Window` 对象，也不承担任何兼容含义。理由：镜像
   `window.h` 在主组 `SetPrivacyMode` slot 108，源码 7.0.0.21 是 88
   （实测，差 20），逐槽布局不同；把本地对象交给镜像消费者就是踩错
   slot。D3 若要 ACE 调用本地窗口，必须先固定与镜像同版本的窗口头，
   再走 vtable 基线。
2. **加载期 fail-closed：动态导出面不含任何 `Window::Create` 重载**
   （PM 2026-12-24 裁决 A：同签名 Create 也已移除），所以任何外部绑定
   都不可能——facade 的 Create 调用是同库内部链接，不进动态表。版本
   脚本（`native/wm/surface/wm.map`，节点 `1.0`、`local: *`）仍导出
   `WindowOption` 的 C1/C2/`SetWindowName`/`SetWindowType`/
   `SetWindowMode`（`WindowOption` 单独不能构造 `Window`）与
   `hapsim_wm_{create,show,destroy,version}`。其余 `Window` 重载/全局
   入口（`Find`/`GetTopWindow*`/`WindowSceneSessionImpl`/`WindowImpl`
   等）在加载期缺符号即失败；**绝不 dlopen 真实 libwm**，也不伪造成功。
   `p5d2.sh` 用 `nm -D --defined-only` 的 mangling 前缀与去修饰名
   （`nm -DC`）双查断言“零 `Window::Create`”，并逐符号断言其余白名单；
   `wm_probe` 在 `dlopen` 成功后用 `dlsym` 精确名与 `.dynsym` 家族前缀
   扫描复核整族缺失。
3. **构建门禁**：`p5d2.sh` 断言 `readelf -d` 的 DT_NEEDED 恰为
   `{libc++.so, libutils.z.so, libc.so}`（并用“多一个
   libace_compatible.z.so”做自测，证明断言会红）；vtable 基线检查
   （`native/wm/vtable_check.py`）断言本地对象 506 表项 / 503 函数表项
   与命名 slot（0 `GetSurfaceNode`、54 `Destroy`、57 `Show`、88
   `SetPrivacyMode`、162 `SetUIContentByName`），并锁定镜像
   `WindowSceneSessionImpl` 主组 692、镜像 `SetPrivacyMode` 108、源码
   88。基线文件的 3 处篡改自测必须全部被拒。
4. **只用主 sysroot**：构建/链接/运行都在 `.work/sysroot`（+ SDK
   clang）上完成；任何需要 p06 闭包的步骤都不做，遇到即停并报告。
   镜像 `libwm.z.so` 只在 `.work/sysroot-p06`，因此镜像侧 vtable 由
   `native/wm/surface/vtable_image_baseline.txt` 的**实测基线**锁定；
   `--image-so`/`HAPSIM_WM_IMAGE_LIBWM` 只是有副本时的额外核对。

**surface 与 Context 语义**

- surface = D1 frame sink 句柄（`HapsimFrameConfig` + 写回调），不是
  `RSSurfaceNode`。`GetSurfaceNode()` 恒返回 null，并发
  `HAPSIM-WM-SURFACE surface=none detail=rs-surface-not-provided
  appStarted=false`；sink 句柄缺失时 `create` 直接
  `surface-unavailable`（`detail=sink-handle-missing`）。不构造任何
  RS 对象。
- `HapsimContext` 是 `AbilityRuntime::Context` 的最小桩（D3 扩展）：
  36 个纯虚方法返回安全空值，bundleName 为 `com.hapsim.bootstrap`，
  `GetProcessName()` 为 `hapsim`。它只满足 `Window::Create` 的签名，
  不声称有任何 UI/系统能力。

**事件与失败**（详见 §7.13 表）

```
HAPSIM-WM-SURFACE surface=none detail=rs-surface-not-provided appStarted=false
HAPSIM-WM-CREATE instance=<i> window=hapsim-<i> surface=frame-sink appStarted=false
HAPSIM-WM-SHOW instance=<i> window=hapsim-<i> frame=<n> appStarted=false
HAPSIM-WM-DESTROY instance=<i> window=hapsim-<i> appStarted=false
HAPSIM-WM-FAIL reason=<wm-create-failed|wm-show-failed|surface-unavailable|wm-without-frame|wm-destroy-failed> [detail=<d>] appStarted=false
```

`frame=<n>` 必须等于同次 `HAPSIM-FRAME-SINK-CALL` 与
`HAPSIM-FRAME-WRITE` 的帧号，`hash` 必须是帧文件 SHA-256（Sink 只有
一份实现，Show 通过回调调用 `hapsim_frame_sink_write`）。事件顺序为
SURFACE → CREATE → SHOW → FRAME-WRITE → DESTROY → PAGE-OK；失败路径
`appStarted=false`、无 `PAGE-OK`/`FRAME-WRITE`，且已创建的窗口仍会
`Destroy`。

**未实现的方法（限定为实际 override 的那一组，不是普遍性质）**：本地
对象只在 `native/wm/local_window.cpp` 里对它**实际 override 的** `Window`
虚方法显式失败：共 12 个 override，其中 3 个实现 D2 路径
（`Show`/`Destroy`/`GetSurfaceNode`），9 个显式失败（打印
`HAPSIM-WM-UNIMPL method=<m> result=unsupported appStarted=false`，返回
`WM_ERROR_DEVICE_NOT_SUPPORT`）。其余 `Window` 虚方法**未 override**，
沿用基类默认；源码 `window.h` 实测 `Window` 类共 486 个虚方法，其中
未 override 且默认实现含 `return WMError::WM_OK;` 的有 148 个（157 个
含该 return，9 个已被本对象 override）。这些“未 override 且基类返回
`WM_OK`”的方法是 **D2 已知偏差**，D2 调用路径不触及（不是“所有未实现
方法都显式失败”的普遍承诺）。`p5d2.sh` 断言正常路径日志里没有
`HAPSIM-WM-UNIMPL`；`wm_probe` 直接调 `Hide`/`Resize`，断言打印
`HAPSIM-WM-UNIMPL method=…` 且返回 `WM_ERROR_DEVICE_NOT_SUPPORT`，把
`Hide` 或 `Resize` 改成返回 `WM_OK` 会红。

## 19. `hapsim run --via-emulator`（独立执行路径，默认关闭）

`--via-emulator` 是产品特性，不是 spike：一条命令完成既有 HAP 预检 →
设备选择 → 安装 → 启动 → 采证（截图 / UITree / hilog）→ 结构化事件与
退出码。默认关闭；关闭时与既有 engine 路径逐字节相同（`--config-only`
文本、`--dry-run --json` plan 文档、`--dry-run --json` 预检文档与一次
Launch 的 `HAPSIM-RUN` 行都锁在 `tests/integration/golden/`，由
`tests/integration/p5d3e.sh` 每次比对）。

**不改变** engine exec、launcher.conf、plan JSON、既有 `HAPSIM-RUN` 事件
与退出码；P1–P5 的裁决语义不变。开启时**不启动 engine**，也不伪造
engine 字段。

| 项 | 契约 |
|---|---|
| stdout | **进入 `run_emulator` 之后**恒为一个 JSON 文档（`schemaVersion: 1`、`viaEmulator: true`、`bundle/module/ability/hap/hapSha256/device/evidenceDir/evidence/hilogLines/hilogTag/packages/appStarted/exitCode`，失败时另有 `failureReason` 与 `failureDetail`），无论是否 `--json`。接管前的用法/解析、HAP 预检、profile 失败沿用既有 CLI 错误契约：`--json` 时 stdout 是既有 error 文档（无 `viaEmulator` 键），无 `--json` 时 stdout 为空；调用方不能假设 exit 2 时 stdout 一定是 JSON |
| stderr | `HAPSIM-EMU-START/INSTALL/LAUNCH/COLLECT`，失败时单个 `HAPSIM-EMU-FAIL reason=<token> detail=<sanitized>`；多包时另有 additive 的 `HAPSIM-EMU-INSTALL pkg=<i>/<n> module=<m> ok` 与 `HAPSIM-EMU-ROLLBACK pkg=<i>/<n> module=<m> ok\|failed`；不打印伪造的 `HAPSIM-RUN exit` |
| reason | `hdc-missing` `emulator-not-running` `device-ambiguous` `install-failed` `launch-failed` `collect-failed` `evidence-dir-invalid` `config` |
| exit | 0 成功；1 设备/安装/启动/采集失败；2 配置/环境（非法组合、包角色/bundle 错误、hdc 缺失、evidence 目录非法） |
| `appStarted` | 只有“启动成功且采证成功”才为 true；安装/启动/采集失败恒 false |

逐 token 退出码（`run --via-emulator`；O5 record 的差异见下方 O5 表）：

| reason | exit |
|---|---|
| `hdc-missing` | 2 |
| `emulator-not-running` | 1 |
| `device-ambiguous` | 1 |
| `install-failed` | 1 |
| `launch-failed` | 1 |
| `collect-failed` | 1 |
| `evidence-dir-invalid` | 2 |
| `config` | 2 |

**重复 `--hap`（P6-2C，窄口径 HSP）**

- **只在 `--via-emulator` 下允许**；列表就是安装顺序，**不重排、不解析
  依赖、不扫描同目录找 HSP**。engine 路径（`run --hap` 不带
  `--via-emulator`）仍只接受一个 HAP，多给一个是 usage error、exit 2，
  错误同时点名 `--hap` 与 `--via-emulator`。
- **预检先于任何 hdc 调用与 data root 写入**：每个包走
  `hapsim_hap::preflight_with(EmulatorPackage)`，它只放宽 P6-2B 的两条
  “单 HAP”拒绝（`module.type == "shared"`、非空 `module.dependencies`），
  ZIP/metadata/名字校验面与 `preflight` 完全相同。任一包预检失败 → 直接
  exit 2，一个包都不装。单 `--hap` 同样走 `EmulatorPackage`：声明
  `module.dependencies` 的 entry 会进入安装并由设备以 `install-failed`
  失败（exit 1），不在预检拒绝；`hapsim <hap>` 与 engine 路径仍保持
  P6-2B 的 `hap-shared-module`/`hap-module-dependency` exit 2。
- **角色与 bundle**：恰好一个 `module.type != "shared"` 的包是 entry
  （提供启动的 bundle/ability、顶层 `hap`/`hapSha256`），其余必须
  `shared`；所有包的 `app.bundleName` 必须相同且等于位置参数。角色错误
  （0 个/多个非 shared；n≥2 时任一个包的 `module.name` 不是
  `^[A-Za-z0-9_.]+$`；单 `--hap` 没有回滚路径，不要求 token）
  → `hap-package-role`；bundle 不一致 → `hap-bundle-mismatch`；均 exit 2、
  错误点名第几个 `--hap`、路径与模块。entry 不是最后一个包时只打
  `HAPSIM-WARN emulator-entry-not-last`（stderr，不阻断、不改退出码）。
- **安装/回滚**：按给定顺序逐包
  `hdc -t <device> install -r <file>`，每包都必须看到
  `install bundle successfully`（hdc rc=0 不算成功）。任一包失败 →
  把**本次已成功安装**的包按相反顺序 best-effort 卸载（每包都用模块级
  `bm uninstall -n <bundle> -m <module>`；镜像实测 entry 也只移除该
  module，反序回滚因此逐包成功；不用一次删整 bundle 的
  `hdc uninstall <bundle>`），
  报 `install-failed`（多包 detail 点名包序号/module 与 hdc 输出摘要，
  并附回滚结果）、`appStarted=false`、exit 1，且不产生证据文件。
- **JSON `packages`（additive，schemaVersion 仍 1）**：按安装顺序记录
  `role`（entry/hsp）、`hap`、`hapSha256`、`module`、`install`
  （ok/failed/skipped），尝试过回滚的包另有 `uninstall`（ok/failed）。
  顶层 `hap`/`hapSha256` 保持 entry 的值。单 `--hap` 的 `packages`
  长度为 1；既有字段、事件与退出码不变。
- **安全不变式**：回滚参数只能由常量与已校验 token 拼成（bundle/module
  走 `is_app_token`；n≥2 时所有包的 `module.name` 在 hdc 之前校验，单
  `--hap` 无回滚命令，不要求 `module.name`）；子进程
  仍是 argv 数组，无 host shell。
- **已知限制**：无法区分“本次新装”与“设备上原先已装”（`install -r`
  会覆盖），回滚按“本次已装”处理；本批不做 `bm dump` 预探测。engine
  路径不支持多包/HSP。

**启动与就绪**：launch 先对目标 bundle 做 best-effort `aa force-stop`
（`install -r` 可能仍在拆除旧进程，紧接着的 `aa start` 会丢失启动请求并
留下空窗口），再 `aa start`。`aa start` rc≠0 立即 `launch-failed`；rc=0
但缺 `start ability successfully` 是 aa 异步 stop/start 的竞态，最多
重试 3 次（间隔 0.5 s）。随后等待目标应用真正拥有窗口：用固定 guest
路径轮询 `uitest dumpLayout -b <bundle>`，输出含 `DumpLayout saved to`
且 dump 描述一个真实窗口（至少一个 `attributes.type` 非空的节点）才继续
采证。旧判据把「dump 里出现 bundle 字符串」当成窗口存在，实际依赖的是
`uitest dumpLayout -b` 在 `attributes.bundleName` 里的回显——那是框架实现
细节，也容易被误读成「应用显示了自己的 bundle」；新判据直接看窗口是否被
填充，不再依赖该回显。上限 15 秒
（`HAPSIM_EMU_READY_MS` 可覆盖，供 fake hdc 门禁压到 0），超时以
`collect-failed` 失败且不创建任何证据文件。因此证据（截图与 UITree）一定
对应目标应用，而不是启动瞬间的 launcher。

**安全不变量（代码强制，不是约定）**：

- 子进程一律 `std::process::Command` 的 argv 数组，绝不拼 host shell；
- hdc 唯一的远程 shell 参数只由固定常量与匹配 `^[A-Za-z0-9_.]+$` 的
  bundle/module/ability、匹配 `^[A-Za-z0-9_.-]+$` 且首字符非 `-` 的 hilog tag
  组成；多包回滚的 `bm uninstall -n <bundle> -m <module>` 同样只用
  预检后通过 `is_app_token` 的 token（所有包的 `module.name` 在 hdc
  之前校验）；
  device id 匹配 `^[A-Za-z0-9_.:-]+$`；
  guest 临时路径是固定常量，用户文本永不进入 guest shell；
- evidence 目录按词法规范化后必须留在实例根内；逐级 `lstat`，目录须为
  本人拥有、非符号链接、非组/其他可写；文件
  `O_CREAT|O_EXCL|O_WRONLY|O_NOFOLLOW`、0600，目录 0700；同名证据文件已
  存在即失败（绝不覆盖），采集失败时删除本次已创建的文件（all-or-nothing）；
- 事件值使用与 `native/engine/event_sanitize.c` 相同的消毒谓词（去
  C0/C1/U+2028/U+2029，安全集 `[A-Za-z0-9._:@/+\-]` 之外替换 `_`，截到
  64 个 UTF-16 code unit 后加 `...`），hostile device id / detail 不能
  新增空格或第二行，也不能伪造 `appStarted=`。

**采证**：截图（固定 guest PNG 路径 `snapshot_display`）、UITree（固定
guest JSON 路径 `uitest dumpLayout`）之后，用 `hilog -x -T <tag>` 抓
hilog；tag 默认 `HAPSIM_O4`（O4 demo 的 tag，保持兼容），非 O4 应用可用
`--hilog-tag TAG` 覆盖为自己的 tag（只在 `--via-emulator` 下可用，字符集
如上且首字符不得为 `-`（guest hilog 会把 `-r`/`-x`/`--help` 当自己的选项）；
非法值在任何 HAP 读取/hdc 调用之前以 usage error、exit 2 拒绝）。
该 tag 同时写入 JSON 的 `hilogTag`，因此默认值与显式值可以从文档区分。
hilog 允许为空并照常写文件（`hilogLines=0`）。

**验收**：`tests/integration/p5d3e.sh`（fake hdc，硬门禁：成功流、设备
0/多/显式选择、hostile token、安装/启动/采集失败矩阵、evidence 逃逸与
符号链接、双向 flag 互斥、off 路径 golden、umask 000 权限、消毒；
P6-2C 多包正序/缺包/反序 WARN/反序回滚/角色与 bundle 拒绝）；
`tests/integration/p5d3e-real.sh`（真模拟器 e2e 软门：前置缺失时
`HAPSIM-EMU-SKIPPED reason=…` + exit 2，`HAPSIM_ALLOW_EMU_SKIP=1` 才
exit 0；前置存在时必须真跑通过）。产品细节与限制见
[docs/O4-EMULATOR.md](docs/O4-EMULATOR.md) §7。

**O5 录制/回放（P7-A，2026-12-24）**

P7-A 在 §19 的设备路径上增加一个**独立产物**：`record` 把真实模拟器上的
归一化帧、UITree、输入事件、日志切片和环境身份写成可入库的 fixture；
`replay` 在主机上不启模拟器、不读 p06/sysroot、不链接 engine，按 manifest
逐项校验后以同格式重建。诚实边界：**“真”发生在录制时**；replay 证明的是
fixture 完整性与材料化的确定性，不是 hapsim 在进程内重跑 ACE。
`appStarted=false` 不变，模拟器依赖不进硬门禁。

```text
hapsim record --via-emulator --out <new-dir> [--bundle <name>] [--hap <file>]...
             [--hdc <path>] [--device-id <id>] [--hilog-tag <tag>]
             [--profile <file>] [--steps default|short|none] [--steps-file <file>]
             [--unattended [--emulator-start <file>] [--max-runtime <sec>]]
             [--ability <name>] [--json]
hapsim replay --bundle <name> --manifest <file> [--out <dir>]
             [--frame-format rgba|pam|png] [--force] [--json]
```

- `record` 只在 `--via-emulator` 下存在；`--out` 必须是新目录
  （`O_EXCL`/已存在即拒绝），目录 0700、文件 0600。
- `replay` 不需要设备或 HAP；manifest 是唯一输入，`--bundle` 只做一致性
  绑定。资产路径必须是相对路径，逐级 `lstat` 拒符号链接，按
  “词法拼接 + realpath 包含”限制在 manifest 目录子树内。

**P7-B ③ 无人值守（`--unattended`，2026-12-24）**

`--unattended` 仅与 `--via-emulator` 连用（record 本来就要求它），不复用手动
record 的语义：一条命令按“探测 → 必要时起模拟器 → 安装 → 录制/采证 →
manifest → 自检回放 → 反序卸载本次命令成功安装的前缀 → `bm dump -n <bundle>` 复查并写
`emulator/uninstall.json` → 仅当本次启动时 stop 模拟器 → 最后才
`HAPSIM-RECORD-DONE`”执行。不带 `--unattended` 时行为完全不变（要求已有
设备、不自动起停、不自动卸载），P7-A/P7-B 既有证据与复算不受影响。

- **环境探测与跳过**：先看 `hdc list targets`；已有唯一 target 时不启动，
  结束时也不 stop。前奏采样两次（固定间隔 500 ms，只等一次、不轮询）：
  两次列表必须相同且非空才继续——无 `--device-id` 时还要求两次都只有
  一台（自动选设备不是猜）；显式 `--device-id` 时该 id 必须在两次列表里
  各**恰好出现一次**（`filter(...).count()==1`，两次都成立），列表可多于
  一台——这是用户选择，不算猜。这次复查批准的 id 是本次运行**唯一**的
  设备选择点：`record_inner` 直接使用它，不再自行 `hdc list targets`
  （只有手动录制、无 `--unattended` 时才由 `record_inner` 自选一次）。
  安装、启动、截图、卸载与 `bm dump` 探查全部读同一个 id，每条后续 hdc
  命令都以 `-t <id>` 开头，不回落默认设备。两次列表不同、或一次空一次非空，都按
  `device-ambiguous` exit 2 fail-closed 且不 install；两次都空才进入启动
  分支（两次同形截断的残余边界见 docs/P7-B-NOTES.md）。
  没有 target 时按固定顺序探测显示（`DISPLAY`/
  `WAYLAND_DISPLAY`）、可读 `/dev/kvm`、`start.sh`/`stop.sh`、模拟器与
  hdc 可执行、`$O4_DEPLOYED_ROOT/$O4_INSTANCE` 实例目录；缺任一项只在
  **stderr** 打印单行
  `HAPSIM-O5-SKIPPED reason=<missing-display|missing-kvm|missing-tools|missing-instance|missing-emulator>`
  并 exit 2，仅 `HAPSIM_ALLOW_EMU_SKIP=1` 时 exit 0（与 `p5d3e-real` 共用，
  不新造 exit-0 语义）。stdout 仍是一份 `hapsim-o5-record` JSON
  （`skipped=true`、`skipReason`、`exitCode`）。两种情况都不打印 DONE/OK，
  也不创建输出目录。`tests/integration/p7b-unattended.sh`（fake hdc、无显示）
  机器看守 display 支的 2,0 与 stderr/stdout 形状；probe 链五支 reason token
  与判定顺序由 `probe_environment` 的可注入路径参数化单测覆盖（不新增产品开关）。
  `missing-tools`/`missing-emulator` 另各有一处同值出口在 `unattended_inner`
  （hdc 解析失败 / start 脚本路径无法解析；stop 由 start 派生，无第二个出口），
  两处都有**映射层**单测（断言返回的 `Skipped` 值，不是裸 helper 值）：
  `choose_unattended_hdc` → `unattended_hdc_end` 在全不可用时返回
  `Skipped(missing-tools)`，而 `--hdc`/`HAPSIM_HDC` 设了却不可用时返回
  `Error(hdc-missing)` exit 2（`HAPSIM_ALLOW_EMU_SKIP` 不放行 config 错误）；
  `emulator_scripts_end` 在无显式 `--emulator-start` 且无 checkout root 时返回
  `Skipped(missing-emulator)`。`record_skipped` 是五支共用的唯一出口，退出码
  维度由该集成用例统一看守。
- **启动/停止**：`--emulator-start FILE` 覆盖 `tools/emulator/start.sh`；
  沿用 `O4_*` 环境（hdc 解析也回退 `O4_HDC`/`$O4_CLT_ROOT`），启动上限用
  `--boot-timeout`/`HAPSIM_EMU_READY_MS`，停止用同目录 `stop.sh`。`start.sh`
  **spawn 成功之后一律 best-effort stop，唯一例外是 exit 4**（已确认是别人的
  实例：按成功继续，但不接管停止）。判据是“本次 run 可能在设备上留下东西”，
  不是 `start.sh` 的退出码白名单——超时/信号根本不带退出码，且
  `--emulator-start` 允许替换成任意脚本。退出 5/6/7（已拉起后失败：boot
  超时/进程早退/已 boot 但 target 数不为 1）、超时、信号终止，以及 2/3
  （发生在拉起前/时；真 `stop.sh` 无实例时 exit 0，是无害 no-op）都 →
  `emulator-start-failed` exit 2（detail 带 `rc=N`、`timed out` 或 `rc=?`），
  并先尽力 stop（`start.sh` 自己在 exit 5/7 前也调 `stop.sh`；Rust 侧再停一次
  幂等）。停止结果分三态并**一律打一行事件**（PM D8）：
  `HAPSIM-O5-EMULATOR-STOP ok detail=stopped|not-running`，或
  `HAPSIM-O5-EMULATOR-STOP failed state=<rc|signalled|timed-out|spawn-error> rc=<N|-> detail=<...>`
  （detail 为 `stop.sh_rc=N`、`stop.sh_signalled`、`timed_out`、
  `cannot_execute_…`，经与 engine 相同的消毒谓词，单 token）。失败时另发既有
  `HAPSIM-RECORD-WARN reason=emulator-stop-failed detail=<same>`，但 WARN
  不是唯一痕迹。**录制成功路径**上的停止失败/被打断：先落盘证据
  （`emulator/uninstall.json` 含 `stop` 对象并刷新 `SHA256SUMS`），再以新
  reason `emulator-stop-failed` exit 1 结束（与 `uninstall-failed` 同族；
  两者同时出现时先报 `uninstall-failed`）。**录制失败路径**（已有非 0 主
  reason）上的停止失败仍只 WARN/事件，不覆盖主错误码（既有 F3 裁决）。
  `not-running` 保持成功但 detail 明示。
- **停止超时独立于 `--timeout`（PM D7）**：`--timeout` 只有一条含义——每条
  hdc 设备命令上限（含就绪轮询里每次探测的那一条调用）；它**不约束
  停止链**。停止预算 `stop_budget()` 读取与 `stop.sh` 同源的
  `O4_STOP_TIMEOUT`（秒，默认 60；即 `Emulator -stop` 的等待上限），再加
  30 s margin（覆盖 TERM 5 s + KILL 1 s）。`EmulatorGuard` 与 `stop_now`
  全部使用该预算，因此 `--timeout 2` 不会在 2 s 掐死一个 8 s 的正常停止。
  停止链路：模拟器是 `start.sh` 里 `nohup timeout -k 10 … &` 的孙进程、
  不是 recorder 的直接子进程，`stop.sh` 按 `emulator/Emulator -start
  <instance>` pgrep 定位它。默认 `$O4_CLT_ROOT/bin/Emulator` 是 272 B 的 bash
  wrapper，`exec` 到 `emulator/Emulator`（同一 pid，argv[0] 变为实际路径），
  所以**默认安装下 pgrep 可命中**；只有自定义 `--emulator-start`/`O4_EMULATOR`
  的路径不含 `emulator/Emulator`（或运行时隐藏 cmdline）时才回退到 start.sh
  写下的 pidfile。**两条路径都只对
  argv 匹配的实例生效**：pidfile 必须自报 instance 与 O4_WORK，且
  `/proc/<pid>/cmdline` 的 token 中同时出现 `-start <instance>` 与
  `-instancePath <O4_WORK>/deployed`（`-start` 与实例名是两个独立 argv 元素，
  按整串 token 匹配，不做逐元素相等）。无关存活 pid、已死/非数字 pid、跨
  O4_WORK/实例的 pidfile，以及不可读的 `/proc/<pid>/cmdline`（hidepid/非 Linux）
  一律视为未运行：只 `rm -f` 本实例的 pidfile，**绝不对该 pid 发信号**。
  pidfile 除 pid 外记录 instance 与 O4_WORK；残余边界是同一 `O4_WORK` 下同名
  实例仍视为同一实例（pgrep 主路径本来就只看实例名，比 pidfile 更宽）。
  `start.sh` 写 pidfile 前先删旧文件，exit 6 清理；exit 5/7 只有在自身调用的
  `stop.sh` 成功后才清；**收到 TERM 等信号被杀时保留 pidfile**——它是 recorder
  的 armed guard 事后让 `stop.sh` 找到孙进程的唯一线索。
  `tests/integration/p7b-stop-identity.sh`（宿主-only，无模拟器/KVM/网络）用
  本脚本自起的替身看守上述正反格。启动前已存在的实例不动。
- **ETXTBSY 有界重试（PM D9）**：`spawn` 只对 `Text file busy` 症状重试，
  最多 40 次、间隔 5 ms（等待合计 ≤200 ms，另加命令自身耗时）；耗尽后原样
  返回最后一次 `spawn_error`（不吞错、不改 rc）。start/stop 脚本与
  probe/hdc 链（`hdc list targets`、`bm uninstall`、`bm dump` 等）共用同一
  helper。机制与实测复现率见 `docs/P7-B-NOTES.md`。
- **卸载与证明**：只卸载本次命令成功执行 `install` 的前缀，按反序逐包
  `bm uninstall -n <bundle> -m <module>`。`hdc install -r` 无法区分本次新装
  与设备上原有的同 bundle 安装，因此**要求干净基线**（见
  `docs/P6-MULTI-MODULE.md` §6.2 已登记限制；本批不做装前 `bm dump` 预探测）。
  随后一次 `bm dump -n <bundle>` 只有**探测成功（`ok` 且未超时）且原始合并
  输出命中已登记的 not-found 文案**（`error: failed to get information…`，
  与 `tools/apps/differential/run_diff.py` 同一 oracle；判据用 `text()` 原文，
  240 字符的 `probeSummary` 只作证据）才算 `absent=true`。
  rc≠0、信号终止、超时、空输出、设备离线类文案（如 `[Fail]ExecuteCommand
  need connect-key?…`，rc 同样为 0）都证明不了卸载，一律 `uninstall-failed`
  exit 1——不把「输出不含 bundle 名」当作已卸载。逐包失败 detail 区分
  「命令没跑起来」（spawn，`could not start`）与「输出不符」
  （`did not report success`），不共用一个句子。结果写入
  `emulator/uninstall.json`（每包 `uninstall=ok|failed`、`ok`、`absent`、
  `probeRc`（被信号杀时为 `null`）、`probeVerdict`、`probeSummary`，成功
  路径另有 `stop` 对象 `{state, rc, detail}`），并刷新 `SHA256SUMS`。
  `HAPSIM-O5-UNINSTALL` 事件行带 `probeRc=<N|null>`，与 json 一致。
  卸载/复查失败同样先落盘该证据（录制成功、输出目录仍在时）再以
  `uninstall-failed` exit 1 报告；录制已写出时保留输出并报告路径，明确
  “录制已出、清理失败”。
- **超时**：`--timeout` 只有一条含义——每条设备（hdc）命令的上限，含就绪
  轮询里每次探测那一条 hdc 调用；**不约束停止链**（见上，独立
  `stop_budget()`）。各预算来源：`start.sh` 单次尝试 = `ready_ms + 120 s`
  （`HAPSIM_EMU_READY_MS`，默认 300 s）；就绪窗口 = `ready_ms`（默认
  15 s）；停止 = `O4_STOP_TIMEOUT + 30 s`（默认 60 + 30 s）。`--max-runtime SEC`（默认 900）是整轮上限，超出为
  `record-timeout` exit 1（record/replay 仍不使用 124 或 3）。检查只在
  `record_inner` 的阶段/步骤边界，不是墙钟硬上限：`finish_recording` 的
  停止链最长还可再超出 `stop_budget()`（默认 90 s）。信号/提前返回是
  Drop 级清理，SIGKILL/断电不做崩溃级保证。
- **schema 一致**：无人值守复用同一个 `record_inner`，manifest、
  `record-info.json`、`input/events.json` 与手动 record 逐字段一致；
  `uninstall.json` 只是额外证据。录制后跑一次主机回放自检；卸载成功路径在
  `uninstall.json` 落盘并刷新 `SHA256SUMS` 后再跑第二次（两次 `report_sha256`
  相同）。清理失败的路径在报告 `uninstall-failed` 前已返回，因此那棵树只有
  第一次自检回放。

**步骤脚本（`--steps-file` 与非 complex app 的 `o5-steps.txt`）**

- 结构性 app 判据：入口 HAP 的 realpath 必须落在仓库 `tools/apps/` 下
  （符号链接按 realpath 解析，仓内→仓内允许，逃逸即拒绝）；否则
  `record-app-not-allowed` exit 2。bundle 与 HAP 元数据不符由 CLI 先以
  `hap-bundle-mismatch` exit 2 拒绝（`record` 库层保留同一检查作为纵深，
  CLI 不可达）。`com.hapsim.p6complex` 的内置 `default|short|none` 仍默认可用。
- 未给 `--steps-file`：complex 用内置脚本；其它 app 自动发现入口 HAP
  同目录的 `o5-steps.txt`，找不到 → `config` exit 2（detail 指明
  `--steps-file`/`o5-steps.txt`）。不伪造任何 app 的步骤。
- 文本格式（UTF-8）：动作 `capture|click|key|swipe`，可选断言
  `expect|page`。`expect <step> <id>|<type>|<text>` 与
  `page <step> <pagePath>` 附着到对应 capture。上限：文件 ≤1 MiB、≤4096
  行、≤64 个动作；步骤/节点/键名 ≤64 字符且字符集受限；canonical 行
  ≤512、pagePath ≤128；swipe velocity 200..=40000。坏行/未知动作/坏 token
  → `record-steps-invalid` exit 2（detail 指行号）。
- 表达力边界（P7-B，item 183 记录，零行为）：文件脚本的 `expect` 只能断
  `<id>|<type>|<text>` 的**存在**，`page` 只能断 `pagePath`；它**不能**断言
  否定（某 id 不存在）或“与上一步相同/不同”。“canonical 必须与上一
  capture 不同”由内置脚本的 `changed` 表达，文件语法没有对应 token，也
  不新增 token；证据里“某节点已滚出/两步相同”一类结论只能是人工核对与
  设计意图。
- 符号链接政策（两个入口故意不同，方向都更严）：步骤脚本文件**一律拒绝
  symlink**（含仓内→仓内；`symlink_metadata` 在 realpath 之前判定为非常规
  文件）；入口 HAP 走 **realpath 收敛**（`canonicalize` 后必须在
  `tools/apps/` 下，仓内→仓内允许、逃逸拒绝）。
- 收敛：`--steps-file` 与自动发现的 `o5-steps.txt` 的 realpath 必须落在该
  app 目录/`tools/apps/` 下；解析器只读这一个文件，不跟随脚本内容里的
  路径、不支持 include。
- 坐标：节点坐标仍从当步稳定 UITree 的 bounds 计算；click/swipe 的落点在
  发送前必须位于当步屏幕内，越界 → `record-steps-invalid` exit 2 且不发送
  该动作。断言失败仍是 `record-expect-failed` exit 1。
- `recordScript.path/sha256`：内置脚本记内置 id 与脚本体 sha；文件脚本记
  相对仓库路径（如 `tools/apps/multi-module/dist/o5-steps.txt`）与文件
  内容 sha。

- 回放帧与 D1 帧 sink **同格式同命名**（RGBA8/PAM/PNG、
  `frames/<seq4>-<step>.<ext>`），但不链接 engine；现有
  `png_sample.py`/`sha256sum`/`cmp`/D1 证据检查与视觉检查可直接使用。
- 校验顺序 fail-closed：manifest 自身（JSON/schema/上限）→ `--bundle`
  绑定 → `SHA256SUMS`（若存在；**清单存在时必须覆盖 `manifest.json`，
  并校验它列出的每个文件；不存在时不做完整性校验**）→ 逐帧 sha/尺寸/
  D1 PNG 剖面（解压长度不得超声明）→ 原始 UITree 与 canonical（现算再
  比对）→ `seq` 连续唯一 → 输入（事件与 `steps[].inputs` **双向**一一
  对应）→ 终态 → 多余文件。
  输出先写临时目录，全部通过后原子 rename，失败不留半成品。
- 读取上限先于读取：`SHA256SUMS` ≤1 MiB/≤4096 行、所列单资产按种类
  上限（未声明资产 ≤16 MiB）、所列资产合计 ≤64 MiB，全部按 stat 判定
  后才开始 64 KiB 分块流式摘要；帧的 2 MiB 判定同样在任何整文件读取前。
- **信任模型**：manifest 既是唯一输入又是完整性锚点，`SHA256SUMS` 可选，
  但**存在时必须列出 `manifest.json` 自身**（清单不完整＝输入非法）；
  replay 证明 fixture 自洽 + 主机材料化确定性，**不证明来源**。环境身份
  可为 `unknown`/空（含 `profilePath`：探测失败或来源无法按检出/包根
  归一化时，主机原文只进 `record-info.json`），入库 fixture 不能仅凭
  仓库独立重建来源；来源证明需
  外部锚（真机两遍录制记录、镜像/版本钉住，或未来 `--expect-manifest-sha256`，
  本批不实现）。已知限制：record 的 all-or-nothing 是 Drop 级（崩溃/
  SIGKILL 会留半棵证据树）；replay `--force` 先删旧输出再 rename
  （rename 失败时旧输出已丢），二者都未在本批改为崩溃级/三步式。

事件（stderr）：

```text
HAPSIM-RECORD-START bundle= out= hap_sha256= device_sha256=
HAPSIM-RECORD-STEP seq=1 id=01-home-initial frame=1 w=320 h=240 sha256=<hex> ui_sha256=<hex>
HAPSIM-RECORD-INPUT seq=2 kind=click id=p6_home_tap x=628 y=885 duration_ms=0
HAPSIM-RECORD-INPUT seq=3 kind=key id=Back duration_ms=0
HAPSIM-RECORD-INPUT seq=4 kind=swipe id=p6_settings_rows x=628 y=2328 x2=628 y2=854 velocity=20000
HAPSIM-RECORD-LOG seq=1 lines=42 truncated=0
HAPSIM-O5-UNINSTALL ok|failed packages=<n> absent=<true|false> probeRc=<N|null>
HAPSIM-O5-EMULATOR-STOP ok detail=<stopped|not-running>
HAPSIM-O5-EMULATOR-STOP failed state=<rc|signalled|timed-out|spawn-error> rc=<N|-> detail=<sanitized>
HAPSIM-RECORD-DONE steps=2 frames=2 out= manifest_sha256=<hex>
HAPSIM-RECORD-FAIL reason=<token> detail=<sanitized>
HAPSIM-REPLAY-START bundle= manifest= manifest_sha256=<hex>
HAPSIM-REPLAY-FRAME seq=1 sha256=<hex> ok
HAPSIM-REPLAY-UITREE seq=1 canon_sha256=<hex> ok
HAPSIM-REPLAY-DONE steps=2 frames=2 out= report_sha256=<hex>
HAPSIM-REPLAY-FAIL reason=<token> detail=<sanitized>
```

日志切片超过行数上限时截断，并在日志文件内追加
`HAPSIM-RECORD-LOG-TRUNCATED` 标记（`HAPSIM-RECORD-LOG` 的 `truncated=1`）。

以上事件块是**格式示例**，不是某一趟的逐字值：坐标 `x/y/x2/y2` 按当步
UITree 的 bounds 现算（跨趟可能差 1 px，例如同一 swipe 在
`tools/apps/complex/evidence-o5/README.md` 的样本里是 `y2=853`），
`<hex>`/`<token>` 等是占位符。

| 侧 | reason | exit | 含义 |
|---|---|---:|---|
| record | `hdc-missing` | 2 | 沿用 §19（环境） |
| record | `emulator-not-running` | 2 | 设备选择失败；record 归环境（`run` 路径为 1） |
| record | `device-ambiguous` | 2 | 同上 |
| record | `install-failed` | 1 | 沿用 §19（设备） |
| record | `launch-failed` | 1 | 同上 |
| record | `collect-failed` | 1 | 同上 |
| record | `evidence-dir-invalid` | 2 | 环境；record 自身不建证据目录，沿用 §19 词表 |
| record | `config` | 2 | 环境 |
| record | `record-out-exists` | 2 | 输出目录已存在（不覆盖；stat 本身失败归 `config`） |
| record | `record-unstable` | 1 | 稳定窗口内 UITree 不收敛（仓库内无自动化看守，只有常驻的稳定窗口逻辑；首轮两次 dump 相等时 `treePolls=2`） |
| record | `record-selfcheck-failed` | 1 | 录制后主机回放自检失败（record 不跑第二遍；两遍录制一致性由仓库外 `repro.sh` 人工比较） |
| record | `record-expect-failed` | 1 | **P7-B**：采集成功，但某个步骤的 canonical 行/`pagePath`/“与上一步不同”断言不符 |
| record | `record-frame-too-large` | 2 | 帧无法压进 D1 上限 |
| record | `record-app-not-allowed` | 2 | 入口 HAP 的 realpath 不在仓库 `tools/apps/`（bundle/元数据不符由 CLI 先以 `hap-bundle-mismatch` 拒绝；record 库层检查为纵深，CLI 不可达） |
| record | `record-steps-invalid` | 2 | **P7-B ③**：步骤脚本坏行/坏 token/超限、realpath 越出 `tools/apps/`、或动作坐标越出当步屏幕 |
| record | `record-timeout` | 1 | **P7-B ③**：无人值守整轮 `--max-runtime` 用尽 |
| record | `uninstall-failed` | 1 | **P7-B ③**：反序卸载或 `bm dump -n` 复查失败（录制已写出时保留并报告路径） |
| record | `emulator-start-failed` | 2 | **P7-B ③**：`start.sh` spawn 成功后非 0 退出、超时或被信号终止（4=已运行按成功处理但不接管停止；其余先 best-effort stop） |
| record | `emulator-stop-failed` | 1 | **P7-B ③**：录制成功、但本次启动的 `stop.sh` 失败/被中断；先落盘 `emulator/uninstall.json`（含 `stop` 对象）并刷新 `SHA256SUMS`，再报告；录制失败路径不覆盖主 reason |
| record | `missing-display` / `missing-kvm` / `missing-tools` / `missing-instance` / `missing-emulator` | 2,0 | **P7-B ③**：`HAPSIM-O5-SKIPPED reason=...` 的五个值（stderr 单行；stdout 仍输出 `skipped=true` 的 `hapsim-o5-record` JSON）；默认 exit 2，仅 `HAPSIM_ALLOW_EMU_SKIP=1` 时 exit 0。probe 链五支由注入路径参数化单测覆盖；`missing-tools`/`missing-emulator` 的另外两个产地（hdc 解析失败 / start 脚本路径无法解析；stop 派生自 start）由 `unattended_inner` 实际调用的映射函数单测覆盖（断言返回的 `Skipped` 值）；`--hdc` 或 `HAPSIM_HDC` 设了却不可用是 `hdc-missing` exit 2，不是 skip，也不受 `HAPSIM_ALLOW_EMU_SKIP` 影响；2,0 由 `tests/integration/p7b-unattended.sh` 看守 |
| replay | `manifest-missing` / `manifest-invalid` | 2 | 缺失 / JSON、schema 或上限失败 |
| replay | `bundle-mismatch` | 2 | `--bundle` 与 manifest 不符 |
| replay | `asset-missing` / `asset-extra` | 2 | 缺失 / 多出未被引用资产 |
| replay | `asset-unsafe-path` | 2 | 绝对路径、`..`、符号链接、反斜杠、盘符、NUL |
| replay | `asset-sha-mismatch` | 1 | `SHA256SUMS` 摘要不符 |
| replay | `sha256sums-invalid` | 2 | 清单非法（含「清单存在但未列 `manifest.json`」） |
| replay | `sha256sums-too-large` | 2 | `SHA256SUMS` 超 1 MiB/4096 行，或所列资产合计超聚合上限；读取前即拒 |
| replay | `asset-too-large` | 2 | `SHA256SUMS` 列出的未声明资产超单资产上限；读取前即拒 |
| replay | `frame-sha-mismatch` / `uitree-sha-mismatch` / `canon-mismatch` | 1 | 内容校验失败 |
| replay | `frame-order` | 2 | 重复/跳号/乱序 |
| replay | `frame-size-invalid` / `frame-decode-failed` | 2 | 尺寸超限 / PNG 解码失败或超声明 |
| replay | `uitree-invalid` / `input-invalid` / `log-invalid` | 2 | 树/输入/日志格式或引用失败 |
| replay | `final-state-mismatch` | 1 | 末步 canonical/帧 sha 与 `finalState` 不符 |
| replay | `out-exists` / `write-failed` | 2 | 输出已存在（无 `--force`）/ 写失败 |

退出码：0 成功；1 内容校验/一致性失败（sha 或终态不一致，含录制后回放
自检失败）；2 用法与不可信输入/配置/环境（坏 manifest、schema/上限、
重复/跳号 `seq`、逃逸路径、bundle 不符、输出已存在，以及 record 的缺
hdc/emulator/uitest 等，设备采集失败归 1）。**record/replay 不使用
124**：record 的 `--timeout` 是逐条设备命令的超时，按现有分类归 1/2。
**exit 3 不复用**：3 在 §7.13 专指 ArkTS 运行时初始化失败（panda::JSNApi），
record/replay 一律不以 3 退出。

## 20. P8-E：kit mock 注册、bundle/模块根与七步交互链

本节是 P8-E 的产品实现契约。它替换 P8-E 尖刺里 `-rdynamic` + 重定向
`open/fopen/access/stat` 的探针手法：**产品路径不允许任何符号拦截，也不
映射宿主机文件系统**。

### 20.1 先做的调查：运行时自己有没有可配置的 bundle 根？

结论：**有，而且不需要文件系统映射。** 运行时对 entry 记录的 kit 解析有
一个纯 JSNApi 的注册面，产品只用它就够了：

1. `JSNApi::SetBundleName(vm, bundle)`（`std::string`）——把当前 VM 的
   bundle 名设为 `entry_bundle`。
2. `JSNApi::SetMockModuleList(vm, map)`（`std::map<std::string,std::string>`）
   ——把模块请求 `@ohos:hilog` / `@ohos:router` 分别映射到
   `@bundle:<bundle>/<module>/ets/mocks/mockhilog|mockrouter`。
3. 用 `JSNApi::ExecuteModuleBuffer` 在**同一个 VM** 上先把这两个 mock
   记录执行一遍。此后 app 的 `@ohos:*` import 在模块缓存里直接命中，
   运行时不会去查 `/data`、不会走 `ValidateAbcPath`、不会打开任何文件。

映射规则（唯一、可预测）：

| app 的模块请求 | 注册的值 | 记录实际所在 |
|---|---|---|
| `@ohos:hilog` | `@bundle:<bundle>/<module>/ets/mocks/mockhilog` | `entry_mocks_abc` 内的同名记录（编译后是点分名） |
| `@ohos:router` | `@bundle:<bundle>/<module>/ets/mocks/mockrouter` | 同上 |

`<bundle>` = plan 的 bundle（`hapsim run` 的第一个参数），`<module>` =
`module.json` 的 module 名（P6 complex 为 `entry`）。两者只允许
`[A-Za-z0-9._-]`，由 launcher 校验后写进 ohm URL；mock 记录按这两个值在
构建期命名（`arkts/mocks/build.sh`），因此“bundle 根”是**注册表里的
ohm 键**，不是磁盘路径。运行时从不把该键当路径打开——strace 验证没有
`/data` open，且在 `/data` 不存在的宿主上成功。

被否掉的其它面（都写进了实现注释，防止以后误用）：

- `SetAssetPath`：要求 `/data/storage/el1/bundle/` 前缀和 `.abc` 后缀，
  无效值会让运行时 abort；它解决的是文件加载，不是 mock 解析。
- `SetHostResolveBufferTracker`：本镜像的这条 entry 路径从不调用它
  （探针安装后零回调）。
- `JSPandaFileManager::OpenJSPandaFileFromBuffer` + `AddJSPandaFile`：
  缓存能命中，但 2 参数 `NewJSPandaFile` 跳过
  `PandaFileTranslator::TranslateClasses`，实际执行在
  `GetSpanFromId` 处 abort。
- 符号拦截：尖刺可行，**产品禁止**；`/tmp` 探针留档，不进仓。

ABI 说明：`SetMockModuleList` 需要真正的 `std::map`，所以
`native/runtime-shim/kit_mocks.cpp` 是引擎里唯一的 C++ TU。镜像 libc++ 的
ABI namespace 是 `std::__h`，SDK 头默认 `std::__n1`；`build-ohos.sh` 复制
一份 SDK libc++ 头、只把 `__config_site` 的 `_LIBCPP_ABI_NAMESPACE` 改成
`__h`，用 OHOS clang++ 编译该 TU，再以 `-l:libc++.so`（镜像 sysroot）链接
引擎。C 侧通过弱符号 `hapsim_kit_register` 调用它；host selftest 不链接
该 TU，mocks 路径在缺符号时以类型化红失败。

### 20.2 配置键与结果码

只有 `hapsim run --entry-mocks-abc ABC --entry-chain` 会写这些键；P8-C 的
conf 字节不变：

```
entry_mocks_abc = <abs path>
entry_bundle    = <plan bundle>
entry_module    = <plan module>
entry_chain     = 1
```

约束：`entry_mocks_abc` 需要 `entry_ohm`；`entry_chain` 需要
`entry_mocks_abc`；`entry_chain` 只接受 `0/1`。结果码新增
`entry-mocks-missing`(2)/`entry-mocks-invalid`(2)/`entry-mocks-failed`(1)/
`entry-chain-failed`(1)。

### 20.3 mock 语义边界（逐 API 声明）

`@ohos:router` **只实现** `pushUrl` / `back` / `getParams`：

- `pushUrl({url, params})`：入栈并记录 `nav`，返回已 resolve 的
  `Promise<void>`；页面记录由引擎在同一个 VM/abc 上执行，参数经
  `getParams()` 交给 Detail 的 `aboutToAppear`。
- `back()`：栈非空则弹栈；空栈是**显式 no-op**（不抛错、不改变状态），
  仍记录 `nav=back`。
- `getParams()`：栈顶 params，空栈返回 `{}`。
- `replaceUrl`、`clear`、`push`、`pop`、`getLength`、`getState` 等**故意
  不存在**：调用得到运行时自己的 `TypeError`（类型化红），绝不静默假装
  成功。这与原 P8-E C 条目中“replaceUrl”不同，原因是最新 owner 约束把
  router 面收窄为三个 API；该偏差记录在此。

`@ohos:hilog` **只是可观测 sink**，不是日志系统：每个调用打印一行
`HAPSIM-P8-CHAIN-HILOG <level> <tag> <message>`，支持
`%{public}s/d/i/f/j` 与裸 `%s/%d`；不碰文件、socket、hilog 服务。
`isLoggable/setMinLogLevel/...` 是显式 no-op。

两个 mock 在**每次调用**都复查模块求值时设置的注册标记；标记缺失就抛
“hapsim kit shim not registered”，由 facade 归类为
`HAPSIM-P8-CHAIN-EVENT-IMPORT-MISSING`。

### 20.4 可复现构建

`arkts/mocks/{mockhilog,mockrouter}.ts` + `arkts/mocks/build.sh` 是唯一
来源。build.sh 用 filesInfo（`path;record;esm;sourcePath;package`）和
`es2abc --merge-abc @filesInfo` 生成一个含两个记录的 abc；输出与仓库
checkout 路径无关（记录的是相对 sourcePath）。`arkts/mocks/mockkits.sha256`
是规范构建的 sha256，**每次构建都重算并比对**，不一致即 `mock-abc-drift`
红。abc 是构建产物，不入库；`--no-verify` 只供突变演练（演练后必须用规范
构建重新验证 sha）。

P8-F 把边车从单行改为**按 `<bundle>/<module>` 分键**（记录名嵌入 bundle
与 module，abc 字节随之不同），每行格式 `<sha256>  <bundle>/<module>`：
`com.hapsim.p6complex/entry`（P8-E 的 canonical）与
`com.hapsim.p6components/entry`（P8-F 的 components app）。build.sh 用
位置参数 `OUT [BUNDLE [MODULE]]` 选择键，键不存在或 sha 不符都拒绝构建，
所以每个门禁构建都是 sha 校验的；`--no-verify` 的语义不变。

### 20.5 七步链

七个快照：`01-home-initial` → `02-home-tap`（真实 `p6_home_tap` handler，
`P6-COUNT`/`TAP` 0→1）→ `03-detail` → `04-home-back` → `05-settings` →
`06-settings-toggle` → `07-settings-scrolled`，与七个 P6 canonical 目录
1:1 对应。

驱动 `arkts/p8/driver-chain.js` 仍是 facade 的薄壳（与生产 preload 同一份
`arkts/facade/facade.js`）：定义 `globalThis.__hapsimP8Step`，原生循环调用
它。驱动返回 `ok` / `nav:push:<ohm>` / `error:<token>` / `done`；原生只
为 `nav:push` 执行 sibling record（同一个 abc 缓冲、同一个 VM），并校验
ohm 前缀、长度（≤512）和 sibling 数（≤8）。门禁断言三次点击引起的变化：
`CLICK-CHANGE proof=home-tap`（`P6-COUNT` 0→1、`TAP` 0→1）、
`proof=nav-item`、`proof=toggle`。步骤、P6 canonical 映射与文档化差异见
`docs/P8-FACADE-GAP.md` §12。

List 滚动是**诚实的“全量构建 + offset”**：所有 25 个 ListItem 始终在树
里，只有 List 节点的 `scrollOffset` 改变；不是虚拟化，SCROLL 行显式写
`mode=full-build-offset virtualization=none`。

### 20.6 事件与门禁令牌

- `HAPSIM-P8-MOCKS-OK bundle=… module=… hilog=… router=… preexec=2`；
  失败 `HAPSIM-P8-MOCKS-FAIL reason=<symbols|register|preexec>`。
- `HAPSIM-P8-CHAIN-OK steps=<calls> nav=<executed>`；失败
  `HAPSIM-P8-CHAIN-FAIL reason=<step-missing|step-threw|step-reply|
  step-reply-invalid|nav-ohm|nav-limit|nav-record-failed|nav-missing|…>`。
- `HAPSIM-P8-CHAIN-EVENT-MISSING`（tap 到无 handler 的 elmtId）与
  `HAPSIM-P8-CHAIN-EVENT-IMPORT-MISSING`（handler 调用时 kit 未注册）。
- 门禁：`tests/integration/p8-facade-chain.sh` → `tools/p8/p8_chain.py`，
  strict + 基线 + 三个负例（`event-missing`、`event-import-missing`、产品
  形态的 gutted-mock abc：删注册标记并清空导出体，`--no-verify` 构建，
  要求 `EVENT-IMPORT-MISSING`/step-threw 且零 HILOG/ROUTER 回显）+ 两个
  突变，全部接进 `run-all.sh`；gutted 演练后 mock 源码从 `/tmp` 还原并用
  规范构建重新校验 sha。`--entry-chain requires --entry-mocks-abc` 的
  CLI/plan 守卫不放宽。
