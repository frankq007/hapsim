# P6-1B 复杂 ArkTS App + `--via-emulator` 端到端

状态：**已实现（2026-12-24）**。这是一个更像真实应用的 HarmonyOS/ArkTS 验证
App，用现有 DevEco 命令行工具链构建+签名，经 `hapsim run --via-emulator`
安装启动，再用 hdc/uitest 做真实交互并逐步采集截图/UITree/hilog。同一流程
跑两遍，逐步 canonical UITree 一致。

它不是 gate：`tests/integration/run-all.sh` 不调用本目录脚本。它依赖窗口 +
软件 Mesa、`/dev/kvm` 和 `/opt/command-line-tools`，由人手动运行。

## 1. 目录结构

```text
tools/apps/complex/
  AppScope/app.json5                 bundle com.hapsim.p6complex
  build-profile.json5                target/compatibleSdk 26.0.0，stage mode
  build.sh                           复制自 tools/emulator/app/build.sh，仅改默认 bundle
  make_icons.py                      生成 app_icon/start_icon/p6_badge（zlib，无图像库）
  e2e.sh                             起模拟器 → 构建签名 → 两遍 run+交互 → 证据 → 停模拟器
  verify_p6.py                       canonical/断言/取中心点（只看 p6_* id）
  entry/src/main/
    module.json5                     mainElement=EntryAbility，pages=pages/{Index,Detail,Settings}
    ets/entryability/EntryAbility.ets
    ets/pages/Index.ets              首页：标题/资源文案/异步/image/计数/List+ForEach/设置入口
    ets/pages/Detail.ets             详情：router params 携带的 item + 返回
    ets/pages/Settings.ets           设置：Toggle + 24 行长列表 + 尾部标记 + 返回
    resources/base/element/string.json
    resources/zh_CN/element/string.json
    resources/en_US/element/string.json
    resources/base/media/p6_badge.png   纯色 #1E88E5，供像素检查
  evidence/                          run1|run2 逐步证据 + hilog + SHA256SUMS + consistency
  dist/                              签名 HAP + .sha256 + build.log（源码/脚本可重建）
```

## 2. App 设计要点

| 要求 | 实现 |
|---|---|
| 多页面真实跳转 | `router.pushUrl` 到 `pages/Detail`（带 `params.item`）与 `pages/Settings`；`router.back()` 返回。不是同页切状态 |
| List + ForEach + Button | 首页 `List` + `ForEach` 5 行，每行 `Button` 有稳定 `.id('p6_item_N')` |
| 稳定交互 id | 标题/滚动/按钮/Toggle 等全部 `p6_*`：`p6_home_*`、`p6_item_N`、`p6_detail_*`、`p6_settings_*` |
| `@State` | 首页 `count`（点按钮 0→1）；设置页 `switchOn`（Toggle onChange off→on） |
| media 资源 | `Image($r('app.media.p6_badge'))`，中心像素 `#1E88E5` |
| 多语言 | `p6_locale_greeting` 在 base/zh_CN/en_US 三份 `string.json`；页面用 `$r` 显示。设备 locale=en_US，实测解析为 `Hapsim English (en_US)` |
| 异步 | 首页 `aboutToAppear` 里 `setTimeout(...,1000)` 把 `p6_home_async` 从 `pending` 改为 `done`，并 hilog `HAPSIM_P6_ASYNC_DONE` |
| 长页面 | 设置页 `List` 24 行 + `P6-SETTINGS-TAIL`，一屏放不下，需 `uitest uiInput swipe` 才能读到尾部 |

## 3. 构建与签名

工具链默认 `/opt/command-line-tools`（`O4_CLT_ROOT` 可覆盖），复用
`tools/emulator/app/build.sh` 的 hvigor + SDK debug 签名做法。debug profile
需要模拟器运行时 UDID：

```bash
HDC=/opt/command-line-tools/sdk/default/openharmony/toolchains/hdc
UDID=$($HDC shell bm get -u | grep -E '^[0-9A-Fa-f]{32,}$')
tools/apps/complex/build.sh --device-id "$UDID"
```

产物在 `dist/`：`entry-default-signed.hap`、`entry-default-signed.hap.sha256`、
`build.log`。`dist/sign/` 与 `entry-default-unsigned.hap` 由 `.gitignore` 排除。

本批 HAP（入库）：

| 项 | 值 |
|---|---|
| bundle / module / ability | `com.hapsim.p6complex` / `entry` / `EntryAbility` |
| sha256 | `70e2f28cc4f121bc97846856cc9da4e46cb54dede1bbcf91a5e7eb253de5e937` |
| size | 98454 字节（约 96 KiB，远小于 5 MB，故 `dist/` HAP 入库） |

