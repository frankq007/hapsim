# P7-A（O5 第一段）设计：真 ACE 录制 + 主机确定性回放

状态：**已批准并开始实现（2026-12-24 PM 批准，10 条默认值全部采纳，两处修正见
§4.2/§4.3/§9 Q7 与 §2/§4.4）**。owner 2026-12-24 裁决做 O5；本文件覆盖
第一段（录制 + 回放契约与验收方案），竖切在 P7-A item 执行。

本文引用现有行为只做**只读核对**：契约以 [DESIGN.md](../DESIGN.md) 为准，
能力边界以 [README.md](../README.md) 为准，模拟器证据见
[O4-EMULATOR.md](O4-EMULATOR.md)。**本文不新增已定契约**；第 4 节的
CLI/事件/退出码已按 2026-12-24 PM 裁决修正（exit 3 不复用；回放帧
D1 兼容），第 9 节记录拍板结果。

---

## 0. 一句话方案与定位

在真实 HarmonyOS 模拟器上用真 ACE 跑一次真实应用（先 `tools/apps/complex`），
把每一步的**归一化帧、UITree、输入事件、日志**和环境身份写成一份可入库、
可校验的**录制 fixture**；随后在**主机上不启模拟器、不依赖 p06/sysroot**
地按 fixture 确定性重建这些产物并逐个校验 sha。目标是让“真实渲染”变成
可复现、可在 CI 校验的证据。

诚实边界（必须写在产品文案里）：**“真”发生在录制时**。回放证明的是
fixture 的完整性与材料化的确定性，不是 hapsim 自己在进程内重跑了 ACE。
`appStarted=false` 不变；主 sysroot 硬门禁不变；模拟器依赖不进硬门禁。

---

## 1. 录制内容

录制是一个**独立产物目录**，与现有 `--via-emulator` 的一次性证据互补，
不替换它。现有产品证据仍是
`<instance>/evidence/{screenshot.png,uitree.json,hilog.txt}`（0600，目录
0700，`O_EXCL`、all-or-nothing，见 DESIGN §19 与 O4-EMULATOR §7.5）。
录制在它之上按“步骤”采集更多样本，并新增 manifest。

### 1.1 (a) 帧序列

| 项 | 设计 | 理由 |
|---|---|---|
| 采集 | 复用现有 `snapshot_display -i <id> -f <guest> -t png`（`tools/emulator/screenshot.sh`）经 `hdc file recv` 取回；按步骤边界各采一帧 | 与 O4 已验证路径一致，不引入新采集器 |
| 归一化 | 解码 guest PNG → 裁到**应用窗口区域**（由该步 UITree 根节点 `bounds` 得出）→ 按固定遮罩列表打码易变区域 → 以 **D1 帧 sink 的 PNG 剖面**重编码 | 见 §3；只有归一化后两遍录制才可能逐字节一致 |
| 文件 | `frames/<seq4>-<step>.png`，`<seq4>` 从 `0001` 起、与 manifest 顺序一致 | 顺序可从文件名复核 |
| 回放格式 | 回放重建的帧**必须与 D1 帧 sink 同格式同命名**（RGBA8/PAM/PNG + `frames/<seq4>-<step>.<ext>`），即使回放不链接 engine 的 C sink | 现有 `png_sample.py`/`sha256sum`/`cmp`/D1 证据检查与视觉检查直接可用 |
| 元数据 | 每帧记 `sha256`（整文件）、`w`/`h`（归一化后）、`crop`（相对设备屏幕的裁切矩形）、`maskRects`（该帧实际应用的遮罩） | 回放校验 `sha256`/`w`/`h`（PNG 尺寸）；`crop`/`maskRects` 是录制来源的审计字段，回放不重做裁切 |
| 帧号/时间戳 | manifest 记 `seq` 与相对时间 `tMs`（相对录制开始，**允许变化，不进逐字节一致要求**） | 时间戳不是证据本体 |
| 兼容 | PNG 剖面固定为：8-bit、colour type 6（RGBA）、非交错、逐行 filter=None、stored deflate（`0x78 0x01`）、只含 IHDR/IDAT/IEND、无附属 chunk | 与 `native/framesink` 的 PNG 输出完全同构（见 `native/framesink/framesink.c` PNG 段），现有 `png_sample.py`/`sha256sum`/`cmp` 可直接读 |

尺寸受 D1 同一组上限约束：每边 `1..=4096`、总像素 `<=2,097,152`、PNG
整文件 `<=2 MiB`（`HAPSIM_FRAME_MAX_PNG_BYTES`，判在最终文件字节）。
complex 的完整设备帧（约 1256×2760）超出该像素上限，因此**裁到应用窗口
区域是硬要求，不是可选优化**。

### 1.2 (b) UITree 快照序列

- 采集机制与现有 `uitest dumpLayout` 完全相同：`dump.sh` 的
  `uitest dumpLayout -p <guest> -b <bundle> -m false` 经 `hdc file recv`
  取回并校验为合法 JSON。录制**不新增**采集语义。
- 与现有证据的关系：现有 `--via-emulator` 在产品路径上只采**一次**
  UITree（采集时刻）。录制在每个步骤边界额外采一份，形成序列；两者
  形状相同，录制序列是“更多采样”，不是不同格式。
- **采样规则**：每个步骤边界采一份（交互前/后各一次由步骤定义决定），
  不做固定频率轮询。
- **去抖/稳定判定**：每次采样后等待至“连续两次 dump 的 canonical 形态
  相等”（canonical 见下）再落盘；上限时间（建议 5 s）内不稳定即以
  `record-unstable` fail-closed，**不记录抖动中的树**。理由：P6-I e2e 已
  证明 UI 刷新与异步（`setTimeout(1000)`）会让相邻 dump 不同。
  **看守缺口**：`record-unstable` 在仓库内没有自动化单测或门禁，只有这份
  常驻的稳定窗口逻辑；只有 UITree 在 5 s 内持续抖动时才进得去这条路径。
  首轮两次 dump 相等即返回，`treePolls=2` 表示零额外等待，不是“等待过”。
