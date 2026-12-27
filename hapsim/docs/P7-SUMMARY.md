# P7 成果汇总（P7-A / P7-B，O5 录制与回放）

> 状态：事实汇总，2026-12-25 按 item 182/183 后的树核对（具体提交见 git log）。本文只汇总仓库里
> 能核到的事实、数字与出处，**不改变任何契约、退出码、门禁阈值、事件 token
> 或测试断言**；契约与权威措辞仍以 [DESIGN.md](../DESIGN.md)（§19）与
> [README.md](../README.md)（P7-A O5 一节）为准。P1–P5-D4 的事实汇总见
> [P5-SUMMARY.md](P5-SUMMARY.md)，P6 的逐批记录见
> [P6-SUMMARY.md](P6-SUMMARY.md)；本文链接这两份，三份文档再通过
> [docs/README.md](README.md) 索引互达。P7 的验收条款逐条分类与差距见
> [P7-O5-GAPS.md](P7-O5-GAPS.md)。
>
> 计数以 [README.md](../README.md) 的 `cargo test` 声明为**单一来源**
> （workspace 总数 = 单元 + 25 CLI 黑盒契约）。本文不重复张贴复跑过程，数字都标了
> 各自的实跑/门禁出处。

P7 分两段：**P7-A** 建立 `record --via-emulator` 与主机 `replay` 的契约和竖切
（[P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md)）；**P7-B** 把录制脚本升级为六步交互
链、增加真 ACE vs D1 保真度对照工具，并把录制、卸载与模拟器起停收进一条
`--unattended` 命令（[P7-B-NOTES.md](P7-B-NOTES.md)）。

## 1. 一句话现状 + 两条链路

P7 新增 **O5：真 ACE 录制 + 主机确定性回放**（[README.md](../README.md):1278）。
两条链路的边界必须分开看：

| 链路 | 前置 | 做什么 | 不做什么 |
|---|---|---|---|
| `record --via-emulator` | **真模拟器**、`hdc`、`uitest`、已签名 HAP（[README.md](../README.md):1278-1306） | 在真实设备上按固定脚本采集每步的归一化帧、UITree、输入事件、日志切片与环境身份，写出可入库的 fixture；录制后跑一次主机回放自检，失败即 `record-selfcheck-failed`（[P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):240-250、[o5record.rs](../crates/hapsim-run/src/o5record.rs):2345-2363） | 不做第二遍录制；不把“真实运行”搬进 hapsim 进程（`appStarted=false` 不变） |
| `replay --bundle … --manifest …` | **纯主机**；不需要设备、`hdc`、`uitest`、p06/sysroot 或 engine（[P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):159-203） | 把 fixture 当不可信数据逐项校验（manifest/`SHA256SUMS`/帧 sha/尺寸/canonical UITree/顺序/终态），并按 D1 同格式重建帧与 canonical | 不启模拟器、不重跑 ACE、不声明“应用被重新启动” |

**硬保证是 record→replay，不是重跑模拟器**：同一份录制产物在主机回放时逐字节
复现（manifest、帧、canonical、输入事件的 sha 逐项校验），`p7a-replay.sh` 看守
这条；真实 ACE 截图跨趟受时序/抗锯齿/状态栏时钟影响，可能不同，两遍录制一致
只是参考环境上的**当次观测**（[P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):229-238、
[P7-B-NOTES.md](P7-B-NOTES.md):86-101、[comparison.txt](../tools/apps/complex/evidence-o5/comparison.txt):7-11）。

## 2. 能力表

