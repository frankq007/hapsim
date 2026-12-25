# O5 录制/回放证据：`tools/apps/components`（第二个多步 app，2026-12-25）

本目录只存**小文件**：两遍真机录制的比较结果、无人值守事件、复现脚本。
帧/原始 UITree/日志/`manifest.json` 原件较大（每帧 1,539,343 B ≈ 1.5 MB，
一次 4 步录制约 6.4 MB，两遍录制加两次回放约 25 MB），不入库；重新生成的
命令见 §3，入库的 sha 锚点见 [comparison.txt](comparison.txt)（与
[unattended.txt](unattended.txt) 的事件行）。

## 1. 这个 app 是什么

`tools/apps/components`（bundle `com.hapsim.p6components`，module `entry`，
ability `EntryAbility`）是 complex 之外的**第二个多步 O5 目标**，组件面刻意
不同：

| 维度 | complex | components（本目录） |
|---|---|---|
| 组件 | List + ForEach、Toggle、Image、多语言 | **Grid（60 格）**、**Swiper（两页）**、**Image** |
| 页面 | 3 页（Index/Detail/Settings） | 2 页（Index/Detail），一次 `router.pushUrl` |
| 滚动 | Settings 的 List 24 行 | 首页 Grid 20 行，`swipe cmp_grid 20000` 触底 |
| 步骤脚本 | 内置六步链 `builtin:complex-chain-v1` | `dist/o5-steps.txt`（4 个 capture，自动发现） |
| id 前缀 | `p6_*` | `cmp_*` |

`dist/o5-steps.txt` 的 4 个 capture：

| capture | 前置动作 | 脚本断言（canonical）+ 人工核对 |
|---|---|---|
| `01-home-initial` | — | 脚本：`cmp_home_title|Text|P6 COMPONENTS HOME`、`cmp_home_state`、`cmp_cell_0`、`page pages/Index` |
| `02-detail` | `click cmp_home_open` | 脚本：`cmp_detail_title|Text|CMP DETAIL`、`cmp_slide_0|Text|CMP-SLIDE-ONE`、`page pages/Detail` |
| `03-home-back` | `key Back` | 脚本：`cmp_home_title`、`cmp_home_open|Button|OPEN DETAIL`、`page pages/Index` |
| `04-home-scrolled` | `swipe cmp_grid 20000` | 脚本：`cmp_cell_59|Text|CMP-CELL-59` 可见、`page pages/Index`；**人工核对**：`cmp_cell_0` 已滚出（脚本的表达不了否定，见 §5） |

文件脚本的动作是空格形 `click <id>` / `swipe <id> <velocity>` / `key Back`
（`click:<id>` 这类冒号形只是内置脚本体在日志/文档里的显示串，不是文件
语法）；所有节点都靠 `cmp_*` inspector id 在当步 UITree 上定位，脚本里
没有坐标。

## 2. 构建与签名

工具链 `/opt/command-line-tools`（`O4_CLT_ROOT` 可覆盖），hvigor + SDK
debug 签名，debug profile 需要模拟器运行时 UDID：

```bash
HDC=/opt/command-line-tools/sdk/default/openharmony/toolchains/hdc
UDID=$($HDC shell bm get -u | grep -E '^[0-9A-Fa-f]{32,}$')
tools/apps/components/build.sh --device-id "$UDID"
```

入库 HAP（本次证据所用）：

| 项 | 值 |
|---|---|
| bundle / module / ability | `com.hapsim.p6components` / `entry` / `EntryAbility` |
| sha256 | `424eaf47a6c3d134190507e1554b7ed90b45454f39098448aa0d286ea521d714` |
| size | 80587 字节 |

HAP sha 每次重签都会变（签名时间戳）；manifest/report 锚点只对这份 HAP
有效。`repro.sh` 重新构建到 app 内 `.work/dist`（gitignored），不改写
`dist/` 的入库 HAP。

## 3. 录制与回放命令（本次实跑）

```bash
HDC=/opt/command-line-tools/sdk/default/openharmony/toolchains/hdc
export O4_WORK=/tmp/o4m O4_DEPLOYED_ROOT=/tmp/o4m/deployed HAPSIM_EMU_READY_MS=120000
for n in 1 2; do
  hapsim record --via-emulator --unattended \
    --hap tools/apps/components/dist/entry-default-signed.hap \
    --bundle com.hapsim.p6components \
    --steps-file tools/apps/components/dist/o5-steps.txt \
    --hdc "$HDC" --profile config/profiles/phone.json \
    --hilog-tag HAPSIM_CMP --max-runtime 900 \
    --out /tmp/o5-components/run$n
done
for n in 1 2; do
  hapsim replay --bundle com.hapsim.p6components \
    --manifest /tmp/o5-components/run$n/manifest.json \
    --out /tmp/o5-components/out$n
done
```

