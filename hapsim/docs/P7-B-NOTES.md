# P7-B（O5 第二段）说明：多交互链与 ACE/D1 保真度对照

状态：**①②③ 已实现（2026-12-24）**；④ fixture 体积策略不变（大文件不入库，
只入 sha 与复现命令）。能力契约
以 [DESIGN.md](../DESIGN.md) §19 与 [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md)
为准，本文件只记录 P7-B 的增量。

---

## 1. 多交互链（①）

### 1.1 脚本

`hapsim record --via-emulator` 的内置脚本由 `PlanStep` 固定描述，**默认**
升级为六步链（`--steps default`）：

| # | 步骤 id | 动作 | 动作参数来源 | canonical/page 断言 |
|---|---|---|---|---|
| 1 | `01-home-initial` | Capture | — | `p6_home_title=P6 COMPLEX HOME`、`p6_home_count=P6-COUNT: 0`、`p6_item_0=OPEN alpha`、`pagePath=pages/Index` |
| 2 | `02-detail` | Click `p6_item_0` → Capture | 节点中心（当步稳定树 bounds） | `p6_detail_title=P6 DETAIL`、`p6_detail_item=P6-DETAIL-ITEM: alpha`、`p6_detail_field=…region=east`、`pagePath=pages/Detail` |
| 3 | `03-home-back` | Key `Back` → Capture | `uitest uiInput keyEvent Back` | 回到 `P6 COMPLEX HOME` 且 `P6-COUNT: 0`（本链不点 TAP）、`pagePath=pages/Index` |
| 4 | `04-settings` | Click `p6_home_settings` → Capture | 节点中心 | `p6_settings_title=P6 SETTINGS`、`p6_settings_state=P6-SETTINGS-STATE: off`、`pagePath=pages/Settings` |
| 5 | `05-settings-toggle` | Click `p6_settings_toggle` → Capture | 节点中心 | `p6_settings_state=P6-SETTINGS-STATE: on` |
| 6 | `06-settings-scrolled` | Swipe `p6_settings_rows` → Capture | 节点 bounds：水平中心，y 从 95% 到 5%，velocity 20000 | 状态仍为 `on`、`p6_settings_tail=P6-SETTINGS-TAIL` 可见、canonical 与上一步不同 |

- 所有目标节点按 inspector id 取，坐标由**当步真实稳定 UITree 的 bounds**
  计算，不写死像素。
- 返回采用 `uitest uiInput keyEvent Back`（任务给出的优先项）；它已在本次
  两次录制中稳定回到 `pages/Index`，并且不依赖 Detail 页布局。`p6_detail_back`
  按钮同样可用，但本批不混用两种返回路径。
- `--steps short` 保留 P7-A 的两帧脚本
  （`builtin:complex-two-step-v1`：`01-home-initial` → 点 `p6_home_tap` →
  `02-home-tap`）；`--steps none` 是单帧 `01-initial`，自 P7-B 起有独立的
  `builtin:complex-capture-only-v1` 身份，**旧的 `none` 证据不能按今天的
  脚本原样复算**（其 `recordScript.path/sha256` 已与当时不同）。三者
  `recordScript.path/sha256` 各自独立。
- `short` 的第 1 步沿用 `HOME_INITIAL`（见 §1.1 第 1 行），因此**严于
  P7-A**：将来首页 `pagePath`/文案一变，`short` 会以
  `record-expect-failed` 结束，而不是安静地产出旧证据。这是有意收紧；
  `short` 第 2 步仍是 `NO_EXPECT`（回放按字节比较该帧），两条合起来才是
  P7-A 的复算语义，`o5record` 的 `short_plan_pins_the_p7a_assertion_combo`
  钉住该组合。
- 任一动作失败仍是 `collect-failed`（exit 1，设备类）。新增的只有
  **步骤断言**失败：`record-expect-failed`（exit 1）——采集成功但树/页面
  与脚本承诺不符，不再继续写一份“看起来成功”的证据。未新增 exit 3/124。
