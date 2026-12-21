# hapsim

> HarmonyOS / OpenHarmony 的单 HAP、单进程、无 VM 应用运行时。

本仓库目前包含：完整设计规格（[DESIGN.md](DESIGN.md)）、P0–P0.6 的实验证据
（[spikes/](spikes/)），以及 **P1–P3 的可运行实现**：配置驱动的 launcher、
实例/param 沙箱、能 `dlopen` 镜像 ArkVM 并执行 bootstrap（53 个伪 SA）的
engine。HAP 预检/安装、AbilityRuntime 与 ArkUI 页面仍属 P4+。

## 目录：现在 vs 目标

```
现在（P1–P3）                            目标（DESIGN §6）
─────────────────────────────────────   ─────────────────────────────────────
DESIGN.md, README.md, docs/             docs/（使用、架构、能力边界）
Cargo.toml                              Cargo.toml
crates/hapsim-{dscore,profile,          crates/hapsim-{cli,run,plan,profile,
  plan,launch,run,cli}/                   launch,dscore,...}/
config/profiles/*.json                  config/profiles/*.json
native/engine/{conf.c,launcher.c,       native/engine/（launcher、control、
  build.sh,build-ohos.sh}                 logbuf、presenter、runtime-shim）
arkts/bootstrap/                        arkts/{bootstrap,fakesa,...}/
spikes/{p0,p06}/                        tests/（fixture 与回归）
tests/integration/{p1,p3,run-all}.sh    tests/integration/
schemas/                                schemas/
tools/                                  tools/
```

`spikes/` 只是证据，不进入产品构建；`native/engine` 已覆盖 P1–P3 的
配置/实例/param/ArkVM bootstrap，`crates/*` 覆盖 P1–P2 命令面。

## 文件

| 文件 | 内容 |
|---|---|
| [DESIGN.md](DESIGN.md) | 完整设计规格：目标、架构、引导链、模块、CLI、协议、阶段、风险、验证 |
| [docs/RUNTIME-FROM-IMAGE.md](docs/RUNTIME-FROM-IMAGE.md) | 用 HarmonyOS 模拟器镜像的 so 作为运行时（P0/P0.5/P0.6 已验证） |
| [tools/image/extract_sysroot.py](tools/image/extract_sysroot.py) | 从模拟器 ext2 镜像提取 sysroot / 解析 DT_NEEDED 闭包 |
| [Cargo.toml](Cargo.toml) | workspace：`crates/hapsim-{dscore,profile,plan,launch,run,cli}` |
| [crates/hapsim-cli/](crates/hapsim-cli/) | `hapsim` 命令：`run`、`profiles`、`instances`、`path`、`completion`、`version` |
| [crates/hapsim-profile/](crates/hapsim-profile/) | profile JSON 解析/校验、参数派生 |
| [crates/hapsim-plan/](crates/hapsim-plan/) | 启动计划：profile/instance/ability/want |
| [crates/hapsim-launch/](crates/hapsim-launch/) | `launcher.conf` 生成与原子写入 |
| [native/engine/](native/engine/) | engine：conf/argv、实例目录与锁、`control.sock`、param 灌入；OHOS 构建加载镜像 ArkVM |
| [tests/integration/p1.sh](tests/integration/p1.sh) | P1/P2 验收：config-only、dry-run、engine exec、实例/param、`--fresh`/`--timeout`、instances/path |
| [tests/integration/p3.sh](tests/integration/p3.sh) | P3 验收：镜像 ArkVM 执行 bootstrap，53 个 SA 查询通过 |
| [tests/integration/run-all.sh](tests/integration/run-all.sh) | P1–P3 一条命令全跑 |
| [arkts/bootstrap/](arkts/bootstrap/) | `hapsim-bootstrap.abc`：SamgrHost + 53 个伪 SA |
| [spikes/p0/](spikes/p0/) | P0/P0.5 演示：执行 `.abc`；`hap_host` 按 `@bundle:` 记录执行 HAP 的 `ets/modules.abc` |
| [spikes/p0/runtime-manifest.json](spikes/p0/runtime-manifest.json) | 固定运行时：image/loader/ArkVM/etsstdlib 的版本与 SHA-256；`env.sh` 校验已提取库，`verify-runtime.sh` 校验三张镜像 |
| [spikes/p06/](spikes/p06/) | P0.6：`libruntime.z.so` / ArkUI 的 dlopen、同 SONAME shim 注入，以及镜像 ArkUI/Rosen + CPU Skia 的离屏首帧（`out/first-frame.png`） |
| [config/profiles/](config/profiles/) | 8 个设备 profile（phone、phone-small、foldable、tablet、2in1、tv、wear、car） |
| [schemas/profile.schema.json](schemas/profile.schema.json) | 设备 profile schema |
| [schemas/capabilities.schema.json](schemas/capabilities.schema.json) | 能力边界报告 schema |
| [schemas/ui-tree.schema.json](schemas/ui-tree.schema.json) | ArkUI 树（dump-views）schema |
| [schemas/bundle.schema.json](schemas/bundle.schema.json) | 实例包数据库 schema |

