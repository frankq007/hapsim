# hapsim

> HarmonyOS / OpenHarmony 的单 HAP、单进程、无 VM 应用运行时。

本仓库目前包含：完整设计规格（[DESIGN.md](DESIGN.md)）、P0–P0.6 的实验证据
（[spikes/](spikes/)），以及 **P1–P7-A 的可运行实现**：配置驱动的 launcher、
实例/param 沙箱、能 `dlopen` 镜像 ArkVM 并调用 `com.hapsim.Bootstrap.main(args)` 的 engine，
P4-B 的原子安装，P5 的 native shim / 页面执行 / 帧 sink / 本地窗口 facade，
以及 P6 的变异模糊门禁、差分证据与 `--via-emulator` 多包路径。
bootstrap 注册表共 53 项：**2 个手写 SA**（`ability_manager`=180、
`bundle_manager`=401）加 **51 个空壳 stub**。手写 SA 是
semantic/registry-local、不是 wire-compatible；P5 的 native shim 提供
framework 侧的本地 `ISystemAbilityManager` 与按 id 注册的 stub（P5-C 起
`GetSystemAbilityManager` 返回本地代理，不再是 NULL），但服务实现仍是
stub，真实 wire/服务逻辑未实现。stub 只实现 `queryInterface` 与返回
UNIMPL 的 `call`。
**P4-A 的 HAP 预检**（ZIP/central directory/DEFLATE + `module.json`/
`config.json` 元数据校验）与 **P4-B 的安装 + bootstrap 入口**已实现：
真实的 `run <bundle> --hap FILE` 先零写预检，再在实例锁内把 HAP 原子安装到
`<data-root>/data/bundles/<bundleName>/<versionName>/`（`bundle.json` +
`base.hap` + 解压树），然后照旧生成 launcher.conf 并 exec engine。
`--dry-run`/`--config-only` 与 `--hap` 同用仍是“只预检、零写、不安装”。
engine 按 conf 的 `main_module`/`main_function` 找到模块记录与导出，并以
**逐元素原样**的 argv 调用 `com.hapsim.Bootstrap.main(args)`；入口缺失报
`bootstrap-entry-missing`（exit 2），`main` 抛未捕获异常报
`bootstrap-failed`（exit 1），已验证成功仍是 `reason=ok` +
`HAPSIM-BOOTSTRAP-OK`、`appStarted=false bootstrapOnly=true`。`started`
事件的最终语义仍等 owner 裁决（当前按 A：成功事件就是 BOOTSTRAP-OK）。
真实 AppRunner、AbilityRuntime 与镜像 ACE/ArkUI 页面仍属后续阶段
（P5-D0 的页面/facade 是仿真，不是镜像 ACE）。
各能力的实现/未实现/验证方式见下方“状态”表。

## 术语：ArkTS 运行时

本项目所说的 **ArkTS 运行时**，指镜像自带的
`/system/lib64/platformsdk/libark_jsruntime.so`（panda VM）。它的嵌入 API 是
`panda::JSNApi`（`CreateJSVM`/`DestroyJSVM` 等），属于 ArkCompiler/ArkTS，
与 Android 的 V8/ART 无关。项目复用镜像里的 `.so`，不含任何 Android 组件；
退出码 3 的历史命名 `reason=jsvm-create` 为兼容保留，值不改。

## 目录：现在 vs 目标

```
现在（P1–P6）                            目标（DESIGN §6）
─────────────────────────────────────   ─────────────────────────────────────
DESIGN.md, README.md, docs/             docs/（使用、架构、能力边界）
Cargo.toml                              Cargo.toml
crates/hapsim-{dscore,profile,          crates/hapsim-{cli,run,plan,profile,
  plan,launch,run,cli,hap,install}/       launch,dscore,hap,...}/
config/profiles/*.json                  config/profiles/*.json
native/engine/{conf.c,launcher.c,       native/engine/（launcher、control、
  build.sh,build-ohos.sh}                 logbuf、presenter）
native/{runtime-shim,framesink,wm,shims}/ native/{runtime-shim,framesink,wm,shims}/
arkts/{bootstrap,page}/                 arkts/{bootstrap,fakesa,...}/
spikes/{p0,p06,p5d}/                    tests/（fixture 与回归）
tests/integration/{p1,p3,p4,p5*,p6*}.sh tests/integration/
tests/hap/*.hap（P4-A/P4-B fixture）     tests/（fixture 与回归）
schemas/                                schemas/
tools/                                  tools/
```

`spikes/` 只是证据，不进入产品构建；`native/engine` 已覆盖 P1–P3 的
配置/实例/param/ArkVM bootstrap，`crates/*` 覆盖 P1–P2 命令面。

## 文件

