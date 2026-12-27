# P5 事实汇总（P1–P5-D4）

> 状态：事实汇总，初版基于提交 `17dce04`（2026-12-24）核实；P6-D/E/F/H
> 随后追加了对应行，P6-J 文档批按 `247c1b4` 校正了计数口径、门禁位置、
> 路径 B 的窄口径多包/HSP 与已知限制。本文只汇总仓库里能核到的
> 结论、数字与出处，**不改变任何契约**；契约与权威措辞仍以
> [DESIGN.md](../DESIGN.md) 与 [README.md](../README.md) 为准。P6 的完整
> 逐批记录见 [P6-SUMMARY.md](P6-SUMMARY.md)。

本文回答三个问题：hapsim 现在到底跑到哪一步、两条执行路径各自保证什么、
哪些事已被裁决为“不做/换路”。每节末尾给出可复核的出处。

## 1. 一句话现状 + 两条路径

hapsim 是 HarmonyOS / OpenHarmony 的单 HAP、单进程运行时（[README.md](../README.md)
开篇）。P1–P4 打通了配置驱动的 launcher、实例/param 沙箱、HAP 预检与原子安装、
镜像 ArkVM 上的 `com.hapsim.Bootstrap.main(args)` 入口；P5 把 native samgr/ipc
换成同 SONAME shim，并在 P5-D 里做出“页面执行 → 节点树 → CPU 像素帧 → 本地窗口
facade”的进程内演示链。**进程内仍然没有真实 Ability/ACE**，因此该链所有成功
事件的 `appStarted=false`。

### 路径 A：进程内自研栈（engine 路径）

默认路径，`hapsim run …` 生成 `launcher.conf` 后 exec `hapsim_engine`。当前能
走到：

| 步骤 | 现状 | 出处 |
|---|---|---|
| HAP 解包/校验（P4-A） | ZIP central directory + DEFLATE，校验 `module.json`/`config.json` 元数据；只预检，不安装、不写 data root、不 exec | [README.md](../README.md)「HAP 预检（P4-A）」、DESIGN §5 Step 1 |
| 安装布局（P4-B） | 原子安装到 `<data-root>/data/bundles/<bundle>/<version>/`（`bundle.json` + `base.hap` + 解压树） | [README.md](../README.md)「HAP 安装与 bootstrap 入口（P4-B）」 |
| bootstrap / ArkTS 执行（P3/P4） | engine 加载镜像 `libark_jsruntime.so`，按 `main_module`/`main_function` 调用 `Bootstrap.main(args)`；53 个注册项（2 个手写 SA + 51 个空壳） | [README.md](../README.md)「快速验证（P1–P6）」、DESIGN §5 Step 6–7 |
| 页面执行与节点树（P5-D0） | `--with-arkui` 执行合成的 hello 页 abc，输出 `HAPSIM-VIEW-TREE n=2 types=Column>Text` | [README.md](../README.md)「P5-D0 页面执行开关」 |
| CPU 真像素帧（P5-D1） | `--frame-out` 用自写最小光栅写 RGBA8/PAM/PNG，帧号与 SHA-256 可复核 | [README.md](../README.md)「P5-D1 软件帧 sink」 |
| 本地假窗口 facade（P5-D2） | `--with-wm` 经同 SONAME `libwm.z.so` 走 `Window::Create`→`Show`→`Destroy`，`Show` 回调同一个 D1 sink | [README.md](../README.md)「P5-D2 本地窗口 facade」、DESIGN §18.3 |

**`appStarted=false` 的含义**：进程内路径没有真实 Ability 生命周期、没有
AppRunner、没有真实 ACE/RenderService，所谓“成功”只是 bootstrap（或页面
facade）执行完成，不是应用被系统启动。`started` 事件的最终语义仍按方案 A
落地（`HAPSIM-BOOTSTRAP-OK` + `reason=ok` 即成功事件），B/C 方案属 owner
未决项（[DESIGN.md](../DESIGN.md) §18.1 第 20 项、§18.2 第 5 项；
[README.md](../README.md) 开篇与「快速验证（P1–P6）」）。

### 路径 B：真环境（`hapsim run --via-emulator`）