| 能力 | 能做什么 | 验证方式 | 出处 |
|---|---|---|---|
| `record --via-emulator`（手动） | 在已运行设备上录制；输出必须是新目录（已存在即 `record-out-exists`），目录 0700、文件 0600；不自动起停/卸载 | 需真模拟器；`cargo test` 的 `o5record` 单测 + 人工 `repro.sh`；**无自动门禁** | [README.md](../README.md):1278-1293、[P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):267-289、[repro.sh](../tools/apps/complex/evidence-o5/repro.sh):1-24 |
| `record --unattended`（P7-B ③） | 一条命令：环境探测（必要时 `start.sh`）→ 安装 → 录制 → manifest → 自检回放 → 反序卸载 + `bm dump` 缺席证明 → 落盘 `uninstall.json`/刷新 `SHA256SUMS` → 仅本次启动才 `stop.sh` | 真机证据 `unattended.txt`；skip 2/0 由 `p7b-unattended.sh` 硬门禁；停止身份由 `p7b-stop-identity.sh` 硬门禁 | [README.md](../README.md):1378-1396、[P7-B-NOTES.md](P7-B-NOTES.md):193-379、[unattended.txt](../tools/apps/complex/evidence-o5/unattended.txt):9-101 |
| 默认六步脚本 `--steps default` | 首页 → 详情 → Back → 设置 → Toggle → 一次高 velocity 滚动（`builtin:complex-chain-v1`）；每步有 canonical/`pagePath` 断言，失败 `record-expect-failed` | `cargo test`（断言组合/`short` 组合）；真机两遍录制证据 | [P7-B-NOTES.md](P7-B-NOTES.md):12-45、[o5record.rs](../crates/hapsim-run/src/o5record.rs):59-68 |
| `--steps short` / `none` | `short` 保留 P7-A 两帧脚本（`builtin:complex-two-step-v1`）；`none` 是单帧 `builtin:complex-capture-only-v1`；三者脚本身份各自独立 | `cargo test`；`p7a-replay.sh` 回放入库两帧 fixture（`short` 语义） | [P7-B-NOTES.md](P7-B-NOTES.md):30-45、[repro.sh](../tools/apps/complex/evidence-o5/repro.sh):60-72 |
| `--steps-file` / `o5-steps.txt`（P7-B ③） | 非 complex app 的任意步骤脚本；入口 HAP 同目录有 `o5-steps.txt` 即自动发现，也可显式 `--steps-file`；realpath 必须留在 `tools/apps/`，坏行/越界坐标 `record-steps-invalid` | 单测覆盖解析/拒绝；真机对 `com.hapsim.p6multi` 实测 1 步（[unattended.txt](../tools/apps/complex/evidence-o5/unattended.txt):61-82）；第二个多步 app `com.hapsim.p6components`（Grid + Swiper + Image，4 个 capture，click/key/swipe + 断言）两遍无人值守录制 + 两遍回放逐字节一致（[components/evidence-o5](../tools/apps/components/evidence-o5/)） | [README.md](../README.md):1393-1396、[o5record.rs](../crates/hapsim-run/src/o5record.rs):665-704 |
| `replay` | 主机重建 `frames/`（png/rgba/pam）、`uitree/` canonical、`replay.json`、`SHA256SUMS`；失败不留半成品（`--force` 先删旧输出的边界见设计 §5.1）；`--out` 已存在无 `--force` 即 `out-exists` | **硬门禁** `p7a-replay.sh`：真实 fixture 正例 + 合成附加 + 22 例负例矩阵，≤5 s | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):159-203、[README.md](../README.md):1430-1443、[p7a_replay.py](../tests/integration/p7a_replay.py):75 |
| 录制后自检回放 | 写出 fixture 后立即主机回放一次，能发现“写出的东西自己都回放不了”；发现不了“两遍录制不一致” | `record-selfcheck-failed`（exit 1）单测/代码路径 | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):246-250、[o5record.rs](../crates/hapsim-run/src/o5record.rs):2345-2363 |
| 保真度对照工具 | `compare_frames.py` 逐帧比较 ACE 与 D1 帧，输出两种差异率口径、`report.json`/`report.md`/差异图；阈值默认 8 | **人工门** `tools/o5/self-test.sh`；**不进门禁、不接 run-all** | [P7-B-NOTES.md](P7-B-NOTES.md):145-175、[README.md](../README.md):1398-1415 |