注意：`build.sh` 每次重建/重签都会因签名时间戳得到不同的 HAP sha256，
`dist/entry-default-signed.hap.sha256` 随之漂移属预期（以该文件内记录为准），
不代表产物被替换。

工具链/模拟器版本（`evidence/environment/versions.txt`）：

```text
HarmonyOS Emulator :26.0.1.200
hdc Ver: 3.2.0f
command-line-tools 26.0.1.450
hvigorw 6.26.22
node v24.14.1
system image HarmonyOS-7.0.1 phone_all_x86 apiVersion=26 abi=x86 version=7.0.0.130
```

## 4. 运行与端到端

一条命令（会自己起/停模拟器、构建、跑两遍、写证据）：

```bash
tools/apps/complex/e2e.sh
```

它做的事：记录原 deployed 实例 → `start.sh` 起 phone7（窗口 + llvmpipe）→
读 UDID → `build.sh` 构建+签名 → `cargo build -p hapsim-cli` → 对每遍
（`--data-root <tmp>/data-runN --instance p6`，**不传 `--ability`**）执行：

```bash
hapsim run com.hapsim.p6complex \
  --hap tools/apps/complex/dist/entry-default-signed.hap \
  --via-emulator --hdc <hdc> --hilog-tag HAPSIM_P6 \
  --data-root <tmp>/data-runN --instance p6 \
  --profile config/profiles/phone.json
```

然后逐步交互（每步 `操作 → screenshot.sh → dump.sh → verify_p6.py --canon`）：

| 步 | 操作 | 断言（UITree 文本） | 证据 |
|---|---|---|---|
| 01 home-initial | 无（启动后等异步完成） | `P6 COMPLEX HOME`；`P6-ASYNC: done`；`P6-COUNT: 0`；`OPEN alpha`…`OPEN echo`；locale ∈ {base, 简体中文, English (en_US)}；image 中心像素 `#1E88E5` | `runN/01-home-initial/{screenshot.png,uitree.json,uitree-canon.txt,pixel-check.txt}` |
| 02 home-tap | click `p6_home_tap` | `P6-COUNT: 1`、`TAP (1)` | `runN/02-home-tap/…` |
| 03 detail | click `p6_item_0` | `P6 DETAIL`、`P6-DETAIL-ITEM: alpha`、`P6-DETAIL-FIELD: region=east`、存在 `p6_detail_back` | `runN/03-detail/…` |
| 04 home-return | click `p6_detail_back` | 回到 `P6 COMPLEX HOME`，`P6-COUNT: 1`（状态保留） | `runN/04-home-return/…` |
| 05 settings | click `p6_home_settings` | `P6 SETTINGS`、`P6-SETTINGS-STATE: off`、存在 `p6_settings_toggle` | `runN/05-settings/…` |
| 06 settings-toggle | click `p6_settings_toggle` | `P6-SETTINGS-STATE: on` | `runN/06-settings-toggle/…` |
| 07 settings-scrolled | 多次 `uitest uiInput swipe` 至出现尾部，再多滑 2 次触底 | `P6-SETTINGS-TAIL` 可读、`P6-SETTINGS-STATE: on` | `runN/07-settings-scrolled/…` |

产品路径现在用 `--hilog-tag HAPSIM_P6` 采本应用的 tag（`runN/hapsim/hilog.txt`，
`hilogLines>0`）。该文件是 collect 时刻 `hilog -x` 的日志环快照，**不清空
缓冲**，因此 run2 可能含上一轮进程的残留行；两条断言（非空、含
`HAPSIM_P6_ABILITY_CREATE`）不依赖“只含本轮”。在此之外 e2e 仍保留早期/
晚期两次快照并合并，避免 guest 日志环被系统日志冲掉而丢失启动/异步/
interaction marker：

```bash
$HDC shell "hilog -x -T HAPSIM_P6"    # 早期（run 返回后）+ 晚期（交互结束）
```

`runN/hilog.txt`（早期+晚期合并）断言含 `HAPSIM_P6_ABILITY_CREATE`、
`CONTENT_LOADED`、`HOME_APPEAR`、`ASYNC_DONE`、`TAP`、`NAV_DETAIL`、
`DETAIL_APPEAR`、`BACK_DETAIL`、`NAV_SETTINGS`、`SETTINGS_APPEAR`、`TOGGLE`。