- **canonical**：与 `tools/apps/complex/verify_p6.py --canon` 同一口径：
  每节点一行 `id|type|text`，按文档序，**排除 bounds、状态栏文本与时钟**。
  为把该口径做成通用规则，canonical 只收录 `attributes.id` 非空的节点
  （complex 的 `p6_*` 节点恰好就是这一集合，因此与 `verify_p6.py --canon`
  输出一致）；匿名布局节点、状态栏与时钟因此不会进入比对本体。
  原始 JSON 一并保存（审计/调试），canonical 文本单独保存（比对本体）。
- 存储：`uitree/<seq4>-<step>.json`（原始）与 `.canon.txt`（canonical）。
  canonical 记 sha 并进 manifest；原始 dump 含易变窗口 id，manifest 只记
  其路径，sha 可选（见 §1.5），仍由 `SHA256SUMS` 覆盖。

### 1.3 (c) 输入事件序列

- 驱动方式沿用现有 `click.sh`/`uitest uiInput`：坐标必须由**当步真实
  UITree bounds 推导的中心点**得出，绝不硬编码像素。
- 记录字段：`seq`、`kind`（`click|swipe|key`）、目标节点 `id`（若有）、
  绝对设备坐标（click: `x,y`；swipe: `x0,y0,x1,y1`）、`durationMs`、
  相对时间 `tMs`；并附该步 UITree 的 canonical sha，便于把“点了哪里”与
  “当时的树”绑死。
- 存储：`input/events.json`（单一文件，按 `seq` 有序）。
- **确定性取舍**：`tMs` 是允许变化项（§3.1），而 `input/events.json`
  必须两遍逐字节一致（§3.2），所以 `tMs` 不写进 `input/events.json`，
  改记在易变的 `record-info.json`（按事件 `seq` 索引）。`events.json`
  只保留 kind/坐标/时长/顺序/canonical sha 这些确定字段。
- 作用：回放**不注入输入**（主机无 UI）；事件序列是**证据**，让审计者/
  再录制者能用真模拟器复现同一交互链。是否允许回放“假装”消费事件见
  §2；本设计规定回放只校验事件序列的完整性与与步骤的对应关系。

### 1.4 (d) 应用日志片段

- 采集沿用 `hilog -x -T <tag>`（默认 `HAPSIM_O4`，complex 用
  `--hilog-tag HAPSIM_P6`），与产品 `hilog.txt` 同一来源。
- 过滤范围：**仅目标 tag**（不抓全量日志）。
- 截断策略：每步日志设上限（建议单文件 ≤ 4 MiB、≤ 20000 行）；触顶时
  在文件尾写显式标记 `HAPSIM-RECORD-LOG-TRUNCATED`，**不静默丢**。日志
  **不参与逐字节一致**（时序/系统噪声易变），只要求“可解析、可追溯、
  截断可见”。
- 存储：`logs/<seq4>-<step>.hilog.txt`，摘要进 `SHA256SUMS`。
- **实现注记（2026-12-24）**：因为 §1.5 要求 `manifest.json` 两遍逐字节
  一致，而日志恰恰被豁免，manifest 的 `steps[]` **不写入日志路径/sha/
  truncated**（否则日志噪声会污染 manifest 身份）。日志仍完整落盘并由
  `SHA256SUMS` 覆盖；回放把 `logs/` 当作可选审计证据，不因未被 manifest
  引用而报 `asset-extra`。手工构造、确实引用了日志的 fixture 仍会被回放
  逐项校验（附加的合成 fixture `tests/fixtures/o5-synthetic` 即如此）。

### 1.5 (e) 环境 manifest（拆分：稳定身份 + 易变记录）

**关键取舍**：第 3 节要求“manifest 自身”两遍录制逐字节一致，而时间与
设备 id 属于允许变化项。因此把 manifest 拆成两份：

1. `manifest.json`——**确定性身份**，设计目标是两遍逐字节一致（参考
   环境实测；口径见 §3.2 注记，不是跨趟保证）：
   - `schemaVersion`、`kind:"hapsim-o5-recording"`、`bundle/module/ability`；
   - `hap`：`sha256`、`size`。**不存路径**：HAP 源路径是主机局部、易变
     的信息，写进确定性 manifest 会让同一录制在不同检出/构建目录下产生
     不同身份；实现把它放在易变的 `record-info.json`（`hapPath`）；
   - 环境身份：emulator 版本字符串、hdc 版本、uitest 版本、签名工具版本、
     system image `{apiVersion,abi,version,sha256}`、profile 相对路径与 sha。
     profile 路径按**稳定锚点**（检出/包根，来自运行中的可执行文件与
     环境，不用 cwd）归一为相对身份；归一化不了（如仓外绝对路径）时
     `profilePath` 写空串，主机原文只进 `record-info.json`（`profilePath`，
     与 `hapPath` 同处）。**字段可为 `unknown` 或空**：环境探测失败**或
     profile 来源无法归一化**时 record 不会伪造值；
     因此入库 fixture **不能只凭仓库内容独立重建其来源**（见 §6、§9.8）；
   - `recordScript` 相对路径与 sha；
   - `deviceSize`（如 `[1256,2760]`）与 `maskRects`（固定遮罩列表）；
   - `steps[]`：`seq`、`id`、帧路径+sha+w/h/crop+mask、UITree 路径、
     canonical 路径+sha、输入引用。原始 dump 路径进 manifest，但其 sha
     **可选**：真实 dump 含窗口 id（`hashcode`/`hierarchy`/`hostWindowId`
     随启动变化），写入 sha 会破坏 manifest 的逐字节一致；canonical 已
     去掉这些字段，因此 canonical sha 必填。手工 fixture 可带
     `rawSha256`，回放会额外校验它；
   - `inputs`：顶层 `{path, sha256}`，指向 `input/events.json`（回放读取并
     校验该摘要，见 §2）；
   - `limits`：本 fixture 声明的解析上限（见 §5）；
   - `finalState`：最后一步的 canonical sha 与最后一帧 sha。
   - **不含**墙钟时间、原始 device id、主机名、耗时。
   - 序列化用**排序键的 canonical JSON**（项目现有 `json::Json` 是
     `BTreeMap`，天然有序），保证两遍字节一致。