**门禁归属**：`record` 本身**没有自动门禁**，唯一入口是人工/证据脚本
`repro.sh`（缺前置时 `HAPSIM-RECORD-SKIPPED` + exit 2，不打印成功）；
`replay` 有硬门禁 `p7a-replay.sh`，已接在 `run-all.sh`
（[run-all.sh](../tests/integration/run-all.sh):466-471、
[P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):516-526）。

## 3. 确定性口径

**record→replay 保证什么**：同一 fixture 的两遍回放逐字节一致；回放 `png`
输出与录制帧逐字节相同；manifest 自 sha、逐帧 sha、canonical sha、终态 sha
全部复核（[P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):217-238、240-250）。

**逐字节一致的清单**（同环境两遍回放是硬性质；两遍录制是参考环境的实测目标）：

| 对象 | 口径 | 出处 |
|---|---|---|
| `manifest.json` | 排序键 canonical JSON，无墙钟/设备原文；同环境两遍录制实测一致 | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):115-156、217-238 |
| 归一化帧 | 裁到应用窗口 + 固定遮罩 + D1 PNG 剖面（8-bit RGBA、filter=None、stored deflate、只 IHDR/IDAT/IEND） | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):37-52、217-224 |
| canonical UITree | `id\|type\|text`，按文档序，排除 bounds/状态栏/时钟；原始 dump 含易变 window id，manifest 只记路径、sha 可选 | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):54-79 |
| `input/events.json` | kind/坐标/时长/顺序/canonical sha；`tMs` 只进易变的 `record-info.json` | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):81-96 |
| 回放产物 | 同 fixture 两遍回放逐字节一致；`png` 与录制帧逐字节相同 | [p7a_replay.py](../tests/integration/p7a_replay.py)、[comparison.txt](../tools/apps/complex/evidence-o5/comparison.txt):36-63 |

**豁免项**：日志、原始 UITree、`record-info.json`（时间/主机名/device sha/耗时/
主机路径）不参与逐字节一致；`comparison.txt` 仍列两侧 sha
（[P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):209-215、149-156、
[comparison.txt](../tools/apps/complex/evidence-o5/comparison.txt):65-80）。

**两遍录制一致性是外部人工比较**：`record` 不做第二遍录制，只做录制后回放自检；
两遍一致性由仓库外 `repro.sh` 的 `cmp`/`diff` 人工比较，不是 record 内置能力
（[P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):240-250、[P7-B-NOTES.md](P7-B-NOTES.md):71-84）。

**跨趟真模拟器截图 sha 不做断言**：真实 ACE 截图受渲染时序/抗锯齿/状态栏时钟
影响；`P5D3E-REAL-OK` 打印的 `screenshot_sha_runN` 只是某次观测值，脚本只逐文件
校验 json 里的 sha 与文件一致，**不跨趟比较两图**
（[p5d3e-real.sh](../tests/integration/p5d3e-real.sh):180-222、
[P7-B-NOTES.md](P7-B-NOTES.md):96-101）。这是 PM 2026-12-25 裁定登记的口径，
不是对将来重跑的承诺（[P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):229-238）。

**固定参考环境**：phone7 + llvmpipe/软件 Mesa + 固定 image sha；固定启动姿势
`aa force-stop` → `aa start` → settle → 就绪轮询；跨环境像素变化视为**需重录**，
不跨环境比较（[P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):252-261、
[P7-B-NOTES.md](P7-B-NOTES.md):123-143）。

**`appStarted=false` 的口径不变**：O5 不声称应用在 hapsim 进程内启动；录制侧的
真启动是模拟器事实，回放侧不产生启动语义
（[P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):23-25、648-655、
[README.md](../README.md):1308-1313）。