- **DSL 表达力边界（item 183 记录，零行为）**：文件脚本
  （`--steps-file`/`o5-steps.txt`）的 `expect` 只能断 `<id>|<type>|<text>`
  存在，`page` 只能断 `pagePath`；否定和“与上一步相同/不同”都不可表达。
  上表第 6 行的“canonical 与上一步不同”属于**内置脚本**的 `changed`，
  文件语法没有该 token，也不新增。`tools/apps/components/evidence-o5/` 里
  “`cmp_cell_0` 已滚出”“01 与 03 相同”因此是人工核对/设计意图，不是
  文件脚本断言。

### 1.2 滚动为什么要高 velocity

`uitest uiInput swipe <x0> <y0> <x1> <y1> [velocity]` 的第 5 个参数是
**velocity（200..40000）**，不是持续时间。低 velocity 的单次滑动会停在
列表中间，停止位置受 fling/注入时序影响，两次录制能差几十像素；canonical
只含可见节点的 `id|type|text`（不含 bounds），看不出这个差异，但帧字节
不同。P7-B 用 velocity 20000 把列表一次性甩到滚动钳位（底部），停止位置
由内容高度决定，因而帧、canonical、manifest 都逐字节稳定。P7-A 的两帧
脚本不滚动，不受影响。

### 1.3 输入事件字段（§19 同步）

`input/events.json` 的 `Event` 仍是 `seq/kind/id/x/y/durationMs/step/canonSha256`，
P7-B 为 swipe 增加两个字段：

| kind | x,y | 额外字段 | durationMs |
|---|---|---|---|
| `click` | 点击点 | 无 | 0 |
| `key` | 0,0（`id` 是键名，如 `Back`） | 无 | 0 |
| `swipe` | 起点 | `x2`,`y2`（终点）、`velocity`（200..=40000） | 0（uitest 没有 duration 参数） |

回放解析强制：swipe 必须同时有 `x2/y2/velocity` 且 velocity 在范围内；
click/key 不得携带它们。旧 fixture（只有 click）字节不变。

### 1.4 两遍录制 / 回放结果

2026-12-24 在 phone7 上同一环境录 `run3`/`run4`（HAP 在 app 内
`.work/dist` 重新签名，gitignored；sha256 见当趟 `WORK/build.log`，
不入库），然后**停模拟器**做两次主机回放：

- manifest、6 张帧、6 份 canonical、`input/events.json`：**当次观测**两遍
  录制逐字节一致（`cmp_rc=0`）；
- 两次回放输出树逐字节一致，回放 PNG 与录制帧逐字节相同；
- 日志、原始 UITree（含易变 window id）、`record-info.json` 属豁免项，
  仍列出两侧 sha。

完整 sha/cmp 见
[tools/apps/complex/evidence-o5/comparison.txt](../tools/apps/complex/evidence-o5/comparison.txt)。

### 1.5 确定性口径：record→replay，不是重跑模拟器

- O5 的逐字节保证是 **record→replay**：同一份录制产物在主机 `replay` 时
  逐字节复现（manifest、帧、canonical UITree、`input/events.json` 的 sha
  逐项校验，回放的 `report_sha256` 亦然）；`p7a-replay.sh` 硬门禁看守
  这条。
- 它**不**保证重跑模拟器得到逐字节相同的截图：真实 ACE 渲染受时序/
  抗锯齿/状态栏时钟影响，跨趟截图可能不同。§1.4/§2.2 的“两遍录制逐字节
  一致”是 **2026-12-24 在 phone7 参考环境上的当次观测**，不是判据，也不
  是对将来重跑的承诺。
- `P5D3E-REAL-OK runs=2` 打印的两个 `screenshot_sha_runN` 同样只是**某次
  观测值**：`tests/integration/p5d3e-real.sh` 只逐文件校验 json 里的 sha
  与文件一致（180-181），末尾只是取值打印（199-222），不跨趟比较两图。
  既有口径相同：截图含状态栏时钟，两次运行 SHA 可能不同
  （`docs/P5-SUMMARY.md:248`、`docs/O4-EMULATOR.md:465`）。