| 文件 | 内容 |
|---|---|
| [DESIGN.md](DESIGN.md) | 完整设计规格：目标、架构、引导链、模块、CLI、协议、阶段、风险、验证 |
| [docs/README.md](docs/README.md) | `docs/` 索引：每个文档的用途、当前状态与最后更新依据（日期 + commit） |
| [docs/RUNTIME-FROM-IMAGE.md](docs/RUNTIME-FROM-IMAGE.md) | 用 HarmonyOS 模拟器镜像的 so 作为运行时（P0/P0.5/P0.6 已验证） |
| [docs/O4-EMULATOR.md](docs/O4-EMULATOR.md) | P5-D4-O4：在真实模拟器上跑真实 HAP 的验证结果、脚本、证据、角色分工与接口草案（2026-12-24） |
| [docs/P5-SUMMARY.md](docs/P5-SUMMARY.md) | P1–P5-D4 事实汇总：两条执行路径、组件能力清单、关键裁决与不做的、数字/复现、已知限制与下一步（不改变契约） |
| [docs/P6-SUMMARY.md](docs/P6-SUMMARY.md) | P6-A…P6-I 事实汇总：每批做了什么、修掉的真问题与交付 commit、当前产品能力、已知限制与数字/复现（不改变契约，与 P5-SUMMARY 互链） |
| [docs/P7-SUMMARY.md](docs/P7-SUMMARY.md) | P7-A/P7-B 事实汇总：record/replay 两条链路、能力表、确定性口径、无人值守、已知边界、保真度、计数与门禁、证据索引；验收条款逐条状态见 [docs/P7-O5-GAPS.md](docs/P7-O5-GAPS.md)（不改变契约） |
| [docs/P8-FACADE-GAP.md](docs/P8-FACADE-GAP.md) + [tools/p8/](tools/p8/) | P8-A ArkUI facade 真实使用面清单与宿主执行门禁：3 app / 6 pages / 3 abilities / 9 entries / 437 加载点；app 并集 27、并入 ams 71（68/1690）、运行时 present 5、缺失 22（complex 17）、per-record 基线 59 行；**只清单+门禁，无新语义**。§9 是 P8-B 首批（真实 entry 与静态首帧 `n=22`），§10 是 **P8-C 产品化**：shared `arkts/facade/facade.js` 一份实现，`hapsim run --entry-ohm/--entry-preload-abc` 走真实 CLI/engine，`entry_host` 已删除；§11 是 **P8-D 自有 ViewPU 语义**：稳定 elmtId、依赖记录、`set()` 单次 partial re-render、`observeComponentCreation2` update 复用节点、`ForEach` 重建、`if/else` 分支替换、`@Prop`/`@Link`（SynchedProperty*PU）；生命周期 `aboutToAppear`/`aboutToDisappear` **已实现并在 committed fixture `tools/apps/viewpu` + driver 上证明**。未做的分两句记，不混写：(a) Detail/Settings、List 滚动/虚拟化、`setTimeout` 仍未做；(b) committed complex Index 的 `aboutToAppear` **仍不被调用**（它需要 hilog/setTimeout） |
| [tools/image/extract_sysroot.py](tools/image/extract_sysroot.py) | 从模拟器 ext2 镜像提取 sysroot / 解析 DT_NEEDED 闭包 |
| [tools/apps/complex/](tools/apps/complex/) | P6-1B 复杂 ArkTS 验证 App（多页面 router 导航、List/ForEach、media/i18n/异步）与 `--via-emulator` 真实 hdc/uitest 交互 e2e、证据与缺口记录 |
| [tools/apps/multi-module/](tools/apps/multi-module/) | P6-2B 多模块 demo：entry HAP 依赖 shared HSP（`module.type=shared`）；构建/签名脚本、安装顺序与失败矩阵证据 |
| [docs/P6-MULTI-MODULE.md](docs/P6-MULTI-MODULE.md) | P6-2B 多模块/HSP 现状评估：单文件多模块不存在、运行路径 fail-closed、静态预检修复（`hap-module-dependency`/`hap-shared-module`）、HSP 工程量与计划 |
| [docs/P6-DIFFERENTIAL.md](docs/P6-DIFFERENTIAL.md) | P6-K：静态预检 vs 模拟器 `hdc install` 的 60 样本差分（P6-G 的 23 个保留 + 37 个新形态；sha256/来源、逐条结论与处置、bundleName 语法修复、复现命令与未覆盖项；不接门禁） |
| [tools/apps/differential/](tools/apps/differential/) | P6-K 差分语料与无人值守运行器：`build_corpus.py`（确定性生成 60 个样本 + `SHA256SUMS`）、`run_diff.py`（hapsim + 调试签名 + 模拟器安装/卸载 + 超时/重试/重启/总时限，证据落 `evidence/p6k/`）；需人工运行，非门禁 |
| [Cargo.toml](Cargo.toml) | workspace：`crates/hapsim-{dscore,profile,plan,launch,run,hap,install,cli}` |
| [crates/hapsim-cli/](crates/hapsim-cli/) | `hapsim` 命令：`run`（P4-A `--hap` 预检 + P4-B 安装/启动接线）、`<hap>`、`profiles`、`instances`、`path`、`completion`、`version`（workspace 八个 crate） |
| [crates/hapsim-hap/](crates/hapsim-hap/) | P4-A HAP 预检：ZIP/DEFLATE 读取用 vendored `zip` 2.4.2（内部 `flate2` 1.1.11）；路径/符号链接/大小上限、`module.json`/`config.json` 提取与 `hap_meta` 校验；P4-B 复用同一份已校验字节做受限解压（`HapPackage`，无第三方依赖） |
| [crates/hapsim-install/](crates/hapsim-install/) | P4-B 原子安装：`<data-root>/data/bundles/<bundle>/<version>/`、`bundle.json`/`base.hap`、0600/0700、临时目录 + rename + 回滚；内置无依赖 SHA-256 |
| [vendor/](vendor/) + [.cargo/config.toml](.cargo/config.toml) | `cargo vendor` 生成的 Rust 依赖源码树与 crates-io source replacement（离线构建；版本见「Rust 依赖与离线构建」） |
| [tests/hap/](tests/hap/) | P4-A/P4-B 提交为二进制的 `.hap` fixture 与离线生成脚本 `make_fixtures.py`（测试运行不依赖 Python） |
| [crates/hapsim-profile/](crates/hapsim-profile/) | profile JSON 解析/校验、参数派生 |
| [crates/hapsim-plan/](crates/hapsim-plan/) | 启动计划：profile/instance/ability/want |
| [crates/hapsim-launch/](crates/hapsim-launch/) | `launcher.conf` 生成与原子写入 |
| [native/engine/](native/engine/) | engine：conf/argv、实例目录、flock 锁、`control.sock` bind、param 灌入、Bootstrap argv 构造与结果映射 |
| [native/runtime-shim/](native/runtime-shim/) | 唯一接触 ArkVM JSNApi ABI 的层：模块记录实例化、导出查找、可调用性检查、以单个 `string[]` 调用 `main`；缺 `HasPendingException` 时降级；P5-D1 起把页面返回的 `draw` 串交给帧 sink |
| [native/framesink/](native/framesink/) | P5-D1 软件帧 sink：`HAPSIMDRAW 1` 绘制表解析、CPU 光栅（实色矩形 + 8×8 ASCII 点阵字体，非 ASCII 显式 WARN + 占位块）、RGBA8/PAM/PNG（stored deflate）编码、内置 SHA-256、realpath 容器校验、`O_NOFOLLOW\|O_CLOEXEC`/0600/拒绝覆盖 |
| [native/shims/](native/shims/) | P5-A/P5-B/P5-C：`libsamgr_proxy.z.so`/`libipc_single.z.so` 同 SONAME shim、`nm -D` 符号面、可移植语义核心（parcel/句柄/fd/分发/注册表/身份/trace）、本地 ISystemAbilityManager 代理与 SA stub 注册、生成 trap 与四个镜像探针 |
| [native/wm/](native/wm/) | P5-D2 本地窗口 facade：同 SONAME `libwm.z.so`（版本脚本白名单：`WindowOption` 5 成员 + `hapsim_wm_*`，**无任何 `Window::Create` 导出**）、`HapsimLocalWindow`（Show 回调 D1 sink、GetSurfaceNode 恒 null、未实现方法显式失败）、`HapsimContext` 最小桩、`vtable_check.py` 本地/镜像基线、`wm_probe`、shadow `__config_site` |
| [tests/integration/p1.sh](tests/integration/p1.sh) | P1/P2 验收：config-only、dry-run、engine exec、实例/param、`--fresh`/`--timeout`、instances/path |
| [tests/integration/p3.sh](tests/integration/p3.sh) | P3 验收：镜像 ArkVM 执行 bootstrap，逐个查询 53 个注册项，断言 2 个手写 SA 与 stub 划分（`window_manager` 同时断言 `id=9000` 和 `name`） |
| [tests/integration/p5.sh](tests/integration/p5.sh) | P5-A/P5-B/P5-C 验收：A0 镜像 `_ZTV` 两组与本地 `_ZTV8LocalSAM` 各 40 槽对比（含 A/B 基线篡改与本地末尾两 virtual 对调的负例）、真实镜像下 shim 前置注入与顺序、P3 bootstrap、eager binding、PreConnect 拦截、framework 经镜像 vtable 调用本地代理（B2）、SA 注册/引用计数/注销/broker -38、off 回退、防自递归、parcel/句柄/fd/分发/注册表/身份/trace、坏真实库 fail-closed 与 engine 映射 |
| [tests/integration/p5d0.sh](tests/integration/p5d0.sh) | P5-D0 验收（真实镜像 1.1 运行时）：`--with-arkui` 的开关开/关 conf 与输出、构建期 `LOCAL_EXPORT` manifest 与 abc 导出逐行一致、facade 安装、`HAPSIM-VIEW-TREE`（Column>Text/"hello"）、`HAPSIM-FRAME-SINK-CALL`、`PAGE-OK`、树先于 sink、`appStarted=false`；page-missing/invalid/entry-missing/failed 四种类型化失败（exit 2、失败不打印成功事件）；manifest 为唯一导出真相源的反例（字符串表条目 `initialRender`/`hello`/`ViewPU` 必须 `page-entry-missing` 且无 PAGE-OK；manifest 缺失/不可解析分别 `page-invalid detail=manifest-missing`/`manifest-parse`；manifest 与 abc 不匹配——去掉 `arkuiRender` 行、换成另一个 abc 的 manifest、manifest 声称 abc 没有的名字、manifest 加一行 `Render`（只是 abc 字符串里的子串）——都 `page-entry-missing`）；64/128 长名与非 ASCII 名经同一 build.sh 生成的 manifest 必须命中；顶层 `ViewPU` 已占用的 abc → `facade-init`/`bootstrap-failed` exit 1 |
| [tests/integration/p5d1.sh](tests/integration/p5d1.sh) | P5-D1 验收（真实镜像 1.1 运行时）：开关关闭时与 D0 逐字节一致（无 frame conf 键、无 `HAPSIM-FRAME-*`、facade/tree/sink/PAGE-OK 原样），`--frame-out` 无 `--with-arkui` 是 CLI 错误；RGBA8 文件的头/精确大小/0600、`HAPSIM-FRAME-WRITE` 的 frame 号与 `HAPSIM-FRAME-SINK-CALL` 一致、hash==文件 SHA-256、两次运行 `cmp` 相同；像素采样（四角不透明白底、Text 区 'h' 字形黑像素、顶部带无墨）；PAM/PNG（签名/IEND/hash）；安全面（已存在文件默认拒绝且不改内容、`--force` 覆盖、`..`/绝对路径/符号链接逃逸、每边 4096 与 2,097,152 像素上限）；四种类型化失败各一（`frame-size-invalid`/`frame-sink-open-failed`/`raster-failed`/`png-encode-failed`，exit 2、无 PAGE-OK/FRAME-WRITE）；事件行 `path=` 注入反例（`--frame-out 'f.rgba appStarted=true'`、`'f.rgba hash=<64 个 0>'` 与 ESC/TAB 文件名：各自仍只有**一个** `appStarted=false`、**一个**等于文件 SHA-256 的 `hash=`，`path=` 无空白/控制字符/`=`）；全部 `appStarted=false` |
| [tests/integration/p5d2.sh](tests/integration/p5d2.sh) | P5-D2 验收（主 sysroot + 镜像 loader）：DT_NEEDED 恰为 `libc++.so/libutils.z.so/libc.so`（含“多一个依赖必须红”的自测）、导出白名单（**零 `Window::Create`**——mangling 前缀与 `nm -DC` 双查断言，恰 9 符号 = `WindowOption` 5 成员 + `hapsim_wm_*` 4 个（facade 的 Create 是同库内部绑定，不进动态表），`Find`/`GetTopWindow`/`WindowSceneSessionImpl`/`WindowImpl` 必须缺席）、本地 vtable 506 表项/503 函数表项与命名 slot、镜像基线（主组 692、SetPrivacyMode 108 vs 源码 88）及 3 处篡改自测；`--with-wm` 无 `--frame-out` 在 CLI 与 engine 两侧都是显式错误（`wm-without-frame`），off 时 conf 只差 `wm_on` 一行且无 WM 事件；Create→Show→Destroy 事件各一次且有序、Show 写出帧文件（hash==`sha256sum`、frame 号与 SINK-CALL/WRITE 一致、像素采样）、`GetSurfaceNode` 恒 null、两次运行字节相同、无 `HAPSIM-WM-UNIMPL`；`wm-create-failed`（shim 不在库路径）与 `wm-show-failed`（已有文件）各一，`surface-unavailable` 由 `wm_probe` 验收；全部 `appStarted=false` |
| [tests/integration/run-all.sh](tests/integration/run-all.sh) | P1–P8-D 一条命令全跑：cargo test、engine selftest、bootstrap selftest（缺 node 则 exit 2）、P1/P2、P3、P5-D0、P5-D1、P5-D2；整体 rc=0 以仓库内 `.work/sysroot` 为前提；缺镜像 sysroot 时 P3 不运行，打印 `HAPSIM-P1-P3-SKIPPED` 并以 exit 2 结束（显式 `HAPSIM_ALLOW_P3_SKIP=1` 时 exit 0；两种情况都不打印 OK，见下）；另跑 P5 软门：按 p5.sh 的真实前置（loader、p06 闭包或镜像包、OHOS_SRC 头文件目录）判定，可跑则执行 p5.sh，否则 stderr 打印 `HAPSIM-P5-SKIPPED reason=…` 且默认 exit 2（`HAPSIM_ALLOW_P5_SKIP=1` 才 exit 0，均不打印 OK）；P5-D3e：每次先跑 fake-hdc 硬门禁 `p5d3e.sh`（关闭开关的 golden 逐字节回归），末尾跑真模拟器软门禁 `p5d3e-real.sh`（缺前置时 `HAPSIM-EMU-SKIPPED reason=…` + exit 2，`HAPSIM_ALLOW_EMU_SKIP=1` 才 exit 0，均不打印 OK；`HAPSIM_EMU_FORCE_MISSING=1` 自钻两分支）；P4 之后接 P6-D 确定性 HAP 预检变异模糊硬门禁（无网络/无模拟器，≤60s），随后接 P6-E/P6-F 确定性 engine conf/arg 解析变异模糊硬门禁（宿主 engine + 真实 CLI，含 conf/param/argv 上限两侧用例，无网络/无模拟器，≤60s，跑两遍比对），再后接 P6-H 确定性 HAP metadata JSON 变异模糊硬门禁（真实 CLI，深度/值/字符串/数组/字段上限两侧 + 重复键/类型错位/BOM/代理对/注入，无网络/无模拟器，≤60s，跑两遍比对）；cargo 计数之后接 `p6i-extract.sh` 工具硬门禁（`extract_sysroot.py extract` 解出 0 项 → exit 2 + `reason=extract-empty`，非空解包仍 exit 0，需 e2fsprogs）；P6-H 之后接 `p7a-replay.sh` 的 O5 回放硬门禁（入库 fixture 正例 + 敌意矩阵，无模拟器，≤5s，不受 P3 sysroot skip 影响），随后接 `p7b-unattended.sh`（fake hdc + 无显示，断言无人值守 skip 的 2/0 与 stdout 文档，无模拟器/无网络/KVM，≤数秒），再后接 `p7b-stop-identity.sh`（pidfile + argv 身份校验硬门禁：无关 pid 不杀、stale 清理、替身可停、`start.sh` 不误报已运行、recorder TERM 保留 pidfile，无模拟器/无网络/KVM，≤数秒）；P8-A 在 sysroot 分支的 P5-D1 之后接 `p8-facade-gate.sh --baseline`（真实 HAP record → host engine 的 facade 差距棘轮）与 `p8-facade-gate-mutation.sh`（断言删除突变自检），两段合计约 1s；随后接 P8-B `p8-facade-entry.sh --baseline tools/p8/entry-expected.tsv`（真实 HAP `Index` record → 首帧树棘轮，≤120s，失败打印前 40 行并以 rc 退出，skip/超时不伪装成功）；最后接 P8-D `p8-facade-viewpu.sh --baseline tools/p8/viewpu-expected.tsv`（同一产品入口驱动 complex Index 的 @State/ForEach 与 committed ViewPU fixture 的 if/else、@Prop/@Link、lifecycle，逐帧断言，≤120s）与 `p8-facade-viewpu-mutation.sh`（五个方向：under-mark/over-mark/不 diff/不删/误刷，各自必红，再从 /tmp 恢复并绿） |
| [tests/integration/p5d3e.sh](tests/integration/p5d3e.sh) | P5-D3e **硬门禁**（fake hdc，无模拟器/网络/KVM）：成功流与 START→INSTALL→LAUNCH→COLLECT 顺序、单 JSON 文档/schemaVersion/hapSha256/证据 sha256、0600/0700；hilog tag 默认 `HAPSIM_O4` 与显式 `--hilog-tag` 进 argv/证据/JSON、非法 tag 在 hdc 前 exit 2；设备 0/多/显式 `--device-id`（fake 记录 argv，断言 `-t` 与无 shell 展开）；hostile bundle/ability 在 hdc 前 exit 2；安装（rc≠0 与 rc=0 无标记）/启动/采集（snapshot rc、UITree 非法 JSON、非 PNG）失败矩阵且后续步骤不执行；采集失败 all-or-nothing（目录无残留文件）；evidence 相对/绝对逃逸与符号链接、默认目录仍可用；双向 flag 互斥与 `--hap` 必需；关闭开关时 `--config-only`/`--dry-run --json`/Launch `HAPSIM-RUN` 与 `tests/integration/golden/` 逐字节一致；`umask 000` 不放宽权限；hostile device id 的消毒 |
| [tests/integration/p5d3e-real.sh](tests/integration/p5d3e-real.sh) | P5-D3e **软门禁**（真模拟器）：探测 Emulator/hdc/`/dev/kvm`/签名 HAP/DISPLAY，缺失或 `HAPSIM_EMU_FORCE_MISSING=1` 时 stderr 打 `HAPSIM-EMU-SKIPPED reason=…` 并 exit 2（不是 pass）；前置存在时用 `start.sh` 起 phone7、连跑两次 `--via-emulator`（同一实例，两次之间清空 evidence），断言 JSON 字段、证据权限/sha、PNG 签名、UITree 含应用标题与 bundle、hilog 非空、事件顺序，再 `stop.sh` 并比较原实例 config/qcow2 mtime 未变 |
| [tests/integration/p6d-fuzz.sh](tests/integration/p6d-fuzz.sh) | P6-D **硬门禁**（无网络/无模拟器）：确定性 HAP 预检变异模糊测试。固定种子列表 + 固定算子，按 `(base, operator, seed)` 生成变异体到临时目录（不入库），对真实 CLI 断言 exit 0/2、无 panic/abort、失败时 stderr 单行且 `--json` 的 `error.code` 属于已知 `hap-*` 集合（限额类断言具体 token）；覆盖签名/CRC/长度字段/EOCD offset·size·条目数·注释、追加/截断、绝对路径/`..`/反斜杠/盘符/NUL、非 UTF-8/控制字符名、符号链接、size 谎报（超上限、超声明、欠声明）、总量超限、zip64/多盘/加密/未知压缩；非空 EOCD 注释（良性/伪造事件行）必须 exit 2 `hap-zip-comment` 且不回显注释文本；**108 例**，单次预算 ≤60s（实测 ~0.3s），同一提交两次运行的用例输出逐字节一致（仅 `elapsed=` 行除外）；与 `p4.sh` 分工：76 个变异里 43 个只钉“类型化失败”（任一已知 `hap-*`），具体 token/分支细节由 `p4.sh` 的 fixture 精确断言看守（例：去掉 name 空值单支 → p6d 仍绿、p4 红（分支级）；摘预检侧调用点则 p6d 红）；`extract_to` 纵深单测（symlink / 不安全 name / 超声明尺寸，直接构造 `HapPackage`）在 `crates/hapsim-hap` 的 `package_extraction_rechecks_*`/`package_extraction_rejects_an_over_declared_size`，P4-B `symlink.hap`/`installable-v1-size-lie.hap` 安装拒绝由 `p4.sh` 看守（exit 2、`hap-zip-unsafe`/`hap-zip-invalid`、零残留） |
| [tests/integration/p6e-fuzz.sh](tests/integration/p6e-fuzz.sh) | P6-E/P6-F **硬门禁**（无网络/无模拟器/无 KVM）：确定性 engine conf/arg 解析变异模糊。oracle 是 `native/engine/build.sh` 的宿主 engine（`cc -DHAPSIM_NO_RUNTIME`，与镜像 engine 共用 conf.c/launcher.c）加真实 CLI。固定种子列表（`[0,1,2,7,13]`）+ 固定算子，按 `(base, operator, seed)` 变异到临时目录（不入库）：`launcher.conf` 键值/引号/空值/超长行/NUL/控制字节/CRLF/重复键/未知键/保留键/非法 UTF-8/注释/BOM/缺键；`${NAME}` 未闭合/未知变量；param 合并 `param_file < conf param < persist.para`（保留键不可被 persist 覆盖）；`persist.para` 只读且坏行不假成功；engine argv 重复/缺值/`--` 值/超长；CLI 重复开关/缺值/非 UTF-8 argv/互斥组合（正反顺序同结果）。断言：exit 0/2、无 panic/abort、失败类型化（`config-error`/`usage-error`，宿主 live 为 `runtime-stub`）、**`HAPSIM-*` 物理行不可注入**（严格 `splitlines()` 下每个 `HAPSIM-` 行必须是该流允许的前缀；conf/argv 里的换行或 CR 不得伪造新事件行）、`appStarted=true` 不得出现；**P6-F 上限**：`launcher.conf` 单行 64 KiB/文件 1 MiB/条目 1024，`param_file` 与 `persist.para` 单行 64 KiB/文件 1 MiB/行数 4096，CLI argv 单元素（含 `--key=value`）64 KiB——每类都有“恰好等于阈值通过 / 超 1 字节类型化拒绝”两侧用例（C 侧 9 条 at 用例断言 rc==0，失败支路不能靠“没有 expected_reason”混过；CLI 接受侧由 `limits.cli_generated_conf_line` 端到端用例钉住——CLI rc=0 写出 conf；size 的 fstat 层与字节计数层用不同 detail 与 FIFO 用例分开看守；`conf-*`/`param-*` token、CLI `usage` exit 2，`--json` 单文档；均先于 profile/HAP/data-root/hdc 读取）；另有 1 条 CLI→engine 端到端用例钉住“CLI 单 argv 64 KiB 与 engine 单 conf 行 64 KiB 是两道防线”；**165 例**（P6-E 140 + P6-F 25：22 上限两侧 + 2 FIFO + 1 端到端），预算 ≤60s（实测 ~0.4s），门禁内跑两遍并 `cmp` 逐字节一致。不覆盖资源耗尽压测（多 GB 文件/百万行；上限不等于压测）、非规则文件/无终止符流与签名/设备行为 |
| [tests/integration/p6h-fuzz.sh](tests/integration/p6h-fuzz.sh) | P6-H **硬门禁**（无网络/无模拟器）：确定性 HAP metadata JSON 变异模糊。语料 = `tests/hap` good fixture 里的 `module.json`/`config.json`（启动时打印 5 行语料来源，含 fixture/entry 的 SHA-256），每例用固定字段、零 DOS 时间戳的 stored ZIP 重建（容器不变，只有 JSON 变），按 `(base, operator, seed)` 生成到临时目录（不入库）。覆盖：深度（数组/对象，128 通过、129 拒绝）、值计数（262144 两侧）、单字符串/键长（256 KiB 两侧）、重复键（同值/异值）、类型错位（数字当字符串、对象当数组、字符串当布尔、null 当对象）、缺必填/多余未知、非法 UTF-8、UTF-8/UTF-16 BOM、裸 `NaN`/`Infinity`/`-Infinity`（以及字符串形态）、超长数组、孤立高/低代理、合法代理对、`\u0000`、`\u2028/\u2029`（转义与原始字节，值内、未知字段、bundleName 与名称字段）、名称字段（`module.name`/`mainElement`/`ability`）的 U+000A/U+2028、bundleName 6/7/8/128/129 与首字符/`-`、module/ability 255/256、versionName 64/65（经 `run --hap` 写前门）、versionCode 数值边界、config.json bundleName 的换行/CR/U+2028/NUL 注入。断言：exit 0/2、无 panic/abort、失败类型化（`hap-json-invalid`/`hap-metadata-invalid`/`hap-metadata-mismatch`）、限额/重复键另钉 parser message 子串（`nesting too deep`/`too many values`/`string too long`/`duplicate object key`），300/600 KiB 串与 ~938 KB 值数用例把 `at byte N` 钉在上限附近而非 EOF、**stderr 单物理行且无 `HAPSIM-`/伪造标记行**（严格 `splitlines()` 同时切 CR/VT/FF/NEL/U+2028/U+2029）、单次调用 ≤500 ms（实测整器 ~0.9 s）、两遍各 ≤60 s 且事后合计超时即红；**109 例**（4 baseline + 4 known-bad + 101 变异，其中 24 个显式 allowed-OK 两侧），门禁内跑两遍 `cmp` 逐字节一致。同一解析器也作用于 profile/UITree：含重复键的 profile 在列表中降级为 `ProfileWarning`（直接加载仍是 `profile` 错误），UITree 解析失败走既有 `collect-failed`（DESIGN P6-H）。不覆盖 P4-A 不读的 `pack.info`/`resources.index`/权限/`compileSdkVersion`（未知字段只断言被忽略）、JSON5 源码与设备侧行为 |
| [tests/integration/p6i-extract.sh](tests/integration/p6i-extract.sh) | P6-I 工具硬门禁（无模拟器/网络/KVM）：`tools/image/extract_sysroot.py extract` 解出 0 项必须 **exit 2** 且 stderr 含 `reason=extract-empty`（qcow2-only deploy 目录即 0 项；修前以 0 退出并打印 `extracted 0 entries`，是假成功）；同一脚本用 `mke2fs`+`debugfs` 合成最小 ext2 fixture 断言非空解包仍 exit 0，并钉住既有 `--include` 缺失路径仍 exit 1 |
| [tests/integration/p7a-replay.sh](tests/integration/p7a-replay.sh) | P7-A **硬门禁**（无模拟器/网络/KVM，≤5s）：主正例跑入库的**真实 phone7 录制裁剪 fixture**（`com.hapsim.p6complex`，裁到 P6-COUNT/TAP 区域，300×120/帧、共 323 KB），断言逐帧 sha、输出 PNG 与入库帧逐字节一致、canonical UITree、`replay.json` 绑定的 manifest/终态 sha、输出 `SHA256SUMS` 自校验、两遍回放逐字节一致；另跑 48×32 合成附加 fixture 覆盖 PAM/RGBA 的 D1 头与 RGBA8 载荷及尺寸边界；负例矩阵 **22 例**逐项钉 reason/exit（+共享 reason 的 `failureDetail` 子串）：篡改帧→`frame-sha-mismatch` 1；改 manifest 字段而不同步 `SHA256SUMS`→`asset-sha-mismatch` 1；`SHA256SUMS` 存在但删掉 `manifest.json` 行→`sha256sums-invalid` 2（detail 钉 `does not list manifest.json`）；缺帧→`asset-missing`、`frames/`/`uitree/`/`input/` 下未被引用的文件→`asset-extra`、重复/跳号→`frame-order`、符号链接/`../`/绝对路径/反斜杠/盘符/NUL→`asset-unsafe-path`（各自 detail 钉层）、超大 manifest→`manifest-invalid`、超 2 MiB PNG→`frame-size-invalid`、超 2M 像素→`frame-size-invalid`、IDAT 超声明→`frame-decode-failed`、`SHA256SUMS` 超 1 MiB 或聚合超 64 MiB→`sha256sums-too-large`、根目录大文件→`asset-too-large`、悬空 `steps[].inputs`→`input-invalid`、bundle 不符→`bundle-mismatch`、out 已存在→`out-exists`，均 2；用例数被钉死，删一例会红），并断言失败不留半成品目录；正例另断言两帧 sha 与像素都不同（把 0002 换成 0001 副本会红） |
| [tests/integration/p7b-unattended.sh](tests/integration/p7b-unattended.sh) | P7-B ③ **硬门禁**（fake hdc + `env -u DISPLAY -u WAYLAND_DISPLAY`，无模拟器/网络/KVM，≤数秒）：`record --via-emulator --unattended` 走 missing-display 分支。断言 stderr **恰一行** `HAPSIM-O5-SKIPPED reason=missing-display`、无 DONE/OK/卸载/停模拟器事件、不创建输出目录；stdout 仍是 `skipped=true`/`skipReason`/`exitCode` 的 `hapsim-o5-record` JSON；默认 rc=2，`HAPSIM_ALLOW_EMU_SKIP=1` 时同一行 rc=0（并把 `record_skipped` 的 2/0 从「无看守声明」变成机器看守）；其余四支的 reason token 与判定顺序由 `o5record` 的可注入路径参数化单测覆盖（`probe_environment_reports_each_reason_in_the_documented_order`）；`missing-tools`/`missing-emulator` 的第二个产地由 `unattended_inner` 实际调用的映射函数单测看守（`choose_unattended_hdc`→`unattended_hdc_end`、`emulator_scripts_end`），且 `--hdc`/`HAPSIM_HDC` 设了却不可用是 `hdc-missing` exit 2、不受 ALLOW 影响。门禁要求被跑的树能解析出 checkout root（`Cargo.toml` + `config/profiles`）；浅快照/安装树会红成 `missing-emulator`，属环境而非回归 |
| [tests/integration/p7b-stop-identity.sh](tests/integration/p7b-stop-identity.sh) | P7-B ③ **硬门禁**（宿主-only，无模拟器/KVM/网络，≤数秒）：用本脚本自起的替身验证停止链路只对 argv 匹配的实例生效。反格：无关存活 pid（`tail`）、pid 复用（argv 无 `-start <instance>`）、已死/非数字 pid、有 `-instancePath` 无 `-start`、有 `-start` 无匹配 `-instancePath`、pidfile 自报的 O4_WORK/instance 不符、`/proc/<pid>/cmdline` 不可读（注入读失败 + 匹配诱饵）→ `o4_running_pid` 为空、清 stale、`stop.sh` 打 `is not running` 且 rc=0、目标进程未被杀、kill 记录只有 `-0` 探活；正格：argv 两个独立元素 `-start <instance> -instancePath <work>/deployed` 的替身被找到，`stop.sh` 经 `o4_kill_pid` TERM 停掉（另跑假 `-stop` 自停）；`start.sh` 对无关 pidfile 不得 exit 4/already running；recorder 以 TERM 杀 `start.sh` 后 pidfile 保留，`stop.sh` 仍能凭它停掉 `timeout` 包装器。`assert_pid_is_own` 保证每个目标 pid 都由本测试拉起；PATH 前置假 `kill` 作为第二记录器（bash 函数/builtin 优先，实测不触发，报告注明） |
| [tests/integration/p8-facade-entry.sh](tests/integration/p8-facade-entry.sh) | **P8-C 产品入口硬门禁**（真实镜像 1.1 运行时，宿主-only，无模拟器/网络，≤120s）：构建真实 `target/debug/hapsim` + 镜像 engine + preload abc，用 `hapsim run --hap … --entry-ohm '@bundle:&entry/src/main/ets/pages/Index&' --entry-preload-abc …` 从 CLI 一路执行 committed complex HAP 的 Index record（shared `arkts/facade/facade.js` 的 P8 模式），断言 `HAPSIM-ENTRY-OK`、`HAPSIM-VIEW-TREE n≥22`、标题 `P6 COMPLEX HOME`、5 行 `OPEN *` 按数组顺序；失败分型 `entry-preload-missing/invalid/failed`、`entry-record-missing`、`entry-module-failed`（`appStarted=false bootstrapOnly=false`）。默认 strict；`--baseline tools/p8/entry-expected.tsv` 为 run-all 棘轮（`state=ok` 比对 record/ohm/tree_n 与整段 `text=` 的 sha256）；退出码 0/1/2，120s wrapper 超时映射为显式红；与 P8-A 加载点门禁的断言对象不同 |
| [tests/integration/p8-facade-entry-mutation.sh](tests/integration/p8-facade-entry-mutation.sh) | **P8-C entry 突变自检**（两组，改 shared `arkts/facade/facade.js`）：① 删 `FontWeight` 的安装行 + `REQUIRED` 条目 → 真实 record 抛 `HAPSIM-P8-ENTRY-MISSING name=FontWeight`（engine `entry-module-failed`）；② 只删首帧不调用的 `SubscriberManager` 安装行 → preload 自检 `HAPSIM-P8-FACADE-FAIL reason=missing-global name=SubscriberManager`（engine `entry-preload-failed`）。每组用 `/tmp` 备份 + `cp` 恢复（禁止 `git checkout`）后 strict 必须绿；打印 `HAPSIM-P8-ENTRY-MUTATION-OK globals=FontWeight,SubscriberManager` |
| [tests/integration/p8-facade-entry-baseline-negative.sh](tests/integration/p8-facade-entry-baseline-negative.sh) | P8-B baseline 重复 key 负例自测（**不接 run-all**）：复制 `tools/p8/entry-expected.tsv`、追加一行重复 `record`，entry baseline 必须 exit 1 并打印 `HAPSIM-P8-ENTRY-BASELINE-MISMATCH expected=duplicate-key observed=record`；同一观测用原 baseline 仍绿，证明红来自重复 key |
| [tests/integration/p8-facade-viewpu.sh](tests/integration/p8-facade-viewpu.sh) | **P8-D ViewPU 语义硬门禁**（同一产品入口 `hapsim run --entry-ohm/--entry-preload-abc`，≤120s）：用 `arkts/facade/facade.js` + `arkts/p8/driver-complex.js` 驱动 committed complex HAP 的真实 `@State`/`ForEach` setter（首帧、`P6-COUNT: 1`、列表 +1/−1 共 4 帧）；再用 `driver-viewpu.js` 驱动 committed unsigned fixture（`tools/apps/viewpu`）的 if/else、`@Link`、`@Prop`、keyed ForEach（add/remove/reorder，7 帧）、`aboutToAppear`/`aboutToDisappear`（+ lifecycle 行）。逐帧断言 n 与文本（不是“无错误”），打印 `HAPSIM-P8-VIEWPU-FIRST/STATE/LIST-ADD/LIST-REMOVE/IF-ELSE/PROP-LINK/LIFECYCLE/OK`；strict 失败打印 `...-STRICT-RED` 并 exit 1；`--baseline tools/p8/viewpu-expected.tsv` 为 run-all 棘轮；120s wrapper 超时显式红 |
| [tests/integration/p8-facade-viewpu-mutation.sh](tests/integration/p8-facade-viewpu-mutation.sh) | **P8-D 突变自检**：把 shared facade 的 `markDependentsDirty` 改成 no-op（`set()` 不再标记依赖脏），gate 必须在 `@State` 快照处 `ASSERT-FAIL reason=state-count-text...` + `STRICT-RED` 且 exit 1；从 `/tmp` 备份 `cp` 恢复后必须绿，打印 `HAPSIM-P8-VIEWPU-MUTATION-OK` |
| [tests/integration/p8-facade-viewpu-baseline-negative.sh](tests/integration/p8-facade-viewpu-baseline-negative.sh) | P8-D baseline 重复 key 负例自测（**不接 run-all**）：追加重复 `fixture_frame1_n`，必须 `HAPSIM-P8-VIEWPU-BASELINE-MISMATCH expected=duplicate-key observed=fixture_frame1_n` + exit 1；原 baseline 仍绿 |
| [arkts/bootstrap/](arkts/bootstrap/) | `bootstrap.js`/`selftest.js` 与 `hapsim-bootstrap.abc`：ES module 导出 `main(args)`；SamgrHost + 53 个注册项（2 个手写 SA + 51 个空壳） |
| [arkts/facade/](arkts/facade/) | **唯一 facade 实现** `facade.js`：`hapsimFacadeInstall(mode, options)` 由 D0 bootstrap/page 与 P8 entry preload 共用；组件/tree/state/枚举/`ListItem`/`ViewPU` 语义只此一份，无 `{}`/Proxy 兜底。P8-D 起 P8 模式还实现稳定 elmtId 注册表、`ViewStackProcessor` 依赖记录、`ObservedProperty*PU`/`SynchedProperty*PU` 的 `set()`→脏标→单次 partial update、`observeComponentCreation2` update 复用节点、keyed `ForEach` diff（复用存活 key、只建新 key、删除即注销、按新 key 重排；reorder 已设备验证，见 GAP §12.8）、`If`/`ifElseBranchUpdateFunction` 分支替换、`aboutToAppear`/`aboutToDisappear`（`options.lifecycle` 控制）与 `options.drive` 钩子 |
| [arkts/p8/](arkts/p8/) | P8 entry preload 薄壳 `preload.js` + `build.sh`：`build.sh OUT [SHELL]` 把 `arkts/facade/facade.js` 拼到薄壳前、包一层 IIFE（不让 `hapsimFacadeInstall` 变成额外全局），编译成普通 script abc。默认 `preload.js` 安装 P8 模式 **27** 个全局（P8-D 增 `If`、`SynchedPropertySimpleOneWayPU`、`SynchedPropertySimpleTwoWayPU`；P8-E 增 `Toggle`、`ToggleType`；P8-F 增 `Grid`、`GridItem`、`Swiper`、`FlexAlign`、`TextAlign`；complex 首帧仍只用到其中 17 个），按 `REQUIRED` 核对 `globalThis` 并以同一清单生成 `FACADE-OK globals=`（名单以 [tools/p8/facade-required.txt](tools/p8/facade-required.txt) 为准，由门禁逐项核对）；gate-only shell `driver-complex.js`/`driver-viewpu.js`/`driver-chain.js`/`driver-components.js` 只加驱动钩子，不是第二份 facade，也不新增全局。仅由 conf `entry_preload_abc`（`hapsim run --entry-preload-abc`）在 entry 模式执行，`--with-arkui` 默认路径不变 |
| [spikes/p0/](spikes/p0/) | P0/P0.5 演示：执行 `.abc`；`hap_host` 按 `@bundle:` 记录执行 HAP 的 `ets/modules.abc` |
| [spikes/p0/runtime-manifest.json](spikes/p0/runtime-manifest.json) | 固定运行时：image/loader/ArkVM/etsstdlib 的版本与 SHA-256；`env.sh` 校验已提取库，`verify-runtime.sh` 校验三张镜像 |
| [spikes/p06/](spikes/p06/) | P0.6：`libruntime.z.so` / ArkUI 的 dlopen、同 SONAME shim 注入，以及镜像 ArkUI/Rosen + CPU Skia 的离屏首帧（`out/first-frame.png`） |
| [config/profiles/](config/profiles/) | 8 个设备 profile（phone、phone-small、foldable、tablet、2in1、tv、wear、car） |
| [schemas/profile.schema.json](schemas/profile.schema.json) | 设备 profile schema（**设计参考**，非契约；与解析器有已知偏差，见 [schemas/README.md](schemas/README.md)） |
| [schemas/profiles-list.schema.json](schemas/profiles-list.schema.json) | `profiles [--names] --json` 列表文档 schema 的**设计参考**（含 `warnings`）；不接自动化校验（owner 2026-12-22 裁决，DESIGN §18.1 第 12 项） |
| [schemas/capabilities.schema.json](schemas/capabilities.schema.json) | 能力边界报告 schema 的**设计参考**（`capabilities` 尚未实现） |
| [schemas/ui-tree.schema.json](schemas/ui-tree.schema.json) | ArkUI 树（dump-views）schema 的**设计参考**（`dump-views` 尚未实现） |
| [schemas/bundle.schema.json](schemas/bundle.schema.json) | 实例包数据库 schema 的**设计参考**（安装/包数据库尚未实现） |