2. `record-info.json`——**易变、仅供审计**，不要求逐字节一致：
   `recordedAt`（ISO-8601）、`durationMs`、`hostname`、
   `deviceIdSha256`（device id 的 SHA-256，**不存原文**）、
   `hapPath`/`profilePath`（主机局部原文）、采集耗时、hilog 原始行数。

`SHA256SUMS` 覆盖两份 manifest 与全部资产；只有 `manifest.json` 进入
“两遍逐字节一致”的验收。

---

## 2. 回放语义

- **不启模拟器**：回放是纯主机路径，不调用 `hdc`/`emulator`/`uitest`，
  不依赖 p06/sysroot/图像包，不加载 engine。
- 输入定位规则：
  - 入口 `hapsim replay --bundle <name> --manifest <file>`；
  - manifest 内所有资产路径**必须相对**于 manifest 所在目录，按“词法
    拼接 + realpath 包含”解析；`--bundle` 必须等于 `manifest.bundle`；
  - 资产只能位于 manifest 目录子树内（逃逸、绝对路径、符号链接、
    反斜杠、盘符、NUL → fail-closed）。
- 校验顺序（任一步失败即停，fail-closed）：
  1. `manifest.json` 自身：存在、可解析、受 §5 上限约束、schema 合法；
  2. 与 `--bundle` 一致；`sha256sums` 若存在则先整体校验：**清单存在时
     必须覆盖 `manifest.json` 自身**（缺该行 → `sha256sums-invalid`，
     exit 2；摘要不符 → `asset-sha-mismatch`，exit 1），并校验它列出的
     每个文件；清单不存在则不做完整性校验，回放只证明 fixture 自洽
     （尺寸/行数/聚合上限始终在读取前判定）；
  3. 逐帧：文件存在且**恰好一次**、`sha256` 等于 manifest、尺寸/上限
     合法、按 D1 PNG 剖面可解码（解压输出不得超声明）；
  4. 逐 UITree：原始 JSON 合法且 sha 匹配；canonical 文件 sha 匹配；
     canonical 文本与“从原始 JSON 现算”的结果**再算一次**并比对；
  5. 顺序：`seq` 必须是 `1..=N` 连续且唯一，输入/帧/树/日志一一对应；
  6. 缺失 → `asset-missing`；多出（frames/ 下有未被引用文件）→
     `asset-extra`；重复/跳号/乱序 → `frame-order`；
  7. 终态：最后一步 canonical sha 与最后一帧 sha 必须等于
     `manifest.finalState`。
- 产出：在 `--out <dir>`（默认 fixture 目录下 `replay/`，已存在则拒绝
  覆盖，除非显式 `--force`）写：
  - `frames/`：按 `--frame-format rgba|pam|png`（默认 `png`）重建，
    文件名/编号与录制完全一致（`<seq4>-<step>.<ext>`）。
    `png` 与录制剖面完全同构，因此**与录制的帧文件逐字节相同**；
    `rgba`/`pam` 用与 D1 sink 相同的头与像素布局（`HAPSIMFRAME 1`
    RGBA8/PAM `RGB_ALPHA`），现有帧工具可直接读。
  - `uitree/`：canonical 文本（原始 JSON 可选复制）；
  - `replay.json`：每步校验结果、输入 sha、输出 sha、`exitCode`、
    失败时 `failureReason`/`failureDetail`（消毒后）；
  - `SHA256SUMS`。
- **D1 兼容是格式兼容，不是链接**：回放产物帧必须与 D1 帧 sink **同格式
  同命名**（RGBA8/PAM/PNG、`frames/<seq4>-<step>.<ext>`、PNG 同一
  stored-deflate 剖面、同一尺寸/像素/2 MiB 上限、整文件 SHA-256 口径），
  这样现有 `png_sample.py`/`sha256sum`/`cmp`/D1 证据检查与视觉检查可以
  直接读回放产物；但回放**不链接、不加载、不依赖** engine 的 C sink
  （`native/framesink`）或 sysroot，回放侧是纯 Rust 数据材料化。

回放**不声明**“重跑了应用”：它只重建并校验录制材料。

---

## 3. 确定性定义

### 3.1 允许变化（不得据此判失败）

- 墙钟时间、帧相对时间 `tMs`、录制耗时、`recordedAt`；
- 原始 device id（只存 `deviceIdSha256`）、主机名；
- 日志内容/行序/时间戳，`hilog -x` 的环快照可能含上一轮残留；
- 设备屏幕状态栏时钟、光标、系统提示条；
- `record-info.json` 整体字节。

### 3.2 必须逐字节一致

| 对象 | 一致性要求 |
|---|---|
| `manifest.json` | 同一环境两遍录制**逐字节相同**（排序键、无时间/设备原文） |
| 归一化帧文件 | 同一环境两遍录制逐字节相同（裁切 + 固定遮罩 + D1 PNG 剖面） |
| 帧像素 | 遮罩/裁切之后逐字节相同；遮罩区域不参与比较 |
| PNG 元数据策略 | 归一化后固定为 D1 剖面、无附属 chunk、无 `tIME`；因此文件字节 = 像素字节 |
| UITree 稳定字段 | canonical `id|type|text` 逐字节相同；bounds/状态栏/时钟排除 |
| 输入事件 | 事件序列（kind/坐标/时长/顺序）逐字节相同（来自固定脚本） |
| 回放产物 | 同一 fixture 两遍回放**逐字节相同**（含 PNG 与输出 sha），与录制帧的 `png` 输出亦逐字节相同 |