默认关闭的独立执行路径：既有 HAP 预检 → hdc 设备选择 → 安装 → 启动 →
截图/UITree/hilog → 单个 JSON 文档，**不启动 engine**。进入该路径后 stdout
恒为一个 JSON 文档，`HAPSIM-EMU-*` 事件走 stderr；只有“安装 + 启动 + 三项
证据采集全部成功”才 `appStarted=true`（[DESIGN.md](../DESIGN.md) §19；
[docs/O4-EMULATOR.md](O4-EMULATOR.md) §7.4）。关闭开关时既有 engine 输出
逐字节不变（golden 快照锁在 `tests/integration/golden/`）。

**P6-C 起路径 B 支持窄口径多包**：`--hap` 可重复，列表就是安装顺序
（shared HSP 先、唯一的 entry 后），角色由 `module.type` 决定而不是位置；
所有包必须同 bundle，n≥2 时 module 名必须是 token。任一安装失败时，对
“本次已装”的包反序 best-effort 卸载，返回 `install-failed`/exit 1；
JSON 增加 additive `packages[]`，顶层 `hap`/`hapSha256` 仍是 entry。CLI
只对 entry 不在最后打 `HAPSIM-WARN emulator-entry-not-last`，不自动重排，
由设备安装结果裁决（[README.md](../README.md) P6-C 行、
[P6-MULTI-MODULE.md](P6-MULTI-MODULE.md) §6）。**engine 路径仍只接受单个
HAP**，`hap-shared-module`/`hap-module-dependency` 的拒绝不变。

软门禁语义：`tests/integration/p5d3e.sh` 是 fake hdc **硬门禁**，永远可跑；
`tests/integration/p5d3e-real.sh` 是**软门禁**，前置（Emulator、hdc、
`/dev/kvm`、签名 HAP、DISPLAY）缺失时打印 `HAPSIM-EMU-SKIPPED reason=…` 并
exit 2，只有 `HAPSIM_ALLOW_EMU_SKIP=1` 才 exit 0；**skip 不是 pass，两种都
不打印 OK**（[README.md](../README.md)「P5-D3e 模拟器执行路径」、
[docs/O4-EMULATOR.md](O4-EMULATOR.md) §7.6）。

## 2. 组件与能力清单

“交付了什么 / 怎么验证”逐段一行；标题与 DESIGN 目录为准。本表只列
P5 能力面与 P6-D/E/F/H 门禁行；P6-A/B/C/G/I 的逐批记录（以及本节未展开
的复核修复）见 [P6-SUMMARY.md](P6-SUMMARY.md)。