## 状态（P1–P7-B；本表随当前 HEAD 核对，最近一次 2026-12-24）

“已实现”指代码存在且能执行；“自检通过”指 `native/engine/selftest.sh`、
`arkts/bootstrap/selftest.js`、`tests/integration/p1.sh`、
`tests/integration/p3.sh` 或 `cargo test` 实际跑过。
两者都不是“完整产品能力”：engine 目前只做配置/实例/param 与 ArkVM
bootstrap，真实 HAP 不会被解析或安装。

| 能力 | 状态 | 验证方式 |
|---|---|---|
| `run --config-only` / `--dry-run` / 真实 exec、`--timeout`（exit 124，杀整个进程组）；host 版 engine 是 stub，报告 `runtime=stub appStarted=false bootstrapOnly=false reason=runtime-stub` 并以 exit 2 结束 | 已实现 | `cargo test`（workspace 341 个：316 单元 + 25 CLI 黑盒契约）+ `p1.sh` |
| `run --via-emulator`（默认关闭）：既有 HAP 预检 → hdc 设备选择 → 安装（可重复 `--hap`，按给定顺序装 entry+HSP，失败反序回滚）→ 启动 → 截图/UITree/hilog → 单个 JSON 文档 + `HAPSIM-EMU-*` 事件；**不启动 engine**，关闭时既有输出逐字节不变 | 已实现 | `cargo test`（emulator 单测）+ `p5d3e.sh`（fake hdc 硬门禁，含 golden 回归与 P6-2C 多包矩阵）+ `p5d3e-real.sh`（真模拟器软门禁，缺前置时 skip 不是 pass） |
| `record --via-emulator` / `replay`（P7-A）：在真实模拟器上按固定脚本录制归一化帧/UITree/输入/日志与确定性 manifest；P7-B ③ 的 `--unattended` 一条命令起停模拟器、录制、卸载并证明 bundle 不在，`--steps-file` 支持 `tools/apps/` 下任意 app；`replay` 在主机上不启模拟器、不依赖 p06/sysroot/engine，逐帧校验 sha/尺寸/D1 PNG 剖面、canonical UITree 与终态，并以 **D1 同格式同命名**（RGBA8/PAM/PNG、`frames/<seq4>-<step>.<ext>`）重建。**“真”发生在录制时**：replay 只证明 fixture 完整性与材料化确定性，不重跑 ACE，`appStarted=false` | 已实现（replay 硬门禁；record 需真模拟器，软验证） | `cargo test`（`hapsim-o5` 单测）+ `p7a-replay.sh`（入库 fixture 正例 + 敌意矩阵，≤5s）+ 真模拟器两遍录制（`tools/apps/complex/evidence-o5/`、第二个多步 app `tools/apps/components/evidence-o5/`） |
| `record --steps default/short/none` / `--ability`（P7-B ①）：默认脚本升级为六步链（首页 → 详情 → Back → 设置 → Toggle → 一次滚动），步骤断言失败 `record-expect-failed`；`short` 保留 P7-A 两帧脚本；`--ability` 仅用于保真度对照的 FidelityAbility | 已实现（需真模拟器，软验证） | `cargo test` + 某次真模拟器两遍录制观测到逐字节一致、回放逐字节一致（`tools/apps/complex/evidence-o5/comparison.txt`；硬保证是 record→replay） |
| 真 ACE vs D1 保真度对照（P7-B ②）：`tools/o5/compare_frames.py` 逐帧比较尺寸/sha/像素差异（公共区域与整图两种口径），输出 `report.json`/`report.md`/差异图；**不进门禁、不接 run-all**；complex 既有页面不可被 D1 facade 渲染，差距表见 `evidence-o5/fidelity/capability-gap.md` | 已实现（工具 + 一次完整证据） | `python3 -I tools/o5/compare_frames.py`；`evidence-o5/repro.sh --fidelity` |
| `profiles`、`instances [--json]`、`path`、`completion`、`version` | 已实现 | `cargo test` + `p1.sh` + `p4.sh`（安装布局/缺失/降级/信任边界）；S1-R 在任何 uid 下都运行，以 root 运行时只有 S2-R 子用例跳过并在 **stderr** 打印 `HAPSIM-P4-S2R-SKIPPED reason=root`；`uid-unknown` 分支仅单测覆盖（Linux 上 euid 恒可读，黑盒锁不住） |
| launcher.conf 生成、实例目录、flock、`control.sock` bind、param 灌入 | 已实现 | `selftest.sh` + `p1.sh` |
| OHOS 版 engine 加载镜像 `libark_jsruntime.so` 并按 `main_module`/`main_function` 调用 `Bootstrap.main(args)` | 已实现（依赖本地镜像 sysroot）；入口缺失 `bootstrap-entry-missing`，`main` 未捕获异常 `bootstrap-failed`，缺 `HasPendingException` 降级 `bootstrap-unverified` | `selftest.sh`（fake VM：入口名/argv 逐元素、entry-missing、throw、成功事件）+ `p3.sh` |
| Bootstrap argv 契约 | 已实现：`<bundle>`、`--instance`、`--module`、可选 `--ability`/`--headless`、`--`、want 三元组，逐元素原样；空 want 时 `--` 仍是最后一个元素 | `selftest.sh`（fake VM 记录一元素一行，含空串边界与顺序） |
| SA 注册表：53 项 = 2 个手写 + 51 个空壳 | 已实现；手写 SA 是 semantic/registry-local，非 wire-compatible | `p3.sh`（`sas=53` / `count=53` / `HAPSIM-SA-HANDWRITTEN-OK` / `HAPSIM-SA-CAPS`）+ `arkts/bootstrap/selftest.js` |
| control.sock 命令循环 | 未实现：只 `bind`，不 `listen`/`accept`/服务 | — |
| `--headless` / `--window` 的窗口呈现 | 未实现；标志只写 `const.hapsim.headless` 并打印 `HAPSIM-WARN option-inert` | `p1.sh`（参数存在） |
| GPU 渲染、宿主音频 | 未实现；`--renderer gpu` / `--audio host` exit 2（`HAPSIM-UNIMPL`） | `p1.sh` |
| 退出码 1 | 已实现转发：`main(args)` 调用期未捕获异常且导出仍可解析（`bootstrap-failed`；模块顶层 throw 归 `bootstrap-entry-missing`/exit 2），CLI 原样保留子进程退出码，不改号 | `cargo test`：`crates/hapsim-cli/tests/run_contract.rs` 的 `bootstrap_failure_exit_one_is_forwarded_verbatim`（fake engine）；production 路径由 `native/engine/selftest.sh` 的 fake ArkVM（`HAPSIM_STUB_MAIN_THROW=1`）在 runtime 构建上复现 |
| 退出码 3 | 已实现：ArkTS 运行时初始化失败（panda::JSNApi）（缺 JSNApi 符号、`CreateJSVM` 失败），是 exit 2 的诊断子码，agent 按“无法启动”处理；没有 Android 式 ANR | `p1.sh`（fake engine 断言 exit 3） |
| HAP 预检（P4-A）：`zip` crate（central directory + DEFLATE），取 `module.json`/`config.json`，`hap_meta::validate_metadata` 已接线；同时提取 `app.versionName`/`versionCode` 与 abilities 列表（不改变既有文本/JSON 字段）。`app.bundleName` 采用设备 bundle manager 的语法（7–128 字节、首字节字母、字母/数字/`.`/`_`，无 `-`；P6-G 差分实测：7/128/大写接受侧样本安装成功，4 个负例同码 `9568344`、子规则不可区分，见 [docs/P6-DIFFERENTIAL.md](docs/P6-DIFFERENTIAL.md)） | 已实现；预检本身不安装、不写 data root、不 exec、不校验签名 | `cargo test`（`hapsim-hap`/`hapsim-plan` 单测）+ `p4.sh`（`tests/hap/` 下 41 个提交 fixture：两种压缩、FA/stage、缺条目、坏元数据/坏 bundleName 语法、zip-slip/绝对路径/符号链接、空名/NUL/反斜杠/盘符、EOCD 少报条目、cd_size 缩短隐藏条目、前置字节（相对 cd_offset）、条目数超限、实际遍历超 4 MiB 而 cd_size 谎报、超大/zip-bomb/声明总量超限、非 ZIP、加密、bundle 不一致，以及 P4-B 的 installable-v1/v2；p4 运行时另生成 big-cd-honest/p4a-absent/p4b_name，并用变体覆盖 version-missing/version-invalid） |
| HAP 安装（P4-B 第 1 轮）：真实 `run --hap` 在实例锁内预检 → 安装 → 写 launcher.conf → exec；`<data-root>/data/bundles/<bundle>/<version>/` 含解压树 + `bundle.json`（0600）+ `base.hap`（0600）；同版本重装幂等、不同版本共存；失败时回滚，正常成功与本机可复现的失败都不留 `.tmp-*`/`.old-*`；若新版本已激活但删除上一版本树失败，返回 `install-atomic`、错误文本给出残留 `.old-*` 路径，新版本保持 active 且不打印 `HAPSIM-BUNDLE-INSTALLED`；锁被占用时 `install-locked` | 已实现；P4-B 第 2 轮的 bootstrap 入口已接线（见上行）；AppRunner、签名校验仍未实现 | `cargo test`（`hapsim-install` 单测：树/权限/manifest/SHA-256/幂等/共存/失败原子性）+ `p4.sh`（安装树/0600/0700/bundle.json 字段/base.hap 摘要/engine 标记、--json 单文档、幂等、共存、install-locked、版本拒绝零写、0555 失败后旧版本完好；root 跳过打印 `HAPSIM-P4B-ATOMIC-SKIPPED reason=root`） |
| 真实 AbilityRuntime / 镜像 ACE ArkUI / dump-views / 输入 | 未实现；P5-D0/D1/D2 只有仿真页面 facade、软件帧 sink 与本地窗口 facade，P0.6 有离屏绘制 spike 证据；全部 `appStarted=false` | `p5d0.sh`/`p5d1.sh`/`p5d2.sh` + `spikes/p06/` |
| native `libsamgr_proxy` / `libipc_single` 同 SONAME shim | **P5-B 语义 + P5-C framework 路径已实现**（2026-12-23）：纯 buffer 的 MessageParcel 方法透明转发真实库（Append 同时合并本地句柄表）；remote object/fd/Ashmem 用本地世代句柄表（不伪造内核对象）；`IPCObjectStub` 分发返回受控负 errno；BrokerRegistration 转发真实注册表、仅成功时记本地索引且 Unregister 删除；身份 token 稳定可复现；`CheckInputSysAbilityId` 按真实范围；**P5-C**：`GetSystemAbilityManager` 返回本地 ISystemAbilityManager sptr（40 个界面槽，加 D1/D0 与 AsObject 共 43 个 vtable 表项；P5-D 起由 `vtable_check.py` 对镜像 `_ZTV` 与本地 `local_sa.o` 的 `_ZTV8LocalSAM` 各做一次 40 槽比对），默认注册 180/401 本地 stub，Get/Check 返回真实 sptr、未注册 NULL、注销生效，broker 对本地 stub 返回类型化 -38；stub 仍非完整 IRemoteObject；未列出的导出不提供 | `tests/integration/p5.sh`（A/B/A2–A4/C/D/E1–E2 保持绿，G/H1–H3/I/I2/I4/J/J2–J7 覆盖 P5-B，新增 **B2**：`p5c_probe` 经镜像 vtable 走本地代理/注册/引用计数/注销/broker -38，含 `CheckSystemAbility(id,bool&)` 的 `isExist=1/0`；B 追加 PreConnect 到达 401 stub；新增 **A0**：`vtable_check.py` 对镜像 A/B 两组与本地 `_ZTV8LocalSAM` 各 40 槽逐槽比对，篡改任一基线或对调本地末尾两个 virtual 必须 exit 1；宿主 `native/shims/tests/run.sh` 198 checks） |
| CLI 并发拒绝 | 已实现：写 conf 前用非阻塞 `flock` 探测并持有 `.lock` 整个写路径（不看 `control.sock`）；`--fresh` 的删除在 engine 持锁后执行，`p1.sh` 用外部 `flock` 验证不会删除活实例的数据 | 见下 |
| `--desktop-notifications`、`--deny-permissions` 等其余列出的选项 | 未接受（unknown option → exit 2） | — |

### P6 批次（A–H）

P6-A…H 为协调侧编号（A=P6-1B、B=P6-2B、C=P6-2C、D–H 同名），无官方
批次映射；仓库里的正式名字写在第一列。每行只写能力、门禁与代表用例，
细节以链接文档为准；逐批的修复问题、commit 归属与实跑数字见
[docs/P6-SUMMARY.md](docs/P6-SUMMARY.md)。

| 批次 | 能力 | 门禁 / 验证 | 代表用例与限制 |
|---|---|---|---|
| P6-A（P6-1B） | 复杂 ArkTS 验证 App：多页面 router、List/ForEach、media/i18n/异步；用 `--via-emulator` 走真实 hdc/uitest 交互 | 人工 e2e（需运行中的模拟器 + hdc + 签名 HAP），非默认门禁 | [tools/apps/complex/](tools/apps/complex/)：首页/设置页/详情页导航、异步完成、`uitest uiInput swipe` 读到列表尾部；证据在 `runN/` |
| P6-B（P6-2B） | 多模块/HSP 现状评估与 fail-closed：`module.dependencies` 非空 → `hap-module-dependency`；`module.type=shared` → `hap-shared-module`（单 HAP 路径） | `cargo test` + `p4.sh`（单 HAP 路径两类拒绝） | [docs/P6-MULTI-MODULE.md](docs/P6-MULTI-MODULE.md)；当时未实现 HSP 安装/运行，HSP 工程量另列 |
| P6-C（P6-2C） | 窄口径 HSP：`--via-emulator` 允许重复 `--hap`，列表即安装顺序（HSP 先、entry 后），按反序回滚；JSON `packages[]` additive | `p5d3e.sh`（fake hdc 硬门禁：正序/缺包/反序 WARN/反序回滚/角色与 bundle 拒绝）+ `p5d3e-real.sh`（真模拟器软门禁） | [docs/P6-MULTI-MODULE.md](docs/P6-MULTI-MODULE.md) §6；engine 路径仍单 HAP |
| P6-D | HAP 预检的确定性变异模糊：108 例，固定种子/算子，真实 CLI 断言 exit 0/2、无 panic、stderr 单行、`hap-*` 类型化 | `tests/integration/p6d-fuzz.sh`（`run-all.sh` 内硬门禁，≤60s，无网络/模拟器） | 覆盖 EOCD/长度谎报/路径逃逸/符号链接/zip-bomb；非空 EOCD 注释固定 `hap-zip-comment`；具体 token 分支由 `p4.sh` 看守 |
| P6-E | engine conf/argv 解析的确定性变异模糊：140 例基线，宿主 engine + 真实 CLI；`HAPSIM-*` 物理行不可注入 | `tests/integration/p6e-fuzz.sh`（硬门禁，≤60s，跑两遍 `cmp`） | conf 键值/引号/CRLF/未知键/`${NAME}`/param 层序/argv 重复与缺值 |
| P6-F | 解析上限（fail-closed）：conf 单行 64 KiB / 文件 1 MiB / 条目 1024；param 单行 64 KiB / 文件 1 MiB / 4096 行；CLI argv 单元素 64 KiB | 同一个 `p6e-fuzz.sh` 内的 25 个上限用例（22 两侧 + 2 FIFO + 1 端到端）+ `cargo test` 单测 | 恰好阈值通过、超 1 字节类型化拒绝；`conf-*`/`param-*` 先于 profile/HAP/data-root 读取 |
| P6-G/P6-K | 静态预检 vs 模拟器 `hdc install` 差分证据：P6-G 的 23 个样本 + P6-K 扩到 60 个并无人值守复跑；sha256/来源、逐条结论与处置 | 人工运行，非门禁 | [docs/P6-DIFFERENTIAL.md](docs/P6-DIFFERENTIAL.md)、[tools/apps/differential/](tools/apps/differential/)；确认 bundleName 7–128/首字母/无 `-` 规则，并记录 60 样本的 leak/过严/不可测判定 |
| P6-H | HAP metadata JSON 解析面变异模糊与加固：109 例（4 baseline + 4 known-bad + 101 变异），深度/值/字符串/重复键/代理对/注入 | `tests/integration/p6h-fuzz.sh`（硬门禁，≤60s，两遍 `cmp`；单次 ≤500ms） | 上限 128/262144/256 KiB 两侧；位置锁定把 `at byte N` 锚在上限；不覆盖设备侧行为 |

关于并发验证的边界：engine 自检和 `p1.sh` 都用外部 `flock` 进程模拟
“已被占用”，不是两个 hapsim engine 同时启动；`p1.sh` 里的 engine 是
host 版 stub，运行完立即退出（毫秒级），所以 `instances` 看到的
`running` 在正常 run 结束后是 `no`，不能据此证明长驻实例的检测。
CLI 侧“启动前拒绝存活实例”（`hapsim-run` 的 `instance_alive`）已有
`cargo test` 的 unit 用例（持锁时 `Mode::Launch` 返回 exit 2 且不覆盖
conf；config-only/dry-run 走 print-only）；`p1.sh` 的 held-lock 用例
覆盖的是 engine 持锁后 `--fresh` 不删除活实例数据。

### Rust 依赖与离线构建

P4-A 起 workspace 使用 vendored 第三方依赖（P4-B 未新增：`hapsim-install`
只用内部 crate 与自带的 SHA-256）：

- `zip = 2.4.2`（精确锁定；`default-features = false`，只启用 `deflate`）
- 其 DEFLATE 后端 `flate2 = 1.1.11`（`rust_backend` → `miniz_oxide`）
- 二者的传递依赖（`crc32fast`、`adler2`、`simd-adler32`、`thiserror`、
  `indexmap` 等）同样在 [vendor/](vendor/)。

`vendor/` 由 `cargo vendor` 生成，[.cargo/config.toml](.cargo/config.toml)
把 `crates-io` 替换为 `vendored-sources`；`Cargo.lock` 与 vendor 一并提交，
因此 `CARGO_NET_OFFLINE=true cargo build --locked` 不需要网络或本地
crates.io 缓存。`zip` 2.4.2 的 MSRV 把 workspace `rust-version` 提升到
Rust 1.73（其余 crate 仍按 edition 2021 构建）。

## 快速验证（P1–P8-D）

前置：下面第一条 `run-all.sh` 的 P3 段需要本机已提取的镜像 sysroot。先跑
`tools/image/extract_sysroot.py extract --images <模拟器镜像目录> --out .work/sysroot`
（见下文「下一步」）。`--images` 目录里要有原始 ext2 盘
（`system.img`/`vendor.img`/`sys_prod.img`）：若只有
`~/.Huawei/Emulator/deployed/phone7/*.qcow2`，该命令会解出 0 项并以
**exit 2** 失败，stderr 打印 `reason=extract-empty`（不再是 0 项静默成功），
需要先转换成原始镜像。工具门禁 `tests/integration/p6i-extract.sh` 另需
e2fsprogs（`debugfs`/`mke2fs`）。`run-all.sh` 的这条前提还包括 `debugfs`
必须在该脚本的 `PATH` 里（常见位置 `/usr/sbin` 或 `/sbin`；两者的可执行
位都要有）：`p6i-extract` 排在 run-all 的**前段**，缺 `debugfs` 时会在
前 3 段之后以 **rc=2** 终止，这是环境缺前置而不是产品回归。没提取又接受
这个缺口时，用
`HAPSIM_ALLOW_P3_SKIP=1 tests/integration/run-all.sh`——此时只打印
`HAPSIM-P1-P3-SKIPPED` 并以 0 退出，不会打印 OK。

`run-all.sh` 要整体 rc=0，需要**仓库内**的 `.work/sysroot`（至少
`system/lib/ld-musl-x86_64.so.1` 与 `system/lib64/platformsdk/libark_jsruntime.so`）。
在浅快照、安装树等没有该目录的环境里，cargo test 与此前的宿主各段
（P4/P5/P6/P7 硬门禁）仍应全绿，随后 P1–P3 打印 `HAPSIM-P1-P3-SKIPPED`
并以 **rc=2** 结束——这是环境差异，不是产品回归；本地确实接受该缺口时
才加 `HAPSIM_ALLOW_P3_SKIP=1`。

P8-A facade 差距计数（单一来源：[docs/P8-FACADE-GAP.md](docs/P8-FACADE-GAP.md)）：
**3 app / 6 pages / 3 abilities / 9 entries / 437 加载点**；app 全局并集 **27**，
并入 ams 后 **71**（68 名字 / 1690 点），运行时 present **5**，缺失 **22**
（complex **17**，旧“18”把运行时自带的 `Reflect` 算成缺失），per-record 基线
**59 行**。strict 门禁在 P8-B 实现完前始终红；run-all 跑 baseline 棘轮与断言
删除突变自检。反作弊：每个 app 的 sentinel 必须逐个 MISSING（任何 present 或
计数不符都红），present 的全局必须命中 `implemented.txt`（有形态断言）或
`runtime-provided.txt`（镜像运行时自带，本批 `JSON`/`Reflect`），否则
`HAPSIM-P8-UNASSERTED-PRESENT` 红，strict 与 baseline 同样适用。

P8-C 产品化 entry（[docs/P8-FACADE-GAP.md](docs/P8-FACADE-GAP.md) §9–§10）：
facade 语义只有一份实现 `arkts/facade/facade.js`，`install(mode)` 同时服务
D0 bootstrap（3 全局 + frame sink）与 P8 entry（27 全局 + REQUIRED 自检；
P8-D 增 `If`/`SynchedPropertySimpleOneWayPU`/`SynchedPropertySimpleTwoWayPU`，
P8-E 增 `Toggle`/`ToggleType`，
P8-F 增 `Grid`/`GridItem`/`Swiper`/`FlexAlign`/`TextAlign`，
complex Index 首帧仍只用其中 17 个；名单见 `tools/p8/facade-required.txt`）；
`arkts/p8/preload.js` 只是选择 P8 模式的薄壳，`arkts/p8/facade.js` 与
`tools/p8/entry_host.*` 已删除。真实路径是
`hapsim run --hap … --entry-ohm OHM --entry-preload-abc ABC`：engine 先在
同一个 1.1 VM 上 `JSNApi::Execute` preload，再由
`ExecuteModuleBufferSecure` 执行 committed complex HAP 的 Index record
（ohm 为 panda key 原样 `@bundle:&entry/src/main/ets/pages/Index&`，不做点转
斜杠）。实测首帧 `n=22`，文本按序为 `P6 COMPLEX HOME`、`P6-LOCALE:`、
`P6-ASYNC: pending`、`P6-COUNT: 0`、`TAP (0)`、`OPEN alpha…echo`、
`SETTINGS`；strict 与 baseline 均绿。默认关闭且 conf 无新键，
`--with-arkui`/D0/D1 路径不变（`p5d0.sh`/`p5d1.sh` 绿）。范围只有
Index 首帧：Detail/Settings、动态 ForEach、List 滚动、`setTimeout`、
`aboutToAppear` 都未实现/未执行。
facade 无 `{}`/Proxy 兜底；装完后按自己的 `REQUIRED` 清单核对
`typeof globalThis[name]`（缺项打印 `HAPSIM-P8-FACADE-FAIL reason=missing-global`），
`FACADE-OK globals=` 也由同一清单生成。两组突变分别证明：删首帧不调用的
`SubscriberManager` 安装行由该自检红；连同清单一起删 `FontWeight` 时由真实
record 的 `ReferenceError` 红。