> **口径注记（2026-12-25，PM）**：上表“同一环境两遍录制”各行（manifest/
> 归一化帧/帧像素/UITree 稳定字段/输入事件）是**参考环境上的实测性质与
> 人工比较目标**（`repro.sh`，结果见
> [comparison.txt](../tools/apps/complex/evidence-o5/comparison.txt)），
> 不是 `run-all` 的门禁判据，也不是“重跑模拟器逐字节相同”的产品承诺——
> 真实 ACE 截图跨趟受渲染时序/抗锯齿/状态栏时钟影响，可能不同。对外的
> 硬保证是 **record→replay**：同一 fixture 两遍回放逐字节一致，且回放
> PNG 与录制帧逐字节相同（本表“回放产物”行、§3.3 两遍回放）。本文件
> 其余处（§1.1、§1.3、§1.5、§3.3、§4.4、§9 Q2/Q10）把两遍录制写成
> “逐字节一致”的表述同此口径。

### 3.3 两遍录制 / 两遍回放的一致性要求

- **两遍录制**（同环境、同启动姿势）：`manifest.json`、归一化帧、canonical
  UITree、`input/events.json` 逐字节一致；日志与 `record-info.json` 豁免。
- **两遍回放**（同 fixture、同参数）：全部产物逐字节一致（回放是纯函数，
  不应有不确定性）。
- **record 不做第二遍录制**：它在写出 fixture 后跑一次**主机回放自检**
  （`record-selfcheck-failed`，exit 1），能发现“写出的东西自己都回放
  不了”，但发现不了“两遍录制不一致”。两遍一致性由仓库外的
  `repro.sh` 人工比较（`cmp`/`diff`；见证据目录），绝不“选一份入库”；
  它不是 record 的内置能力。

### 3.4 已知不可复现风险与对策

| 风险 | 现象 | 对策 |
|---|---|---|
| 状态栏时钟/电量 | 截图左上/右上像素每帧变化 | manifest 固定 `maskRects`（状态栏条带），并裁到应用窗口；遮罩区域不比较 |
| 字体/抗锯齿渲染 | 不同驱动/GPU 后端像素不同 | 固定参考环境（phone7 + llvmpipe + 固定 image sha），录制与验收文档钉版本；跨环境变化视为**需重录**，不跨环境比较 |
| 动画/异步时序 | 点击后中间帧不稳定 | 只录**稳定帧**：等待 canonical 连续两次相等再采样；不录动画中间态 |
| 启动姿势 | 冷/热启动窗口堆叠不同 | 固定 `aa force-stop` → `aa start` → settle → 就绪轮询（沿用 DESIGN §19 契约） |
| 光标/焦点框 | 闪烁 | 归入固定遮罩或裁切；不点击后立即采样（等稳定） |
| 日志环残留 | run2 含 run1 行 | 日志不参与一致；证据标注为环快照 |

---

## 4. 契约（2026-12-24 PM 批准；两处修正见 4.2/4.3 与 §9 Q7）

### 4.1 CLI 形态

```text
hapsim record --via-emulator --out <dir> [--bundle <name>] [--hap <file>]...
             [--hdc <path>] [--device-id <id>] [--hilog-tag <tag>]
             [--profile <file>] [--steps default|short|none] [--ability <name>]
             [--json]
hapsim replay --bundle <name> --manifest <file> [--out <dir>]
             [--frame-format rgba|pam|png] [--force] [--json]
```

> P7-B（2026-12-24）把默认脚本升级为六步链，并保留 P7-A 两帧脚本为
> `--steps short`；`--ability` 只用于 P7-B 保真度对照。契约细节见
> [P7-B-NOTES.md](P7-B-NOTES.md)。

- `record` 只在 `--via-emulator` 下存在（录制必须先有真设备）；同一
  device 串行，沿用固定 guest 临时路径与现有安全不变式。
- `record` 的 `--out` 必须是**新目录**（`O_EXCL`/已存在即拒绝），目录
  0700、文件 0600，不覆盖已有证据。
- `replay` 不需要 `--via-emulator`，不需要 HAP；`--manifest` 是唯一输入
  入口，`--bundle` 只做一致性绑定。
- 两个子命令的 `--json` 语义沿用现有：无 `--json` 时事件在 stderr、
  结构化文档在 stdout（record/replay 各自一个 `schemaVersion:1` 文档）。

### 4.2 事件 token

录制（stderr）：

```text
HAPSIM-RECORD-START bundle= out= hap_sha256= device_sha256=
HAPSIM-RECORD-STEP seq=1 id=01-home-initial frame=1 w=320 h=240 sha256=<hex> ui_sha256=<hex>
HAPSIM-RECORD-INPUT seq=2 kind=click id=p6_home_tap x=628 y=885 duration_ms=0
HAPSIM-RECORD-LOG seq=1 lines=42 truncated=0
HAPSIM-RECORD-DONE steps=2 frames=2 out= manifest_sha256=<hex>
HAPSIM-RECORD-FAIL reason=<token> detail=<sanitized>
```

回放（stderr）：

```text
HAPSIM-REPLAY-START bundle= manifest= manifest_sha256=<hex>
HAPSIM-REPLAY-FRAME seq=1 sha256=<hex> ok
HAPSIM-REPLAY-UITREE seq=1 canon_sha256=<hex> ok
HAPSIM-REPLAY-DONE steps=2 frames=2 out= report_sha256=<hex>
HAPSIM-REPLAY-FAIL reason=<token> detail=<sanitized>
```

失败 reason（已接入 DESIGN §7.13/§19 表；下表为现状）：