| 阶段 | 交付 | 验证 | 出处 |
|---|---|---|---|
| P1 | `launcher.conf`、实例目录、`flock`、`control.sock` bind、param 灌入、engine stub 的 `runtime=stub appStarted=false` exit 2 | `native/engine/selftest.sh` + `p1.sh` + `cargo test` | README「状态」表、DESIGN §5 Step 3–4 |
| P2 | `profiles` / `instances` / `path` / `completion` / `--fresh` / `--engine` / `run --headless` | `p1.sh` | README「快速验证（P1–P6）」、DESIGN §12 P2 |
| P3 | `arkts/bootstrap` 的 SamgrHost + 53 个注册项；engine 在镜像 ArkVM 上执行 `Bootstrap.main(args)` | `p3.sh` + `arkts/bootstrap/selftest.js` | README「快速验证（P1–P6）」、DESIGN §7.4–7.5 |
| P4-A | HAP 元数据预检：ZIP64/多盘/加密/未知压缩/路径逃逸/符号链接/zip-bomb fail-closed，`hap_meta` 校验接线 | `cargo test`（`hapsim-hap`）+ `p4.sh`（`tests/hap/` 41 个提交 fixture，另运行时生成变体） | README「HAP 预检（P4-A）」、DESIGN §18.1 第 18 项 |
| P4-B | 原子安装 + run 接线 + `Bootstrap.main(args)` 入口与 argv 契约 | `cargo test`（`hapsim-install`）+ `p4.sh` + `selftest.sh` fake ArkVM | README「HAP 安装与 bootstrap 入口（P4-B）」、DESIGN §18.1 第 19–20 项 |
| P6-D | HAP 预检的确定性变异模糊：固定种子+固定算子生成 108 例，真实 CLI 断言 exit 0/2、无 panic、stderr 单行、`hap-*` typed code、限额不可绕过、非空 EOCD 注释固定 `hap-zip-comment` 且不回显 | `tests/integration/p6d-fuzz.sh`（`run-all.sh` P4 之后，≤60s） | README「tests/integration/p6d-fuzz.sh」、DESIGN §5 Step 1 P6-D |
| P6-E | engine conf/arg 解析的确定性变异模糊：固定种子（`[0,1,2,7,13]`）+固定算子生成 140 例基线，宿主 engine + 真实 CLI 断言 exit 0/2、无 panic、失败类型化（`config-error`/`usage-error`/宿主 `runtime-stub`）、param 层序与 `persist.para` 只读、`HAPSIM-*` 物理行不可注入（conf/argv 的换行/CR 不伪造新事件行）、非 UTF-8 argv 不再 panic | `tests/integration/p6e-fuzz.sh`（`run-all.sh` P6-D 之后，≤60s，跑两遍比对） | README「tests/integration/p6e-fuzz.sh」、DESIGN §7.13 P6-E |
| P6-F | 解析上限（fail-closed）：`launcher.conf` 单行 64 KiB/文件 1 MiB/条目 1024；`param_file` 与 `persist.para` 单行 64 KiB/文件 1 MiB/行数 4096；CLI argv 单元素（含 `--key=value`）64 KiB 且在 dispatch 前检查。超限为 `conf-*`/`param-*` exit 2（CLI `usage`，`--json` 单文档），不截断；恰好阈值通过。p6e 新增 25 个上限用例（22 个两侧 + 2 个 FIFO 非规则流 + 1 个 CLI→engine 端到端，140 → 165），另加 1 个 CLI 单测与 2 个黑盒契约用例（231 → 234；P6-G 再新增 1 个 `hapsim-plan` 单测，234 → 235） | `tests/integration/p6e-fuzz.sh`（`limits.*`）、`cargo test` | README「tests/integration/p6e-fuzz.sh」、DESIGN §7.13「解析上限」、`native/engine/README.md` |
| P6-H | HAP metadata JSON 解析面的确定性变异模糊与加固：语料为 committed good fixture 的 `module.json`/`config.json`（启动时打印 5 行 SHA-256/来源），确定性重建 ZIP 后生成 109 例（4 baseline + 4 known-bad + 101 变异，24 allowed-OK 两侧）。新增 JSON 解析上限（深度 128、值 262144、单字符串 256 KiB，恰好通过/129、262145、+1 拒绝）、重复键拒绝；限额/重复键钉 parser message 子串，另有位置锁定三档（300/600 KiB 串、~938 KB 值数尾巴、100k 层深度）把 `at byte N` 锚在上限而非 EOF；修 config.json bundleName 在 mismatch detail 的换行注入（先白名单 + `{:?}`）；bundleName 7–128/首字母/无 `-`、module/ability 255、versionName 64/65（经 `run --hap` 写前门）、名称字段换行/U+2028 两侧 | `tests/integration/p6h-fuzz.sh`（`run-all.sh` P6-E 之后，`env -u HAPSIM_P6H_TIMEOUT`，两遍各 ≤60s + 合计检查，跑两遍比对） | README「tests/integration/p6h-fuzz.sh」、DESIGN §5 Step 1 P6-H |
| P5-A/B/C | `libsamgr_proxy.z.so` / `libipc_single.z.so` 同 SONAME shim：MessageParcel/IPC 语义、本地 SA 代理与 stub 注册、AbilityHost 最小骨架 | `tests/integration/p5.sh`（含 `p5c_probe`）+ 宿主 `native/shims/tests/run.sh`（198 checks + 事件消毒 9 checks） | README「P5-A/P5-B/P5-C native shim」、DESIGN §7.3.2 |
| P5-D0 | `--with-arkui`：1.1 JSNApi 上的 hello 页 facade，`HAPSIM-VIEW-TREE` / `HAPSIM-FRAME-SINK-CALL` / `PAGE-OK`，构建期 `LOCAL_EXPORT` manifest 作唯一导出真相源 | `tests/integration/p5d0.sh` | README「P5-D0 页面执行开关」、DESIGN §18.1 第 23 项 |
| P5-D1 | `--frame-out`：软件帧 sink，自写光栅 + RGBA8/PAM/PNG，realpath 容器校验与类型化失败 | `tests/integration/p5d1.sh` | README「P5-D1 软件帧 sink」、DESIGN §18.1 第 24 项 |
| P5-D2 | `--with-wm`：本地 `libwm.z.so` facade，`Window::Create`→`Show`→`Destroy`，`Show` 复用 D1 sink，导出面**零 `Window::Create`** | `tests/integration/p5d2.sh` + `vtable_check.py` | README「P5-D2 本地窗口 facade」、DESIGN §18.3 |
| P5-D3e | `--via-emulator` 产品路径：hdc 安装/启动/采证，fake-hdc 硬门禁 + 真模拟器软门禁 | `tests/integration/p5d3e.sh`、`p5d3e-real.sh` | README「P5-D3e 模拟器执行路径」、DESIGN §19 |
| P5-D4 | 真实 ACE 渲染路径可行性（O1–O5 选项矩阵）+ O4 在真模拟器上跑真实 HAP | `spikes/p5d/README.md` §13、`tools/emulator/` 脚本与证据 | [spikes/p5d/README.md](../spikes/p5d/README.md) §13、[docs/O4-EMULATOR.md](O4-EMULATOR.md) |