P8-D 自有 ViewPU 语义（[docs/P8-FACADE-GAP.md](docs/P8-FACADE-GAP.md) §11）：
`observeComponentCreation2` 为每个组件分配稳定 elmtId 并登记 update 函数，
`ViewStackProcessor.StartGetAccessRecordingFor/Stop` 包住回调；状态属性的
`get()` 记录当前 elmtId，`set()` 只把记录到的 elmtId 标脏并调用所属
`ViewPU.updateDirtyElements()`，后者每个脏 elmtId 只跑一次 update 函数
（兄弟节点不重建）。同一 elmtId 的 `create` 在 update 时复用节点原地改属性；
`ForEach` update 清空行并按新数组重建（增/删可见）；`if/else` 用
`If` + `ifElseBranchUpdateFunction` 换分支子树；`@Prop` 走
`SynchedPropertySimpleOneWayPU.reset`，`@Link` 走
`SynchedPropertySimpleTwoWayPU` 的 source 订阅/`syncPeerHasChanged`。
实数证据用 committed fixture `tools/apps/viewpu`（真实 ArkTS 构建的 unsigned
HAP，不是手写假页）：首帧 `n=17`（`PHASE appeared` 证明 aboutToAppear 已由
facade 调用）、`BRANCH other` 证明 if/else、`LINK 5`/`VALUE 5` 证明 @Link、
`CHILD beta`/`PROP beta` 证明 @Prop、`ROW four` 与 `slice(0,2)` 证明 ForEach
增删、`HAPSIM-P8-VIEWPU-LIFECYCLE aboutToAppear=appeared
aboutToDisappear=1` 证明 teardown 调用了 aboutToDisappear。committed complex
Index 的 `aboutToAppear` 需要 hilog/setTimeout，宿主 facade 不提供，故默认
不调用（gate 只驱动其真实 `@State`/`ForEach` setter），差异记在 §11。

```bash
tests/integration/run-all.sh       # cargo test + engine/boot selftest + P1/P2 + P3
cargo test                         # workspace 测试（数量见上）
native/engine/selftest.sh          # 配置/实例/param/锁
node arkts/bootstrap/selftest.js   # SA 表/占位 id/消息净化（run-all 已包含）
tests/integration/p1.sh            # P1/P2 验收
tests/integration/p3.sh            # 镜像 ArkVM + bootstrap
tests/integration/p4.sh            # profile 信任边界 + P4-A HAP 预检 + P4-B 安装
tests/integration/p6d-fuzz.sh      # P6-D 确定性 HAP 预检变异模糊（≤60s 硬门禁）
tests/integration/p6e-fuzz.sh      # P6-E/P6-F 确定性 engine conf/arg 解析变异模糊（含解析上限，≤60s 硬门禁）
tests/integration/p6h-fuzz.sh      # P6-H 确定性 HAP metadata JSON 变异模糊（含 JSON 解析上限，≤60s 硬门禁）
tests/integration/p6i-extract.sh   # extract_sysroot.py 空提取 fail-closed（解出 0 项 → exit 2 + reason=extract-empty）
tests/integration/p8-facade-gate.sh --baseline tools/p8/expected-gap.tsv  # P8-A facade 差距棘轮（真实 HAP record → host engine；≤120s）
tests/integration/p8-facade-gate-mutation.sh  # P8-A 断言删除突变红（≤120s）
tests/integration/p8-facade-entry.sh  # P8-B 真实 Index entry + 首帧断言（strict，≤120s）
tests/integration/p8-facade-entry.sh --baseline tools/p8/entry-expected.tsv  # P8-B 首帧棘轮（run-all 使用）
tests/integration/p8-facade-entry-mutation.sh  # P8-B 两组突变（真实 ReferenceError + facade 台账自检；≤120s）
tests/integration/p8-facade-entry-baseline-negative.sh  # P8-B baseline 重复 key 负例（不接 run-all）
tests/integration/p8-facade-viewpu.sh --baseline tools/p8/viewpu-expected.tsv  # P8-D ViewPU 语义棘轮（complex @State/ForEach + fixture if/@Prop/@Link/lifecycle；≤120s）
tests/integration/p8-facade-viewpu-mutation.sh  # P8-D 突变：set() 不标脏必须红，恢复后绿
tests/integration/p8-facade-viewpu-baseline-negative.sh  # P8-D baseline 重复 key 负例（不接 run-all）
tests/integration/p8-facade-components.sh --baseline tools/p8/components-baseline.tsv  # P8-F components Grid/Swiper 覆盖棘轮（≤120s）

# HAP 预检（只读元数据，不安装）
cargo run -q -p hapsim-cli -- tests/hap/good-deflate.hap
cargo run -q -p hapsim-cli -- run com.example.app --hap tests/hap/good-stored.hap --dry-run --json

# 生成并查看 launcher.conf
cargo run -q -p hapsim-cli -- run com.example.app --config-only --profile phone

# 只解析计划（非存活实例也会写 conf），不执行 engine
cargo run -q -p hapsim-cli -- run com.example.app --dry-run --headless --json

# 设备 profile
cargo run -q -p hapsim-cli -- profiles
cargo run -q -p hapsim-cli -- profiles tablet
```

`tools/reason-exits.tsv`（token→允许的退出码机器表）与
`tools/docs-token-check.py` 的 reason→exit 交叉核对是**人工门**：按 P6-I
约定**不接 `run-all.sh`**，忘了跑就没有任何东西会拦下漂移。

profile 目录在**运行期**解析（不依赖编译期仓库路径），顺序是：
`$HAPSIM_PROFILES` → 可执行文件**带标记**的祖先目录下的 `config/profiles`
与 `lib/hapsim/config/profiles`（覆盖 `target/debug/hapsim` 开发树与
`<pack>/bin/hapsim` / `<pack>/lib/hapsim/tools/hapsim` 安装树）→
`$HAPSIM_HOME/packs/*/hapsim/lib/hapsim/config/profiles`（及
`config/profiles`）→ `$HAPSIM_HOME/profiles`。多个 pack 版本共存时
**最高版本优先**：解析开头的数字点分段（允许 `0.1.0-rc1` 这类后缀，按
`0.1.0` 比较），逐段数值比较（`0.10.0` > `0.9.0`）；不可解析的名字
（`latest`）排最后；同值或都不可解析时按目录名字典序（小者在前）。
例：`0.1.0` + `0.2.0` → `0.2.0`，`0.9.0` + `0.10.0` → `0.10.0`，
`latest` + `0.1.0` → `0.1.0`。
祖先只有在带开发树标记
（`Cargo.toml` + `config/profiles`）或 pack 标记（`host/` + `sysroot/`）
时才参与搜索；否则即使它下面有 `config/profiles` 也会被跳过，并在 stderr
打印 `HAPSIM-WARN profile-source-skipped dir="<path>" reason="unmarked"`。
世界可写（`mode & S_IWOTH`，**不区分 owner**）的祖先一律跳过，即使带标记
也不接受，打印同样的行、`reason="world-writable"`；effective uid 读不到时
同样拒绝，`reason="uid-unknown"`（fail-closed，不会用可执行文件 owner
顶替）。WARN 行的 `dir` 语义随 reason 变化：`unmarked`/`uid-unknown`
指向被拒的候选目录，`world-writable` 指向来源自身的世界可写成员（候选
目录、pack 根、`host/` 等），`world-writable-ancestor` 则指向**肇事祖先
目录**（如 `<home>/packs`），不是被拒的来源路径。除目录自身外，
**祖先链**也逐级 stat 到文件系统根：世界可写且
**无 sticky** 的祖先同样拒绝（`reason="world-writable-ancestor"`）；
世界可写**带 sticky** 的祖先（`/tmp`、`/var/tmp`、`/dev/shm`）放行，
因为 sticky 禁止非 owner rename/unlink 他人条目。来源目录自身世界可写
仍一律拒绝，**不**豁免 sticky。`$HAPSIM_HOME/packs/*` 与
`$HAPSIM_HOME/profiles` 是**隐式**来源（没人显式指定），其中任一目录
（含 `<version>/hapsim` 与候选目录）世界可写时同样跳过并告警，并从候选
profiles 目录一路 stat 到文件系统根——`$HAPSIM_HOME/packs`、`$HAPSIM_HOME`
及以上，也包括 pack 内部的 `config`、`lib`、`lib/hapsim` 等中间目录；
显式 `HAPSIM_PROFILES`
则按用户意图信任，与 `--host`/`--sysroot` 同口径，世界可写也照用。该检查
仅在 unix 上有意义。标记只用于
**排除误命中**：标记文件与 `config/profiles` 同处一个目录，能写该目录的
对手也能伪造标记，所以它不是对同机低权限用户的防线。来源目录自身不要
设为世界可写；标准安装（`$HOME` 下、`mkdir` 默认 0755）不受影响。安装布局
`~/.hapsim/packs/<version>/hapsim` 下 `profiles --names` /
`profiles --json` 正常返回。

**sticky 只防替换、不防新增**（owner 2026-12-22 裁决，见 DESIGN §18.1
第 16 项）：1777 的祖先/容器放行，因为非 owner 不能 rename/unlink 别人的
条目；但 sticky **不禁止新建条目**。枚举发现的来源若其父目录是 1777，
则额外打印一条观测告警（来源仍被采用，**不改变 rc**）：

```
HAPSIM-WARN sticky-listing-source dir="<source>" parent="<container>"
```

规则边界只有枚举入口的两级：`<home>/packs` 被列出时，来源是
`<home>/packs/<version>`、父目录是 `<home>/packs`；`<home>/profiles` 是
`<home>` 列出的来源、父目录是 `<home>`。`<version>/hapsim`、`config`、
候选 `config/profiles` 等条目内部仍由上面的
`world-writable`/`world-writable-ancestor` 拒绝规则处理，不触发这条告警。
`<home>/profiles` 本身是来源目录、不是枚举容器：它自己 1777 时按来源
自身世界可写拒绝（`reason="world-writable"`），不产生本告警。
已知可新建路径：`<home>/packs/<新版本>`（新建后按 O1「最高版本优先」直接
被采用，因此会放大该风险）与 `<home>/profiles`。选择不收紧判据的理由是
低成本、可观测优先；真正防护需要写权限模型。残余风险：能写该 1777 容器
的本地用户仍可新建来源。

列目录时单个来源里的坏文件**降级**为
`HAPSIM-WARN profile-source-unreadable dir="<path>" file="<name>" reason="<...>"`
（stderr），健康来源照常列出。目录级问题（`read_dir` 失败、权限、路径不是
目录、文件名非 UTF-8）同样降级，`file="-"`（`--json` 中 `file` 为
`null`）。WARN 的 `dir`/`file`/`reason` 值统一用双引号包裹并转义内部
引号/反斜杠，路径含空格也不会裂成额外 token；`--json` 不受影响。
`--json` 列表因此带 `{"warnings":[{"dir","file","reason"}]}`（sticky 条目
另带 `parent`，`file` 为 `null`，`reason` 为 `sticky-listing-source`），
`schemaVersion` 仍为 1。一个可读 profile 都没有时仍不会 `rc=0` 返回空列表：
`profiles-missing` 表示没有任何 profile 数据，`profiles-unreadable` 表示
所有来源都拿不到可读 profile（错误 message 指认第一个坏来源）；两者都
exit 2，`--json` 下给
`{"schemaVersion":1,"error":{"code":"...","message":"..."}}`。
`profiles NAME` / `run --profile NAME` 取第一个存在的文件，**该文件坏了
就是硬错误**（`profile` code），不会静默回退到低优先级来源；单个
`profiles NAME` 找不到时也是 `profile` code。

`--profile` 默认 `phone`，也可传 JSON 路径；`--host`/`--sysroot` 的解析
顺序是显式参数 → `$HAPSIM_HOST`/`$HAPSIM_SYSROOT` → 按运行中可执行文件的
布局定位已安装 pack 的基路径 → 开发仓库根。pack 同时接受两种深度：
`<pack>/host`+`<pack>/sysroot`（扁平，基路径 `<pack>`）和 DESIGN §6.2 的
`<pack>/lib/hapsim/host`+`<pack>/lib/hapsim/sysroot`（嵌套，基路径
`<pack>/lib/hapsim`）；两层同时带标记时扁平层优先；`bin/hapsim` 的符号
链接会先规范化再判断。命中
哪一层，`var.H`/`var.SYSROOT` 和默认 engine（`host/bin/hapsim_engine`）
就以哪一层为基路径。**回退也做世界可写检查**：pack 根、嵌套层
`<pack>/lib/hapsim`，以及实际被 exec/绑定的 `<layer>/host`、
`<layer>/sysroot`（含 `<layer>/host/bin`）世界可写（不区分 owner）时该
候选被丢弃；开发树标记（`Cargo.toml` + `config/profiles`）同样按运行期
pack 检查其 `host/`、`sysroot/`、`host/bin/`，所以“开发树回退”不会绕过
这些检查。pack 根/开发树根到文件系统根的**祖先链**也逐级检查：世界可写
且**无 sticky** 的祖先拒绝该候选（`world-writable-ancestor`），世界可写
**带 sticky** 的祖先（`/tmp` 等）放行；来源目录自身世界可写仍一律拒绝，
不豁免 sticky；euid 不可得时 fail-closed。被拒候选绝不从中推导
`var.H`/`var.SYSROOT` 或执行其 engine；只有回退真正被采用时才发
`HAPSIM-WARN pack-source-skipped dir="<path>" reason="world-writable"`（此处
`dir` 是来源自身的世界可写成员，如 pack 根、`host/`、`sysroot/`、
`host/bin`；`reason="world-writable-ancestor"` 时 `dir` 是肇事祖先目录，
`reason="uid-unknown"` 时是来源根），显式
`--host`/`--sysroot`（或对应的环境变量）
不会描述这些未被采用的候选。所有候选都被拒时按既有错误失败：exit 2 +
`cannot locate the host pack: pass --host or set HAPSIM_HOST`。开发仓库下
默认 `host/`、`sysroot/`，P1–P3 的 `--config-only`/`--dry-run` 不要求它们
存在。
`--instance` 缺省取 bundleName，若同名实例的 `.lock` 仍被持有（flock
存活判定），自动派生 `<bundleName>-2`、`-3`…；显式 `--instance` 不派生：
launch 模式指向存活实例时直接 exit 2，`--config-only`/`--dry-run` 则只
打印、exit 0，且绝不覆盖该实例的 `launcher.conf`。数据根默认
`$HAPSIM_HOME` 或 `~/.hapsim`。**`--data-root` 必须是专用目录**：不存在时
以 0700 创建；已存在时必须为空，或只含 hapsim 布局的 `run/`、`packs/`、
`profiles/`（且都是真实目录）。`--data-root` 本身是符号链接、含外来文件或
白名单外的条目时 exit 2，`reason=data-root-not-dedicated`（`--json` 的
`error` 对象带 `path`），**拒绝前不写文件、不改权限、不跟随符号链接**。
已存在且通过校验的数据根与 `run/` 不会被 chmod；只有 hapsim 新建的目录才是
0700（实例目录由 engine 收敛到 0700，是文档化的例外）。见 DESIGN §18.1
第 14 项。

真实 `run` 会写 conf、exec engine、等待退出并原样转发退出码；`--timeout`
到点杀掉 engine 的整个进程组并返回 124。`--timeout` 上限为 365 天
（31536000 秒），更大的值是 usage error（exit 2），不会被静默当成“无超时”。
没有 `--timeout` 时不建进程组（engine 与 CLI 同组），有超时时才
`process_group(0)`；超时的毫秒值写进计划的 `timeoutMs` 字段（`--json`
文档可见，未给 `--timeout` 时不出现；`0` = 1 ms 看门狗，`300000` = 5 分钟，
`31536000000` = 365 天上限）。
host 版 engine 没有运行时，启动任何应用都以 exit 2 结束，并在事件与 JSON
里报告 `runtime=stub` / `appStarted=false` / `bootstrapOnly=false` /
`reason=runtime-stub`，因此“什么都没启动”不会被误当成正常退出；OHOS 版
报告 `runtime=arkvm`。
engine 的受控致命路径（usage/conf/lock/socket/abc 预检等）都会发
`HAPSIM-ENGINE-START-FAILED ... reason=<token>` 并写 fd 3 状态行，exit 2
的归因要看 `reason` 而不是只看退出码；CLI 侧 fail-fast（未知选项、profile
错误、engine 找不到、显式 `--instance` 指向存活实例等）发生在 spawn 之前，
形状是 `--json` 的 `error.code`（`usage|io|profile|profiles-missing|profiles-unreadable|config|unsupported|data-root-not-dedicated|fresh-partial`
或某个 `hap-*`/`install-*` token），没有 engine 事件。exit 2 内部按 `runtime` 分三类：`stub`（host 无运行时）、
`none`（选定运行时之前的 conf/usage/lock/socket 失败）、`arkvm`（abc 预检
失败或 `bootstrap-entry-missing`），详见 DESIGN §7.13“三类 exit 2 的区分”。
`bootstrap-entry-missing` 表示 `main_module`/`main_function` 指向的模块或
导出不存在、或导出不可调用：exit 2、`bootstrapOnly=false`，不发
READY/BOOTSTRAP-OK；`main` 调用期的未捕获异常是 `bootstrap-failed`（exit 1、
`bootstrapOnly=true`）。用 `--engine` 可指向
host 版（配置/实例/param）或 OHOS 版（额外加载镜像 ArkVM 与 bootstrap）。

`instances` 列出 `~/.hapsim/run/*` 的运行状态（`.lock` 的 flock 是否被
持有）、`.lock` 里的 PID 与目录大小；`path --instance NAME` 输出沙箱路径。
`control.sock` 不参与存活判定。**前置条件**：实例目录加 `/control.sock`
的完整路径必须 ≤107 字节（Linux `sun_path` 为 108 字节、含结尾 NUL）；
超长时 engine 以 `socket-error` exit 2（`control.sock path is too long`），
所以 `--data-root`/`--instance` 不要选过深的路径。

### 被拒绝或惰性的选项

CLI 对尚未实现的选项选择“明确拒绝”，而不是悄悄忽略（全部 exit 2，
stdout 无输出，stderr 以 `hapsim:` 开头；解析阶段就返回，不会创建实例
目录或写 launcher.conf）：

- `--renderer gpu` → `HAPSIM-UNIMPL renderer-gpu`；
- `--audio host` → `HAPSIM-UNIMPL audio-host`；
- `--verify-signature` → `HAPSIM-UNIMPL hap-signature`。HAP 签名至今
  **完全不校验**，所以该 flag 显式拒绝（exit 2，`--json` 下错误 code 为
  `unsupported`），绝不静默接受成 no-op；与其它合法选项组合也一样拒绝；
- 多个 UNIMPL 选项同时出现时只报第一个，顺序固定为 `--renderer gpu` →
  `--audio host` → `--verify-signature`（`--hap` 已不再属于 UNIMPL，见
  “HAP 预检（P4-A）”）；修正第一个后重跑才会看到下一个；
- 不存在 UI 看门狗/ANR 选项：hapsim 是 OpenHarmony 运行时，不继承
  Android 的 ANR 语义。

`--headless` / `--window` 会被接受，但 P1–P3 没有 presenter：它们只设置
`const.hapsim.headless`（1/0），真实 launch 时向 stderr 打印
`HAPSIM-WARN option-inert headless|window`。`--renderer auto` 在计划里被
解析成 `software`（`--dry-run`/`--json` 的 `renderer` 字段），conf 里写
`const.hapsim.renderer=software`；不存在 GPU 路径。

### HAP 预检（P4-A）

`hapsim <hap> [--json]` 与 `hapsim run <bundleName> --hap FILE [--json]`
只读取并校验 HAP 的元数据，然后结束。**不安装、不写 `bundle.json`/`data/*`、
不生成 launcher.conf、不 exec engine，也不创建 `--data-root`**（预检在任何
写入之前；`--dry-run`/`--config-only` 与 `--hap` 同用时输出同样的 OK 文档）。
`run` 的位置参数 bundleName 必须等于 HAP 的 `app.bundleName`，否则
`hap-bundle-mismatch`；`--verify-signature` 仍在读取 HAP 之前拒绝
（`HAPSIM-UNIMPL hap-signature`，exit 2）。

成功（stdout，字段顺序固定）：

```
HAPSIM-HAP-PREFLIGHT-OK bundle=<bundleName> module=<moduleName> ability=<name|-> entry=<module.json|config.json>
```

`--json`（字段按对象键排序输出）：

```json
{"schemaVersion": 1,
 "hap": {"bundleName": "com.example.app", "module": "entry",
          "ability": "EntryAbility", "moduleType": "entry",
          "entry": "module.json"},
 "preflight": "ok"}
```

`ability` 在没有 `mainElement`/`mainAbility` 时为 `null`。stage 模型读
编译后的 `module.json`（源码形态是 `module.json5`），FA 模型读
`config.json`；两者都在时 `module.json` 为准，且 config.json 的
bundleName 先过 `validate_bundle_name`（非法 → `hap-metadata-invalid`），
合法但不同 → `hap-metadata-mismatch`。FA 条目的 `moduleType` 为
`"fa"`。

拒绝（全部 exit 2；文本 stderr 带 `reason=<token>`，`--json` 的 `error`
对象带 `code`（同 token）、`message`、`reason` 与 `path`）：