| 侧 | reason | 含义 |
|---|---|---|
| record | `hdc-missing` / `emulator-not-running` / `device-ambiguous` | 沿用 §19 |
| record | `install-failed` / `launch-failed` / `collect-failed` / `evidence-dir-invalid` / `config` | 沿用 §19 |
| record | `record-out-exists` | 输出目录已存在（不覆盖；stat 本身失败归 `config`） |
| record | `record-unstable` | 稳定窗口内 UITree 不收敛 |
| record | `record-selfcheck-failed` | 录制后主机回放自检失败（不做第二遍录制） |
| record | `record-frame-too-large` | 帧无法压进 D1 上限 |
| record | `record-app-not-allowed` | 不在允许录制的 app 白名单 |
| replay | `manifest-missing` / `manifest-invalid` | 缺失 / JSON/schema/上限失败 |
| replay | `bundle-mismatch` | `--bundle` 与 manifest 不符 |
| replay | `asset-missing` / `asset-extra` | 缺失 / 多出未被引用资产 |
| replay | `asset-unsafe-path` | 绝对/`..`/符号链接/反斜杠/盘符/NUL |
| replay | `asset-sha-mismatch` / `sha256sums-invalid` | `SHA256SUMS` 摘要不符 / 清单非法（含「清单存在但未列 `manifest.json`」，exit 2） |
| replay | `sha256sums-too-large` / `asset-too-large` | 清单超限 / 未声明资产超限；读前拒 |
| replay | `frame-sha-mismatch` / `uitree-sha-mismatch` / `canon-mismatch` | 校验失败 |
| replay | `frame-order` | 重复/跳号/乱序 |
| replay | `frame-size-invalid` / `frame-decode-failed` | 尺寸超限 / PNG 解码失败或超声明 |
| replay | `out-exists` / `write-failed` | 输出已存在（无 `--force`）/ 写失败 |

事件值沿用现有消毒谓词（安全集外替换 `_`、截到 64 UTF-16 code unit），
hostile 路径/详情不得注入空格或第二行。

### 4.3 退出码

| 码 | 语义 |
|---:|---|
| 0 | 成功（record 完整写出并自校验；replay 全部校验通过） |
| 1 | **校验/一致性失败**：sha/顺序/终态不一致（内容问题，输入本身可信）；record 的录制后回放自检失败、设备采集失败也是 1 |
| 2 | **用法与不可信输入/配置/环境**：坏 manifest、schema/上限、逃逸路径、bundle 不符、输出已存在、参数错误；record 的配置/环境类失败（缺 hdc/emulator/uitest 等）也归 2 |

**record/replay 不使用 124**：record 的 `--timeout` 是**逐条设备命令**的
超时（不是整体 deadline），超时按现有分类归 1 或 2；replay 是纯主机
材料化，没有超时退出码。

> **exit 3 不复用（PM 2026-12-24 裁决）**：退出码 3 在引擎契约里专指
> 「ArkTS 运行时初始化失败（panda::JSNApi）」（§7.13），record/replay
> 一律不使用 3。原先“3 = 缺依赖”的提案作废：record 的缺 hdc/emulator/
> uitest 属于**配置/环境**，与 §19 的 `config` 一致归 **2**；校验/一致性
> 失败归 **1**。这样三档语义与 §19 完全同构，且不会把“缺依赖”误报成
> ArkTS 运行时失败。

> 与 §19 的关系：`--via-emulator` 现有的 1(设备/安装/启动/采集) 与
> 2(配置/环境/hdc 缺失) 不变；record 沿用同一映射（设备类 1、配置/环境
> 2），replay 的校验不一致为 1、不可信输入/用法为 2。

### 4.4 证据目录结构

录制 `<out>/`（0700）：

```text
<out>/
  manifest.json                 0600  确定性身份（回放可逐字节复算；两遍录制实测一致，见 §3.2 注记）
  record-info.json              0600  易变审计信息（时间/device sha/耗时）
  SHA256SUMS                    0600  覆盖以上与下列全部资产
  frames/0001-01-home-initial.png
  frames/0002-02-home-tap.png
  uitree/0001-01-home-initial.json
  uitree/0001-01-home-initial.canon.txt
  input/events.json
  logs/0001-01-home-initial.hilog.txt
  emulator/                           现有 --via-emulator 证据的副本/引用
    run.json  run.stderr
    evidence/{screenshot.png,uitree.json,hilog.txt}
    SHA256SUMS
```

回放 `<out>/`（0700）：

```text
<out>/
  replay.json                   0600  每步校验结果 + 输出 sha + exitCode
  frames/0001-01-home-initial.png     （或 .rgba/.pam；与 D1 帧 sink 同格式同命名）
  uitree/0001-01-home-initial.canon.txt
  SHA256SUMS
```

回放帧与 D1 帧 sink **同格式同命名**但**不链接 engine**：`png` 用 D1 的
stored-deflate 剖面（8-bit RGBA、filter=None、仅 IHDR/IDAT/IEND），
`rgba` 用 `HAPSIMFRAME 1` 头（`frame=` 取该步 `seq`），`pam` 用
`P7 ... TUPLTYPE RGB_ALPHA` 头；文件名仍是 `frames/<seq4>-<step>.<ext>`。
因此 `png_sample.py`、`sha256sum`、`cmp` 与 D1 证据检查可原样读取。

**与现有 `--via-emulator` 证据布局的关系**：`run/e2e/evidence` 的语义
不变——产品仍写 `<instance>/evidence/` 三件套，`--json` 文档字段不变。
录制把这一次产品运行的 `run.json`/`run.stderr` 与其证据**复制**到
`<out>/emulator/` 作为 provenance，并在其上一层新增 O5 资产。O5 不修改
现有证据目录、权限、all-or-nothing 或 JSON/事件契约；只是在其上叠加。

---

## 5. 安全（录制产物一律按不可信输入）

**信任模型（2026-12-24 收口）**：replay 证明的是 **fixture 自洽 + 主机
材料化确定性**，不是**来源真实性**。manifest 既是唯一输入又是完整性
锚点，`SHA256SUMS` 可选；今天没有录制侧签名，也没有 `--expect-manifest-sha256`
这类外部锚（本批不实现）。因此“fixture 能重放出同样的字节”不等于
“这些字节来自某台真机上的某次运行”；来源证明需要仓库外的外部锚
（两遍录制的 `repro.sh` 记录、镜像/版本钉住、HAP sha 对照）。

回放与任何消费 fixture 的路径都必须：

- **只当数据**：PNG 只按图像数据解析，UITree/输入/日志只按文本/JSON
  解析；**绝不执行**录制里的任何代码、脚本、命令或路径（不 `source`、
  不 `exec`、不按路径调用工具）。