---

## 2. ACE vs D1 保真度对照（②）

### 2.1 可行性核查结论

**host 引擎不能渲染 complex 既有页面。** D1 facade 只实现 `ViewPU`、
`Column`、`Text`；complex 的 app abc 实际加载 21 个全局，其中 17 个未实现
（旧文写 18，误含运行时自带的 `Reflect`；三 app 并集缺失 22，见
[P8-FACADE-GAP.md](P8-FACADE-GAP.md) §3）。17 个是
`ViewStackProcessor`、`List`、`ListItem`、`ForEach`、`Button`、`Row`、
`Image`、`Toggle`、`ObservedProperty*PU`、`SubscriberManager`、
`registerNamedRoute`、`FontWeight`、`HorizontalAlign`、`ToggleType`、
`ImageFit`、`setTimeout`。`router`/`hilog`/`$r` 资源/ability 生命周期也
不在 facade 表面。任何一页都会在画帧前以 `ReferenceError` 失败
（`arkui-page-failed`，exit 2）。逐项差距表、`ark_disasm` 统计与复现命令见
[tools/apps/complex/evidence-o5/fidelity/capability-gap.md](../tools/apps/complex/evidence-o5/fidelity/capability-gap.md)。

因此本批采用任务允许的替代：在 `tools/apps/complex` 新增**仅用
Column/Text** 的极简页面（真 ACE 侧 `entry/src/main/ets/pages/Fidelity.ets`
+ `FidelityAbility`；D1 侧 `fidelity/page.js`），两侧是同一页面的两种表示。
既有首页/详情/设置页**未改动**，默认启动仍是 `EntryAbility`。

### 2.2 采集与对齐

| 侧 | 生成方式 | 结果 |
|---|---|---|
| 真 ACE | `record --steps none --ability FidelityAbility`（phone7，同一启动姿势） | 418×920 归一化应用窗口帧，D1 PNG 剖面；**当次观测**两遍录制字节一致（见 §1.5 口径） |
| D1 | `evidence-o5/d1_frame.sh --size 418x920`：`HAPSIM_PAGE_SOURCE=fidelity/page.js` 构建 abc → `hapsim run --with-arkui --frame-out` conf → host engine | 418×920 PNG；两次运行字节一致 |

对齐方式：两侧都取**同一个归一化应用窗口**（record 的 `crop`+最近邻缩放
产物 418×920）；D1 按最终帧尺寸渲染。页面尺寸、`crop`、帧 sha 均在
manifest/报告中。**没有**为对齐而裁剪 D1 或伪造状态栏。

Fidelity 页的 5 个 `Text` 都带 `fid_*` inspector id（`D1` 侧不参与
canonical，`fidelity/page.js` 不变），所以录制侧 canonical 非空、首轮两次
dump 的比对**从此有判别力**（此前 canon 恒空，任意两棵树都判等）。这不是
“等待”：`dump_stable_tree` 每轮两次 dump 后立即比对，`treePolls=2` 恰是
首轮即收敛、零额外等待；且该计数只进不入库的 `record-info.json`，仓库内
读者无法复核它。`repro.sh --fidelity` 另断言
`logs/0001-01-initial.hilog.txt` 含 `HAPSIM_P6_FIDELITY_LOADED`，排除
“两遍一致地拍到 start window”的情况；若重跑只改变 `ace/manifest.json`
与 HAP sha（canon 由空变非空），而 `report.json` 逐字节不变，就说明帧本身
仍是同一布局。

### 2.3 工具：`tools/o5/compare_frames.py`

```bash
python3 -I tools/o5/compare_frames.py \
  --ace <ace-frame-dir> --d1 <d1-frame-dir> --out <report-dir> [--json] \
  [--pixel-threshold 8] [--rate-threshold 1.0] [--note TEXT] \
  [--ace-label TEXT] [--d1-label TEXT]
```

- 逐帧配对：两目录内 `*.png`/`*.pam` 按文件名排序一一配对；数量不等即
  拒绝（exit 2）。