## P1–P3 快速验证

```bash
tests/integration/run-all.sh       # cargo test + engine selftest + P1/P2 + P3
cargo test                         # 20 个单元测试
native/engine/selftest.sh          # 配置/实例/param/锁
tests/integration/p1.sh            # P1/P2 验收
tests/integration/p3.sh            # 镜像 ArkVM + bootstrap

# 生成并查看 launcher.conf
cargo run -q -p hapsim-cli -- run com.example.app --config-only --profile phone

# 只解析计划，不执行
cargo run -q -p hapsim-cli -- run com.example.app --dry-run --headless --json

# 设备 profile
cargo run -q -p hapsim-cli -- profiles
cargo run -q -p hapsim-cli -- profiles tablet
```

`--profile` 默认 `phone`，也可传 JSON 路径；`--host`/`--sysroot` 缺省为
仓库下的 `host/`、`sysroot/`（或 `$HAPSIM_HOST`、`$HAPSIM_SYSROOT`）。
`--instance` 缺省取 bundleName，若同名实例已有存活的 `control.sock`，
自动派生 `<bundleName>-2`、`-3`…。数据根默认 `$HAPSIM_HOME` 或
`~/.hapsim`。

真实 `run` 会写 conf、exec engine、等待退出并原样转发退出码；`--timeout`
到点杀进程并返回 124。用 `--engine` 可指向 host 版（配置/实例/param）或
OHOS 版（额外加载镜像 ArkVM 与 bootstrap）。

`instances` 列出 `~/.hapsim/run/*` 的运行状态（`control.sock` 存活）、
PID 与占用；`path --instance NAME` 输出沙箱路径。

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

1. `tools/image/extract_sysroot.py` 从
   `~/.Huawei/Emulator/deployed/phone7/` 解析出 SDK base image，
   再提取 `/system/lib64` 的 DT_NEEDED 闭包（ArkVM 闭包约 23 MB）；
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

空壳 `libsamgr_proxy`/`libipc_single` 原生 shim 仍未实现（符号面可枚举，
465 个未定义符号）；P3 的 53 个 SA 目前注册在 ArkTS 侧，供 bootstrap 自检。

**P1–P3 已通过（2026-12-21）**：

- **P1**：`--config-only` 生成与 DESIGN §5 Step 3 一致的 `launcher.conf`；
  `--dry-run` 输出完整计划。`hapsim_engine` 解析 argv/conf，创建实例目录树、
  `.lock`、`control.sock`，按 persist.para → param_file → conf param 灌参并
  写回；CLI exec engine、转发退出码，`--timeout` 以 124 结束。
- **P2**：`profiles`、`instances`（running/PID/size）、`path`、`completion`、
  `--fresh`、`--engine`；`run --headless` 可真实执行。
- **P3**：`arkts/bootstrap` 经 SDK `es2abc` 编译为
  `hapsim-bootstrap.abc`；OHOS 版 engine `dlopen` 镜像
  `libark_jsruntime.so`，执行 bootstrap，注册并逐个查询 53 个伪 SA
  （`HAPSIM-BOOTSTRAP-OK sas=53`、`HAPSIM-SA-QUERY-OK count=53`）。

`tests/integration/run-all.sh` 一条命令跑完：20 个单元测试、engine selftest、
P1/P2 与 P3 集成测试。

后续按 [DESIGN.md](DESIGN.md) §12：

1. **P4**：HAP ZIP 预检（`module.json5`/`pack.info`/ABI）与安装布局；
2. **P5**：AbilityRuntime/AbilityHost + native `libsamgr_proxy`/`libipc_single`
   同 SONAME shim，把 framework 调用转进 SA 表；
3. **P6**：ArkUI `libace_compatible.z.so` + 离屏 surface，把真实页面
   `FlushBuild/FlushLayout` 接到 P0.6 已打通的录制/CPU 回放管线上。细节见
   [docs/RUNTIME-FROM-IMAGE.md](docs/RUNTIME-FROM-IMAGE.md)。