- **路径**：所有资产路径必须相对、无 `..`/绝对/盘符/反斜杠/NUL；逐级
  `lstat` 拒绝符号链接；realpath 必须落在 manifest 目录内。输出侧
  `O_CREAT|O_EXCL|O_NOFOLLOW`、0600（目录 0700），默认拒绝覆盖。
- **sha 校验**：先校验 manifest 自身的结构与 `SHA256SUMS`，再逐资产比对
  sha；任何不匹配 fail-closed。
- **解析/解压上限**（复用现有风格）：

| 输入 | 上限 | 复用依据 |
|---|---|---|
| `manifest.json` | ≤ 1 MiB；JSON 深度 ≤128、值 ≤262144、单串 ≤256 KiB | `hapsim-profile` P6-H 上限（`MAX_DEPTH/MAX_VALUES/MAX_STRING_BYTES`） |
| 帧数 | ≤ 4096 | 与 HAP 条目数 4096 同量级 |
| 单帧 PNG | ≤ 2 MiB；每边 ≤4096；总像素 ≤2,097,152；解码 RGBA ≤8 MiB | D1 帧 sink 上限 |
| PNG 解压 | IDAT 解压输出必须等于 `H*(W*4+1)`，超出即失败；不允许无限解压 | `take(declared+1)` 风格 |
| 单 UITree 原始 JSON | ≤ 1 MiB；与 manifest 同 JSON 上限 | 现有 `dumpLayout` 产出远小于此 |
| canonical 文本 | ≤ 1 MiB/步 | 与原始同量级 |
| 输入事件 | ≤ 4096 条；单字段走 JSON 串上限 | 与步骤数同量级 |
| 日志 | ≤ 4 MiB/步、≤ 20000 行；触顶写标记并记 `truncated` | 显式截断，不静默丢 |
| `SHA256SUMS` 自身 | ≤ 1 MiB、≤ 4096 行；超限 `sha256sums-too-large` | 新增；**读前**按文件大小判定 |
| `SHA256SUMS` 列出的单资产 | manifest 声明的资产用各自上限；未声明资产 ≤ 16 MiB（`asset-too-large`） | 新增；**读前**按 stat 判定 |
| `SHA256SUMS` 聚合 | 所列资产合计 ≤ 64 MiB（`sha256sums-too-large`） | 新增；两遍遍历，先定尺寸再流式摘要 |
| 总解码预算 | ≤ 256 MiB（防多帧叠加） | 新增，按实际 fixture 复核 |

- **失败即停**：任何一项超限/不合法都进入 §4.3 的 2（不可信输入），
  不“尽量解析”。现有 `--via-emulator` 的 O_EXCL/权限/消毒不变式在
  record 路径继续适用。

### 5.1 已知限制（与 DESIGN §19、README 同口径）

- record 的 all-or-nothing 是 **Drop 级**：正常错误会删掉本次新建的输出
  目录，但崩溃/SIGKILL/断电仍可能留下半棵证据树；record 不覆盖已有目录，
  重跑必须用新的 `--out`。
- **断言失败不留 out 是有意决定**：`record-expect-failed` 与其他错误走同一
  条 `OutCleanup`（删除本次新建的输出目录），不保留半成品树。该 token 的
  语义是“采集成功、状态不符”，失败细节（step id + problems）与当步
  canonical 摘要 `canon_sha256=…` 只落在 stderr 的 `HAPSIM-RECORD-FAIL`
  detail 里；需要完整树时用同一脚本重跑并让录制成功。
- replay 的 `--force` 先 `remove_dir_all(<out>)` 再 rename 临时树；若
  rename 失败，**旧输出已经删除**。除这一处外，失败都发生在 rename 前，
  不留半成品；两者都未在本批改为崩溃级/三步式。

---

## 6. provenance 与许可

- **只录自家 app 与开源样本**：首期只允许 `tools/apps/*`（先 `complex`），
  由白名单 `record-app-not-allowed` 强制；第三方 HAP 不录，除非是
  明确开源且 manifest 记录来源与许可证。
- **manifest 记录环境身份，但可为 unknown**：emulator/hdc/uitest/签名工具
  版本、system image `{apiVersion,abi,version,sha256}`、HAP sha、profile
  sha、录制脚本 sha 都会记录；探测失败时字段是 `unknown`/空，record 不
  伪造。因此“两遍一致”只证明**同一环境内的**确定性，**不等于**可以从
  仓库独立重建来源；来源需要外部锚（真机两遍录制记录、镜像版本钉住、
  HAP sha 对照）。HAP 源路径只进 `record-info.json`（易变），不入
  manifest。
- **大文件不入库**：帧序列（尤其完整设备帧或长序列）只入 `sha256` 与
  **生成脚本**（`record` + 复现命令），不入 Git。仓库只保留**小型
  fixture**（竖切的最短链）与复现命令；上限见第 9 节问题 4。
- **不写用户环境**：沿用 O4 的实例复制与前后 sha 记录，原 deployed 实例
  不被修改。
- **签名材料/镜像**：不随仓库分发私钥；模拟器与镜像受其原始许可约束，
  不入库。

---

## 7. 门禁计划

### 7.1 可做硬门禁（进 `run-all.sh`，无网络/无模拟器/无 KVM）

1. **回放入库 fixture**：`p7a-replay.sh` 对仓库内小 fixture 跑
   `hapsim replay`，断言：逐帧 sha、canonical UITree、manifest 自 sha、
   终态 sha 全通过；两遍回放输出逐字节一致。