- 指标（分母口径写死并有文档）：
  - **公共区域**：`min(w)×min(h)` 的交集；`diff / (min(w)*min(h))`。
  - **整图**：`max(w)×max(h)` 画布；公共区域差异 + 只在单侧存在的位置
    都算差异；`diff / (max(w)*max(h))`。
  - **exact**：任一通道不同；**significant**：最大通道差 >
    `--pixel-threshold`（默认 8）。
- 输出 `report.json`、`report.md`、`diff/NNNN-*.png`（红=显著差异（两侧
  都有且任一通道差 > 阈值）、黄=非零但亚阈值的差异（始终画出）、橙=仅
  单侧、灰=一致、深灰=公共区域外）。
- 安全：输入是不可信数据；拒绝符号链接/非普通文件/超过 D1 上限的帧
  （整文件 2 MiB、每边 4096、总像素 2,097,152），PNG 只接受 8-bit
  RGB/RGBA、非交错、filter 0–4，IDAT 有界解压；PAM 只接受 `P7` 头、
  8-bit RGB/RGBA（MAXVAL 255）。只解码，不执行输入内容。输出目录拒绝
  符号链接，文件 0600。
- **不是门禁**：不接 `run-all`、不参与可安装性判定。差异率是保真度
  量化，D1 与 ACE 的字体/布局本就不同，非零差异是预期。
- **人工门**：`tools/o5/self-test.sh` 覆盖同帧 0%、fixture `0001` vs
  `0002` = 194 px（显著 190）、超限画布（两个各自合法的输入合成
  4096×4096）exit 2、符号链接输入 exit 2。它**不进 `run-all`**，改工具后
  手动跑；工具本身的正确性由这道人工门看守。

### 2.4 本次数字

同一 Fidelity 页、同一 418×920 帧（`report.md` 见
`tools/apps/complex/evidence-o5/fidelity/`）：

| 口径 | 差异像素 | 差异率 | 显著差异 |
|---|---:|---:|---:|
| 公共区域 418×920 | 22,099 | 5.75% | 21,967（5.71%） |
| 整图 418×920 | 22,099 | 5.75% | — |

两侧同尺寸，两个口径因此重合。主要来源：ACE 顶部被遮罩的状态栏条带、
ACE Column 默认居中且内容从状态栏下方开始、系统字体 vs 8×8 位图字体
（D1 字形行序实测与 ACE 相反）、无测量/换行。

---

## 3. 无人值守 record（③，2026-12-24）

`hapsim record --via-emulator --unattended` 一条命令完成：环境探测（必要时
`tools/emulator/start.sh` 起模拟器）→ 安装 → 按脚本录制/采证 → manifest →
自检回放 → 按反序卸载本次命令成功安装的前缀 → 一次 `bm dump -n <bundle>` 证明不在
（写 `emulator/uninstall.json`）→ 仅当本次启动了模拟器时 `stop.sh`。

```text
环境探测 ──缺前置──> HAPSIM-O5-SKIPPED reason=<...>  (exit 2 / ALLOW=1 时 0)
   │齐
   ├─ hdc 已有唯一 target ───────────────────────────────┐
   └─ 无 target -> tools/emulator/start.sh -> 等 target ─┤
                                                          ▼
                     install -> record(script) -> manifest -> replay 自检
                                                          ▼
           uninstall 反序 -> bm dump -n 复查 -> emulator/uninstall.json
                                                          ▼
                本次启动过？-> stop.sh（失败只 HAPSIM-RECORD-WARN）
                                                          ▼
                                                HAPSIM-RECORD-DONE
```

- **不改变手动 record**：不带 `--unattended` 时行为逐字节不变（要求已有
  设备、不自动起停、不自动卸载）。
- **schema 一致**：无人值守复用同一个 `record_inner`；manifest、
  `record-info.json`、`input/events.json` 与手动 record 逐字段一致。
  `uninstall.json` 是额外证据：录制后先做一次自检回放；**卸载成功路径**在
  写入并刷新 `SHA256SUMS` 后再做第二次（两次 replay report sha 相同）。
  清理失败路径在报告 `uninstall-failed` 前已返回，那棵树只有第一次回放。