| token | 触发 |
|---|---|
| `hap-missing` | 文件不存在/不可读/不是普通文件 |
| `hap-not-zip` | 没有 EOCD，根本不是 ZIP |
| `hap-entry-missing` | `module.json` 与 `config.json` 都不存在 |
| `hap-entry-too-large` | 超过任一大小/资源上限（见下） |
| `hap-zip-unsafe` | 空名、NUL、绝对路径/盘符、反斜杠、`.`/`..` 组件、符号链接条目 |
| `hap-zip-unsupported` | ZIP64、多盘、加密条目、stored/deflate 以外的压缩方法 |
| `hap-zip-invalid` | 结构损坏、截断、CRC-32 不符、重复的元数据条目 |
| `hap-zip-comment` | EOCD 记录带非空 archive comment（设备对任何非空 EOCD 注释一律拒绝，预检是可安装性预测故对齐；注意区分：本 token 只看注释是否存在，结构问题仍归 `hap-zip-invalid`） |
| `hap-json-invalid` | 元数据不是合法 JSON/UTF-8，或超过 JSON 解析上限（嵌套 128 通过、129 拒绝；值 262144 通过、262145 拒绝；单字符串 256 KiB 通过、+1 拒绝；重复键也归此，见 DESIGN P6-H） |
| `hap-metadata-invalid` | 名称未通过 `hap_meta` 白名单（空、bundleName 不在 7–128 字节或首字母/`-` 不合语法、module/ability 超 255 字节、控制字符/换行/空格等），或 config.json 的 bundleName 不合语法 |
| `hap-metadata-mismatch` | module.json 与 config.json 的 bundleName 不同（config.json 的值先过白名单：非法 → `hap-metadata-invalid`，合法但不同 → 本 token） |
| `hap-bundle-mismatch` | `run <bundle>` 的位置参数与 HAP 不一致（含列表内 bundle 不一致） |
| `hap-package-role` | `--via-emulator` 包列表角色不合法：0 个或多于 1 个非 shared 包；exit 2，hdc/data root 之前 |
| `hap-module-dependency` | `module.dependencies` 非空：HAP 需要外部 HSP；单 HAP 路径拒绝（`--via-emulator` 的多包列表由设备裁决） |
| `hap-shared-module` | `module.type` 为 `shared`：这是 HSP，不是可安装的 HAP（单 HAP 路径） |

上限与拒绝分支按覆盖层级标注（不是“全部黑盒锁定”）：

- **p4 黑盒锁定**：`../`/绝对路径/符号链接（detail 断言区分我方
  `validate_name` 与 crate 的 `enclosed_name`）；空名/NUL/反斜杠/盘符；
  64 MiB 声明总量（`total-too-large.hap`，不依赖 1 MiB 条目上限或
  zip-bomb 路径）；4097 条目计数（`too-many-entries.hap`）；zip-bomb
  输出封顶；EOCD 少报条目（`under-report-*.hap`）与同时缩短 `cd_size`
  隐藏条目（`under-cdsize.hap`）；前置字节 + 相对 `cd_offset` 的正常归档
  （`prefixed-good.hap`）及其无元数据变体（`prefix-nonhap.hap`）；实际
  遍历区间跨过 4 MiB 而 EOCD 谎报 `cd_size=46`（`big-cd-lie.hap`），以及
  诚实声明 `cd_size` 的同一上限（p4 运行时用 `dd` + POSIX `printf` 生成，
  不落第二份 4 MiB fixture）。
- **单测锁定**（`hapsim-hap`）：64 MiB HAP 文件、central directory
  4 MiB 上限本体（声明支与遍历支已由 p4 黑盒分别锁定，见上；单测另锁
  `walk_central_directory` 的区间判据与 `scan_limits` 的声明支）、ZIP64
  哨兵/locator、多盘、4096 条目上限本体、声明大小判据
  `check_declared_metadata_size`（直接传入 1 MiB / 1 MiB+1，不经
  `read_text`），以及 `NotZip`/`Unsupported`/`Invalid`/`TooLarge` 到
  reason 的映射（含 method=12 的 archive 映射）；EOCD 遍历的
  `eocd > data.len()`、`start > eocd` 与记录字段越过 EOCD 的边界。
  2 MiB 元数据声明（`huge-entry.hap`）在 p4 里也会失败，但它**不是**
  声明大小判据的独占证据：关掉 `check_declared_metadata_size` 后
  `read_text` 的 produced-vs-declared 与最终 1 MiB 复核仍会拒绝，p4
  保持绿色，所以该判据只按单测锁定。
  `hap-json-invalid` 由 `hapsim-profile` 的 JSON 上限单测 + P6-H 黑盒
  变异门禁共同锁定（含非法 UTF-8/BOM/深度/值/字符串/重复键；P6-H 之前
  这里只有单测，没有独立坏 JSON fixture）。
- **冗余防御（代码审查确认，无行为测试可区分）**：`preflight` 的
  `ZipArchive::len()` 二次核对（少报/多报已由 EOCD 预扫拒绝）；
  `read_text` 的 produced-vs-declared 与最终 1 MiB 复核（声明上限与
  `take` 已先行失败）；`scan_limits` 的 `cd_end > data.len()` 分支被
  `cd_end > eocd` 蕴含（`find_eocd` 只返回文件内位置），保留为
  fail-closed 防御。

inflate 一旦超过声明大小或 1 MiB 立即失败（zip-bomb 不会解压到上限
以上）。只读 `module.json`/`config.json`，其余条目不读取。

EOCD 预扫分两步：crate 构造前只校验 ZIP64/多盘/条目数/声明目录大小等
上限；crate 构造后从 `ZipArchive::central_directory_start()`（已按前置
字节重定位）遍历到**真实 EOCD 位置**，要求恰好落在 EOCD 且真实条目数等于
`entries_disk` / `entries_total`（少报、多报都 `hap-zip-invalid`）。不使用
EOCD 的 `cd_size` 作为遍历终点，也不使用未重定位的 `cd_offset`：两者都
来自同一份未经验证的 EOCD。4 MiB central directory 上限按**实际遍历区间**
`eocd - start` 判定（`hap-entry-too-large`），不只看声明的 `cd_size`：谎报
小值不能绕过 crate 真实解析/遍历的资源上限。条目之后允许一条恰好结束于
EOCD 的 central-directory digital signature record，其余多余字节拒绝。
遍历起点由 crate 的 `central_directory_start()` 给出，已含前置数据的
archive-offset 重定位；相对 `cd_offset` 的前置写法可用。绝对 `cd_offset`
形态不额外拒绝、也不承诺支持，行为以 crate 为准：local header offset
同样写成绝对且自洽时被接受，仍为相对值时 crate 解析本地头失败并报
`hap-zip-invalid`。
`preflight` 里 `ZipArchive::len()` 与真实条目数的二次核对是冗余防御：
不一致已在遍历被拒绝，行为测试无法单独命中它，由代码审查确认。

fixture 在 [tests/hap/](tests/hap/) 并以二进制提交；离线重新生成用
`python3 tests/hap/make_fixtures.py`，测试运行本身不需要 Python。

### HAP 安装与 bootstrap 入口（P4-B）

真实的 `hapsim run <bundleName> --hap FILE` 按以下顺序执行；任何一步失败
都不会留下半安装的包：

1. **预检（零写）**：`hapsim_hap::preflight` 校验 ZIP/元数据，并检查
   `run` 的位置参数等于 `app.bundleName`（否则 `hap-bundle-mismatch`）；
2. **版本门禁（仍零写）**：`app.versionName` 缺失 →
   `install-version-missing`；不是单一安全路径组件 →
   `install-version-invalid`。两者都在创建 data root、profile 解析或加锁
   之前拒绝；
3. **data root 校验 + 实例锁**：沿用 P1–P3 的 data root 契约与实例
   `flock`。安装与 launcher.conf 写入持有同一把锁；锁被其它进程占用时
   不触碰任何 bundle 目录，exit 2 `install-locked`；
4. **安装**：把 HAP 读到一份已校验字节（`HapPackage`），据此计算 SHA-256、
   写 `base.hap` 并解压；解压复用 P4-A 的路径/符号链接/单条目与 64 MiB
   总量上限（每项 `take(declared+1)` 且 produced 必须等于 declared）；
5. **launcher.conf**：安装成功后才生成（既有 Profile/Plan 逻辑不变）；
6. **exec engine**：engine 构造 Bootstrap argv，并按 conf 的
   `main_module`/`main_function` 调用 `main(args)`；host 版 engine 仍是
   stub，报告 `runtime=stub appStarted=false` 并以 exit 2 结束，安装成功
   不会被伪装成应用启动成功。

目录布局（版本根即解压根）：

```
<data-root>/data/bundles/<bundleName>/<versionName>/
  module.json, ets/, resources/, ...   # HAP 的全部文件条目（0600；目录 0700）
  bundle.json                          # 0600
  base.hap                             # 原始归档副本，0600
```

`bundle.json`（schemaVersion 1，单行、键序固定）：

```json
{"schemaVersion":1,"bundleName":"com.example.app","versionName":"1.0.0",
 "versionCode":1,"moduleName":"entry","moduleType":"entry",
 "abilities":["EntryAbility","Other$Ability"],"mainAbility":"EntryAbility",
 "hapSha256":"<64 hex>","entryCount":4}
```

`versionCode` 缺失时为 `null`；`entryCount` 是实际写出的文件条目数。
`<versionName>` 来自 HAP（module.json 优先，FA 的 config.json 同名字段），
只允许 `[0-9A-Za-z._-]`、≤64 字节、非 `.`/`..`、不含分隔符。

原子性与幂等：

- 先在同文件系统的 `<bundle>/.tmp-<version>-<pid>-<n>` 建整棵树，成功后
  `rename` 到版本目录；目标已存在时先把旧目录改名为
  `.old-<version>-<pid>-<n>`，新树就位后再删除旧树；
- 构建失败删除临时树；激活失败把旧目录改回原位；回滚本身失败时错误里
  写明旧安装留在哪个路径。正常成功与本机可复现的失败（如
  `<bundle>` 目录 0555）都不留 `.tmp-*`/`.old-*`；
- 同一 bundle+version 重装得到内容与权限等价（0600/0700）的目录，可重复；
  不同版本共存，互不覆盖；
- 安装只写 `data/bundles`，不创建/修改 `data/app`、`data/storage`、
  `data/param`；`data/` 已加入 data root 允许的布局条目。

成功安装后，事件流打印（文本 stdout；`--json` 时与其它事件一样走 stderr）：

```
HAPSIM-BUNDLE-INSTALLED bundle=<bundleName> version=<versionName> path=<version dir>
```

拒绝（全部 exit 2；文本 stderr 带 `reason=<token>`，`--json` 的 `error`
对象带 `code`（同 token）、`message`、`reason` 与 `path`）：

| token | 触发 |
|---|---|
| `install-version-missing` | HAP 元数据没有 `app.versionName` |
| `install-version-invalid` | `app.versionName` 不能作为单一安全目录名（空、>64 字节、`.`/`..`、含分隔符或白名单外字符） |
| `install-io` | 创建临时/版本目录、写文件或设置权限失败（权限、短写等） |
| `install-locked` | 另一进程持有该实例的锁 |
| `install-atomic` | 原子换入或回滚失败；错误文本说明留下的状态 |

`--dry-run`/`--config-only` 与 `--hap` 同用时仍保持 P4-A 语义：只预检、零
写、不安装、不 exec（`p4.sh` 的 P4-A 断言不变）。`--hap` 的 `--json`
成功文档在真实运行时是 run 文档（不再输出 preflight 文档），事件与安装
token 在 stderr，stdout 只有一个 JSON 文档。`bundle.json` 的
`hapSha256` 由 `hapsim-install` 内置的无依赖 SHA-256 计算（不新增第三方
依赖，vendor 不变）。

### 信任边界（当前）

- **HAP 签名**：不校验。`--verify-signature` 显式拒绝（见上），没有
  接受但忽略的路径。
- **HAP 元数据**：`hapsim_plan::hap_meta::validate_metadata` 提供
  bundleName/module/ability 的白名单字符集、255 字节上限与控制字符/
  换行/反斜杠/注入拒绝（单测固定）。P4-A 的预检已对 bundleName、
  module.name、mainElement/mainAbility 与全部 abilities[].name 逐项调用
  这些 helper，并再调用一次聚合的 `validate_metadata`（聚合调用与逐字段
  helper 行为等价，无法被行为测试区分；其接线由代码审查确认）。launcher.conf
  仍只来自 Plan；HAP 元数据只写入安装树的 `bundle.json`。`versionName` 的
  路径组件白名单由 `hap_meta::validate_version_name` 与 `hapsim-install`
  的再次校验共同执行（单测 + p4 黑盒）。
- **镜像与 so**：hapsim 的安装/启动路径**当前不校验** sysroot、host、so
  的 SHA；路径来源的可信度只做最低限度检查——从可执行文件布局推导的 pack
  根、`lib/hapsim` 嵌套层、`host/`/`sysroot/`/`host/bin/` 以及开发树根和
  它的同名子目录必须非世界可写，祖先链中世界可写且无 sticky 的目录也会
  拒绝该候选（sticky 祖先放行；euid 不可得则 fail-closed），否则 launch
  回退拒绝用它推导 `var.H`/`var.SYSROOT`/engine（见上），但显式
  `--host`/`--sysroot`/`HAPSIM_*` 仍按用户输入信任，也不校验 so 来源摘要。
  `tools/image/extract_sysroot.py manifest` 会生成 SHA-256
  闭包清单，`spikes/p0/verify-runtime.sh` 用清单校验，但两者都是开发/
  打包工具，不会在 `hapsim run` 前自动运行。分发时的 pack SHA-256 校验
  仍属 §11.2 计划。
- **engine exec 目标（文件级）**：只对**回退推导**的最终目标
  `<host>/bin/hapsim_engine`，在 `execute` 入口、**任何写入之前**、且仅
  在真实 launch 时检查**这一个文件**——符号链接或非规则文件 fail-closed
  拒绝（`engine-not-regular`），mode 含组/他人写位（`mode & 0022`，不
  区分 owner）拒绝（`world-writable-file`），exit 2 且不 spawn；拒绝时
  data root/`run/`/实例目录/`launcher.conf` 都不创建，stderr 给出路径与
  mode 证据。检查只针对**已存在**的回退目标：目标缺失不产生新 reason，
  仍落到既有的 `engine not found` 配置错误（与 DESIGN §18.1 第 17 项
  一致）。`--config-only`/`--dry-run` 不 exec，不受影响。不查属主，
  不遍历依赖库或 sysroot，父目录判据仍由上面的目录检查负责。显式
  `--engine`/`$HAPSIM_ENGINE` 按用户意图豁免（与
  `--host`/`--sysroot`/`HAPSIM_PROFILES` 同谱系）。
- **profile 来源**：只有显式 `HAPSIM_PROFILES`、`HAPSIM_HOME` 下的
  packs/profiles，以及带标记的可执行文件祖先（开发树 `Cargo.toml` +
  `config/profiles`，或 pack `host/` + `sysroot/`）被当作来源；无标记
  祖先里植入的 `config/profiles` 会被跳过并告警，世界可写（不区分
  owner）的祖先即使带标记也会被跳过并告警，祖先链中世界可写且无 sticky
  的目录同样拒绝（sticky 祖先放行），euid 不可得时按 `uid-unknown` 拒绝。
  `HAPSIM_HOME` 下的 packs/profiles 是隐式来源，目录世界可写时同样跳过
  并告警，并检查 `HAPSIM_HOME/packs`、`HAPSIM_HOME` 及其祖先链；显式
  `HAPSIM_PROFILES` 按用户意图信任（世界可写也照用，同
  `--host`/`--sysroot`）。**sticky 豁免只防替换、不防新增**：1777 的
  `<home>`/`<home>/packs` 放行，但能写它的本地用户仍可新增
  `<home>/profiles` 或更高版本的 `<home>/packs/<version>`；这种枚举来源
  会打印 `sticky-listing-source` 观测告警（rc 不变）。标记只用于排除
  误命中，**不**构成对同机低权限用户的防线：能写标记目录的对手也能伪造
  标记。profile 内容本身没有签名/来源摘要，仍不应视为可信输入。
- `capabilities` 命令尚未实现（P8+）；实现时必须如实列出以上未校验项，
  而不是把“没有字段”当成“已校验”。

### `--json` 语义

- stdout **只**输出一个 JSON 文档（格式化的单个对象），没有事件行或人类
  日志；退出码仍按 run 结果返回。
- 顶层对象始终含 `"schemaVersion": 1`（字段名 `schemaVersion`，当前整数值
  `1`）；但字段集合**不承诺跨版本稳定**，字段契约以代码与本节文字为准，
  `schemas/` 仅是设计参考（DESIGN §18.1 第 12 项）。
- engine 把事件写在自己的 stdout；CLI 在 `--json` 时把这些行与所有诊断
  转发到 **stderr**，非 `--json` 时转发到 stdout（engine 日志本就在
  stderr）。
- engine stdout 按字节逐行读取（`read_until(b'\n')`），每行单独做 lossy
  UTF-8 解码：**每个事件行都会送达**，非法字节替换为 U+FFFD，不会让
  后续事件丢失；engine 未以换行结束最后一行时，tee 会补一个换行，避免
  下一条事件黏连。
- `profiles --json` 是 `{schemaVersion, profiles: [...]}`，
  `profiles --names --json` 是 `{schemaVersion, names: [...]}`，
  `instances --json` 是 `{schemaVersion, instances: [...]}`，都是对象，
  不是裸数组。两个 profile 列表文档还总带 `warnings` 数组（可能为空）：
  `{"dir": "...", "file": "broken.json"|null, "reason": "..."}`，对应
  stderr 的 `HAPSIM-WARN profile-source-unreadable`；`schemaVersion` 不变。
- `run --json` 的文档在计划字段之外还有 `mode`、`exitCode`、
  `instanceRunning`、`launcherConfWritten`、`launcherConf`、`runtime`、
  `appStarted`、`bootstrapOnly`、`failureReason`、`engine`、`engineArgs`；
  launch 模式额外有 `engineStdout`（engine 解码后的 stdout 文本），
  config-only/dry-run（或活实例未写）额外有 `launcherConfText`。
  `launcherConf` 在实例存活、未写 conf 时为 `null`。`runtime` 取 engine
  报告的 `runtime=`（launch 为 `stub`/`arkvm`，config-only/dry-run 为
  `none`，engine 在报告前死亡或状态行不可信时为 `unknown`）；
  `failureReason` 是 engine 报告的失败 `reason=` token；engine 的**最后状态**
  `reason` 为 `ok`/`config-check` 时一律省略（**与退出码无关**），没有失败时
  为 `null`。因此 `--timeout` 杀掉一个已经报过 `reason=ok` 的 engine 时，
  JSON 的 `failureReason` 仍为 `null`，失败信号是 `exitCode=124`。**`exitCode=0`
  与 `runtime=unknown` 并存是合法组合**（owner 2026-12-22 裁决）：退出码
  始终原样转发，不因状态矛盾归一；`unknown` 只表示状态字段不可信，不表示
  运行失败；此时 `appStarted`/`bootstrapOnly`/`failureReason` 都不可信，
  agent 不得据此推断应用已启动。`unknown` 不只来自 engine 早死：
  `--timeout` 的 124 与被 SIGKILL/abort 终止的 engine 不执行 atexit，
  没有 fd 3 终态行；回退扫描通常
  也没有可解析的 `HAPSIM-ENGINE-` 终态行。此外 engine stdout 存储触顶
  （8 MiB）后，**没有 fd 3** 的 engine 即使终态行已经 tee 送达，回退解析也
  看不到被丢弃的终态行，同样会得到 `runtime=unknown`（事件行本身不会丢）。
  CLI 不会为这些运行合成 reason（`failureReason` 为 `null`）。
  `appStarted`/`bootstrapOnly` 是
  事实：`bootstrapOnly` 只在 bootstrap 实际开始后为 `true`（P4 成功
  跑完 `main` 时为 `appStarted=false bootstrapOnly=true`，启动前失败
  为 false）；engine 若送来自相矛盾的 `appStarted=true bootstrapOnly=true`，
  CLI 归一化为 `runtime=unknown`、两个布尔均 false，并在 **stderr**
  （`--json` 时同样只在 stderr，绝不进 JSON 文档）打印
  `HAPSIM-WARN status-contradictory instance=<instance> (appStarted=true with bootstrapOnly=true; status normalized to runtime=unknown appStarted=false bootstrapOnly=false)`。
  engine 自身在可选 JSNApi 符号（`pending`/`enable`/`print_ex`/`clear_ex`/
  `destroy`）缺失时也只向 **stderr** 打印每个符号一行
  `HAPSIM-WARN bootstrap-symbol-missing symbol=<name> <consequence>`（见
  DESIGN §7.13 的 `symbols` 行），不写 stdout。`pending`
  （`HasPendingException`）缺失时无法证明 bootstrap 成功：engine 不打印
  `HAPSIM-BOOTSTRAP-OK`、fd 3 报 `reason=bootstrap-unverified`，进程仍
  exit 0，所以 `failureReason` 为 `"bootstrap-unverified"`（不是 `null`）；
  **exit 0 只表示进程正常结束，不表示 bootstrap 成功**。其余可选符号缺失
  只告警，不改变成功判定与退出码。
- 失败时 `--json` 也是恰好一个文档：
  `{"schemaVersion":1,"error":{"code":"...","message":"..."}}`，`code` 为
  `usage|io|profile|profiles-missing|profiles-unreadable|config|unsupported|data-root-not-dedicated|fresh-partial`
  之一，或某个 `hap-*`/`install-*` token（都 exit 2）。`data-root-not-dedicated`、
  `hap-*`/`install-*` 与 `fresh-partial` 另带 `reason`；`fresh-partial` 还带
  `deleted[]`/`remaining[]`（见 `--fresh` 的范围与 DESIGN §7.13）。
- 单行事件上限 64 KiB、engine stdout 总捕获上限 8 MiB；触顶时发
  `HAPSIM-EVENT-TRUNCATED stream=stdout limit=line|total cap=<n>`。
  总捕获上限只停止**存储**，不停止 tee：之后的事件仍逐行送达。截断行
  自身的标记与截断通知都以换行结束，因此后续终态事件和 `HAPSIM-RUN
  exit` 始终各占一行，不会黏连。
- **breaking change**：`run --config-only` 和 `run --dry-run` 的 `--json`
  输出中，`launcherConf` 由“总是字符串”变为**可能为 `null`**（实例存活、
  conf 未落盘时），消费者必须处理 `null`；此时 conf 文本仍在
  `launcherConfText`，状态用 `instanceRunning` / `launcherConfWritten`
  表达。人类可读输出会注明 `instance is running`，JSON 文档里不夹带
  提示文字。
- 非 `--json` 的 launch 模式在结尾向 stdout 打印 `HAPSIM-RUN exit
  status=<code> instance=... conf=... runtime=... appStarted=...
  bootstrapOnly=...`（engine 最后状态的 reason 是失败 token 时追加
  `reason=<token>`；为 `ok`/`config-check` 时一律不追加，**与退出码无关**，
  fd 3 内部仍可能是它们；因此 `--timeout` 的 124 即使 engine 已报
  `reason=ok` 也不带 `reason=`）；`--json` 模式把同一
  事件写到 **stderr**，stdout 仍只有一个 JSON 文档，退出码同时出现在
  文档的 `exitCode` 字段里。