2. **坏输入 fail-closed**（同一脚本的负例矩阵）：
   - 篡改一帧 → `frame-sha-mismatch`，exit 1；
   - 删除一帧 → `asset-missing`，exit 2；
   - `frames/` 放一个未被引用文件 → `asset-extra`，exit 2；
   - 重复/跳号 `seq` → `frame-order`，exit 2；
   - 资产路径写 `../x`/绝对路径/符号链接/反斜杠/盘符/NUL →
     `asset-unsafe-path`，exit 2（每个分支用 `failureDetail` 子串钉住）；
   - manifest 超 JSON 上限/坏 schema → `manifest-invalid`，exit 2；
   - 改 manifest 字段（含 `module`/`environment` 这类不被消费的字段）而
     不同步 `SHA256SUMS` → `asset-sha-mismatch`，exit 1；
   - `SHA256SUMS` 存在但删掉 `manifest.json` 行 → `sha256sums-invalid`，
     exit 2（清单不完整＝输入非法）；
   - `SHA256SUMS` 超 1 MiB/超 64 MiB 聚合、根目录大文件 →
     `sha256sums-too-large`/`asset-too-large`，exit 2（读取前即拒）；
   - 悬空 `steps[].inputs` → `input-invalid`，exit 2；
   - PNG 超尺寸/超 2 MiB/超 2M 像素/IDAT 超声明 → `frame-size-invalid`/
     `frame-decode-failed`，exit 2；
   - 两帧相同（sha 或像素）→ 正例直接红；
   - `--bundle` 与 manifest 不符 → `bundle-mismatch`，exit 2；
   - 已有 `--out` 且无 `--force` → `out-exists`，exit 2。
3. 上述负例均断言**不产生半成品输出**（all-or-nothing）与退出码，风格
   对齐 `p5d3e.sh`/`p5d1.sh`。
4. 运行时预算：回放门禁 **≤5 s**（fixture 为个位数小帧，纯 CPU/IO）。

### 7.2 不能做硬门禁（与原因）

- **录制本身**需要真 ACE（模拟器 + `/dev/kvm` + 窗口/llvmpipe）。**record
  没有自动门禁**，也不接 `run-all`：唯一入口是人工/证据脚本
  `tools/apps/complex/evidence-o5/repro.sh`。该脚本缺前置时打印
  `HAPSIM-RECORD-SKIPPED reason=…` 与缺失项并以 exit 2 结束，**不打印
  成功标记**；`--replay-only` 分支不需要设备，只复算入库 fixture。
- **跨环境像素一致**不能门禁：不同 GPU/驱动/镜像会变像素；只要求同环境
  两遍一致，跨环境由文档钉版本并要求重录。
- **日志逐字节一致**不能门禁：`hilog -x` 是环快照，含上一轮残留。

### 7.3 与现有门禁的关系

- 不改变 `appStarted=false`、主 sysroot 硬门禁、`--via-emulator` 的
  JSON/事件/退出码与 `p5d3e.sh` 断言。
- 回放门禁不需要 sysroot，因此**不受 P3 skip 影响**，可无条件跑。
- 新事件 token 与 reason 落地时，需同步 DESIGN §7.13/§19 表，否则
  `tools/docs-token-check.py` 会报“代码有码而 DESIGN 未提及”。

---

## 8. 竖切计划（设计确认后执行，另立 item）

用 `tools/apps/complex` 录**最短交互链**：初始帧 + 一次点击 + 结果帧
（`01-home-initial` → click `p6_home_tap` → `02-home-tap`，
断言 `P6-COUNT: 0 → 1`）。

步骤：

1. `apps/complex` 增加录制入口（复用现有 `e2e.sh` 的起停/构建/签名与
   `hap` 产物），只跑上述两步。
2. 实现 `record`（先 Rust 侧骨架 + 复用现有 hdc/uitest/截图路径），
   产出 `<out>/` 的 §4.4 结构；两遍分别录到 `run1/`、`run2/`。
3. 在**同一主机、不启模拟器**下实现并运行 `replay`：`--manifest run1/manifest.json`
   → `out1/`，`--manifest run2/manifest.json` → `out2/`。
4. 比对：`manifest.json` run1==run2；`frames/` run1==run2（遮罩后）；
   canonical 同；回放 out1==out2 且 `png` 输出 == 录制帧。
5. 把真实录制的**最小 fixture**入库到 `tests/fixtures/o5/`：2 帧 + 2 树 +
   events + manifest，按固定 crop 裁到证据区域。**实现注记（2026-12-24）**：
   全窗口 D1 stored-deflate 帧约 1.5 MB/帧（418×920），两帧即超 1 MiB，
   因此取归一化坐标 `[0,320,300,440]`（折算设备坐标
   `[0,960,901,1320]`）的 300×120 区域——同时包含 `P6-COUNT` 行与
   `TAP` 按钮，且两帧唯一变化的像素 `[142,341]-[175,406]` 完全在区域内。
   裁剪后每帧 144,198 B，fixture 共 322,759 B。manifest 的
   `w/h/crop/maskRects/sha` 与 `finalState.frameSha256` 按裁剪重写；
   canonical、`input/events.json`、`hap.sha256` 沿用该次真实录制。
   裁剪由 `tools/o5/crop_fixture.py` 完成，可复现。合成 fixture 保留在
   `tests/fixtures/o5-synthetic/`，只作附加用例（PAM/RGBA 与尺寸边界），
   不再作为主正例。接入 `p7a-replay.sh` 与 `run-all.sh`。
6. 在 `docs/` 记录证据与复现命令；`README` 补能力边界（“真是录制时”）。

证据清单（竖切交付时）：

```text
tests/fixtures/o5/                    入库真实裁剪 fixture（manifest+frames+uitree+input+SHA256SUMS）
tests/fixtures/o5-synthetic/          附加合成 fixture（PAM/RGBA、尺寸边界）
tools/o5/crop_fixture.py              从真实录制裁剪并重写 manifest/SHA256SUMS
tools/o5/make_fixture.py              生成附加合成 fixture
tests/integration/p7a-replay.sh       硬门禁（真实正例 + 合成附加 + 负例矩阵）
tools/apps/complex/evidence-o5/       两遍录制 + 两遍回放证据（大文件不入库，只入 sha/脚本）
docs/P7-A-O5-DESIGN.md                本设计
docs/P7-SUMMARY.md（或并入 P6）        竖切结果（执行时新建）
```