- **缺环境显式跳过**：无显示 / 无可读 `/dev/kvm` / 缺工具 / 缺实例 /
  缺 start.sh 时只在 stderr 打印单行
  `HAPSIM-O5-SKIPPED reason=<missing-display|missing-kvm|missing-tools|missing-instance|missing-emulator>`
  并 exit 2；仅 `HAPSIM_ALLOW_EMU_SKIP=1` 时 exit 0（与 `p5d3e-real` 同一
  开关）。stdout 仍输出一份 `hapsim-o5-record` JSON（`skipped=true`、
  `skipReason`、`exitCode`）。两种情况都不打印 `HAPSIM-RECORD-DONE` 或任何
  OK 事件，也不创建输出目录。该 2/0 由
  `tests/integration/p7b-unattended.sh` 看守。
- **启动失败**：spawn 成功之后一律先尽力 `stop.sh`，**唯一例外是 exit 4**
  （已运行：按成功继续但**不接管停止**）。判据是“本次 run 可能留下实例”，
  不是 `start.sh` 的退出码白名单：超时/信号不带退出码，`--emulator-start`
  也允许替换脚本。`start.sh` 退出 5/6/7（已拉起后失败）、超时、信号终止，
  以及 2/3（拉起前/时；真 `stop.sh` 无实例时 exit 0，是无害 no-op）都 →
  `emulator-start-failed` exit 2（detail 带 `rc=N`/`timed out`/`rc=?`）；
  stop 失败在失败路径只发 STOP failed 事件 + `HAPSIM-RECORD-WARN`，不改
  结果（start.sh 自己在 exit 5/7 前也调 stop.sh，Rust 侧再停一次幂等）。
  **成功支（exit 0）的看守**：函数在等待 target **之前** `armed`，target
  永不出现时随 `?` 返回的 Drop 仍 stop 一次
  （`start_success_without_a_target_stops_what_it_started`，把该行
  `armed` 改 `disarmed` 即红）；正常返回 `(device, guard)` 后
  `drop(guard)` 恰好 stop 一次
  （`start_success_returns_an_armed_guard`，删掉 `Drop` 的 `stop_now()`
  即红）。两格各自单格红，不靠别的格连带。因此“启动的实例在成功或失败后
  都停”在新判据下成立。
- **停止三态与事件（PM D8）**：`guard.stop_now()` 每次打印一行
  `HAPSIM-O5-EMULATOR-STOP`：成功为 `ok detail=stopped|not-running`；失败为
  `failed state=<rc|signalled|timed-out|spawn-error> rc=<N|-> detail=<...>`
  （detail 为 `stop.sh_rc=N`、`stop.sh_signalled`、`timed_out`、
  `cannot_execute_…`，经消毒谓词，单 token）。失败时另发既有的
  `HAPSIM-RECORD-WARN reason=emulator-stop-failed`，但它**不是唯一痕迹**。
  录制**成功**路径上停止失败/被打断：先把 `emulator/uninstall.json`（含
  `stop` 对象）落盘并刷新 `SHA256SUMS`，再以新 reason
  `emulator-stop-failed` exit 1 结束；两者同时出现时先报
  `uninstall-failed`。录制**失败**路径（已有非 0 主 reason）仍只
  WARN/事件、不覆盖主错误码；那条路径的输出树按设计已被 OutCleanup 删除，
  所以持久证据就是 STOP failed 事件行（不伪造 uninstall.json）。
  `not-running` 保持成功但 detail 明示。看守：
  `a_failed_stop_prints_its_own_event_line_and_a_warn`、
  `a_failed_recording_keeps_the_failed_stop_event_and_its_own_reason`、
  `a_stop_failure_after_a_recording_persists_evidence_then_fails`。