shim 的诚实边界：它只拦截不实现，ABI 只是“调用不崩”的近似，不是 wire 兼容；
180/401 仍是 stub，分发到未实现方法返回类型化 `-38`（[README.md](../README.md)
「P5-A/P5-B/P5-C native shim」末段）。

## 3. 关键裁决与不做的

1. **`appStarted=false`（进程内）**：P5-D0/D1/D2 的所有成功事件都带
   `appStarted=false`；“真实启动信号”仍是独立裁决点，仓库里没有进程内
   `appStarted=true` 的路径（[spikes/p5d/README.md](../spikes/p5d/README.md)
   §8.1、DESIGN §18.1 第 22–25 项）。例外只在路径 B：`--via-emulator` 在
   安装/启动/采证全成功时 `appStarted=true`（DESIGN §19）。
2. **`exitCode=0` + `runtime=unknown` 是合法组合**：退出码原样转发，不做
   状态归一；`runtime=unknown` 只表示状态字段不可信，**不表示运行失败**
   （DESIGN §18.1 第 9 项、[README.md](../README.md)「`--json` 语义」）。
3. **镜像 `etsstdlib.abc` 与 1.1 运行时二进制不兼容**：该文件是 ArkTS static
   1.2（`0x07000100`），1.1 libpandafile 会直接 abort；engine 在读 panda 头后
   以 `reason=etsstdlib-unloadable` / exit 2 失败关闭。1.1 的内建对象已编译在
   `libark_jsruntime` 内，不需要加载它（[spikes/p5d/README.md](../spikes/p5d/README.md)
   结论摘要第 1 条、DESIGN §18.1 第 22 项、[README.md](../README.md)「P5-D
   spike 与实验开关」）。
4. **进程内真 ACE 渲染在本机/现有门禁下不可行**：
   - O1（全真实 p06 + 真 render_service + 软件 GPU）不可行：镜像 musl 进程
     加载不了 host glibc 的 EGL/GL/软件 ICD；p06 只有 ACE 运行时闭包，缺
     `render_service` 服务端、`libcomposer.z.so`、`libdgles.z.so`、
     `libzvulkan.z.so`（[spikes/p5d/README.md](../spikes/p5d/README.md)
     §13.1.2–§13.1.4、§13.2 O1）。
   - O3（真 ACE + 本地 WMS + 真 RS）不可行：`libwms.z.so` 在三张镜像分区
     全部不存在，且同样缺软件 GLES（同上 §13.1.1、§13.2 O3）。
   - 进程内真 ACE 的 O2（真 ACE + 假 RS）**未证**：SA 10 拦截点存在，但 ACE
     直接 import 14 个 EGL/GL 符号、窗口 ABI 已实测 SIGSEGV、页面运行时仍是
     static ArkTS 另一条链；且它要求 p06 成为硬依赖，违反“硬门禁只在主
     sysroot”（§13.2 O2）。所以本机现状是“O1/O3 不可行、O2 未证且需改口径”，
     不是“真 ACE 已在进程内跑通”。