验收命令（竖切）：

```bash
# 录两遍（需要真模拟器，人工；真实入口是 hapsim record --via-emulator，
# 或封装好的 tools/apps/complex/evidence-o5/repro.sh）
hapsim record --via-emulator --out /tmp/o5/run1 \
  --hap tools/apps/complex/dist/entry-default-signed.hap \
  --bundle com.hapsim.p6complex --hdc /opt/command-line-tools/sdk/default/openharmony/toolchains/hdc \
  --hilog-tag HAPSIM_P6 --profile config/profiles/phone.json
hapsim record --via-emulator --out /tmp/o5/run2 \
  --hap tools/apps/complex/dist/entry-default-signed.hap \
  --bundle com.hapsim.p6complex --hdc /opt/command-line-tools/sdk/default/openharmony/toolchains/hdc \
  --hilog-tag HAPSIM_P6 --profile config/profiles/phone.json

# 主机回放两遍（不需要模拟器）
hapsim replay --bundle com.hapsim.p6complex --manifest /tmp/o5/run1/manifest.json --out /tmp/o5/out1
hapsim replay --bundle com.hapsim.p6complex --manifest /tmp/o5/run2/manifest.json --out /tmp/o5/out2

# 逐字节一致
cmp /tmp/o5/run1/manifest.json /tmp/o5/run2/manifest.json
diff -r /tmp/o5/out1 /tmp/o5/out2
cmp /tmp/o5/run1/frames/0001-01-home-initial.png /tmp/o5/out1/frames/0001-01-home-initial.png

# 硬门禁
tests/integration/p7a-replay.sh        # 含坏输入 fail-closed
tests/integration/run-all.sh           # p7a-replay 在列
```

---

## 9. 待 PM 确认的开放问题（每题给推荐默认值）

1. **帧采样频率**：推荐**按步骤边界采样 + 稳定去抖**（不是固定帧率
   视频）。理由：fixture 最小、确定性最好，与现有证据风格一致；固定帧率
   会引入动画中间态与体积膨胀。
2. **PNG 元数据是否归一化**：推荐**归一化到 D1 PNG 剖面**（RGBA8、
   filter=None、stored deflate、只 IHDR/IDAT/IEND、无 `tIME`/`tEXt`/
   `pHYs`）。理由：两遍逐字节一致的前提，且与 `native/framesink` 同构，
   现有工具直接可读。
3. **replay 是否允许依赖 D1 sink**：推荐**不依赖**——只复用其文件剖面
   与上限，回放是纯 Rust 数据材料化，不链 engine、不碰 sysroot。理由：
   保持主 sysroot 硬门禁与“回放主机无 GUI/无模拟器”的目标；产物仍与
   D1 兼容。若 PM 要求“程序上共用同一份 C 编码器”，需重新评估 sysroot
   与门禁耦合。
4. **入库体积上限**：推荐**单个 fixture ≤1 MiB、仅竖切最短链入库**；
   更长序列只入 sha + 生成脚本。理由：帧是大文件，仓库要可克隆；1 MiB
   足以覆盖 2 帧裁切窗口 + 2 份树 + manifest。
5. **允许录制的 app 列表**：推荐**首期仅 `tools/apps/complex`**，确认后
   扩到 `tools/apps/*` 自家 app；第三方仅限明确开源且记录许可证。
   理由：provenance 干净、可重建。
6. **device id 脱敏**：推荐**只存 `deviceIdSha256`**（不存原文），并把
   `deviceIdSha256` 放 `record-info.json`（不属于逐字节一致项）。理由：
   身份可追溯但不泄露原始 UDID，且不破坏 manifest 的确定性。
7. **退出码 3 是否保留**：**已裁决（PM 2026-12-24）：不保留**。3 专指
   ArkTS 运行时初始化失败，record/replay 一律不用 3；配置/环境/缺依赖
   归 2，校验/一致性失败归 1（见 §4.3）。这保留“缺依赖 vs 坏输入”的
   诊断性，同时不改引擎退出码语义。
8. **日志是否参与入库**：推荐**入库但标注为环快照、可不逐字节一致**，
   并对每步设 4 MiB/20000 行上限 + 显式截断标记。理由：日志是重要证据，
   但不适合做确定性断言。
9. **两遍录制不一致时的处置**：**已裁决（PM 2026-12-24）**：record 不
   做第二遍录制，只做录制后回放自检（`record-selfcheck-failed`）；两遍
   一致性由仓库外 `repro.sh` 人工比较，不一致就不入库，绝不自动选一份。
10. **是否把录制脚本 sha 写进 manifest**：推荐**写**（脚本可重建
    fixture），但脚本本身入库；这也让“重录得到同一 manifest”可复核。

---

## 10. 约束复述（不改已裁口径）

- `appStarted=false` 不变：O5 不声称应用在 hapsim 进程内启动；录制侧
  的真启动是模拟器事实，回放侧不产生启动语义。
- **主 sysroot 硬门禁不变**：回放不依赖 p06/sysroot；不把图像包或 p06
  引入 `run-all` 的硬路径。
- **模拟器依赖不进硬门禁**：录制与真机 e2e 仍只作软门/人工证据；无
  模拟器时 skip 且不打印成功。
- **D0–D2 契约不动**：帧 sink 的 CLI/conf 键、事件、退出码、文件剖面
  与上限不变；O5 只是**复用**其剖面与上限。
- **`--via-emulator` additive 演进**：现有 JSON 字段、`HAPSIM-EMU-*`
  事件、退出码、证据目录语义不变；record/replay 是新增子命令与新
  `HAPSIM-RECORD-*`/`HAPSIM-REPLAY-*` 事件，不重命名、不改旧字段。
- **现状（2026-12-24）**：本设计已实现——`hapsim record --via-emulator`/
  `replay` 已接入，`p7a-replay.sh` 已是 `run-all.sh` 的硬门禁；第 4、8 节
  的契约以本文件与 `DESIGN.md` §19 的现状为准，不再是“待确认提案”。