- 非 `--json` 的 `run --config-only` / `run --dry-run` 各以一条 CLI 令牌
  收尾，都写 **stdout**：`HAPSIM-CONFIG-OK <conf 路径>` 与
  `HAPSIM-DRY-RUN-OK instance=<i> conf=<conf 路径>`。落在存活实例上、conf
  未落盘时分别变为
  `HAPSIM-CONFIG-OK <conf 路径> not written (instance is running)` 与
  `HAPSIM-DRY-RUN-OK instance=<i> conf=<conf 路径> not written (instance is running)`。
  `--json` 下这两条都不出现（stdout 只有 JSON 文档）；集成脚本靠
  `sed -n 's/^HAPSIM-CONFIG-OK //p'` 从写入形态取 conf 路径。

### 锁、并发与控制面

- **存活判定只看 `.lock` 的 flock**：engine 对 `<instance>/.lock` 持有
  `flock(LOCK_EX | LOCK_NB)`，fd 在进程生命期内不关闭；进程退出时内核
  自动释放，崩溃不会留下死锁。CLI 用一次非阻塞 flock 探测，launch 的
  第二次启动会 exit 2（消息带 `.lock` 记录的 PID）；config-only/dry-run
  走只打印路径。读不到锁文件按“不存活”处理；
  其他异常按错误处理（fail closed），绝不当成“不存活”而放行双启动。
- engine 在持锁**之后**才 `unlink` 并 `bind` `control.sock`，因此已存在的
  路径只会是死 socket；这里不做 `connect()` 探测。P1–P3 **不调用
  `listen`、不 accept、不服务命令**；`control.sock`（0600）只为将来的
  P7 控制循环占位。
- CLI 在写 launcher.conf 前先探测 `.lock`；不存活时再用非阻塞 flock
  持有整个写路径，关闭 probe→write 的 TOCTOU。若锁在写入前被抢走，
  按存活处理：launch exit 2，`--config-only`/`--dry-run` 只打印。CLI
  **不**删除实例数据，`--fresh` 的清理由 engine 在
  拿到 `.lock` 的 flock 之后执行。
- P1–P3 只 `bind`，**不** `listen`/accept，也没有命令循环：控制面不可用，
  `ctl quit` 不是可用的退出路径。目前没有客户端能执行
  `dump-views`/`input` 等命令（见 DESIGN §7.11，属 P7）。

### `--fresh` 的范围

`--fresh` 删除 `data/app`、`data/storage` **整棵树**、`cache` 三项及其
内容。以下内容会保留：`data/bundles`（已安装包）、
`data/param/persist.para`（只含用户设过的键；其中对 `ro.*` 与保留
`const.*` 的赋值会在读取时被忽略，见 DESIGN §7.10）、`files`、`mnt`、
`storage/emulated/0`（真实目录）以及 `sdcard` 符号链接（绝对目标指向
`storage/emulated/0`）；此外 `launcher.conf`、`.lock`、`control.sock`
也不受影响。删除由 engine 在取得 `<instance>/.lock` 的 flock **之后**
执行，CLI 不做 check-then-delete：若实例仍存活，engine 在删除前就以
exit 2 退出，活实例的数据不会被清掉。清理后 engine 会重建 `data/app`、
`data/storage/el1/bundle`、`data/storage/el2/base` 与 `cache`。

删除**不是原子事务**（DESIGN §18.1 第 15 项）：三个子树逐个尝试、逐个
记录，判定以文件系统为准——只有**验证为完全消失**的子树算“已删”，部分
删除（哪怕只剩空目录）算“未删”。任一失败就不建目录树、不启动 bootstrap，
exit 2、`reason=fresh-partial`；fd 3 状态行与 START-FAILED 事件追加
`freshDeleted`/`freshRemaining`/`freshDetail`。`--json` 时 stdout 是一个
错误文档（不是 run 文档）：

```json
{"schemaVersion": 1, "error": {"code": "fresh-partial", "reason": "fresh-partial",
 "message": "fresh reset incomplete: deleted [data/app,data/storage] remaining [cache]; cache: permission-denied",
 "deleted": ["data/app", "data/storage"], "remaining": ["cache"]}}
```

文本模式在 stderr 打印同样的两个清单。修好权限后重跑 `--fresh` 会清掉
`remaining[]` 里的子树；已删除的子树不会恢复（它们本就是应用数据）。
成功路径行为不变，状态行与成功 JSON 都不出现 `fresh-partial` 或清单键。
`storage/emulated/0` 与 `data/storage` 是 P3 新建的真实目录；`files/`
与 `mnt/expand/` 只创建、不写入、没有挂载/映射实现；`data/log` 与
`storage/self/primary` 是 P4+ 目标。`persist.para` 不由 engine 创建：
全新实例没有它，合并出的派生值也绝不回写；engine 只读它，但会把
`data/param` 下已存在的常规文件（含 `persist.para`）收敛为 0600
（见 DESIGN §18.1 第 7 项；owner 2026-12-22 批准的既定行为）。

### 库搜索路径：conf 声明 vs 运行时实际

`launcher.conf` 写的是
[docs/RUNTIME-FROM-IMAGE.md §2.1](docs/RUNTIME-FROM-IMAGE.md) 的完整
18 项规范顺序（不含 `ndk`）。engine 对 `env` 条目仍只做
`conf_require`/`conf_count`/`conf_print`，**没有任何 `setenv`/`putenv`**：
musl loader 在 `main` 之前就定下了搜索路径。

**P5-A 起**的实际行为（默认 `HAPSIM_SHIM_MODE=prepend`）：

- `hapsim-launch` 在 exec 前解析 `<host>/lib64/hapsim/shims/<arch>/`
  （`<arch>` 取 engine ELF 的目标 ABI，当前 `x86_64`）；目录存在时把它
  放到子进程 `LD_LIBRARY_PATH` 最前，其余分量保持调用方给的顺序；
- 调用方没有给 `LD_LIBRARY_PATH` 时，launch 用 conf 声明的 18 项顺序
  展开 `${H}` 作为基底，再前置 shim 目录；
- engine 在解析 conf 之后、dlopen 之前向 stderr 打印一行
  `HAPSIM-LDPATH mode=prepend shim="..." order="..." first="..." match=1`；
- shim 目录不存在（P1–P4 的 dev host）或 `HAPSIM_SHIM_MODE=off` 时，
  launch 不注入任何东西，并移除子进程里的 `HAPSIM_SHIM_*` 变量，
  运行与输出和 P5 之前一致（off 也不打印 `HAPSIM-LDPATH`）。

仍要注意 conf 的声明与运行时实际的区分：`p3.sh` 直接跑 engine、自己设
`LD_LIBRARY_PATH`；它没有 shim 目录，所以不走注入。`p3.sh` 的 libffrt
host overlay 只在 dev sysroot 缺少 `lib64/libffrt.so` 时激活（激活时向
stderr 打印一行 `p3: dev-sysroot libffrt host overlay active: ...`）；
真实镜像的 `lib64` 自带该文件，分支不会触发——它不是“产品 conf 需要
ndk”的证据。P5-A 已让**调用方没有 `LD_LIBRARY_PATH` 时的 18 项镜像
fallback** 真正生效（launch 用它作基底再前置 shim）；调用方已有值时
只前置、不重排（非 UTF-8 分量按原字节保留）。其余 env 条目与顺序策略
仍开放（见 DESIGN §18.2 第 3 项）。

### P5-A/P5-B/P5-C native shim（2026-12-23）

代码在 [native/shims/](native/shims/)：两个同 SONAME shim
（`libsamgr_proxy.z.so` / `libipc_single.z.so`）、符号面清单
（`surface/*.syms`，由镜像闭包的 `nm -D` 求出）、可移植语义核心
（`semantics.c/h`，libc+pthread，可宿主机单测）、本地 SA 代理
（`local_sa.cpp`，SDK clang++）、生成的通用 trap，以及四个镜像探针
（`p5_probe`、`resolve_probe`、`p5b_probe`、`p5c_probe`）。

- **注入**由 launch 完成，engine 只读环境并打印生效顺序；shim 目录按 pack
  层 + engine ABI 解析，只进入这一次 spawn 的 envp。
- **三类入口**（完整表见 `surface/*_coverage.md`）：ipc 104 个导出中
  42 个是手写语义（`forward` 透明转发真实库 / `local` 本地语义 / 受控
  结果），其余 62 个是通用 trap（记录 HIT 后返回 0）；samgr 8 个导出中
  7 个手写。P5-C 起 `GetSystemAbilityManager` 返回本地代理 sptr（不再是
  NULL），`GetSystemAbility/CheckSystemAbility/RemoveSystemAbility/
  ListSystemAbilities` 由该代理实现，其余 39 个虚函数返回类型化 -38。
- **P5-B 语义**：
  - MessageParcel 的纯 buffer 方法（ctor/dtor/Append/Read|WriteRawData/
    raw size/interface token）转发给真实库（`libutils.z.so` 的 Parcel 仍是
    真实现）；转发找不到真实符号时**不返回假 0**，而是写
    `<instance>/hapsim-shim-status` 的 `HAPSIM-SHIM-REAL-FAIL` 行，engine
    在 READY 之前把它映射为 `reason=symbols` / exit 3。launch 在持有实例锁
    时于 spawn 前删除上一轮状态并预创建空 0600 文件；engine 用
    `O_NOFOLLOW`+`S_ISREG` 读取，注入态下“不存在（含被删除）”=无失败，
    “存在但读不了/非常规文件/非标记内容”=失败。shim 若**无法写状态**
    （open/fstat/chmod/write 任一失败）则记 `HAPSIM-SHIM-FAIL` 后
    `_exit(3)`，不让空的预创建文件冒充成功（不打印 READY/BOOTSTRAP-OK）。
    CLI 的 `prepare_shim_status` 遇到目录 status 是 **launch 配置错误**
    （不是 engine 的 `symbols`）；`p5.sh` J4–J7 是**直接给 engine** 的场景。
  - `Append` 复制真实字节后同时合并本地句柄表（对象多一个 owner 引用、fd
    复制），源 parcel 先析构，目标仍可读。合并失败（表满/fd dup 失败/
    未注册源 parcel）时 wrapper 返回 false；此时**真实 raw buffer 可能已
    追加**、只是本地表未合并，后续读 handle 会失败。
  - `Write/ReadRemoteObject`、`Write/ReadFileDescriptor`、
    `Write/ReadAshmem`、`ContainFileDescriptors` 用本地表：对象是
    `RefBase*` 引用的句柄（put 时 retain，parcel 析构释放）、fd 用
    `F_DUPFD_CLOEXEC` 复制、Ashmem 与 remote 句柄按 kind 区分；句柄带
    世代号，伪造/过期/越界 id 返回负 errno 并记日志，不伪造 binder/内核对象。
  - `IPCObjectStub::{SendRequest,OnRemoteRequest,ProcessProto}` 按注册的
    stub 指针分发：坏 parcel `-EINVAL(-22)`、未知对象 `-ENOENT(-2)`、
    无 handler `-ENOSYS(-38)`；handler 的返回值原样返回（不吞成 0）。
  - BrokerRegistration 的 `Get/Register/Unregister/NewInstance` 转发真实
    注册表（保证行为正确），仅当真实 `Register` 成功时才记录本地
    name→delegator 索引，`Unregister` 删除同名字项；`Get` 在真实库不可用时
    返回 NULL（不伪造单例），**调用方不得解引用**（否则会在 engine 读
    status 前 SIGSEGV，失去 `symbols`/exit 3），探针在 real=0 时显式断言
    NULL。日志
    `HAPSIM-SHIM-BROKER-REGISTER name=... index=N result=N count=N`。
  - 身份：pid/uid 取真实值；token 是固定规则
    `0x48415053_00000000 | uid`（高 32 位 "HAPS" 标记），可复现、非随机。
  - SA 注册表/分发在 shim 内；除了测试探针通过导出的
    `hapsim_sa_register` 注册，P5-C 的本地管理器在首次使用时惰性注册
    `180 ability_manager` 与 `401 bundle_manager`（`HAPSIM-SHIM-SA-DEFAULT`）。
- **P5-C framework 路径**（`local_sa.cpp` + `samgr_proxy.c` +
  `ipc_single.c`）：
  - `SystemAbilityManagerClient::GetSystemAbilityManager` 把本地
    `ISystemAbilityManager` 的 sptr 写进 sret（进程永久引用 + 调用者引用），
    日志 `HAPSIM-SHIM-SA-MANAGER result=local object=...`；工厂缺失时仍
    返回 NULL（`reason=local-factory-missing`），不伪造。
  - 本地管理器按镜像 `_ZTVN4OHOS25SystemAbilityManagerProxyE` 手写：采用
    complete-object 组（group A）的 40 个界面槽（加 D1/D0 与 AsObject
    共 43 个 vtable 表项）。P5-D 起 `native/shims/vtable_check.py` 做两次
    比对：镜像 `_ZTV` 对两份独立提交的基线（A 对应本文件 `LocalSAM` 的
    声明顺序，40/40；B 对应 `if_system_ability_manager.h` 的接口子对象
    视图，`_ZThn112_` thunk，40/40），以及我们自己的
    `local_sa.o` 的 `_ZTV8LocalSAM` +0x30…+0x168 也对基线 A 逐槽比对
    （40/40，按方法名+参数的“值/引用”形状，参数类型是本地的 opaque 替身）。两组只在
    尾部 9 槽错位一位。机械验证的是声明顺序；探针实走的仍只有 5 个槽
    （+0x18/+0x20/+0x28/+0x30/+0x60，两组一致），其余实现都是单行
    `-38` unimplemented，所以错位的后果是报错方法名不同，不是内存破坏。
    `_ZTC` construction vtable 不能当命名来源（32 个
    `__cxa_pure_virtual` + 5 个 RefBase 槽，没有命名的 override）。sptr
    返回走一指针 sret，
    vector 返回是清零的 24 字节 POD。工程只借用 `IRemoteBroker`/`RefBase`
    声明，无 `std::__n1` 引用，链接时 `-nostdlib++` 并显式 NEEDED
    `libutils.z.so`（真实 RefBase，和真实 `libipc_single` 一样）。
  - 每个注册 id 一个本地 stub：派生 `virtual Parcelable, virtual RefBase`
    以复现 `IRemoteObject` 的双虚基 vtable 头（镜像内联 sptr 用
    `vptr[-0x20]` 求 RefBase；管理器单虚基用 `-0x18`）。用
    `IRemoteBroker` 冒充会让 `RefBase::IncStrongRef` 读到垃圾偏移并
    SIGSEGV——`p5c_probe` 的 `refs=1->2->3`/释放回 1 锁住这条边界。
    每个 stub 持一次永久强引用，同一 id 多次 Get 返回同一对象。
  - 注册：重复 id 返回 `-17` 且不替换旧 stub；注销成功 0、未知 `-2`，
    计数减一，之后 Get 回到 NULL；默认 stub 生命周期是进程级。按 id 分发
    （`hapsim_sa_dispatch_id`）与 P5-B 按 stub 分发使用相同的
    `-22/-2/-38` 校验和返回值规则。
  - `BrokerRegistration::NewInstance` 遇到本地 stub 时返回类型化空 sptr
    并记 `HAPSIM-SHIM-BROKER new-instance result=none
    reason=local-stub-unsupported rc=-38`：不复制真实 libc++ `__h`
    `std::function` creator，也不让镜像把非完整 `IRemoteObject` 包成代理；
    其它对象仍透明转发。
  - `BundleMgrHelper::PreConnect` 因此走到 `GetSystemAbility(401)` 拿到
    stub、再被 broker guard 挡下（`p5.sh` B 断言），framework 不再只是
    “服务不可用”分支。
- **AbilityHost 最小骨架**：`arkts/bootstrap/bootstrap.js` 内的
  `AbilityHost` 提供 init/register/launch/destroy 与
  `HAPSIM-ABILITY-HOST/CREATE/DESTROY/FAIL` 事件；失败原因
  `missing-ability|unregistered|callback-throw|missing-callback|
  not-created|duplicate-ability`。只有生命周期：无 HAP/abc、无 ArkUI/
  窗口/首帧，AppRunner 仍不存在；所有事件 `appStarted=false`。
- **`--trace-sa[=SPEC]`**（DESIGN §7.5.3）：`off`（默认）/`all`/`saId=N`/
  文件路径；`saId=` 的值在 `=` 与空格两种写法下统一校验（仅数字、非空、
  ≤ 0xFFFFFFFF），非法值是 usage error。命中的分发写一行
  `HAPSIM-SA-TRACE saId=... saName=... command=... result=... layer=shim-native`
  到 stderr 与实例日志；给文件路径时另追加 TSV（每次 open 都 `fchmod` 0600，
  open 失败记一次 `reason=trace-open-failed`）。当前只在 shim 层可观测：
  没有真实 wire，“到达的 SA 请求”指经过 shim 分发入口的调用。
- **防自递归**：shim 要真实实现时按 `LD_LIBRARY_PATH` 跳过 shim 目录与
  自己的文件，用绝对路径 `dlopen(..., RTLD_LAZY | RTLD_LOCAL)`；可用
  `resolve_probe` 验证 `same_handle=0 same_symbol=0`。
- **实例隔离**：shim 日志写到 `<instance>/hapsim-shim.log`（0600，
  `HAPSIM_SHIM_LOG` 指向它），同时镜像到 stderr；每行
  `HAPSIM-SHIM-HIT ... via=entry|stub|forward count=N`，以及
  `HAPSIM-SHIM-DISPATCH`/`HAPSIM-SHIM-FAIL`/`HAPSIM-SHIM-BROKER-*`。
- **开关**：`HAPSIM_SHIM_MODE=off`（默认 `prepend`；其他值 exit 2）。
  off 模式不注入、不写状态/日志，输出与 P5 之前逐字节一致。
- **跑法**：`tests/integration/p5.sh`（需要 `.work/sysroot` 与
  `.work/sysroot-p06`；后者缺失时会尝试用 `tools/image` 从镜像重建，
  失败则 exit 2，不假绿）。第一个场景 A0 是 vtable 比对
  （`vtable_check.py`：镜像两组各 40 槽 + 本地 `_ZTV8LocalSAM` 40 槽；
  篡改任一基线或对调本地末尾两个 virtual 都 exit 1）。宿主语义
  测试 `native/shims/tests/run.sh` 现为 198 checks（含 P5-C 的注销/按
  id 分发），它不依赖镜像；同一脚本还直接调用 runtime-shim 共用的
  `hapsim_sanitize_event_path`（`sanitize_test.c`，9 checks）直调该 helper，
  钉住 ETSSTDLIB 行的空格/`=`/CR/LF 不能伪造字段或第二行；真正端到端的
  ETSSTDLIB 行由 `native/engine/selftest.sh` 把真实 `runtime_shim.c` 编进
  宿主 engine 后覆盖。镜像侧 B2
  （`p5c_probe`，37 checks，含
  `CheckSystemAbility(id,bool&)` 的 `isExist=1/0`）。
- **`run-all.sh` 的 P5 软门**：判定与 p5.sh 的实际可达性一致
  （`HAPSIM_IMAGE_SYSROOT` / `HAPSIM_P06_SYSROOT` / `HAPSIM_IMAGES` /
  `OHOS_SRC` 可覆盖）：
  - 缺 `.work/sysroot/system/lib/ld-musl-x86_64.so.1` 或
    `.work/sysroot/system/lib64/platformsdk/libark_jsruntime.so` → stderr
    `HAPSIM-P5-SKIPPED reason=sysroot`，**exit 2**（与 P3 谓词一致；p5.sh
    自己在 loader/libark 缺失时也是 exit 2，不会漏到 build.sh 的
    libutils 报错）；
  - 缺 p06 的 `libruntime.z.so` **且** 无可见镜像包（默认
    `~/.Huawei/Emulator/deployed/phone7`，按子进程同样的 `HOME` 求值，
    演练不改 `HOME`）→ `reason=p06-images`。只有 p06 缺、镜像可见时
    **不跳过**，让 p5.sh 从镜像自愈重建；只有镜像缺、p06 在时也照跑。
    注意自愈有副作用：p5.sh 会把 P0.6 闭包解压进
    `.work/sysroot-p06`（本次实测约 39 MB，随镜像闭包大小而定，写在
    仓库工作区），这是“跑而不是跳过”的代价；
  - 缺 `OHOS_SRC`（默认 `/home/frankq/openharmony`）的三个头文件目录
    （`samgr_proxy/include`、`ipc_core/include`、`c_utils/base/include`）
    → `reason=ohos-src`，因为 `build.sh` 编 `local_sa.cpp` 需要它们；
  - 设 `HAPSIM_ALLOW_P5_SKIP=1` 时 skip 改为 exit 0，但**两种都不打印
    OK**——skip 不是 pass（与 P3 同一口径）。谓词只覆盖前置；其余失败
    （p5.sh 的闭包解压失败、缺 cargo，build.sh 的 SDK clang/libutils 等）
    是真实失败，rc=2 原样传播、没有 skip marker，不会被吞成跳过。前置
    齐全时 p5.sh 的真实退出码原样传播，其 stderr 上会先出现
    `P5-VTABLE-MATCH-OK group=A slots=40 group=B slots=40` 与
    `P5-VTABLE-LOCAL-OK slots=40`。
  演练：`HAPSIM_P5_FORCE_MISSING_SYSROOT=1` 让齐全的机器也强制走 skip
  分支；run-all 每次都用合成路径自钻全部判据（`HAPSIM-P5-GATE-DRILL-OK
  forced-rc=2 allow-rc=0 reasons=sysroot,p06-images,ohos-src
  selfheal=ready main=skip-rc-2`），并断言 marker 在 stderr 上，所以跳过/
  放行的断言不依赖本机镜像是否存在。
  决策只有一个实现：`p5_gate` 产出 READY/SKIP，`p5_gate_apply` 是唯一的
  消费者（READY → 跑 p5.sh 或只打 READY；SKIP → 按 `HAPSIM_ALLOW_P5_SKIP`
  exit 0/2，绝不落到成功路径）。drill、自证子跑和主 gate 都调它；drill 另
  有一条 `HAPSIM_P5_GATE_ONLY_MAIN=1` + `HAPSIM_P5_GATE_SKIP_DRILL=1` 的
  forced-main 子跑走真实主路径，断言 rc=2、有 marker、且没有
  `HAPSIM-P1-P3-OK`。
  两个子跑互不继承调用者的 `HAPSIM_ALLOW_P5_SKIP`（rc=2 那跑显式
  `env -u`，rc=0 那跑显式 `=1`）；在此之上还有两条自证：以 `FORCE+ALLOW`
  重新执行本脚本必须 rc=0 且 stderr 有 marker（`HAPSIM-P5-SELFPROOF-OK
  forced-rc=2 forced-allow-rc=0`），以 `FORCE`（无 ALLOW）必须 rc=2、有
  marker 且不打印 `HAPSIM-P1-P3-OK`；即调用方直接组合这些变量不会再得到
  rc=1 或假 OK。自证子跑带 `HAPSIM_P5_GATE_ONLY_MAIN=1`：只演练 drill、
  真实主 gate 路径和退出语义，不跑 cargo/selftest/p1/p3/p4/p5，因此
  run-all 耗时不再翻倍，也不会把无关的单测偶发卷进自证；
  `HAPSIM_P5_SELFPROOF_ACTIVE` 仍阻止子跑再套一层自证。

