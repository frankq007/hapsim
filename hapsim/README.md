# hapsim

> HarmonyOS / OpenHarmony 的单 HAP、单进程、无 VM 应用运行时。

本仓库目前包含：完整设计规格（[DESIGN.md](DESIGN.md)）、P0–P0.6 的实验证据
（[spikes/](spikes/)），以及 **P1–P3 的可运行实现**：配置驱动的 launcher、
实例/param 沙箱、能 `dlopen` 镜像 ArkVM 并执行 bootstrap 的 engine。
bootstrap 注册的 53 个伪 SA **全部是空壳 stub**（`queryInterface` 可答、
`call` 返回 UNIMPL），还没有手写实现；HAP 预检/安装、AbilityRuntime 与
ArkUI 页面仍属 P4+。各能力的实现/未实现/验证方式见下方“状态”表。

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
| [crates/hapsim-cli/](crates/hapsim-cli/) | `hapsim` 命令：`run`、`profiles`、`instances`、`path`、`completion`、`version`（workspace 只有 `dscore/profile/plan/launch/run/cli` 六个 crate） |
| [crates/hapsim-profile/](crates/hapsim-profile/) | profile JSON 解析/校验、参数派生 |
| [crates/hapsim-plan/](crates/hapsim-plan/) | 启动计划：profile/instance/ability/want |
| [crates/hapsim-launch/](crates/hapsim-launch/) | `launcher.conf` 生成与原子写入 |
| [native/engine/](native/engine/) | engine：conf/argv、实例目录、flock 锁、`control.sock` bind、param 灌入；OHOS 构建加载镜像 ArkVM 并执行 bootstrap |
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

## 状态（commit cf31e58）

“已实现”指代码存在且能执行；“自检通过”指 `native/engine/selftest.sh`、
`tests/integration/p1.sh`、`tests/integration/p3.sh` 或 `cargo test` 实际跑过。
两者都不是“完整产品能力”：engine 目前只做配置/实例/param 与 ArkVM
bootstrap，真实 HAP 不会被解析或安装。

| 能力 | 状态 | 验证方式 |
|---|---|---|
| `run --config-only` / `--dry-run` / 真实 exec、`--timeout`（exit 124）；host 版 engine 是 stub，报告 `runtime=stub appStarted=false` 并以 exit 2 结束 | 已实现 | `cargo test`（24 个）+ `p1.sh` |
| `profiles`、`instances [--json]`、`path`、`completion`、`version` | 已实现 | `cargo test` + `p1.sh` |
| launcher.conf 生成、实例目录、flock、`control.sock` bind、param 灌入 | 已实现 | `selftest.sh` + `p1.sh` |
| OHOS 版 engine 加载镜像 `libark_jsruntime.so` 并执行 bootstrap | 已实现（依赖本地镜像 sysroot） | `p3.sh` |
| 注册/查询 53 个伪 SA | 已实现，**全部为空壳 stub** | `p3.sh`（`sas=53` / `count=53`） |
| control.sock 命令循环 | 未实现：只 `bind`+`listen`，不 accept/服务 | — |
| `--headless` / `--window` 的窗口呈现 | 未实现；标志只写 `const.hapsim.headless` 并打印 `HAPSIM-WARN option-inert` | `p1.sh`（参数存在） |
| GPU 渲染、宿主音频 | 未实现；`--renderer gpu` / `--audio host` exit 2（`HAPSIM-UNIMPL`） | `p1.sh` |
| ANR watchdog | 未实现；`--anr-timeout 0` 接受（关闭看门狗），非零 exit 2（`HAPSIM-UNIMPL`）；“默认 5、0 关闭”仍是契约 | `p1.sh`（0/2） |
| HAP 预检/安装 | 未实现（P4）；`--hap` exit 2（`HAPSIM-UNIMPL`） | `p1.sh` |
| AbilityRuntime / ArkUI / 首帧 / dump-views / 输入 | 未实现（P5–P8）；只有 P0.6 的离屏绘制 spike 证据 | `spikes/p06/` |
| native `libsamgr_proxy` / `libipc_single` 同 SONAME shim | 未实现（P5） | — |
| CLI 并发拒绝 | 已实现：启动前 `connect()` 探测 `control.sock`；`--fresh` 的删除在 engine 持锁后执行，`p1.sh` 用外部 `flock` 验证不会删除活实例的数据 | 见下 |
| `--desktop-notifications`、`--deny-permissions` 等其余列出的选项 | 未接受（unknown option → exit 2） | — |