## 4. 无人值守（P7-B ③）

一条命令的完整流程（[P7-B-NOTES.md](P7-B-NOTES.md):193-213、
[README.md](../README.md):1378-1396）：

1. 环境探测（固定顺序：显示 → `/dev/kvm` → `start.sh`/`stop.sh` → 工具 →
   实例）：缺显示 / 不可读 `/dev/kvm` / 缺 `start.sh` / 缺工具 / 缺实例
   分别打印单行 `HAPSIM-O5-SKIPPED reason=<missing-display|missing-kvm|missing-tools|missing-instance|missing-emulator>`，默认 exit 2，仅
   `HAPSIM_ALLOW_EMU_SKIP=1` 时 exit 0；stdout 仍是 `skipped=true` 的
   `hapsim-o5-record` JSON；不创建输出目录、不打印 DONE/OK
   （[o5record.rs](../crates/hapsim-run/src/o5record.rs):910-928、
   [p7b-unattended.sh](../tests/integration/p7b-unattended.sh)）。
2. **两次 `hdc list targets` 复查**：固定等 `TARGET_PROBE_SETTLE`=500 ms；两次都
   为空才走“再拉实例”；两次不同、或一次空一次非空 → `device-ambiguous` exit 2，
   **不 install**；显式 `--device-id` 必须在两次列表里各**恰好出现一次**（列表
   可多于一台），无 `--device-id` 时两次都必须是同一唯一 target
   （[o5record.rs](../crates/hapsim-run/src/o5record.rs):1592-1679）。
3. **单一设备选择点**：复查批准的 id 是本次运行唯一选择；`record_inner` 直接
   使用它，不再自行探测（只有手动录制才自选一次）。安装、启动、截图、卸载与
   `bm dump` 全读同一个 id，每条后续 hdc 命令都以 `-t <id>` 开头，不回落默认设备
   （[o5record.rs](../crates/hapsim-run/src/o5record.rs):1701-1767、1920-2014；
   看守 `every_hdc_command_after_target_selection_carries_the_chosen_id`）。
4. 必要时 `tools/emulator/start.sh` 起模拟器；`exit 4`（已运行）按成功继续但
   **不接管停止**；spawn 成功后其他结果（exit 2/3/5/6/7、超时、信号）都先尽力
   `stop.sh`，再以 `emulator-start-failed` exit 2 结束
   （[o5record.rs](../crates/hapsim-run/src/o5record.rs):1213-1278、
   [P7-B-NOTES.md](P7-B-NOTES.md):230-245）。
5. 安装 → 录制 → manifest → **自检回放**。
6. 反序卸载本次命令成功安装的前缀 → 一次 `bm dump -n <bundle>` 证明不在：
   只有探测成功（`ok` 且未超时）**且**命中登记的 not-found 原文
   `error: failed to get information…` 才算 `absent=true`；rc≠0、信号、超时、空
   输出、离线 `connect-key` 文案都不算。结果写 `emulator/uninstall.json`（含
   `probeRc`/`probeVerdict`/`probeSummary`），并列入 `SHA256SUMS`
   （[o5record.rs](../crates/hapsim-run/src/o5record.rs):1419-1543、
   [unattended.txt](../tools/apps/complex/evidence-o5/unattended.txt):30-60）。
7. 成功路径在卸载证据落盘并刷新 `SHA256SUMS` 后**再做一次**回放；两次 report sha
   相同（[P7-B-NOTES.md](P7-B-NOTES.md):215-221）。
8. 仅本次启动了模拟器才 `stop.sh`；停止成功/未运行/失败三态都打
   `HAPSIM-O5-EMULATOR-STOP`：成功 `ok detail=stopped|not-running`，失败
   `failed state=<rc|signalled|timed-out|spawn-error> rc=<N|-> detail=<...>`
   （[P7-B-NOTES.md](P7-B-NOTES.md):246-261、
   [o5record.rs](../crates/hapsim-run/src/o5record.rs):1000-1174）。