限制（诚实边界）：没有真实 IPC wire、没有 binder 线程/事务、没有
DBinder、没有 `OnRemoteDump`；死亡/刷新 recipient 只是 trap；本地 stub
只有 RefBase/身份形状，**不是完整 `IRemoteObject`**（对它的虚调用是错的；
broker guard 挡住现实路径，但没有通用防线）；180/401 仍是 stub，没有真实
服务实现，分发只会到类型化 `-38`；没有 AppRunner/HAP 加载/窗口/ArkUI
首帧，`appStarted` 仍为 false（独立裁决点）；`BrokerRegistration::Register`
的真实 `std::function` 只转发不复制；句柄表是进程内表，不跨进程。
未列在 `surface/*.syms` 里的真实导出（samgr 175 个、ipc 597 个）
**不提供**——将来闭包引用到它们会在加载期缺符号。全局
`LD_LIBRARY_PATH` 会影响 engine 进程内每一次 `dlopen`，只是同 SONAME
的两个库命中 shim；ABI 只是“调用不崩”的近似，不是 wire 兼容实现。

### P5-D spike 与实验开关（2026-12-23）

`hapsim run --with-etsstdlib` 是 P5-D spike 的实验开关（只把 conf 键
`etsstdlib_abc` 写进 `launcher.conf`；engine 只读 conf），**默认关闭**；
关闭时生成的 conf 与运行路径不变（无该键、无 `ETSSTDLIB` 行）。打开后
engine 在 bootstrap 前把镜像 `/system/etc/etsstdlib.abc` 交给同一 JSNApi
执行。

限制（当前事实）：该文件是 ArkTS static 1.2（`0x07000100`），1.1 运行时
拒绝；engine 会先读 panda 头并以 `reason=etsstdlib-unloadable` / exit 2
失败关闭，不会把 1.2 文件交给 libpandafile（后者会 abort）。因此这个
开关目前只证明“默认关闭的安全路径”，不是可用功能。spike 另确认
`libruntime`/`libace` 可加载，但 WindowManager SA 4606 的
`libwms.z.so` 不在镜像、`render_service` 需要 composer/GPU。卡点、证据
与分期见 [spikes/p5d/README.md](spikes/p5d/README.md) 与 DESIGN §18.1
第 22 项；`appStarted` 口径不变。

### P5-D0 页面执行开关：`--with-arkui`（2026-12-23）

`hapsim run --with-arkui` 是 P5-D0 决策门的实验开关，**默认关闭**。它也
只写 conf（`arkui_page_abc` / `arkui_page_exports` / `arkui_page_module` /
`arkui_page_entry`），engine 只读 conf。关闭时 conf 不含这四个键，
bootstrap/engine 不打任何 `ARKUI` 行，输出逐字节不变；`appStarted=false`
不变。

打开后，engine 执行 `arkts/page/build.sh` 合成的 app abc
（`hapsim-arkui.abc`：bootstrap 与 hello 页在同一 record，导出 `main` 与
`arkuiRender`）。同一 build.sh 对 abc 跑 `ark_disasm`，把 module record 的
`LOCAL_EXPORT` 导出名写成 **构建期 manifest** `hapsim-arkui.abc.exports`
（与 abc 同目录、原子写，一行一个 export_name，允许 `#` 注释/空行），
构建时即要求 manifest 非空且含 `main`/`arkuiRender`。bootstrap 装
`ViewPU`/`Column`/`Text` facade，随后调用页面入口，产出：

```text
HAPSIM-ARKUI-FACADE-OK globals=ViewPU,Column,Text sink=log scope=simulated appStarted=false
HAPSIM-VIEW-TREE n=2 types=Column>Text text="hello" appStarted=false
HAPSIM-FRAME-SINK-CALL frame=1 nodes=2 types=Column>Text sink=log appStarted=false
HAPSIM-ARKUI-PAGE-OK module=com.hapsim.Bootstrap entry=arkuiRender appStarted=false
```

失败全部类型化（`arkui-page-missing` / `arkui-page-invalid` /
`arkui-page-entry-missing` / `arkui-page-failed`，exit 2；facade 安装失败
`bootstrap-failed`，exit 1），失败不打印成功事件。页面 entry 在 launcher
按 **manifest 整行精确匹配**（去 CR/首尾空白，UTF-8 原样）判定：
manifest 路径为空/不可读 → `reason=page-invalid detail=manifest-missing`，
manifest 无可解析行 → `detail=manifest-parse`（两者都 exit 2 且绝不执行）；
entry 不在 manifest → `page-entry-missing`。manifest 是唯一导出真相源，
abc 的 panda 字符串表只作交叉核对（manifest 声称有、abc 里没有，同样
`page-entry-missing`）。不再按字符串表推断导出：`initialRender`/`hello`/
`ViewPU` 都是 abc 字符串表里的完整条目（方法/全局名与 `Text("hello")`
字面量），但不是导出；旧实现会让运行时 `GetExportObjectFromOhmUrl`
回退执行首个导出并打印假 `PAGE-OK`，现在一律拒绝。交叉核对按 ULEB128
长度标签 + 精确字节 + NUL 匹配完整表条目，所以只作为其它名字子串出现的
文本（如 `Render` 在 `arkuiRender`/`initialRender` 内）即使在 manifest
里有一行也会被拒。

**限定（诚实边界）**：manifest 是与 abc 同目录、**未签名**的文本文件，
权限与 abc 相同；能写 abc 的人同样能改写导出集。launcher 的交叉核对只
证明 manifest 与 abc 同属（不是一份 manifest 配了另一个 abc），**不构成
鉴真**。D1/D2 若允许用户自带 page abc/entry，必须重评鉴真（签名或构建期
绑定）。

限制（诚实边界）：这是**仿真 facade**，不是 ArkUI——只实现 hello 页需要
的三个全局，无状态/布局/属性/重渲染；D0 的帧 sink 是日志 sink，无像素、
无 surface（D1 的 `--frame-out` 才写像素文件）；页面类在 `arkuiRender()`
内创建、bootstrap 与页面共用一条 record，原因（1.1 VM 一个进程只执行
一个 abc；facade 晚于模块实例化）与逐项偏差见
[arkts/page/README.md](arkts/page/README.md) 与
[spikes/p5d/README.md](spikes/p5d/README.md) §8。窗口/首帧仍是 D2/D3；
`appStarted` 口径不变。验收：`tests/integration/p5d0.sh`（前置：镜像
sysroot，`HAPSIM_IMAGE_SYSROOT`；SDK 的 es2abc/`ark_disasm`，默认在
`/opt/command-line-tools/sdk/default/openharmony/` 下，可用 `ES2ABC`/
`ARK_DISASM` 覆盖；缺任一脚本以 exit 2 报告缺前置）。

### P5-D1 软件帧 sink：`--frame-out`（2026-12-23）

`hapsim run --with-arkui --frame-out <path>` 把 D0 的 log sink 换成真的
**CPU 渲染文件**，仍默认关闭。开关完全由 CLI/conf 驱动：`--frame-out`
写 conf 键 `frame_out` / `frame_size`（默认 `320x240`）/ `frame_format`
（`rgba` 默认、`pam`、`png`）/ `frame_force`；没有 `--frame-out` 时 conf
和输出与 D0 **逐字节相同**。`--frame-out` 不配 `--with-arkui` 是 CLI
错误（exit 2，绝不静默忽略）；`--with-arkui` 不配 `--frame-out` 保持 D0
行为。

**数据通路**（ArkTS 运行时没有 fs，写文件不在 JS）：页面 `arkuiRender()`
在 flush 结果里多返回一个 `draw` 串——紧凑绘制表
`HAPSIMDRAW 1 / frame=N / size=WxH / bg=RRGGBBAA` 加
`rect x y w h RRGGBBAA` 与 `text x y px RRGGBBAA <utf8-hex>` 行；runtime
shim 用 `ObjectRef::Get`+`StringRef` 取出字符串，交给
`native/framesink` 在 C 侧解析、光栅、写盘。页面与 sink 的边界只信数据：
尺寸不符/坏行一律类型化失败。

**最小布局规则**（D1，不是 ArkUI）：Column 纵向堆叠（默认
`padding=8`、`space=4`，`Column({space,padding})` 可覆盖），Text 以
`fontSize`（默认 16）在 `(x+padding, y+padding)` 起始、按 8×8 字体的整数
缩放绘制；`Text(v,{fontSize})` 可覆盖。非 ASCII 码点在 sink 侧发
`HAPSIM-WARN frame-text-non-ascii codepoint=U+XXXX` 并画占位块（不静默丢
字）。偏差逐项记录在 [arkts/page/README.md](arkts/page/README.md)。

**输出**：`rgba` = 明文头（`HAPSIMFRAME 1`、`format=rgba8`、`width`、
`height`、`stride`、`frame`、`ENDHDR`）+ 紧接 RGBA8；`pam` = 标准
`P7` RGB_ALPHA；`png` = 引擎侧 stored-deflate PNG（无新增依赖）。同一
输入字节稳定，事件与文件两处可验：

```text
HAPSIM-FRAME-WRITE path=/…/frame.rgba w=320 h=240 format=rgba8 frame=1 hash=<sha256-hex> appStarted=false
```

`frame=` 与同次 `HAPSIM-FRAME-SINK-CALL` 一致，`hash` 是整个文件的
SHA-256（`sha256sum` 可复核）。`path=` 是消毒后的展示形式（与 bootstrap
`sanitizeToken` 同规则：去掉 C0/C1 控制字符含 CR/LF/ESC/TAB/BS 与
U+2028/2029，安全集外替换 `_`，截到 64 个 UTF-16 code unit 后加 `...`），
所以带空格的 `--frame-out` 也不能在同一行添第二个 `appStarted=`/`hash=`
字段；消费方按空格分隔的单字段读取，真实路径以 conf/realpath 为准。
文件以 `O_WRONLY|O_CREAT|O_CLOEXEC|
O_NOFOLLOW`、0600 打开；默认 `O_EXCL` 拒绝覆盖已有文件（`--frame-force`
才 `O_TRUNC`）。输出路径按 **realpath** 必须落在实例目录内：`..`、绝对
路径、实例内指向外部的符号链接都被拒绝；尺寸上限每边 4096、总像素
2,097,152。

**诚实边界（TOCTOU）**：包含性以 realpath 为准，父目录链在 realpath 与
`open` 之间不做原子保证；该边界成立的前提是实例目录属主唯一（launcher
将其建成 0700）。D2/D3 若放宽实例目录权限，此项必须重新评估，否则会
静默变成真实漏洞。

**类型化失败**（全部 exit 2、`appStarted=false`、不打印成功事件）：
`frame-size-invalid`（尺寸非法，CLI 与 launcher 各校验一次）、
`frame-sink-open-failed`（路径/打开/写入类，detail 全集
`empty-path`/`control-char-path`/`parent-escape`/`path-too-long`/
`bad-basename`/`parent-unresolved`/`instance-unresolved`/
`outside-instance`/`exists`/`open`/`chmod`/`write`/`close`，
见 DESIGN §7.13 表）、`raster-failed`（坏绘制表/尺寸不符/分配失败）、
`png-encode-failed`（**最终 PNG 文件**超过 2 MiB，含全部 chunk）。
window/UIContent/真实 RS 仍是 D2/D3；`appStarted` 口径不变。验收：
`tests/integration/p5d1.sh`。

### P5-D2 本地窗口 facade：`--with-wm`（2026-12-23）

`hapsim run --with-arkui --frame-out <path> --with-wm` 让帧写入经过一个
**本地 `OHOS::Rosen::Window` 对象**：engine 通过同 SONAME
`libwm.z.so` shim 的 C 门面调用 `Window::Create` → `Show` → `Destroy`，
`Show` 内再回调**同一个** D1 `hapsim_frame_sink_write`。因此像素、帧号
与 `hash` 仍是 D1 的 CPU 光栅结果，`appStarted` 仍为 false。`--with-wm`
只写 conf 键 `wm_on = 1`；没有它时 conf 与 P5-D1 逐字节相同、无任何
`HAPSIM-WM-*` 事件。`--with-wm` 不配 `--frame-out` 在 CLI 和 engine
两侧都是显式错误（`wm-without-frame`，exit 2），绝不静默退回 D1 或
无窗口路径。

**边界（重要）**：这个窗口对象**只服务于我们自己的 native facade**，
与它用同一份头、同一次构建；**不承诺**镜像预编译的
ACE/AbilityRuntime 能直接虚调用它（镜像 `SetPrivacyMode` 主组 slot 108，
源码 88，实测漂移 20）。shim 的导出面只有 `WindowOption` 5 成员 +
`hapsim_wm_*`，**不含任何 `Window::Create` 重载**（facade 的 Create 是同库
内部绑定，不进动态表），其余入口加载期缺失即失败，
且**绝不 dlopen 真实 libwm**。surface 是 D1 frame sink 句柄，不是
`RSSurfaceNode`：`GetSurfaceNode()` 恒返回 null 并发
`HAPSIM-WM-SURFACE surface=none detail=rs-surface-not-provided`；Context
是最小安全空桩，不含任何假 UI/系统能力。构建只用主 sysroot，
DT_NEEDED 恰为 `libc++.so/libutils.z.so/libc.so`（无 p06）。

```text
HAPSIM-WM-CREATE instance=<i> window=hapsim-<i> surface=frame-sink appStarted=false
HAPSIM-WM-SHOW instance=<i> window=hapsim-<i> frame=<n> appStarted=false
HAPSIM-WM-DESTROY instance=<i> window=hapsim-<i> appStarted=false
```

事件顺序 SURFACE → CREATE → SHOW → FRAME-WRITE → DESTROY → PAGE-OK；
`frame=` 与 `HAPSIM-FRAME-SINK-CALL`/`HAPSIM-FRAME-WRITE` 相同。类型化
失败：`wm-create-failed`（shim 缺失 `detail=library-unavailable`、名字
非法、Create 返回空）、`wm-show-failed`（sink 失败，detail 同 D1）、
`surface-unavailable`（sink 句柄缺失；engine 正常路径不触发，由
`wm_probe` 验收），全部 exit 2、无 `PAGE-OK`/`FRAME-WRITE`。完整契约
见 [DESIGN.md](DESIGN.md) §18.3；验收 `tests/integration/p5d2.sh`。

### P5-D3e 模拟器执行路径：`--via-emulator`（2026-12-24）

`hapsim run` 增加一条**默认关闭**的独立执行路径：把已预检的 HAP 通过
`hdc` 安装/启动到正在运行的 HarmonyOS 模拟器，并采集截图、UITree 与
hilog。它**不启动 engine**，也不改变 engine 路径的任何字节。

```bash
hapsim run com.hapsim.o4demo \
  --hap tools/emulator/app/dist/entry-default-signed.hap \
  --via-emulator --hdc /opt/command-line-tools/sdk/default/openharmony/toolchains/hdc \
  --data-root /tmp/hapsim-emu --instance demo

# entry HAP + HSP：重复 --hap，列表就是安装顺序（HSP 先、entry 后）
hapsim run com.hapsim.p6multi \
  --hap tools/apps/multi-module/dist/library-default-signed.hsp \
  --hap tools/apps/multi-module/dist/entry-default-signed.hap \
  --via-emulator --hilog-tag HAPSIM_P6MULTI \
  --data-root /tmp/hapsim-multi --instance p6multi
```

| 开关 | 默认 | 说明 |
|---|---|---|
| `--via-emulator` | off | 模拟器路径；与 `--with-arkui`/`--with-wm`/`--with-etsstdlib`/`--frame-*`/`--trace-sa`/`--config-only`/`--dry-run` 互斥，且要求至少一个 `--hap` |
| `--hap FILE` | 必需 | 可重复；只在 `--via-emulator` 下允许多个。列表即安装顺序，恰好一个非 shared 包（entry）、其余为 shared（HSP），所有包同 bundle；多给时 engine 路径是 usage error（exit 2） |
| `--emulator-dir DIR` | `$HOME/Huawei/Emulator` | hdc 推导根（仅在 `--via-emulator` 下可用） |
| `--device-id ID` | 恰好一个 target | 指定 hdc target；不猜设备 |
| `--hilog-tag TAG` | `HAPSIM_O4` | 采证的 hilog tag；`^[A-Za-z0-9_.-]+$` 且首字符不得为 `-`（guest hilog 会把 `-r`/`-x`/`--help` 当选项），非法值在 hdc 前 exit 2（仅在 `--via-emulator` 下可用） |
| `--evidence-dir DIR` | `<instance>/evidence` | 证据目录；规范化后必须留在实例根内 |
| `--hdc PATH` | `$HAPSIM_HDC` → SDK 路径 → `PATH` | hdc 覆盖（仅在 `--via-emulator` 下可用） |

非 O4 应用可加 `--hilog-tag HAPSIM_P6`（示例）采集自己的日志；默认
`HAPSIM_O4` 保持 O4 demo 的既有行为。

**进入模拟器路径后** stdout 恒为一个 JSON 文档（`schemaVersion: 1`、
`viaEmulator: true`、`hapSha256`、`evidence` 的路径+sha256、`hilogLines`、
`hilogTag`、`packages`（每包 role/hap/sha/module/install，回滚包另有
uninstall）、`appStarted`、`exitCode`、失败时
`failureReason`/`failureDetail`），全部
`HAPSIM-EMU-START/INSTALL/LAUNCH/COLLECT/FAIL` 事件走 stderr（多包另有
additive 的 `INSTALL pkg=…`/`ROLLBACK pkg=…` 行）；退出码 0 成功、
1 设备/安装/启动/采集失败、2 配置/环境（`hdc-missing`、
`evidence-dir-invalid`、`config`、包角色/bundle 错误）。接管前的用法/预检/profile 失败沿用既有
错误契约：仅 `--json` 时 stdout 是既有 error 文档（无 `viaEmulator` 键），
否则 stdout 为空，调用方不能假设 exit 2 一定有 JSON。证据文件 0600、
目录 0700、`O_EXCL|O_NOFOLLOW`，采集失败不留任何 claimed-good 文件；
事件值使用与 engine 相同的消毒规则。完整契约与限制见
[docs/O4-EMULATOR.md](docs/O4-EMULATOR.md) §7 与 [DESIGN.md](DESIGN.md) §19。

**边界（P6-2C，窄口径 HSP）**：`--via-emulator` 接受重复 `--hap`，列表
就是安装顺序；**不解析依赖、不重排、不扫描同目录**。设备上必须 HSP 先、
entry 后；entry 不是最后一个包时只打 `HAPSIM-WARN
emulator-entry-not-last`，由设备安装失败并按反序回滚（只回滚本次已装包，
不区分设备原有安装）。角色/bundle/module-token 错误在 hdc 前 exit 2。
engine 路径与 `hapsim <hap>` 仍是单 HAP：P6-2B 的
`hap-shared-module`/`hap-module-dependency` 拒绝不变。模拟器路径上的单
`--hap` 也按包预检：声明 HSP 依赖的 entry 会进入安装并由设备以
`install-failed` 失败（exit 1），而不是在预检 exit 2。实测与更宽 scope
的工程量见 [docs/P6-MULTI-MODULE.md](docs/P6-MULTI-MODULE.md)。

验收：`tests/integration/p5d3e.sh`（**硬门禁**，fake hdc，永远可跑）与
`tests/integration/p5d3e-real.sh`（**软门禁**，真模拟器；缺前置时
`HAPSIM-EMU-SKIPPED reason=…` + exit 2，`HAPSIM_ALLOW_EMU_SKIP=1` 才
exit 0）。关闭开关时，`--config-only`/`--dry-run --json`/`HAPSIM-RUN`
输出与改动前的 golden 快照逐字节一致。

### P7-A O5 录制与主机回放：`record --via-emulator` / `replay`（2026-12-24）

`record` 在正在运行的模拟器上按固定脚本采集每一步的**归一化帧、
UITree、输入事件与日志切片**，连同环境身份写成一份可入库的录制
fixture；`replay` 在主机上按 manifest 逐项校验并确定性重建，**不需要
设备、hdc、uitest、p06/sysroot 或 engine**。设计见
[docs/P7-A-O5-DESIGN.md](docs/P7-A-O5-DESIGN.md)。

```bash
# 录制（输出必须是新目录，已存在即拒绝；目录 0700、文件 0600）
hapsim record --via-emulator --out /tmp/o5/run1 \
  --hap tools/apps/complex/dist/entry-default-signed.hap \
  --bundle com.hapsim.p6complex --hilog-tag HAPSIM_P6

# 无人值守：模拟器未运行也可，一条命令起→装→录→自检→卸载→复查→停
hapsim record --via-emulator --out /tmp/o5/run1 --unattended \
  --hap tools/apps/complex/dist/entry-default-signed.hap \
  --bundle com.hapsim.p6complex --hilog-tag HAPSIM_P6 --max-runtime 900

# 任意 tools/apps 下的 app：入口 HAP 同目录放 o5-steps.txt，或显式 --steps-file
hapsim record --via-emulator --out /tmp/o5/multi --unattended \
  --hap tools/apps/multi-module/dist/library-default-signed.hsp \
  --hap tools/apps/multi-module/dist/entry-default-signed.hap \
  --bundle com.hapsim.p6multi --steps-file tools/apps/multi-module/dist/o5-steps.txt

# 第二个多步 app（Grid + Swiper + Image，4 个 capture）：tools/apps/components
# 的 dist/o5-steps.txt 与入口 HAP 同目录，自动发现；也演示显式 --steps-file
hapsim record --via-emulator --out /tmp/o5/components --unattended \
  --hap tools/apps/components/dist/entry-default-signed.hap \
  --bundle com.hapsim.p6components \
  --steps-file tools/apps/components/dist/o5-steps.txt

# 回放（默认 png；也可 rgba/pam；--out 已存在时需显式 --force）
hapsim replay --bundle com.hapsim.p6complex --manifest /tmp/o5/run1/manifest.json \
  --out /tmp/o5/out1
```

**诚实边界**：**“真”发生在录制时**。回放证明的是 fixture 的完整性与
材料化的确定性，不是 hapsim 在进程内重跑了 ACE；录制与回放都不改变
`appStarted=false`，模拟器依赖也不进硬门禁。回放帧与 D1 帧 sink
**同格式同命名**（RGBA8/PAM/PNG、`frames/<seq4>-<step>.<ext>`），因此
`png_sample.py`/`sha256sum`/`cmp` 与现有 D1 证据/视觉检查可直接使用，
但回放**不链接** engine。