5. **O4 裁决：真跑归模拟器，hapsim 保留装配/静态/校验/日志与退出码契约**。
   角色分工见 [docs/O4-EMULATOR.md](O4-EMULATOR.md) §1：hapsim 负责 HAP 装配、
   静态校验、日志/退出码契约；真实执行、渲染/像素、UITree 由模拟器提供；
   模拟器是“真值/像素 oracle”，不是 hapsim 进程内的 ACE 替代品。落地形态就是
   `--via-emulator`（DESIGN §19）。
6. **D3-B（自研 facade 语义子集当“ArkUI 首帧”）被 owner 拒绝**：owner 裁决
   （item 103）要求真实 ACE 渲染路径，D3-B 实现停止、首帧契约草案停在 DRAFT，
   归 D4 单独裁决（[spikes/p5d/README.md](../spikes/p5d/README.md) §13 开篇）。

## 4. 数字与复现

### 测试计数（README 为单一来源）

- workspace `cargo test`：**以 [README.md](../README.md) 的 `cargo test` 声明为单一来源**
  （workspace 总数 = 单元 + 25 CLI 黑盒契约；P6 结束时为
  241 = 216 + 25）。P6-2C 新增 6 个单元：预检模式
  1、多包编排/角色/回滚 3、CLI 重复 `--hap` 与角色错误 2；P6-2B follow-up
  新增 1 个（`module.dependencies[].moduleName` 白名单）。
  复核 `cargo test --workspace` 为 241，与 README 一致（`P6-2A` 时为 216，
  `P6-2B` 时为 220，`P6-2C` 时为 226；`P6-E` 新增 1 个 CLI 非 UTF-8 argv
  回归用例，227 → 228；P6-D follow-up 新增 3 个 `hapsim-hap` 纵深单元，
  228 → 231；P6-F 新增 1 个 `collect_utf8_args` 64 KiB 边界单测与 2 个
  `run_contract.rs` argv 上限用例，231 → 234；P6-G 新增 1 个
  `hapsim-plan` 的 `bundle_name_matches_the_device_bundle_manager` 单测，
  234 → 235 = 210 + 25；P6-H 新增 4 个 `hapsim-profile` JSON 上限/重复键
  单测与 2 个 `hapsim-hap` 回归单测，235 → 241 = 216 + 25）。
  P6-J 文档批按 `247c1b4` 离线复跑 `cargo test --workspace --locked`
  仍为 **241（216 + 25）**；P6-I 只改 CLI 文案/tool/门禁脚本，未新增
  cargo 测试目标。P7-A 新增 `hapsim-o5` 22 个单测与 `o5record` 3 个
  单测（录制/回放契约），241 → **266 = 241 + 25**，CLI 黑盒契约数不变；P7-A 复核批再增 1 个 sha256 增量单测，**267 = 242 + 25**；P7-B 新增 1 个 swipe 事件单测（`o5record`），**268 = 243 + 25**；复核残余批再增 5 个（replay 缺 manifest 行 1 + `o5record` profile 归一化 3 + eocd 1 字节注释 1），**273 = 248 + 25**；P7-B ③ 新增 10 个无人值守步骤脚本/白名单/坐标单测，**283 = 258 + 25**；P7-B ①② 里程碑复核批再增 5 个（`o5record` 的 `check_expectations`/`page_path` 断言看守 4 + `short` 组合钉住 1），**288 = 263 + 25**；P7-B ③ 里程碑复核批再增 11 个 `o5record` 失败路径单测（`bm dump` absent 三形状 3、登记文案/信号 rc=null 2、失败卸载落盘 1、`start.sh` exit 7 自停与 exit 4/3 不接管 3（exit 5/6 当时无看守，由二次复核批补齐）、五支 skip reason 与顺序 1、start 脚本路径 None 1），**299 = 274 + 25**；P7-B ③ 二次复核批再增 14 个，**313 = 288 + 25**：命令读线程有界 join 2；`start.sh` spawn 后兜底 stop 7 例（exit 5/6/7、2/3、超时、信号、spawn 失败；替换原有 3 例，净 +5）；`HAPSIM-O5-EMULATOR-STOP` 的 stopped/not-running 1；hdc 选择映射 4（全缺→missing-tools，`--hdc`/`HAPSIM_HDC` 不可用→hdc-missing exit 2，ALLOW 不放行 config）；失败清理先落盘再报错 1；`bm dump` 按原文而非 240 字符摘要判 absent 1。P7-B ③ 三次复核批再增 12 个，**325 = 300 + 25**：success 分支无 target 仍自停 / 返回 armed guard 2；stop 预算独立于 `--timeout` 1；STOP failed 事件行（成功路径 stop 失败、失败录制保原 reason）2；`finish_recording` 注入 recheck 的落盘与顺序 3；uninstall spawn 失败 vs 输出不符两种文案 2；读线程 500 ms 宽限保住迟到完整行 1；ETXTBSY 有界重试返回原错误 1。P7-B ③ 收口追加批（item 178）再增 5 个，**330 = 305 + 25**：两次 target 复查 4（稳定唯一继续 / 2→1 拒绝 / 0→1 拒绝且不自启 / 0→0 仍自启）+ `HAPSIM-O5-UNINSTALL` 事件行 probeRc 数字与 null 两形状 1。P7-B ③ 收口二批（item 178 追加）再增 3 个，**333 = 308 + 25**：多台列表 + `--device-id` 各出现一次的正格 1、重复 id 反例 1、选定后全部 hdc 命令 `-t <id>` 的 argv 看守 1。P7-B ③ 收口三批（item 180）再增 2 个，**335 = 310 + 25**：直接驱动 `unattended_inner` 的“复查批准 == 安装 == 清理”argv 看守 1（假 hdc 第三次 `list targets` 改答，`record_inner` 二次探测即红）+ 两次探测不一致即 `device-ambiguous` exit 2 且零 install 的看守 1（探测退回单次即红）。P7 收口 item 183 再增 1 个（当前总数以 README.md 的 `cargo test` 声明为准）：直接驱动生产入口 `record` → `record_inner` 的假 hdc 录制循环看守——`expect` 失败必须 `record-expect-failed` exit 1、`OutCleanup` 删除输出目录，且 argv 证明 install/launch/capture 已实际执行（循环里的 `?` 改成 `let _ =` 即红）。
