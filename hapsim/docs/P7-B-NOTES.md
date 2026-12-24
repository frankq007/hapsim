# P7-B（O5 第二段）说明：多交互链与 ACE/D1 保真度对照

状态：**①② 已实现（2026-12-24）**；③ record 无人值守化本批未做；
④ fixture 体积策略不变（大文件不入库，只入 sha 与复现命令）。能力契约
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
  `02-home-tap`），因此 P7-A 的现有证据可原样复算；`--steps none` 仍是
  单帧 `01-initial`。三者的 `recordScript.path/sha256` 各自独立。
- 任一动作失败仍是 `collect-failed`（exit 1，设备类）。新增的只有
  **步骤断言**失败：`record-expect-failed`（exit 1）——采集成功但树/页面
  与脚本承诺不符，不再继续写一份“看起来成功”的证据。未新增 exit 3/124。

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

2026-12-24 在 phone7 上同一环境录 `run3`/`run4`（新签 HAP sha256
`0facaad4…18f0`，不入库），然后**停模拟器**做两次主机回放：

- manifest、6 张帧、6 份 canonical、`input/events.json`：两遍录制逐字节
  一致（`cmp_rc=0`）；
- 两次回放输出树逐字节一致，回放 PNG 与录制帧逐字节相同；
- 日志、原始 UITree（含易变 window id）、`record-info.json` 属豁免项，
  仍列出两侧 sha。

完整 sha/cmp 见
[tools/apps/complex/evidence-o5/comparison.txt](../tools/apps/complex/evidence-o5/comparison.txt)。

---

## 2. ACE vs D1 保真度对照（②）

### 2.1 可行性核查结论

**host 引擎不能渲染 complex 既有页面。** D1 facade 只实现 `ViewPU`、
`Column`、`Text`；complex 的 app abc 实际加载 21 个全局，其中 18 个未实现
（`ViewStackProcessor`、`List`、`ListItem`、`ForEach`、`Button`、`Row`、
`Image`、`Toggle`、`ObservedProperty*PU`、`SubscriberManager`、`Reflect`、
`registerNamedRoute`、`FontWeight`、`HorizontalAlign`、`ToggleType`、
`ImageFit`、`setTimeout`）。`router`/`hilog`/`$r` 资源/ability 生命周期也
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
| 真 ACE | `record --steps none --ability FidelityAbility`（phone7，同一启动姿势） | 418×920 归一化应用窗口帧，D1 PNG 剖面；两遍录制字节一致 |
| D1 | `evidence-o5/d1_frame.sh --size 418x920`：`HAPSIM_PAGE_SOURCE=fidelity/page.js` 构建 abc → `hapsim run --with-arkui --frame-out` conf → host engine | 418×920 PNG；两次运行字节一致 |

对齐方式：两侧都取**同一个归一化应用窗口**（record 的 `crop`+最近邻缩放
产物 418×920）；D1 按最终帧尺寸渲染。页面尺寸、`crop`、帧 sha 均在
manifest/报告中。**没有**为对齐而裁剪 D1 或伪造状态栏。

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
- 输出 `report.json`、`report.md`、`diff/NNNN-*.png`（红=exact 差异、
  橙=仅单侧、黄=亚阈值差异、灰=一致、深灰=公共区域外）。
- 安全：输入是不可信数据；拒绝符号链接/非普通文件/超过 D1 上限的帧
  （整文件 2 MiB、每边 4096、总像素 2,097,152），PNG 只接受 8-bit
  RGB/RGBA、非交错、filter 0–4，IDAT 有界解压；PAM 只接受 `P7` 头、
  8-bit RGB/RGBA（MAXVAL 255）。只解码，不执行输入内容。输出目录拒绝
  符号链接，文件 0600。
- **不是门禁**：不接 `run-all`、不参与可安装性判定。差异率是保真度
  量化，D1 与 ACE 的字体/布局本就不同，非零差异是预期。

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

## 3. 明确未做（③）

record 的无人值守化（自动发现设备/重试/超时策略/无人值守证据链）**本批
不做**。本批的录制仍是人工驱动，`repro.sh` 需要真实模拟器、显示和 KVM，
缺前置时 `HAPSIM-RECORD-SKIPPED` + exit 2，绝不伪装成功。本批只把
`HAPSIM_EMU_READY_MS` 默认提高到 120000（本机装包后首个窗口可能远慢于
CLI 的 15 s 默认），这不是无人值守化。

## 4. 证据与门禁

取证目录：[tools/apps/complex/evidence-o5/](../tools/apps/complex/evidence-o5/)
（入库：`README.md`、`comparison.txt`、`repro.sh`、`d1_frame.sh`、
`fidelity/{report.json,report.md,sha256sums.txt,capability-gap.md}`；不入库：
两侧大帧、差异 PNG、录制/回放树——sha 与复现命令见 `sha256sums.txt` 和
README §4）。

门禁不变：offline `cargo test`、p6d/p6e/p6h/p7a、shims、engine selftest、
全量 `run-all` rc=0；`evidence/p6k` 不改写；差分脚本与对比工具都**不进**
`run-all`。`p7a-replay.sh` 继续回放已入库的两帧 fixture（`--steps short`
语义），本批不新增 fixture。