**新 reason 与 exit**：`emulator-stop-failed`（exit 1，**仅成功路径**：录制已
写出、停止失败/被中断；先落盘证据再报错）；`uninstall-failed`（exit 1）；失败
路径保留主 reason，停止失败只 WARN/事件、不覆盖
（[DESIGN.md](../DESIGN.md):4519-4527、[P7-B-NOTES.md](P7-B-NOTES.md):246-261）。
`--max-runtime` 用尽 → `record-timeout` exit 1（不用 124/3，
[o5record.rs](../crates/hapsim-run/src/o5record.rs):2395-2408）。

真机证据（2026-12-24，2026-12-25 复查）：`com.hapsim.p6complex` 六步链 rc=0，
manifest sha `b4d569…`，两次回放 report sha `87a0f644…`；非 complex 的
`com.hapsim.p6multi`（HSP + entry）用 `o5-steps.txt` 自动发现，1 步，反序卸载
两包并证明 bundle 不在（[unattended.txt](../tools/apps/complex/evidence-o5/unattended.txt):9-82）。

第二个多步 app（item 182，2026-12-25 真机）：`tools/apps/components`
（`com.hapsim.p6components`，Grid + Swiper + Image，4 个 capture：
首页 → `click` 跳详情（`Swiper`）→ `key Back` → `swipe` 滚动到底）两遍
`--unattended` 录制均 rc=0（各 4 步；自检回放与反序卸载后回放同
report sha `b908f08e…`；`bm dump` 证明 bundle absent，STOP ok），manifest
`d0e0c01a…`、4 帧、4 份 canonical 与 `input/events.json` 两遍逐字节一致；
两次主机回放整目录逐字节一致，回放 PNG 与录制帧逐字节相同
（[comparison.txt](../tools/apps/components/evidence-o5/comparison.txt)、
[unattended.txt](../tools/apps/components/evidence-o5/unattended.txt)）。

## 5. 已知边界

以下都是仓库里已登记的边界，不是本文新造的结论：

- **两次同形截断可能漏过 target 复查**：bounded reader 可能在同一个位置截断两次；
  复查只能看见两次输出**不同**的截断。真 hdc 时序未测
  （[P7-B-NOTES.md](P7-B-NOTES.md):319-343、[o5record.rs](../crates/hapsim-run/src/o5record.rs):1618-1622）。
- **`stop_detail` 子类截断**：停止成功与否由 rc/timeout/spawn 判定，绝不由文本
  判定；但“已停止”与“本来就没运行”两个**成功**子类靠 `is not running` 文本区分，
  尾行丢失会把 `not-running` 标成 `stopped`。不会把失败谎报成成功
  （[P7-B-NOTES.md](P7-B-NOTES.md):319-327、[o5record.rs](../crates/hapsim-run/src/o5record.rs):1176-1192）。
- **D9 共享重试的接线残余**：`spawn_retrying_text_busy` 的重试循环本身有单测，但
  `spawn`/`run_command` 是否真的接到它**没有接线看守**；item 178 裁定只登记、
  不加用例（[P7-B-NOTES.md](P7-B-NOTES.md):364-376）。
- **`--max-runtime` 不是墙钟硬上限**：检查只在阶段/步骤边界，已在飞行中的 hdc
  命令仍由自己的 timeout 约束；`finish_recording` 的停止链最长还可再超出
  `stop_budget()`（默认 90 s = `O4_STOP_TIMEOUT` 60 + 30 margin）
  （[P7-B-NOTES.md](P7-B-NOTES.md):309-318、[o5record.rs](../crates/hapsim-run/src/o5record.rs):985-998）。