- native shim 宿主语义：**198 checks** + runtime-shim 事件消毒 **9 checks**
  （同一 `native/shims/tests/run.sh`；后者直接调用
  `hapsim_sanitize_event_path`，见 [README.md](../README.md)「P5-A/P5-B/P5-C
  native shim」）。
- P6-D 变异模糊门禁：`tests/integration/p6d-fuzz.sh` 是 shell 包装 + Python
  标准库变异器（108 例，fuzz 体 ≤60s，实测 ~0.3s），**门禁本身不新增
  cargo 测试目标**；P6-D follow-up 的 3 个 `extract_to` 纵深单测使计数
  228 → 231。同一提交两次运行的用例输出逐字节一致。
- P6-E/F 变异模糊门禁：`tests/integration/p6e-fuzz.sh` 是 shell 包装 +
  Python 标准库变异器（**165 例** = P6-E 140 + P6-F 25：22 个上限两侧 +
  2 个 FIFO 非规则流 + 1 个 CLI→engine 端到端，
  预算 ≤60s，实测 ~0.3–0.4s）；P6-E 给 `run_contract.rs` 增加了 1 个非
  UTF-8 argv 回归用例，P6-F 增加 1 个 64 KiB 边界单测与 2 个 argv 上限
  黑盒用例（231 → 234；P6-G 再 +1，234 → 235 = 210 + 25）。门禁自身连跑两遍并 `cmp`，同一提交
  逐字节一致；引擎从源码重建，缺失 cargo/python/cc 一律 exit 2，不 skip。
  P6-F 的三个上限突变（conf 单行、param 单行、CLI argv）分别使对应
  `limits.*` 用例变红，还原后全绿。