关于并发验证的边界：engine 自检和 `p1.sh` 都用外部 `flock` 进程模拟
“已被占用”，不是两个 hapsim engine 同时启动；`p1.sh` 里的 engine 是
host 版 stub，运行完立即退出（毫秒级），所以 `instances` 看到的
`running` 在正常 run 结束后是 `no`，不能据此证明长驻实例的检测。CLI 侧
“启动前拒绝存活实例”的逻辑（`hapsim-run` 的 `instance_alive`）目前仍
没有直接用例；`p1.sh` 的 held-lock 用例覆盖的是 engine 持锁后 `--fresh`
不删除活实例数据。

## P1–P3 快速验证

```bash
tests/integration/run-all.sh       # cargo test + engine selftest + P1/P2 + P3
cargo test                         # 24 个单元测试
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
自动派生 `<bundleName>-2`、`-3`…；显式 `--instance` 指向存活实例则直接
exit 2，不会派生。数据根默认 `$HAPSIM_HOME` 或 `~/.hapsim`。

真实 `run` 会写 conf、exec engine、等待退出并原样转发退出码；`--timeout`
到点杀进程并返回 124。host 版 engine 没有运行时，启动任何应用都以
exit 2 结束，并在事件与 JSON 里报告 `runtime=stub` /
`appStarted=false`，因此“什么都没启动”不会被误当成正常退出；OHOS 版
报告 `runtime=arkvm`。用 `--engine` 可指向 host 版（配置/实例/param）或
OHOS 版（额外加载镜像 ArkVM 与 bootstrap）。

`instances` 列出 `~/.hapsim/run/*` 的运行状态（`control.sock` 是否可
`connect`）、`.lock` 里的 PID 与占用；`path --instance NAME` 输出沙箱路径。

### 被拒绝或惰性的选项

CLI 对尚未实现的选项选择“明确拒绝”，而不是悄悄忽略（全部 exit 2，
stdout 无输出，stderr 以 `hapsim:` 开头；解析阶段就返回，不会创建实例
目录或写 launcher.conf）：

- `--hap FILE` → `HAPSIM-UNIMPL hap-preflight`；首参数直接给 `.hap` 时
  提示 “HAP preflight/install lands in P4; --hap is rejected today
  (exit 2)”，不再指向被拒绝的 `--hap` 命令形式；
- `--renderer gpu` → `HAPSIM-UNIMPL renderer-gpu`；
- `--audio host` → `HAPSIM-UNIMPL audio-host`；
- 非零 `--anr-timeout SEC` → `HAPSIM-UNIMPL anr-watchdog`（契约是
  DESIGN §8 的“默认 5，0 关闭”；`--anr-timeout 0` 被接受）。

`--headless` / `--window` 会被接受，但 P1–P3 没有 presenter：它们只设置
`const.hapsim.headless`（1/0），真实 launch 时向 stderr 打印
`HAPSIM-WARN option-inert headless|window`。`--renderer auto` 在计划里被
解析成 `software`（`--dry-run`/`--json` 的 `renderer` 字段），conf 里写
`const.hapsim.renderer=software`；不存在 GPU 路径。

### `--json` 语义

- stdout **只**输出一个 JSON 文档（格式化的单个对象），没有事件行或人类
  日志；退出码仍按 run 结果返回。
- 顶层对象始终含 `"schemaVersion": 1`。
- engine 事件（stdout 行）与所有诊断在 `--json` 时写到 **stderr**；非
  `--json` 时 engine 事件写到 stdout、engine 日志写到 stderr。
- engine stdout 按字节逐行读取（`read_until(b'\n')`），每行单独做 lossy
  UTF-8 解码：**每个事件行都会送达**，非法字节替换为 U+FFFD，不会让
  后续事件丢失；engine 未以换行结束最后一行时，tee 会补一个换行，避免
  下一条事件黏连。
- `profiles --json` 是 `{schemaVersion, profiles: [...]}`，
  `profiles --names --json` 是 `{schemaVersion, names: [...]}`，
  `instances --json` 是 `{schemaVersion, instances: [...]}`，都是对象，
  不是裸数组。
- `run --json` 的文档在计划字段之外还有 `mode`、`exitCode`、`runtime`、
  `appStarted`、`engine`、`engineArgs`；launch 模式额外有 `engineStdout`
  （engine 解码后的 stdout 文本），config-only 模式额外有
  `launcherConfText`。`runtime` 取 engine 报告的 `runtime=`（launch 为
  `stub`/`arkvm`，config-only/dry-run 为 `none`），`appStarted` 只有
  engine 报告 `appStarted=true` 时才为真。
- 非 `--json` 的 launch 模式在结尾向 stdout 打印
  `HAPSIM-RUN exit status=<code> instance=... conf=... runtime=... appStarted=...`；
  `--json` 模式把同一事件写到 **stderr**，stdout 仍只有一个 JSON 文档，
  退出码同时出现在文档的 `exitCode` 字段里。

### 锁、并发与控制面

- engine 对 `<instance>/.lock` 持有 `flock(LOCK_EX | LOCK_NB)`，fd 在进程
  生命期内不关闭；进程退出时内核自动释放，崩溃不会留下死锁。第二次
  engine 启动会 exit 2 并在消息里带上 `.lock` 记录的 PID。
- engine 绑定 `control.sock`：若 `bind` 返回 `EADDRINUSE`，先用
  `connect()` 探测；探到活监听 → exit 2；探到死 socket（`ECONNREFUSED`
  等）→ `unlink` 后重绑。`listen` 的 backlog 是 `SOMAXCONN`。
- CLI 在写 launcher.conf、spawn engine 之前先探测 `control.sock`，存活
  则 exit 2；CLI **不再**删除实例数据，`--fresh` 的清理由 engine 在拿到
  `.lock` 的 flock 之后执行。
- P1–P3 只 `bind`+`listen`，**没有** accept/命令循环；目前没有客户端
  可用它执行 `dump-views`/`input` 等命令（见 DESIGN §7.11，属后续阶段）。

### `--fresh` 的范围

`--fresh` 只删除 `data/app`、`data/storage`、`cache` 三项及其内容。以下
内容会保留：`data/bundles`（已安装包）、`data/param/persist.para`
（参数表）、`files`、`mnt`、`storage/emulated/0`（外部存储）以及
`sdcard` 符号链接（它指向 `storage/emulated/0`）；此外
`launcher.conf`、`.lock`、`control.sock` 也不受影响。删除由 engine 在
取得 `<instance>/.lock` 的 flock **之后**执行，CLI 不做
check-then-delete：若实例仍存活，engine 在删除前就以 exit 2 退出，活
实例的数据不会被清掉。清理后 engine 会重新创建 `data/app` 与 `cache`
空目录。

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

**P1–P3 自检通过（2026-12-21，commit cf31e58）**。这里说的“通过”是
自检脚本和单元测试层面，不等于产品能力已经完整：

- **P1**：`--config-only` 生成 `launcher.conf`；`--dry-run` 输出完整计划。
  `hapsim_engine` 解析 argv/conf，创建实例目录树、`.lock`、`control.sock`，
  按 persist.para → param_file → conf param 灌参并写回；CLI exec engine、
  转发退出码，`--timeout` 以 124 结束。已由 `selftest.sh` 与 `p1.sh` 覆盖。
- **P2**：`profiles`、`instances`（running/PID/size）、`path`、`completion`、
  `--fresh`、`--engine`；`run --headless` 可真实执行。已由 `p1.sh` 覆盖。
  注意 `--headless` 只是 inert 标志（见上）。
- **P3**：`arkts/bootstrap` 经 SDK `es2abc` 编译为
  `hapsim-bootstrap.abc`；OHOS 版 engine `dlopen` 镜像
  `libark_jsruntime.so`，执行 bootstrap，注册并逐个查询 53 个伪 SA
  （`HAPSIM-BOOTSTRAP-OK sas=53`、`HAPSIM-SA-QUERY-OK count=53`）。
  **这 53 个 SA 都是空壳 stub**：只实现 `queryInterface` 与返回 UNIMPL 的
  `call`；没有 framework 方法分发，也没有 native samgr/ipc shim。
  `p3.sh` 需要本机已提取的镜像 sysroot 才会运行，否则 `run-all.sh` 跳过。

`tests/integration/run-all.sh` 一条命令跑完：24 个单元测试、engine selftest、
P1/P2 与（镜像 sysroot 存在时的）P3 集成测试。Bootstrap 之外的
HAP/Ability/ArkUI 行为没有任何集成测试，因为对应实现还不存在。

后续按 [DESIGN.md](DESIGN.md) §12：

1. **P4**：HAP ZIP 预检（`module.json5`/`pack.info`/ABI）与安装布局；
2. **P5**：AbilityRuntime/AbilityHost + native `libsamgr_proxy`/`libipc_single`
   同 SONAME shim，把 framework 调用转进 SA 表；
3. **P6**：ArkUI `libace_compatible.z.so` + 离屏 surface，把真实页面
   `FlushBuild/FlushLayout` 接到 P0.6 已打通的录制/CPU 回放管线上。细节见
   [docs/RUNTIME-FROM-IMAGE.md](docs/RUNTIME-FROM-IMAGE.md)。