- **失败录制树被 `OutCleanup` 删除**：失败是 Drop 级清理，SIGKILL/断电会留半棵
  证据树；失败路径没有 `uninstall.json`，STOP 事件行是唯一的停止证据
  （[P7-B-NOTES.md](P7-B-NOTES.md):252-261、[o5record.rs](../crates/hapsim-run/src/o5record.rs):2559-2570）。
- **`replay --force` 先删旧输出再 rename**：rename 失败时旧输出已删除；本批未改成
  三步式（[P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):457-460）。
- **多设备 / `--device-id` fail-closed**：手动路径无 id 且多台 → `device-ambiguous`；
  有 id 但不在列表 → `device-ambiguous`；无人值守路径要求 id 在两次复查里各恰好
  一次。真实多设备列表未在真机验证，只有 fake-hdc 单测
  （[emulator.rs](../crates/hapsim-run/src/emulator.rs):729-765）。
- **缺环境的分类**：缺显示 / KVM / `start.sh` / 工具 / 实例是 skip（exit 2，ALLOW=1 时 0）；
  显式 `--hdc`/`HAPSIM_HDC` 设了却不可用是 `hdc-missing` exit 2，**不是 skip**，
  也不受 ALLOW 影响（[README.md](../README.md):111）。

## 6. 保真度

**数字**：同一 Fidelity 页、同一 418×920 归一化应用窗口，公共区域
**22,099 / 384,560 = 5.75%** 差异，显著差异（任一通道差 >8）
**21,967 = 5.71%**；两侧同尺寸，整图口径与公共区域重合
（[fidelity/report.md](../tools/apps/complex/evidence-o5/fidelity/report.md):10、
[P7-B-NOTES.md](P7-B-NOTES.md):177-190）。

**这个数字说明什么**：它是 **D1 facade 的能力差距**，不是“D1 的全局结论”。D1
facade 只实现 `ViewPU` + `Column` + `Text` 三个全局；complex 的 app abc 实际加载
**21 个全局，其中 17 个 facade 没有**（旧文写 18，误含运行时自带的 `Reflect`；
三 app 并集缺失 22，见 [P8-FACADE-GAP.md](P8-FACADE-GAP.md) §3），既有页面任何
一页都会在画帧前 `ReferenceError`（`arkui-page-failed`，exit 2）。逐项差距见
[capability-gap.md](../tools/apps/complex/evidence-o5/fidelity/capability-gap.md):3-7、43-70。
因此 P7-B 新增了只含 Column/Text 的 Fidelity 页作为两侧同页对照；5.75% 来自这个
已布局的页面，不是启动窗（[capability-gap.md](../tools/apps/complex/evidence-o5/fidelity/capability-gap.md):80-100）。

**对照工具不进门禁**：`compare_frames.py` 是量化工具，非零差异是预期；工具自身
正确性靠人工门 `tools/o5/self-test.sh`，不进 `run-all`
（[P7-B-NOTES.md](P7-B-NOTES.md):145-175、[README.md](../README.md):1398-1415）。

## 7. 计数与门禁

- **测试计数**：计数以 [README.md](../README.md) 的 `cargo test` 声明为单一来源（workspace 总数 = 单元 + 25 CLI 黑盒）。`run-all.sh` 里另有 test-count 闸门，会解析 cargo 输出并要求与 README 的这条唯一声明一致（[run-all.sh](../tests/integration/run-all.sh):380-418）。
- **硬门禁（在 `run-all.sh`）**：`p7a-replay.sh`（O5 回放 + 22 例敌意矩阵，≤5 s）、`p7b-unattended.sh`（skip 的 2/0 与 stdout 文档）、`p7b-stop-identity.sh`（pidfile + argv 身份校验）分别在 P6-H 之后、P7-A 之后、`p1.sh` 之前运行（[run-all.sh](../tests/integration/run-all.sh):466-487）。
- **人工门**：`python3 tools/docs-token-check.py` 不进 `run-all`（P6-I 约定）；本次运行 **OK**，0 个 reason/exit/事件映射不一致（[docs/README.md](README.md):31-44）。
- **软验证**：record 的证据脚本 `repro.sh`（两遍录制 + 两遍回放 + `cmp`）、保真度 `repro.sh --fidelity`、对比工具自检 `tools/o5/self-test.sh` 都不进门禁；缺前置时 exit 2 且不打印成功（[P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):516-526、[README.md](../README.md):1398-1415）。
- **`P5D3E-REAL` 的跨趟截图只打印不比较**（[p5d3e-real.sh](../tests/integration/p5d3e-real.sh):222）。