- P6-H 变异模糊门禁：`tests/integration/p6h-fuzz.sh` 是 shell 包装 +
  Python 标准库变异器（**109 例** = 4 baseline + 4 known-bad + 101 变异，
  24 个显式 allowed-OK 两侧；深度/值/单字符串上限 128/262144/256 KiB 与
  bundleName/module/ability/versionName 边界；限额/重复键钉 message 子串，
  位置锁定三档把 `at byte N` 锚在上限；两遍各 ≤60s + 事后合计检查，实测
  整器 ~0.9s）；门禁内跑两遍 `cmp`，同一提交逐字节一致。六个突变（关深度
  检查、关重复键拒绝、关 bundleName 长度、去掉 config bundle 校验并恢复
  原始字符串插值、串检查移到循环后、深度检查移到容器关闭处）分别使
  `deep_array_over`/`dup_bundle_same`/`known:bad-metadata-long`/
  `config_bundle_newline`/`long_value_huge`（位置上限，300/600 KiB 报
  307341/614541，而 +1 的 `long_value_over` 仍绿）/`deep_array_huge`
  （rc=-6 abort）变红，还原后全绿。
- 若门禁跑出不同数字，先报告差异，不自行改口径。

### 关键 commit（`git log --oneline`）

| commit | 内容 |
|---|---|
| `69e8d03` / `5daf094` / `106d2a9` | 初始导入，以及 P1–P3 自检/真实门禁基线（README 状态表引用后两者） |
| `28316ea` / `a7f97b3` | P4-B 第 1 轮原子安装 + 第 2 轮 `Bootstrap.main` 入口与 argv 契约 |
| `af1029d` | P5-D4-O4：真模拟器跑真实 HAP，脚本与证据入库 |
| `82bafa4` | P5-D4/P5-D2 收口（三条 docs-only low findings 修正） |
| `13d54c3` / `676302f` / `17dce04` | P5-D3e：`--via-emulator` 编排、真模拟器 e2e 门禁与 run-all 接线、软门 drill 环境修正与 stdout 契约收窄 |

### 复现命令

`--via-emulator` 端到端（示例取自 [docs/O4-EMULATOR.md](O4-EMULATOR.md) §7.1；
hdc 解析顺序见 §7.2）：

```bash
hapsim run com.hapsim.o4demo \
  --hap tools/emulator/app/dist/entry-default-signed.hap \
  --via-emulator \
  --hdc /opt/command-line-tools/sdk/default/openharmony/toolchains/hdc \
  --data-root /tmp/hapsim-emu --instance demo
```

P5-D 各段验收：

```bash
tests/integration/p5d0.sh     # 页面执行 + 节点树
tests/integration/p5d1.sh     # CPU 像素帧
tests/integration/p5d2.sh     # 本地窗口 facade
tests/integration/p5d3e.sh    # --via-emulator 硬门禁（fake hdc）
```

一条命令全跑与软门语义见 [README.md](../README.md)「快速验证（P1–P6）」与
`tests/integration/run-all.sh`：缺镜像 sysroot 时 P3 段打印
`HAPSIM-P1-P3-SKIPPED` 并以 exit 2 结束，只有显式 `HAPSIM_ALLOW_P3_SKIP=1`
才 exit 0；P5 软门缺前置时打印 `HAPSIM-P5-SKIPPED reason=…`，只有
`HAPSIM_ALLOW_P5_SKIP=1` 才 exit 0；真模拟器软门缺前置时打印
`HAPSIM-EMU-SKIPPED reason=…`，只有 `HAPSIM_ALLOW_EMU_SKIP=1` 才 exit 0。
三种情况都**不打印 OK**——skip 不是 pass。

P6 的门禁位置（硬门禁，失败即 exit 2，不 skip）：P4 之后接 P6-D；
P6-D 之后接 P6-E/P6-F；P6-E 之后接 P6-H；cargo 计数之后接
`p6i-extract.sh`（需 e2fsprogs；`extract` 解出 0 项 → exit 2 +
`reason=extract-empty`）。`tools/docs-token-check.py` 按 P6-I 约定
**不进** `run-all.sh`。逐批范围与实跑数字见 [P6-SUMMARY.md](P6-SUMMARY.md) §4。

## 5. 已知限制与下一步选项

### 已知限制

- **进程内没有真 Ability/ACE**：没有 AppRunner、没有真实 AbilityRuntime，
  `appStarted` 恒 false（路径 A）；`--with-wm` 的窗口只服务本仓 native
  facade，不承诺镜像预编译 ACE 能虚调用它（[README.md](../README.md)
  「P5-D2 本地窗口 facade」边界、DESIGN §18.3）。
- **假窗口只是本地表面**：surface 是 D1 frame sink 句柄，不是
  `RSSurfaceNode`；`GetSurfaceNode()` 恒 null（DESIGN §18.3）。