环境：phone7 模拟器（窗口 + 软件 Mesa/llvmpipe，Emulator 26.0.1.200，
hdc 3.2.0f，Linux 6.6.87.2-microsoft-standard-WSL2），`/dev/kvm` 可读，
`$DISPLAY` 可用。两遍都从“模拟器未运行”开始，由 `--unattended` 自起自停。

## 4. 结果（sha 锚点）

| 对象 | sha256 | 两遍一致 |
|---|---|---|
| `manifest.json` | `d0e0c01aadb6743f40f965677b78fb413136761583ad7700416516a992dde50d` | 是（cmp rc=0） |
| `frames/0001-01-home-initial.png` / `0003-03-home-back.png` | `546ccb55…`（两步相同，见下） | 是 |
| `frames/0002-02-detail.png` | `7fa804fd…` | 是 |
| `frames/0004-04-home-scrolled.png` | `364777bc…` | 是 |
| `uitree/*.canon.txt` | 见 [comparison.txt](comparison.txt) | 是（4/4） |
| `input/events.json` | `707e4ed0…` | 是 |
| 回放 `replay.json` / 两次回放 report sha | `b908f08ed26cb2b4c12764d8feddb6315fb3bdd4b7115bf2d5de9562498a0859` | 是（out1==out2，且与录制后自检相同） |

`03-home-back` 与 `01-home-initial` 的帧/canonical 逐字节相同是**设计意图 +
本次 sha 对照**，不是脚本断言：脚本没有改首页状态，`key Back` 回到的首页
预期与初始页一致；文件脚本只能断 `<id>|<type>|<text>` 存在与 `pagePath`，
表达不了“与上一步相同”（`changed` 仅内置脚本可用，见 §5）。

**豁免项**（设计允许不同，`comparison.txt` 两侧 sha 并列）：原始 UITree
（含易变 window id）、hilog 环快照（run1 每步 5–7 行、run2 每步 2–5 行，
属日志环状态差异）、`record-info.json`（墙钟/主机路径/耗时）。

## 5. 诚实边界

- **“真”发生在录制时**：replay 只证明 fixture 自洽与主机材料化确定性，不
  证明 hapsim 在进程内重跑了 ACE；`appStarted=false` 不变。
- 两遍录制逐字节一致是**同一参考环境上的当次观测**（设计 §3.2 口径），不是
  跨环境承诺；跨 GPU/镜像变化按设计“需重录”。
- `manifest`/`replay.json` 是本次会话身份：重签 HAP 或换环境即变。
- 缺真机前置时 `repro.sh` 打印 `HAPSIM-RECORD-SKIPPED reason=…` 并 exit 2，
  不伪装成功；`--replay-only` 明确说明本 app 无人库 fixture（大文件不入库）。
- **DSL 限制**：文件脚本（`--steps-file` / `o5-steps.txt`）的 `expect` 只能
  断言 `<id>|<type>|<text>` 存在与 `page <step> <pagePath>`，**不能**断言
  否定（某 id 不存在）或“与上一步相同/不同”；`changed` 只有内置脚本可以
  表达。本目录里 `cmp_cell_0` 已滚出、`03-home-back` 与 `01-home-initial`
  相同都属人工核对/设计意图，不是文件脚本能表达的断言。

## 6. 文件清单

| 文件 | 内容 |
|---|---|
| [README.md](README.md) | 本文件：app 能力、构建/录制/回放命令、证据清单 |
| [comparison.txt](comparison.txt) | cmp/diff 命令与结果、manifest/回放 sha 锚点、两遍一致结论 |
| [unattended.txt](unattended.txt) | 两遍的 START/STEP/INPUT/UNINSTALL/STOP 事件与 absent/probeRc 摘要 |
| [repro.sh](repro.sh) | 可重跑（full / `--replay-only`）；缺前置 exit 2，不伪造 |

大文件（帧/日志/原始 UITree/manifest）不入库，留在 `WORK`；重跑命令见 §3。