- **停止预算独立于 `--timeout`（PM D7）**：`stop_budget()` 读与 `stop.sh`
  同源的 `O4_STOP_TIMEOUT`（秒，默认 60）+ 30 s margin（覆盖 `Emulator
  -stop` 等待、TERM 5 s、KILL 1 s）；`EmulatorGuard`/`stop_now` 全用它。
  `--timeout` 只有一条含义：每条 hdc 设备命令上限（含就绪轮询里每次探测的
  那一条调用）；**不约束停止链**。`start.sh` 单次尝试用
  `default_start_timeout()`（`ready_ms + 120 s`），就绪窗口是 `ready_ms`
  （默认 15 s），与 `--timeout` 无关。看守：
  `timeout_does_not_bound_the_stop_chain`（request `--timeout 2` +
  `stop.sh` sleep 8 + start exit 7 → stop 正常完成、事件 ok、无 WARN、
  总耗 < 预算）；把 `stop_budget()` 改回 `command_timeout()` 即红。
- **停止链路定位**：模拟器是 start.sh `nohup timeout -k 10 … &` 的孙进程，
  `stop.sh` 按 `emulator/Emulator -start <instance>` pgrep 定位。默认
  `$O4_CLT_ROOT/bin/Emulator` 是 **272 B 的 bash wrapper**，`exec` 到
  `emulator/Emulator`（同一 pid、argv[0] 变实际路径），所以默认安装
  **pgrep 可命中**；只有自定义 `--emulator-start`/`O4_EMULATOR` 的路径不含
  `emulator/Emulator`（或运行时隐藏 cmdline）时才回退到 pidfile。
  **两条路径都只对 argv 匹配的实例生效**：pidfile 自报 instance/O4_WORK，且
  `/proc/<pid>/cmdline` 的 token 同时含 `-start <instance>` 与
  `-instancePath <O4_WORK>/deployed`（`-start` 与实例名是两个独立 argv 元素，
  整串 token 匹配）。无关存活 pid、已死/非数字 pid、跨 work/实例的 pidfile、
  以及不可读 `/proc/<pid>/cmdline`（hidepid/非 Linux）一律 not-running：清
  stale、绝不发信号。`start.sh` 写前删旧文件，exit 6 清理，exit 5/7 仅在
  `stop.sh` 成功后清理；**被 TERM 等信号杀掉时保留 pidfile**，供 recorder 的
  armed guard 随后 `stop.sh` 找到包装器。看守：
  `tests/integration/p7b-stop-identity.sh`（宿主-only，无模拟器/KVM/网络）。
- **卸载证明**：只卸载本次命令成功执行 `install` 的前缀（`install -r`
  无法区分预装副本，需干净基线，见 `P6-MULTI-MODULE.md` §6.2）。
  `bm dump -n <bundle>` 只有探测成功（`ok` 且未超时）**且**命中已登记的
  not-found 文案（`error: failed to get information…`，按原始合并输出判定，
  不按 240 字符的 `probeSummary`）才算 `absent=true`；rc≠0、信号终止、超时、
  空输出、离线/`connect-key` 文案（rc 也为 0）都算失败，`uninstall.json`
  会记录 `probeRc`（信号终止为 `null`）/`probeVerdict`/`probeSummary`，
  成功路径另有 `stop` 对象 `{state, rc, detail}`；`HAPSIM-O5-UNINSTALL`
  事件行带 `probeRc=<N|null>`，与 json 一致。逐包失败 detail 区分「命令没
  跑起来」（spawn，`could not start`）与「输出不符」
  （`did not report success`），不共用一个句子（
  `uninstall_probe_distinguishes_spawn_failure_from_output_mismatch`）。
  判据**故意窄于**“输出不含 bundle 名”：空输出、`{"hapModuleInfos":[]}`、
  `[Empty]`、以及任何未登记的 error 文案都记 `unproven` 并按
  `uninstall-failed` 失败。这是在“已卸报成失败”与“未卸报成已卸”之间故意
  选前者；设备若真的用这些形状回“包不在”，正确做法是把该形状登记进
  `BM_DUMP_NOT_FOUND`（随真机观测增补），而不是放宽判据。卸载或复查失败 →
  `uninstall-failed` exit 1；**录制已写出时（失败清理同样）先落盘
  `emulator/uninstall.json` 并刷新 `SHA256SUMS`**，再保留输出、报告路径
  （“录制已出、清理失败”）。若录制本身失败，既有 all-or-nothing Drop 会
  删除输出目录，因此没有 `uninstall.json`；卸载仍会执行并打
  `HAPSIM-O5-UNINSTALL` 事件，最后以原录制 reason 失败。