> 订正备注：README 的 `p7a-replay.sh` 负例数正文原写 **21 例**，本批已订正为
> **22 例**，与表格行（[README.md](../README.md):109）和代码
> `EXPECTED_NEGATIVE_CASES = 22`（[p7a_replay.py](../tests/integration/p7a_replay.py):75）
> 一致；正文同时注明“下面只列类别，逐例清单以 `p7a_replay.py` 为准”。本批只改
> 事实表述，未改计数来源。

## 8. 证据索引

| 入口 | 内容 |
|---|---|
| [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md) | 录制内容、回放语义、确定性定义、CLI/事件/退出码、证据目录、安全与信任模型、provenance、门禁与竖切 |
| [P7-B-NOTES.md](P7-B-NOTES.md) | 六步链、swipe 字段、ACE vs D1 保真度、无人值守全流程与已知边界 |
| [P7-O5-GAPS.md](P7-O5-GAPS.md) | 对照设计验收条款的逐条状态、证据、差距与建议 |
| [tools/apps/complex/evidence-o5/](../tools/apps/complex/evidence-o5/) | 两遍录制/回放比较（`comparison.txt`）、无人值守事件与卸载证明（`unattended.txt`）、复现脚本（`repro.sh`）、保真度报告与能力差距（`fidelity/`） |
| [tools/apps/components/evidence-o5/](../tools/apps/components/evidence-o5/) | 第二个多步 app（Grid + Swiper + Image，4 步）的两遍无人值守录制 + 两遍回放证据：`README.md`、`comparison.txt`、`unattended.txt`、`repro.sh` |
| [tests/fixtures/o5/](../tests/fixtures/o5/) | 真实 phone7 录制裁剪 fixture（2 帧 300×120，322,759 B） |
| [tests/fixtures/o5-synthetic/](../tests/fixtures/o5-synthetic/) | 48×32 合成附加 fixture（PAM/RGBA 与尺寸边界） |
| [tests/integration/p7a-replay.sh](../tests/integration/p7a-replay.sh) / [p7a_replay.py](../tests/integration/p7a_replay.py) | 回放硬门禁与敌意矩阵 |
| [tests/integration/p7b-unattended.sh](../tests/integration/p7b-unattended.sh) / [p7b-stop-identity.sh](../tests/integration/p7b-stop-identity.sh) | 无人值守 skip 语义与停止身份硬门禁 |
| [run-all.sh](../tests/integration/run-all.sh) | 全量入口；P7 三个硬门禁在列 |
| [README.md](../README.md) / [DESIGN.md](../DESIGN.md) / [docs/README.md](README.md) | 能力边界、契约（§19）与文档索引 |

## 9. 边界声明

本文是 P7 的**事实汇总**：所有结论都能在链接的 README / DESIGN / P7 专项文档、
证据文件与提交里核到。本文不新增契约、不改退出码、不改门禁阈值、不改测试断言，
也不把“一次参考环境观测”写成跨趟保证、把“软验证/人工门”写成硬门禁、把
“facade 对 complex 页面的能力差距”写成 D1 的全局结论。任何冲突以
[DESIGN.md](../DESIGN.md) 与 [README.md](../README.md) 为准；逐条验收状态与缺口
见 [P7-O5-GAPS.md](P7-O5-GAPS.md)。
