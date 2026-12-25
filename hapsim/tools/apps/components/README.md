# P6 components ArkTS App（第二个多步 O5 录制目标）

状态：**已实现（2026-12-25）**。这是一个与 `tools/apps/complex` 组件树不同
的 HarmonyOS/ArkTS 验证 App：用 **Grid + Swiper + Image**（complex 用
List + Toggle），一次真实 `router.pushUrl` 页面跳转，一个内容超一屏、可滚动
的 Grid。它的 `dist/o5-steps.txt` 被 `hapsim record --via-emulator` 自动发现
（入口 HAP 同目录），用于证明步骤脚本对**不同组件树**的通用性，而不是只对
complex 的既有页面有效。

它不是门禁：`tests/integration/run-all.sh` 不调用本目录脚本。它依赖窗口 +
软件 Mesa、`/dev/kvm` 和 `/opt/command-line-tools`，由人手动运行。真机两遍
录制/回放证据见 [evidence-o5/](evidence-o5/)。

## 1. 目录结构

```text
tools/apps/components/
  AppScope/app.json5                 bundle com.hapsim.p6components
  build-profile.json5                target/compatibleSdk 26.0.0，stage mode
  build.sh                           复制自 tools/apps/complex/build.sh，仅改默认 bundle
  entry/src/main/
    module.json5                     mainElement=EntryAbility，pages=pages/{Index,Detail}
    ets/entryability/EntryAbility.ets
    ets/pages/Index.ets              首页：标题/Image/状态行/跳转按钮/60 格可滚动 Grid
    ets/pages/Detail.ets             第二页：Swiper 两页 + 返回按钮
    resources/base/element/*.json
    resources/base/media/cmp_badge.png
  dist/                              签名 HAP + .sha256 + build.log + o5-steps.txt
  evidence-o5/                       两遍真机录制 + 两遍主机回放的比较证据
```

## 2. App 设计要点

| 要求 | 实现 |
|---|---|
| 组件面不同于 complex | **Grid**（60 个 `cmp_cell_N` 网格单元，`columnsTemplate: 1fr 1fr 1fr`）、**Swiper**（详情页两页）、**Image**（首页 `cmp_home_image`） |
| 一次页面跳转 | 首页 `cmp_home_open` 按钮 `router.pushUrl('pages/Detail')`；详情页 `cmp_detail_back` 与 `key:Back` 都回到首页。两页 `pagePath` 不同、canonical 文本不同 |
| 一次滚动 | 首页 Grid `layoutWeight(1)`，60 格 × 3 列 = 20 行，内容高度约两屏；`swipe:cmp_grid 20000` 触底后 `cmp_cell_59` 可见 |
| inspector id | 所有被脚本操作/断言的节点都是 `cmp_*`：`cmp_home_title`、`cmp_home_image`、`cmp_home_state`、`cmp_home_open`、`cmp_grid`、`cmp_cell_N`、`cmp_detail_title`、`cmp_detail_note`、`cmp_swiper`、`cmp_slide_0/1`、`cmp_detail_back` |
| 无写死坐标 | o5 步骤只按 id 选择；click/swipe 的坐标由录制器在当步 UITree 的节点 bounds 上计算 |

## 3. 构建与签名

工具链默认 `/opt/command-line-tools`（`O4_CLT_ROOT` 可覆盖），与 complex
相同的 hvigor + SDK debug 签名做法。debug profile 需要模拟器运行时 UDID：

```bash
HDC=/opt/command-line-tools/sdk/default/openharmony/toolchains/hdc
UDID=$($HDC shell bm get -u | grep -E '^[0-9A-Fa-f]{32,}$')
tools/apps/components/build.sh --device-id "$UDID"
```

产物在 `dist/`：`entry-default-signed.hap`、`entry-default-signed.hap.sha256`、
`build.log`、`o5-steps.txt`。`dist/sign/` 与 `entry-default-unsigned.hap` 由
`.gitignore` 排除。

入库 HAP（构建于 2026-12-25）：

| 项 | 值 |
|---|---|
| bundle / module / ability | `com.hapsim.p6components` / `entry` / `EntryAbility` |
| sha256 | `424eaf47a6c3d134190507e1554b7ed90b45454f39098448aa0d286ea521d714` |
| size | 80587 字节（远小于 5 MB，故 `dist/` HAP 入库） |

注意：`build.sh` 每次重建/重签都会因签名时间戳得到不同的 HAP sha256，
`dist/entry-default-signed.hap.sha256` 随之漂移属预期（以该文件内记录为准），
不代表产物被替换。

## 4. o5-steps.txt

`dist/o5-steps.txt`（入口 HAP 同目录，自动发现）定义了 4 个 capture：

| capture | 前置动作 | 断言 |
|---|---|---|
| `01-home-initial` | 无 | `cmp_home_title`、`cmp_home_state`、`cmp_cell_0`；`page pages/Index` |
| `02-detail` | `click cmp_home_open` | `cmp_detail_title`、`cmp_slide_0`；`page pages/Detail` |
| `03-home-back` | `key Back` | `cmp_home_title`、`cmp_home_open`；`page pages/Index` |
| `04-home-scrolled` | `swipe cmp_grid 20000` | `cmp_cell_59`；`page pages/Index` |

动作只用了 `click:<id>`、`swipe:<id>` 与 `key:Back`；没有坐标、没有
fake hdc。

## 5. 录制与回放（真机）

```bash
HDC=/opt/command-line-tools/sdk/default/openharmony/toolchains/hdc
for n in 1 2; do
  hapsim record --via-emulator --unattended \
    --hap tools/apps/components/dist/entry-default-signed.hap \
    --bundle com.hapsim.p6components \
    --steps-file tools/apps/components/dist/o5-steps.txt \
    --hdc "$HDC" --profile config/profiles/phone.json \
    --out /tmp/o5-components/run$n
done
for n in 1 2; do
  hapsim replay --bundle com.hapsim.p6components \
    --manifest /tmp/o5-components/run$n/manifest.json \
    --out /tmp/o5-components/out$n
done
```

环境：phone7 模拟器（窗口 + 软件 Mesa/llvmpipe，Emulator 26.0.1.200，
hdc 3.2.0f）、`/dev/kvm`、`O4_DEPLOYED_ROOT=/tmp/o4m/deployed`。两遍录制
各自从“模拟器未运行”开始，由 `--unattended` 起停。比较结果、sha 锚点与
STOP/UNINSTALL 摘要见 [evidence-o5/comparison.txt](evidence-o5/comparison.txt)
与 [evidence-o5/unattended.txt](evidence-o5/unattended.txt)。

## 6. 复现

```bash
tools/apps/components/evidence-o5/repro.sh            # 两遍真机录制 + 两遍回放
tools/apps/components/evidence-o5/repro.sh --replay-only
```

缺少真机前置时 `repro.sh` 打印 `HAPSIM-RECORD-SKIPPED reason=…` 并 exit 2，
不伪装成功。`--replay-only` 没有入库 fixture 时明确说明并跳过。