- **超时**：`--timeout` 只有一条含义——每条 hdc 设备命令上限（含就绪轮询里
  每次探测那一条调用）；**停止链不读它**（独立 `stop_budget()`，见上
  D7）。其他预算各有来源：`start.sh` 单次尝试 = `ready_ms + 120 s`；就绪
  窗口 = `ready_ms`（默认 15 s）；停止 = `O4_STOP_TIMEOUT + 30 s`。
  `--max-runtime SEC`（默认
  900）是整轮上限，超时为 `record-timeout` exit 1（不用 124/3）。检查只在
  `record_inner` 的阶段/步骤边界，已在飞行中的 hdc 命令仍由自己的
  timeout 约束；它不是墙钟硬上限——`finish_recording` 的停止链最长还可
  再超出 `stop_budget()`（默认 90 s）。信号/提前返回的清理是 Drop 级，
  SIGKILL/断电不做。
- **D2 读线程边界（已知边界登记）**：子进程 stdout/stderr 的 reader 在
  直接子进程退出后最多再等 `READER_GRACE`（500 ms），避免孙进程/自定义
  start.sh 泄漏的 pipe writer 卡住调用方。只依赖 rc/timed_out 的调用可以
  直接使用；文本消费点分两类。① 需要**正向 marker** 的：install/uninstall/
  launch/screenshot/dumpLayout 截断即失败；就绪探针缺 JSON 即“未就绪”；
  `bm dump` 需要登记的 not-found 原文，截断即 `unproven`。`stop_detail`
  只用文本区分两个**成功**子类，丢失 `is not running` 尾行会把
  `not-running` 标成 `stopped`；失败与否由 rc/timed_out/spawn 判定，绝不
  由文本判定，因此不会把失败谎报成成功（该子类仍是残余边界）。
  ② 把文本**解析成计数/选择**的：`hdc list targets` 截断可静默改变选择。
  无人值守前奏因此采样两次（`probe_targets_twice`，两次 `run_command` 之间
  固定等 `TARGET_PROBE_SETTLE`=500 ms，与 reader 宽限同量级；只等一次、
  不轮询）：两次都必须非空且列表相同才继续——无 `--device-id` 时还要求
  两次都是同一唯一 target；显式 `--device-id` 时该 id 必须在两次列表里
  各**恰好出现一次**（`filter(...).count()==1`，两次都成立），列表可多于
  一台（用户选择，不算猜）。这次复查批准的 id 是本次运行**唯一**的设备
  选择点：`record_inner` 直接使用它，不再自行 `hdc list targets`（只有
  手动录制、无 `--unattended` 时才由 `record_inner` 自选一次）。安装、
  启动、截图、卸载与 `bm dump` 探查全部读同一个 id，每条后续 hdc 命令都
  以 `-t <id>` 开头，不回落默认设备。`2→1` 被复查拦下并按
  `device-ambiguous` exit 2 fail-closed，detail 带前后两次的 target 列表
  （如 `(127.0.0.1:5555 -> 127.0.0.1:5557)`，不再只报长度）；一次为空
  一次非空、或两次不同，同样 fail-closed 且不 install；只有两次都为空才走“再拉实例”分支
  （`1→0` 若两次同形截断仍会多拉一次，由 start 后的 target 等待兜底）。
  复查只能看见两次输出**不同**的截断，两次同形截断仍可能漏过；真 hdc
  时序未测，登记为已知边界。正向看守：读线程
  `a_late_grandchild_line_survives_the_bounded_reader_grace`（150 ms 后写
  `late-line`，500 ms 内返回且行完整；`READER_GRACE=1ms` 即红）；两次采样
  由 `a_stable_unique_target_proceeds_to_install_once`、
  `a_target_list_that_changes_between_probes_fails_closed_before_install`、
  `an_empty_first_probe_and_a_target_second_probe_fails_closed_without_starting`、
  `two_empty_probes_still_start_the_emulator`；
  `an_explicit_device_id_in_an_identical_multi_target_list_proceeds`（多台 +
  id 各一次的正格）、
  `a_duplicate_device_id_in_both_probes_fails_closed_before_install`（重复
  id 反例）、
  `every_hdc_command_after_target_selection_carries_the_chosen_id`（选定后
  全部 `-t <id>` 的 argv 看守）、
  `unattended_inner_installs_and_cleans_up_on_the_approved_target_only`
  （item 180：直接驱动 `unattended_inner`，钉住“复查批准 == 安装 == 清理”；
  假 hdc 从第三次 `list targets` 起改答另一个 id，`record_inner` 一旦二次
  探测/换设备即红）、
  `unattended_inner_fails_closed_when_the_two_probes_name_different_targets`
  （item 180 S2：两次探测各答一台不同设备，必须 `device-ambiguous` exit 2、
  恰两条 `list targets` 且零 install；探测退回单次即红）看守。