`hapsim run` 自己的 JSON 契约逐步断言：`schemaVersion=1`、`viaEmulator=true`、
`appStarted=true`、`exitCode=0`、`bundle`、`ability=EntryAbility`（未传
`--ability` 时从 `module.json5` 的 `mainElement` 发现）、`hapSha256`、证据三件套
存在且 `0600`、sha256 一致、evidence 目录 `0700`、`hilogTag=HAPSIM_P6`、
`hilogLines>0`、stderr 事件顺序 START→INSTALL→LAUNCH→COLLECT 且无
`HAPSIM-EMU-FAIL`。产品采集的 `hapsim/hilog.txt` 另断言含
`HAPSIM_P6_ABILITY_CREATE`。

两遍之间先 `aa force-stop`，第二遍由 `hapsim run` 重新 install/launch（同一
HAP）。证据根 `evidence/` 有 `SHA256SUMS`，每个 run 目录也有自己的
`SHA256SUMS`。

## 5. 证据

```text
evidence/
  environment/{versions.txt,hap.txt,start.log,original-before.txt,original-after.txt}
  run1|run2/
    run.json run.stderr                # hapsim run 的 JSON 与事件
    hapsim/{screenshot.png,uitree.json,hilog.txt}  # 产品路径自采的三件套副本
                                                    # hilog.txt 是 collect 时刻快照
                                                    # （hilog -x 不清缓冲，可能含上一轮残留）
    01-home-initial … 07-settings-scrolled/{screenshot.png,uitree.json,uitree-canon.txt}
    hilog.txt                          # HAPSIM_P6 早期+晚期快照（另抓，兜底）
    SHA256SUMS
  consistency.txt                       # 两遍逐步 canonical UITree 对比
  SHA256SUMS
```

两遍一致性（`evidence/consistency.txt`）：7 个步骤的 canonical UITree
（`id|type|text`，排除 bounds/状态栏/时钟）**全部相同**。截图 sha 不同是预期
（状态栏时钟），只锁结构/文本/权限/字段。

原 deployed 实例前后 `config.ini`/`hardware-qemu.ini`/`huawei-settings.cfg`
的 sha 与 qcow2 的 mtime/size 一致（`original-before/after.txt`），说明
`start.sh` 的副本机制没有写原实例。

## 6. 缺口清单与处理

测试真实应用形态时逐项观察：

| 缺口/观察 | 结论 | 处理 |
|---|---|---|
| entry ability 发现（不传 `--ability`） | 正常：`hapsim_hap::preflight` 取 `mainElement`，JSON `ability=EntryAbility` | 无需改 |
| 多页面 router 跳转后 `uitest dumpLayout -b <bundle>` | 正常：`pushUrl`/`back` 后 dump 仍返回当前页 | 无需改 |
| 长页面滚动后 UITree | 正常：swipe 后可见行集合与 `P6-SETTINGS-TAIL` 更新；触底后集合稳定 | 无需改 |
| media / 多语言资源加载 | 正常：image 中心像素 `#1E88E5`；locale 解析为 `Hapsim English (en_US)`（base/zh_CN/en_US 均在源码） | 无需改 |
| **就绪等待依赖框架回显的 bundleName 属性** | **真缺口（依赖实现细节）**：`wait_for_app` 旧判据把“dump 里出现 bundle 字符串”当成窗口存在；实际是 `uitest dumpLayout -b` 在 `children[0].attributes.bundleName` 回显了 bundle（框架行为，不是应用文本）——该回显是 incidental 的，且真实 dump 的带 type 节点在 `children[0]` 而不是顶层 | **小修**：改为“dump 描述真实窗口（任意节点 `attributes.type` 非空）”。默认关闭语义不变，JSON/事件/权限契约不变；`p5d3e.sh` fake 改成真实形状且不含 bundle 的窗口树并保留 `ready-missing` 用例，旧判据回退即红（见 §7） |
| `hilog.txt` 曾固定 `-T HAPSIM_O4` | 原限制：非 O4 应用该 tag 为空，`hilogLines=0`（合法） | **P6-2A 已修**：产品新增 `--hilog-tag`（默认 `HAPSIM_O4` 保持兼容），`e2e.sh` 传 `HAPSIM_P6`，产品自采 `runN/hapsim/hilog.txt` 非空且含启动 marker。该文件是 collect 时刻的日志环快照（`hilog -x` 不清缓冲），run2 可能含上一轮残留；早/晚期另抓仍保留作交互 marker 与日志环兜底。见 `docs/O4-EMULATOR.md` §7.7 |
| `aa force-stop` + 立即 `aa start` 的竞态 | 开发中观察到一次失败轮询中应用不在前台；修复就绪判据后两遍均未再需要额外 start 重试 | 未单独改；`launch` 已有“缺成功标记最多重试 3 次”的既有处理 |