- **O4 需窗口 + 软件 Mesa（llvmpipe）**：`-noWindow`（headless）在本机不可行，
  guest foundation 会崩到 kernel panic；默认 D3D12 也会 `EGL_BAD_MATCH`
  （[docs/O4-EMULATOR.md](O4-EMULATOR.md) §9、[spikes/p5d/README.md](../spikes/p5d/README.md)
  §13.6）。
- **模拟器 e2e 依赖外部 SDK**：需要 Emulator、hdc、`/dev/kvm`、签名 HAP 与
  DISPLAY；缺任一即软门 skip（不是 pass）。截图含状态栏时钟，两次运行
  SHA 可能不同，可复现性只锁结构/权限/字段/UITree 文本
  （[docs/O4-EMULATOR.md](O4-EMULATOR.md) §7.7）。
- **P6 门禁的覆盖边界**：P6-G 是一次性差分证据（23 个样本、不接门禁，
  只对 bundleName 可测子集给出结论）；P6-D/E 不覆盖资源耗尽压测与非规则
  流；P6-H 不覆盖设备侧与 P4-A 不读的字段；HSP 仅 `--via-emulator` 窄
  口径，engine 路径仍只接受单个 HAP；`p6i-extract.sh` 需 e2fsprogs。
  逐项见 [P6-SUMMARY.md](P6-SUMMARY.md) §3。
- **复杂度/覆盖率限制（引用现状）**：Bootstrap 之外的 Ability/ArkUI 行为没有
  集成测试，因为对应实现不存在（[README.md](../README.md)「下一步」）；1.1
  VM 一个进程只执行一个 abc，页面与 bootstrap 必须合进同一 record
  （[README.md](../README.md)「P5-D0 页面执行开关」、DESIGN §18.1 第 23 项）；
  D0/D1 facade 只实现 hello 页所需的最小全局与布局，不是 ArkUI。
- **shim 是近似的 ABI 拦截**：没有真实 IPC wire/ binder 线程/事务，不是 wire
  兼容实现（[README.md](../README.md)「P5-A/P5-B/P5-C native shim」）。

### 下一步选项（均来自 DESIGN/README 或 §13 已列项）

1. **O5：真机录制 + 本机确定性回放**——录制一次真 ACE（依赖 O4），回放复用
   `native/framesink`，主 sysroot 门禁不变；工程量 3–6 周，fixture 的
   provenance/许可需 owner 定（[spikes/p5d/README.md](../spikes/p5d/README.md)
   §13.2 O5、§13.3）。
2. **进程内 O2：真 ACE + 本地渲染面**——唯一进程内真 ACE 路线，但需 p06 硬
   依赖、GLES/窗口 ABI/页面运行时三处未通，15–30+ 周；只有 owner 明确改
   “p06 不入硬门禁”的口径才考虑（同上 §13.2 O2、§13.3）。
3. **复杂真实 App 验证**——P6-A（P6-1B）已交付 `tools/apps/complex/` 的
   多页面 ArkTS App 与 `--via-emulator` 模拟器 e2e（人工运行，非门禁）；
   更宽的 Ability/ArkUI 行为覆盖仍受“进程内没有真实 Ability/ACE”限制
   （[P6-SUMMARY.md](P6-SUMMARY.md) §1/§2、[README.md](../README.md)
   「P6 批次（A–H）」）。
4. **DESIGN/README 已列的待办**：`started` 事件 B/C 裁决（DESIGN §18.2 第 5
   项）、`capabilities`、`dump-views`、控制面命令循环、P6 的 ArkUI
   `libace_compatible.z.so` + 离屏 surface 等（[README.md](../README.md)
   「下一步」、DESIGN §12）。

## 6. 边界声明

本文是 P1–P5-D4 的**事实汇总**（P6 各批随后追加了 D/E/F/H 行，P6-J 按
`247c1b4` 校正了受 P6 影响的事实；P6 的完整记录见
[P6-SUMMARY.md](P6-SUMMARY.md)）：所有结论都能在链接的 README / DESIGN /
spikes / O4 文档里核到；本文不新增契约、不改退出码、不改测试计数、不把
“未证”写成“可行”。任何冲突以 [DESIGN.md](../DESIGN.md) 与
[README.md](../README.md) 为准。