录制目录：`manifest.json`（确定性身份：同一 fixture 的回放可逐字节复算；
两遍录制一致是参考环境上的实测，不是跨趟保证，见
[docs/P7-A-O5-DESIGN.md](docs/P7-A-O5-DESIGN.md) §3.2 口径注记）、
`record-info.json`（时间/设备/耗时等易变审计信息）、`SHA256SUMS`、
`frames/`、`uitree/`（原始 JSON + canonical 文本）、`input/events.json`、
`logs/`、`emulator/`（既有 `--via-emulator` 证据的副本）。确定性
manifest 不存主机绝对路径：`--profile` 按检出/包根（运行期锚点，非
cwd）归一为相对身份与 sha，归一化不了时写空串；`hapPath`/`profilePath`
的主机原文只在 `record-info.json`。
回放目录：`replay.json`、`frames/`、`uitree/`、`SHA256SUMS`，
先写临时目录、全部校验通过后原子 rename，失败不留半成品。

事件（stderr；`--json` 时 stdout 只有一个 `schemaVersion:1` 文档）：

```text
HAPSIM-RECORD-START bundle= out= hap_sha256= device_sha256=
HAPSIM-RECORD-STEP seq=1 id=01-home-initial frame=1 w=320 h=240 sha256=<hex> ui_sha256=<hex>
HAPSIM-RECORD-INPUT seq=2 kind=click id=p6_home_tap x=628 y=885 duration_ms=0
HAPSIM-RECORD-LOG seq=1 lines=42 truncated=0
HAPSIM-RECORD-DONE steps=2 frames=2 out= manifest_sha256=<hex>
HAPSIM-RECORD-FAIL reason=<token> detail=<sanitized>
HAPSIM-REPLAY-START bundle= manifest= manifest_sha256=<hex>
HAPSIM-REPLAY-FRAME seq=1 sha256=<hex> ok
HAPSIM-REPLAY-UITREE seq=1 canon_sha256=<hex> ok
HAPSIM-REPLAY-DONE steps=2 frames=2 out= report_sha256=<hex>
HAPSIM-REPLAY-FAIL reason=<token> detail=<sanitized>
```

失败 reason（完整表见 [DESIGN.md](DESIGN.md) §19）：record 沿用
`hdc-missing`/`emulator-not-running`/`device-ambiguous`/`install-failed`/
`launch-failed`/`collect-failed`/`evidence-dir-invalid`/`config`，另有
`record-out-exists`、`record-unstable`（稳定窗口内不收敛；仓库内无自动化
看守，只有常驻稳定窗口逻辑）、`record-selfcheck-failed`（录制后
回放自检失败）、`record-expect-failed`（P7-B 步骤断言不符）、
`record-frame-too-large`、`record-app-not-allowed`（入口 HAP realpath 不在
仓库 `tools/apps/`；bundle 与 HAP 元数据不符由 CLI 以 `hap-bundle-mismatch`
先拒绝）、`record-steps-invalid`（步骤
脚本坏行/越出 `tools/apps/`/坐标越界）、`record-timeout`（无人值守
`--max-runtime` 用尽）、`uninstall-failed`、`emulator-start-failed`；replay
有 `manifest-missing`/`manifest-invalid`、
`bundle-mismatch`、`asset-missing`/`asset-extra`/`asset-unsafe-path`、
`asset-sha-mismatch`/`sha256sums-invalid`/`sha256sums-too-large`/
`asset-too-large`、
`frame-sha-mismatch`/`uitree-sha-mismatch`/`canon-mismatch`、
`frame-order`、`frame-size-invalid`/`frame-decode-failed`、
`uitree-invalid`/`input-invalid`/`log-invalid`、`final-state-mismatch`、
`out-exists`/`write-failed`。退出码：**0** 成功；**1** 内容校验/一致性
失败（sha/终态，含录制后回放自检失败与设备采集失败）；**2** 用法与
不可信输入/配置/环境（坏 manifest/schema/上限、重复/跳号 `seq`、逃逸
路径、bundle 不符、输出已存在、record 缺 hdc/emulator/uitest 等）。
**record/replay 不使用 124**：record 的 `--timeout` 是逐条设备命令的
超时，按现有分类归 1/2。**exit 3 不复用**：3 只表示引擎的 ArkTS 运行时
初始化失败。

回放是**不可信输入解析器**：资产路径必须相对、逐级 `lstat` 拒符号链接、
realpath 必须留在 manifest 目录内，拒绝绝对路径/`..`/反斜杠/盘符/NUL/
控制字节，并为 manifest JSON、单帧 PNG、解压总量、UITree、日志、步数
和 `SHA256SUMS`（≤1 MiB/≤4096 行、单资产、≤64 MiB 聚合）设置上限，
**所有尺寸判定都在整文件读取之前**，摘要按 64 KiB 分块流式计算；
`SHA256SUMS` 存在时必须覆盖它列出的每个文件，**且必须列出
`manifest.json` 自身**（缺该行 → `sha256sums-invalid`，exit 2）；清单
不存在时不做完整性校验，回放只证明 fixture 自洽。录制内容永不被执行。

**无人值守与步骤脚本（P7-B ③）**：`--unattended` 先探测环境；缺显示/
KVM/工具/实例/start.sh 时只在 stderr 打印单行
`HAPSIM-O5-SKIPPED reason=<missing-display|missing-kvm|missing-tools|missing-instance|missing-emulator>`
并 exit 2（仅 `HAPSIM_ALLOW_EMU_SKIP=1` 时 exit 0，均不打印 DONE/OK；stdout
仍是一份 `skipped=true`/`skipReason`/`exitCode` 的 `hapsim-o5-record` JSON）。
起模拟器用 `tools/emulator/start.sh`（`--emulator-start FILE` 覆盖），
沿用 `O4_*` 环境；只有本次启动的实例才在结束时 `stop.sh`。录制后按反序
卸载本次命令成功安装的包（`install -r` 无法区分预装副本，需干净基线，
见 `docs/P6-MULTI-MODULE.md` §6.2），并用 `bm dump -n <bundle>` 复查：
只有探测成功（`ok` 且未超时）且命中 not-found 文案
（`error: failed to get information…`）才算 absent，结果写进
`emulator/uninstall.json`（含 `probeRc`/`probeVerdict`；被信号终止时
`probeRc` 为 `null`）且列入
`SHA256SUMS`；卸载/复查失败 → `uninstall-failed` exit 1（录制已出时同样
先落盘证据并保留、报告路径）。manifest 与手动
record 逐字段一致，刷新清单后再做一次主机回放。`--steps-file` 的
realpath 必须留在 `tools/apps/`；格式为每行
`capture <step>|click <node>|key <name>|swipe <node> <velocity>|expect <step> <id>|<type>|<text>|page <step> <pagePath>`，
上限 1 MiB/4096 行/64 步，动作坐标在当步 UITree 上越界即拒绝执行。

**如何看保真度**：`tools/o5/compare_frames.py` 比较真实 ACE 帧与主机 D1
帧，输出 `report.json`/`report.md` 和差异图；它**不是门禁**，也不进
`run-all`。两个差异率口径：`common` = 差异像素 / (min w · min h)（只看
两侧同尺寸的公共区域），`whole` =（公共区域差异 + 单侧像素）/ (max w ·
max h)（含只有一侧存在的画布）。显著差异阈值默认 8（任一通道差 >8 才
计入 significant）。差异图颜色：红=显著差异（两侧都有且任一通道差 > 阈值），
黄=非零但亚阈值的差异（始终画出），橙=只在一侧存在，灰=相同，深灰=
公共区域之外。`tools/apps/complex/evidence-o5/fidelity/` 的现有数字是公共与整图
口径都 22,099/384,560 = **5.75%**（显著 21,967 = 5.71%）；这**不代表 D1
facade 支持了 complex 页面**（能力差距见 `capability-gap.md`）。差异图与
两侧大帧不入库，只入 sha 和复现命令。工具正确性靠**人工门**
`tools/o5/self-test.sh`（同帧 0%、fixture 194 px、超限画布/符号链接
exit 2；不进 `run-all`）。可复制命令：

```bash
python3 -I tools/o5/compare_frames.py --ace <ace-frames-dir> \
  --d1 <d1-frames-dir> --out /tmp/o5/compare --pixel-threshold 8
```

**信任模型**：replay 证明的是 **fixture 自洽 + 主机材料化确定性**，不是
来源真实性——manifest 既是唯一输入又是完整性锚点，今天没有录制侧签名
或 `--expect-manifest-sha256` 外部锚（本批不实现）。manifest 的环境身份
（emulator/uitest/signTool/`systemImage.sha256`）可以是 `unknown`/空，
入口 fixture 不能仅凭仓库独立重建来源；来源由证据目录里的人工两遍录制
与镜像/版本钉住来支撑。已知限制：record 的 all-or-nothing 是 Drop 级
（SIGKILL/断电会留半棵证据树），`replay --force` 先删旧输出再 rename
（rename 失败时旧输出已丢）；两者都未在本批改为崩溃级/三步式。
**步骤断言失败不留 out 是有意的**：`record-expect-failed` 与其他错误一样
由 `OutCleanup` 删除本次新建的输出目录；失败 step id、problems 与当步
`canon_sha256` 只出现在 stderr 的 `HAPSIM-RECORD-FAIL` detail，需要完整
树时用同一脚本重跑至成功。

验收：`tests/integration/p7a-replay.sh`（**硬门禁**，无模拟器，≤5s）对
入库 fixture 断言逐帧 sha/canonical/终态/两遍回放逐字节一致，并跑敌意
矩阵（22 例；下面只列类别，逐例清单以 `p7a_replay.py` 为准：坏 sha 与 manifest 未覆盖→1；缺帧/目录内多余文件/重复跳号/
符号链接/`../`/绝对路径/反斜杠/盘符/NUL/超限 JSON/超尺寸或超像素 PNG/
IDAT 超声明/`SHA256SUMS` 或聚合超限/根目录大文件/悬空输入引用/bundle
不符/out 已存在→2），每个失败都不留半成品。
`tests/fixtures/o5/` 是**真实录制**（phone7 上的 `com.hapsim.p6complex`）
按固定 crop 裁出的 fixture：全窗口 stored-deflate 帧约 1.5 MB/帧，故取
归一化 `[0,320,300,440]`（设备 `[0,960,901,1320]`）的 300×120 区域，
覆盖 `P6-COUNT` 与 `TAP`；manifest 的尺寸/crop/sha 已按裁剪重写，
canonical 与输入沿用该次录制。`tests/fixtures/o5-synthetic/` 是附加的
48×32 合成用例（`tools/o5/make_fixture.py`，PAM/RGBA 与尺寸边界），
不再是主正例；裁剪工具是 `tools/o5/crop_fixture.py`。真模拟器两遍录制的
全窗口证据在 `tools/apps/complex/evidence-o5/`，大文件不入库。

## 一句话架构

```
Rust CLI → hapsim_engine (C++) → 宿主 ArkVM/ArkUI/AbilityRuntime
        → hapsim-bootstrap.abc (伪 SA / AbilityHost / WindowHost / ControlServer)
        → HAP 的 abc + 声明式 UI
```

## 与 apksim 的关系

hapsim 复刻 apksim 的产品形态与工程杠杆：

- 宿主原生运行时，而不是模拟器；
- 进程内伪系统服务，而不是真实 IPC/内核；
- 配置驱动启动（`launcher.conf`）；
- agent-first：`HAPSIM-RUN` 事件流、确定性退出码、JSON UI 树、能力自披露；
- 实例沙箱与设备 profile。

详细对照见 [DESIGN.md](DESIGN.md) §3 与 §16。

## 下一步

**路线已切换为“模拟器镜像运行时”**（不是预览器）：

1. `tools/image/extract_sysroot.py` 从模拟器镜像目录解析出 SDK base
   image，再提取 `/system/lib64` 的 DT_NEEDED 闭包（ArkVM 闭包约 23 MB）。
   目录里要有原始 ext2 盘；`deployed/phone7/` 只有 `*.qcow2` 时需先转换
   （命令本身不读 qcow2，见「快速验证」前置）；
2. `spikes/p0/arkvm_host.c` 用 OHOS SDK clang 编译成 OHOS musl 程序，
   以镜像的 `ld-musl-x86_64.so.1` 为解释器，`dlopen` 镜像里的
   `libark_jsruntime.so`，`CreateJSVM` + `Execute` 运行 `.abc`。

P0 已通过：`print("HELLO-FROM-ABC")` 正常输出，死循环 abc 能被超时终止。

**P0.5 已通过**：`spikes/p0/hap_host.c` + `spikes/p0/run-hap.sh` 能读取
`module.json`，并按 `@bundle:` 记录执行 HAP 的 `ets/modules.abc`。
`spikes/p0/selftest-p05.sh` 覆盖三条路径：fixture 正常执行、
未捕获异常 exit 1、记录缺失 exit 1。镜像自带真实 HAP `amsdialog` 的
`PhonePage` 记录能执行到入口（`func_main_0`），但在注入
`console`/`ViewPU` 等全局之前会以未捕获 `ReferenceError` 退出 1。
入口的 `print` 标记才是 P0.5 的验收依据；`GetExportObjectFromOhmUrl`
对缺失名字也返回非空模块对象，不能当作具名导出存在性检查。
镜像的 `etsstdlib.abc` 是 ArkTS 静态 1.2 格式，1.1 运行时会拒绝，
但 1.1 内建对象在 `libark_jsruntime` 内，不需要加载它。

**P0.6 已通过（离屏 ArkUI 首帧）**：`spikes/p06/` 证明
`libruntime.z.so` 与 `libace_compatible.z.so` 的完整闭包可以在镜像 musl 下
`dlopen`（ArkUI 需导出 `GetHardwareModel`/`GetProductModel`，否则构造器
对 NULL 取 `strlen`）。`first-frame.c` 用镜像的
`RSRecordCmdUtils` 录制画布 + `RecordingCanvas` 绘制 + `SkiaSurface`
CPU 光栅 + `Image::EncodeToData(PNG)` 出帧，完全不经过
RenderService/EGL/GPU；`selftest.sh` 校验 PNG 尺寸、颜色与文字像素。
镜像的 GLES（`libdgles.z.so`）依赖模拟器专用 `/dev/teleport_express`，
普通 WSL2 无法走 GPU 路线；录制画布里的文字 op 因缺 typeface 注册回调
不会回放，首帧把文字直接画在 CPU canvas 上。

P5-A 已把 `libsamgr_proxy`/`libipc_single` 换成同 SONAME shim 并验证
拦截链路（见上）；MessageParcel/IPC 语义、SA 分发与 AbilityHost 仍是
P5-B 目标。P3 的 SA 注册表在 ArkTS 侧，供 bootstrap 自检。

**P1–P3 自检通过（2026-12-21；本节与状态表在 2026-12-24 复核）；P4-A 自检通过（2026-12-22）；P4-B（安装 + run 接线 + bootstrap 入口）自检通过（2026-12-22）**。
这里说的“通过”是自检脚本和单元测试层面，不等于产品能力已经完整：

- **P1**：`--config-only` 生成 `launcher.conf`；`--dry-run` 输出完整计划
  （在非存活实例上也会写 conf）。`hapsim_engine` 解析 argv/conf，先建实例
  目录并持 `.lock`，再建目录树、`control.sock`（只 bind，不 listen），按
  system.para → hapsim.para → conf param → persist.para 灌参（persist 通常
  最高，但 `ro.*` 与保留 `const.*` 只读，不回写）；CLI exec engine、转发
  退出码，`--timeout` 杀掉 engine 的整个进程组并以 124 结束。已由
  `selftest.sh` 与 `p1.sh` 覆盖。
- **P2**：`profiles`、`instances`（running/PID/size）、`path`、`completion`、
  `--fresh`、`--engine`；`run --headless` 可真实执行。已由 `p1.sh` 覆盖。
  注意 `--headless` 只是 inert 标志（见上）。
- **P3**：`arkts/bootstrap` 经 SDK `es2abc` 编译为
  `hapsim-bootstrap.abc`（P4 起是 merged ES module，记录名
  `com/hapsim/Bootstrap`，导出 `main(args)`）；OHOS 版 engine `dlopen` 镜像
  `libark_jsruntime.so`，按 conf 的 `main_module`/`main_function` 调用该
  入口，注册并逐个查询 53 个注册项
  （`HAPSIM-SA-REGISTRY-OK sas=53`、`HAPSIM-SA-QUERY-OK count=53`）。
  其中 2 个是手写 SA（180/401，semantic、registry-local、非
  wire-compatible），51 个是空壳 stub（保留 id 9000–9099，恒
  `stub:true`）；没有 framework 方法分发，也没有 native samgr/ipc shim。
  `arkts/bootstrap/selftest.js` 用 Node 在独立 vm context 里对照内置
  manifest 校验这 53 项、占位 id 范围与真实 id 不相交、stub 可按 name/
  描述符查询，并验证 `samgr.register`/UNIMPL 消息的净化（去掉 C0/C1 与
  U+2028/U+2029，id/name 截到 64 个 UTF-16 code unit + `...`）。显式设置
  `HAPSIM_SA_DEFINITION` 时，头文件不可读直接失败；可读时其 id 集合必须
  与 fallback 表一致（缺失/多余分别报告），未设置时打印使用 fallback。
  `p3.sh` 需要本机已提取的镜像 sysroot 才会运行，否则 `run-all.sh` 打印
  `P3 integration SKIPPED`。
- **P4-A**：`hapsim <hap>` 与 `run <bundle> --hap FILE` 只预检元数据：
  ZIP/DEFLATE 读取用 vendored `zip` 2.4.2（内部 `flate2` 1.1.11），
  自研部分只剩安全策略与 EOCD 最小预扫；拒绝 ZIP64/多盘/加密/未知压缩方法、路径逃逸/绝对路径/
  符号链接条目与 zip-bomb，读取 `module.json`（优先）/`config.json` 后
  对 bundle/module/main ability/abilities 逐项调用
  `hap_meta::validate_metadata`。预检本身不安装、不写 data root、不 exec；
  `p4.sh` 用 `tests/hap/` 的 41 个提交 fixture（另生成
  big-cd-honest/p4a-absent/p4b_name 等运行时输入）断言文本/JSON 两面与
  「目录未创建」。
- **P4-B**：真实 `run --hap` 在预检与版本门禁之后、实例锁内调用
  `hapsim-install`，把 HAP 原子安装到
  `data/bundles/<bundle>/<version>/`，再走既有 launcher.conf/exec 路径。
  `p4.sh` 覆盖安装树与 0600/0700、`bundle.json`/`base.hap`、同版本幂等、
  版本共存、`install-locked`、版本拒绝零写与 0555 失败后旧版本完好，
  并证明 host stub 仍以 `runtime=stub appStarted=false` exit 2 结束
  （安装成功不被伪装成启动成功）。第 2 轮把 engine 入口改成按
  `main_module`/`main_function` 调用 `Bootstrap.main(args)`：`selftest.sh`
  用 fake VM 逐元素断言入口名与 argv（含空 want 的 `--` 结尾、多个 want
  的顺序、空串边界）、`bootstrap-entry-missing`（exit 2 /
  `bootstrapOnly=false`）、`bootstrap-failed`（exit 1 /
  `bootstrapOnly=true`）与成功事件；`p3.sh` 在真实镜像上走同一入口。
  `started` 事件的最终形态仍等 owner 裁决，当前按 A（BOOTSTRAP-OK +
  `reason=ok` 即成功事件）。AppRunner 仍未实现。

`tests/integration/run-all.sh` 一条命令跑完：`cargo test`（数量见上）、
engine selftest、bootstrap selftest（node 不存在时 exit 2）、P1/P2、
P5-D3e fake-hdc 硬门禁与（镜像 sysroot 存在时的）P3 集成测试、P5 软门
（前置齐全才跑 `p5.sh`），P5-D0/P5-D1/P5-D2 三条页面/帧/窗口接线，
P6-D/P6-E/P6-F/P6-H 四条确定性变异模糊硬门禁，
`p6i-extract.sh` 空提取 fail-closed 工具门禁（`extract` 解出 0 项 →
exit 2 + `reason=extract-empty`），最后是真模拟器软门
（`p5d3e-real.sh`；缺前置时默认 exit 2，`HAPSIM_ALLOW_EMU_SKIP=1` 才
exit 0，均不打印 OK）。脚本用 bash `set -o pipefail`：
任一子测试失败会立即停止，不会在失败后仍打印 OK。缺镜像 sysroot 时 P3
不会运行：脚本打印 `P3 integration SKIPPED` 与 `HAPSIM-P1-P3-SKIPPED`
并以 **exit 2** 结束，**不会**打印 `HAPSIM-P1-P3-OK`；只有 P3 真跑过才
打印 OK。本地确实要接受这个缺口时须显式设置 `HAPSIM_ALLOW_P3_SKIP=1`，
此时仍只打印 SKIPPED 标记并以 exit 0 结束。P5-D0/D1/D2 覆盖的是仿真
ArkUI facade、软件帧 sink 与本地窗口 facade，不是镜像 ACE 的真实
`FlushBuild/FlushLayout`；AbilityRuntime/AppRunner 仍不存在，`appStarted`
恒为 false。P4-A 的 HAP 元数据预检与 P4-B 的安装/run 接线由 `p4.sh`
覆盖（host engine 仍是 stub，不启动应用）。

后续按 [DESIGN.md](DESIGN.md) §12：

1. **P4**：P4-A（HAP ZIP 元数据预检）与 P4-B（安装布局、
   `bundle.json`、run 接线、`Bootstrap.main(args)` 入口与 argv 契约）已完成；
   剩余是 `started` 事件的最终裁定、ABI/API 门禁与 AppRunner；
2. **P5**：P5-A/B/C（同 SONAME shim、MessageParcel/IPC 本地语义、本地
   SA 代理/注册与 AbilityHost 骨架）与 P5-D0/D1/D2（仿真页面、软件帧
   sink、本地窗口 facade）已实现；剩余是真实 IPC wire/binder 线程、
   AbilityRuntime 与 AppRunner，以及 D3 的真实 ACE 渲染；
3. **P6**：变异模糊门禁（D/E/F/H）、差分证据（G）与多模块/模拟器多包
   路径（1B/2B/2C）已落地；真实 ArkUI `libace_compatible.z.so` + 离屏
   surface（把 `FlushBuild/FlushLayout` 接到 P0.6 的录制/CPU 回放）仍未
   实现。细节见 [docs/RUNTIME-FROM-IMAGE.md](docs/RUNTIME-FROM-IMAGE.md)。