## 7. `--via-emulator` 小修：就绪判据（含突变自证）

旧代码（`crates/hapsim-run/src/emulator.rs`）：

```text
if !timed_out && ok && text.contains("DumpLayout saved to") && text.contains(bundle)
```

新代码：把最后一项换成 `ready_dump_is_populated(&text)`——从 “DumpLayout
saved to” 之后的 JSON 里找至少一个 `attributes.type` 非空的节点。切片取
“DumpLayout saved to” 之后的最后一个 `}`：尾随 stderr 不含花括号时不影响
判断；若尾随文本自带 `}`（如 `warning {x}`），`rfind('}')` 会落到尾随段而
仍判不就绪——这是 fail-closed，只白等 15 s 后 `collect-failed`，不会假就绪。
空窗口 dump 是 `type=""` 的 hollow root，不算就绪。**真实 dump 的形状是顶层
`type=""`、带 type 的 `root` 在 `children[0]`**，所以递归遍历子节点是必需的。
单测 `readiness_needs_a_real_window_not_the_bundle_string`（顶层 typed / 带尾随
warning / bundle-only / 坏 JSON）与 `readiness_counts_a_real_nested_window`
（真实嵌套形状 + 无 typed 后代）共同守住递归分支。

fake-hdc 硬门禁 `tests/integration/p5d3e.sh` 的 fake 现在对就绪探针返回
**真实形状且不含 bundle 字样**的窗口树（外层 `type=""`，`children[0]` 是
`root`，其下再挂一个 `Text`）；`ready-missing` 返回 hollow root。因此：

- 旧判据（回退 `&& text.contains(bundle)`）下成功流永远不就绪 → gate 失败；
- 新判据下成功流通过，`ready-missing` 仍按 `collect-failed` 失败。

突变自证（本批实测）：

```text
# 回退旧判据 + cargo build 后
$ ./tests/integration/p5d3e.sh        # rc=1
== success: events, JSON document, hashes and permissions
FAIL: success flow exited 1 (... HAPSIM-EMU-LAUNCH ok ... 
  HAPSIM-EMU-FAIL reason=collect-failed detail=app_window_for_com.example.app_not_ready_after_0_ms)

# 还原后
$ ./tests/integration/p5d3e.sh        # rc=0
P5D3E-INTEGRATION-OK
```

# 突变 M1（复核指出的“真机坏而门禁全绿”口子）：把
# tree_has_typed_node 的 children 递归体删成 false（只查顶层）
$ cargo test -p hapsim-run            # rc!=0：readiness_counts_a_real_nested_window panic
$ ./tests/integration/p5d3e.sh        # rc=1（真实形状的 fake 窗口树不再被识别）
# 还原后：单测绿、p5d3e rc=0

`cargo test -p hapsim-run`：46 passed（含真实嵌套形状与 hilog tag 单测）。
P6-2A 后 workspace 总数为 216（194 单元 + 22 CLI），README 的权威声明已同步。

## 8. 限制 / 未做

- 只在本机 x86_64 phone7 + llvmpipe 验证；无显示器 / 无 `/dev/kvm` 不能跑。
- 两遍截图不做像素级相等断言（时钟/光标），只锁 canonical UITree 文本/结构。
- `--via-emulator` 不点击、不做业务断言；本目录的交互与断言都在 `e2e.sh`
  （这是 P6-1B 的验证范围，不是产品契约）。
- `hilog -T` 的 tag 默认 `HAPSIM_O4`、可用 `--hilog-tag` 覆盖；`-b <bundle>`
  的窗口过滤是现有产品边界。多 ability/多窗口场景未在本批覆盖，若需要应另立 item。
- 同一 device 上请串行运行 `run --via-emulator`：guest 临时文件是固定常量，
  不支持并发。
- `e2e.sh` 故意不接入 `run-all.sh`：它需要窗口+模拟器，属于证据工具。

## 9. 复现

```bash
# 前置：/opt/command-line-tools、$DISPLAY/WAYLAND_DISPLAY、/dev/kvm、
#      $HOME/.Huawei/Emulator/deployed/phone7
tests/integration/run-all.sh                 # 含 p5d3e fake 硬门禁与真模拟器软门禁
tools/apps/complex/e2e.sh                    # 本目录两遍真实交互 + 证据
```