- **D9 ETXTBSY 有界重试**：`spawn` 只对 `Text file busy` 重试，最多 40 次、
  间隔 5 ms（等待合计 ≤200 ms，另加命令自身耗时）；耗尽返回最后一次
  原始 `spawn_error`（不吞错、不改 rc）。机制：fake 脚本 write→chmod→
  rename 与并发 fork 的窗口——另一个线程 fork 出的子进程在 exec 前继承了
  脚本的写描述符，exec 目标因此短暂 ETXTBSY（测试夹具的 rename 已把可见
  文件与写入解耦，但仍可能撞上）。本机实测复现率约 **0.8%**（约 250–300
  次运行 2 次），此前只覆盖 start 链的 only-test 重试；本批提升为
  `emulator::spawn_retrying_text_busy` 共享 helper，start/stop 与
  probe/hdc 链（`hdc list targets`、`bm uninstall`、`bm dump` 等）共用。
  看守：`text_busy_retry_is_bounded_and_returns_the_last_error`。
  **残余**：该用例只守 helper 自身的重试循环；`spawn`/`run_command` 是否
  真的接到 `spawn_retrying_text_busy` 没有接线看守，拆掉接线不会被现有
  用例发现（item 178 裁定只登记、不加用例）。
- **测试样本**：`tools/apps/multi-module/dist/o5-steps.txt`（非 complex app，
  自动发现）；真实一次无人值守的事件与卸载证明见
  [tools/apps/complex/evidence-o5/unattended.txt](../tools/apps/complex/evidence-o5/unattended.txt)。

## 4. 证据与门禁

取证目录：[tools/apps/complex/evidence-o5/](../tools/apps/complex/evidence-o5/)
（入库：`README.md`、`comparison.txt`、`repro.sh`、`d1_frame.sh`、
`unattended.txt`、`fidelity/{report.json,report.md,sha256sums.txt,capability-gap.md}`；不入库：
两侧大帧、差异 PNG、录制/回放树——sha 与复现命令见 `sha256sums.txt` 和
README §4）。

门禁不变：offline `cargo test`、p6d/p6e/p6h/p7a、p7b-stop-identity、shims、
engine selftest、全量 `run-all` rc=0；`evidence/p6k` 不改写；差分脚本与对比工具都**不进**
`run-all`。`p7a-replay.sh` 继续回放已入库的两帧 fixture（`--steps short`
语义），本批不新增 fixture。

**已知环境边界（不是产品回归）**：全量 `run-all` 的真模拟器软门曾观测到
模拟器已起、但 `hdc` 没有 connected target——`p5d3e-real.sh`/无人值守
record 停在 target 复查或 `missing-emulator` 分支。这是模拟器/`hdc` 的
环境状态，不是本产品的行为回归；换一次真机/模拟器会话即可复现绿。
