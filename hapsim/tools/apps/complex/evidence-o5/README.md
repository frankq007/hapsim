# O5 录制/回放与保真度证据（P7-A + P7-B，2026-12-24）

本目录只存**小文件**：两遍录制 + 两次主机回放的比较结果、复现脚本、保真度
报告与能力差距表。帧/差异图/manifest 原件较大（每帧约 1.54 MB），不入库；
重新生成的命令见 §3/§4，入库产物的 sha 见
[fidelity/sha256sums.txt](fidelity/sha256sums.txt) 与
[comparison.txt](comparison.txt)。

## 1. P7-B ①：六步链两遍录制 + 主机回放

- 设备：phone7 模拟器（Emulator 26.0.1.200，hdc 3.2.0f），
  `O4_DEPLOYED_ROOT=/tmp/o4m/deployed`，窗口 + 软件 Mesa。
- 应用：`tools/apps/complex`（`com.hapsim.p6complex`）。`repro.sh` 每次按
  guest UDID 重新构建/签名，产物落在 app 内 `.work/dist`（gitignored；
  HAP sha256 见当趟 `WORK/build.log`）。签名产物**不入库**；仓库 `dist/`
  属于 P6 证据，repro 不再读写它。
- 脚本：`--steps default`，即 `builtin:complex-chain-v1`
  （home → detail → Back → settings → toggle → swipe；契约见
  [docs/P7-B-NOTES.md](../../../../docs/P7-B-NOTES.md) §1）。
- 结果（**当次观测**，不是跨趟保证）：两遍录制的 manifest、6 张帧、6 份
  canonical、`input/events.json` 逐字节一致；**停模拟器后**两次回放输出
  逐字节一致，回放 PNG 与录制帧逐字节相同。六步链的 canonical 断言由
  `repro.sh` 的 `assert_chain` 当场检查（不重复写进 `comparison.txt`）。
- `comparison.txt` 用当前 `repro.sh full` 的格式（头里注明脚本 commit 与
  两侧来源）。帧/canon/events 在参考环境上可复现（本次实测逐字节一致），
  但跨趟/跨环境不是保证：真实 ACE 截图受时序/抗锯齿/状态栏时钟影响；
  同一 manifest 的回放产物可跨会话逐字节复算；
  `manifest.json` 行是**该趟录制**的身份（重签 HAP 或换环境即变）；
  回放侧 `replay.json` 内嵌 `manifestSha256`、`SHA256SUMS` 又链到
  `replay.json`，所以这两个文件在同一会话的两遍回放间逐字节一致，但
  跨会话会随 manifest 身份变——不要拿它们跨会话比对。
- 稳定资产与豁免项：日志、原始 UITree（含易变 window id）、
  `record-info.json` 不参与逐字节一致，仍在 `comparison.txt` 中列两侧 sha。
- 环境身份口径同 P7-A：manifest 的 `environment.emulator/uitest/signTool`
  与 `systemImage.sha256` 可以是 `unknown`/空；replay 证明 fixture 自洽 +
  材料化确定性，不证明来源。

## 1b. P7-B ③：无人值守一条命令

`hapsim record --via-emulator --unattended` 从“模拟器未运行”开始，
自动起模拟器 → 安装 → 六步链录制 → 自检回放 → 反序卸载 → `bm dump -n`
证明 bundle 不在（`emulator/uninstall.json`）→ 停模拟器 → 才打印
`HAPSIM-RECORD-DONE`。本次真机运行的事件样本、两包 app 样本
（`tools/apps/multi-module/dist/o5-steps.txt` 自动发现）、整轮超时
（`record-timeout`）与缺显示跳过分支，见
[unattended.txt](unattended.txt)。大文件仍在工作目录，不入库。

## 2. P7-B ②：真 ACE vs D1 保真度对照

- **能力核查**：host D1 facade 只支持 `ViewPU`/`Column`/`Text`，不能渲染
  complex 既有页面（app abc 共加载 21 个全局，17 个未实现；旧文写 18，
  误含运行时自带的 `Reflect`，三 app 并集缺失 22 见
  [P8-FACADE-GAP.md](../../../../docs/P8-FACADE-GAP.md) §3）。逐项差距、
  `ark_disasm` 统计和复现命令：
  [fidelity/capability-gap.md](fidelity/capability-gap.md)。
- **对照页**：为本次对照新增 `entry/src/main/ets/pages/Fidelity.ets`（真
  ACE）与 `fidelity/page.js`（D1 facade 形式），都是仅用 Column/Text 的
  同一页面；由 `FidelityAbility` 显式启动，既有页面行为不变。
- **同页同姿势**：两侧都是 418×920 归一化应用窗口。
  - ACE：`record --steps none --ability FidelityAbility`（**当次观测**：
    两遍录制帧逐字节一致，manifest sha 相同）；
  - D1：`evidence-o5/d1_frame.sh --size 418x920`（两次渲染逐字节一致）。
- **数字**（`fidelity/report.md`）：公共区域与整图口径均为
  22,099 / 384,560 = **5.75%** 差异（显著差异 21,967 = 5.71%，通道差 >8）。
  两侧同尺寸，所以两个口径重合；工具对不等尺寸的分母语义见
  [docs/P7-B-NOTES.md](../../../../docs/P7-B-NOTES.md) §2.3。
- 差异主要来自 ACE 状态栏条带、Column 默认居中、系统字体 vs 8×8 位图
  字体（D1 字形行序实测与 ACE 相反）、无测量/换行。**这不是 facade 支持
  了未实现组件的证据，也不是门禁**。
- 差异图 `diff/0001-0001-fidelity.png` 有 1.54 MB，不入库；sha 见
  `fidelity/sha256sums.txt`。入库的 `report.json`/`report.md` 两行是干净的
  两列式，可直接 `cd fidelity && sha256sum -c sha256sums.txt`（rc=0）；
  未入库的帧/差异图/manifest 行整行注释，重生成后取消注释再逐行核对
  （命令见 §3/§4）。
- `fidelity/report.json` 的 `aceDir`/`d1Dir` 只写会话内相对占位（`ace`、
  `d1`）：当趟实际目录在 `WORK` 下（如 `/tmp/hapsim-o5-evidence/fidelity/…`），
  不把主机绝对路径写进入库证据；帧与差异图按 `fidelity/sha256sums.txt` 核对。

## 3. 复现

前置：`DISPLAY`/`WAYLAND_DISPLAY`、可读 `/dev/kvm`、DevEco
command-line-tools、已部署的 phone7 实例。另需 `.work/sysroot`、已构建的
`native/engine/out/hapsim_engine_ohos` 与 `target/debug/hapsim`
（p5d1 跑过即有）。

```bash
# P7-B ①：两遍六步链录制 + 两次主机回放 + 逐字节比较（需要设备）
tools/apps/complex/evidence-o5/repro.sh

# P7-A 两帧脚本的复算（同一脚本，切到 short）
HAPSIM_O5_STEPS=short tools/apps/complex/evidence-o5/repro.sh

# P7-B ②：两遍 ACE 录制 + 两次 D1 渲染 + compare_frames.py（需要设备）
tools/apps/complex/evidence-o5/repro.sh --fidelity

# 只复算入库 fixture（不需要设备）：两遍 replay + 逐字节比较
tools/apps/complex/evidence-o5/repro.sh --replay-only /tmp/hapsim-o5-replay
```

- 两个设备模式会：起模拟器 → 按 guest UDID 重新构建/签名 → 录制/渲染 →
  **停模拟器** → 主机回放或 D1 渲染 → `cmp`/报告 → 停模拟器。缺前置时
  打印 `HAPSIM-RECORD-SKIPPED reason=…` 并 **exit 2**，不伪装成功。
- `repro.sh` 把 `HAPSIM_EMU_READY_MS` 默认设为 120000：本机装包后首个
  窗口有时远慢于 CLI 的 15 s 默认。
- record/replay/对比工具都没有自动门禁，也不接 `run-all`。

单独手工跑：

```bash
HDC=/opt/command-line-tools/sdk/default/openharmony/toolchains/hdc
hapsim record --via-emulator --out /tmp/o5/run1 \
  --hap tools/apps/complex/dist/entry-default-signed.hap \
  --bundle com.hapsim.p6complex --steps default --hdc "$HDC" \
  --hilog-tag HAPSIM_P6 --profile config/profiles/phone.json
hapsim replay --bundle com.hapsim.p6complex \
  --manifest /tmp/o5/run1/manifest.json --out /tmp/o5/out1

# 保真度对照的 ACE 侧（单帧；先构建含 Fidelity 页的 HAP 到 gitignored 目录）
tools/apps/complex/build.sh --device-id "$(hdc shell bm get -u | tr -d '\r')" \
  --out tools/apps/complex/.work/dist
hapsim record --via-emulator --out /tmp/o5/fidelity-ace \
  --hap tools/apps/complex/.work/dist/entry-default-signed.hap \
  --bundle com.hapsim.p6complex --ability FidelityAbility --steps none \
  --hdc "$HDC" --hilog-tag HAPSIM_P6 --profile config/profiles/phone.json
# D1 侧
mkdir -p /tmp/o5/d1
tools/apps/complex/evidence-o5/d1_frame.sh \
  --out /tmp/o5/d1/0001-fidelity.png --size 418x920
# 比较
python3 -I tools/o5/compare_frames.py --ace /tmp/o5/fidelity-ace/frames \
  --d1 /tmp/o5/d1 --out /tmp/o5/compare
```

## 4. 事件样本（六步链）

以下是一趟真实录制（run3）的事件样本：坐标按当步 UITree 的 bounds 现算，
重跑可能差 1 px（DESIGN 的格式示例把同一 swipe 写成 `y2=854`）。

```text
HAPSIM-RECORD-INPUT seq=1 kind=click id=p6_item_0 x=628 y=1388 duration_ms=0
HAPSIM-RECORD-INPUT seq=2 kind=key id=Back duration_ms=0
HAPSIM-RECORD-INPUT seq=3 kind=click id=p6_home_settings x=455 y=2256 duration_ms=0
HAPSIM-RECORD-INPUT seq=4 kind=click id=p6_settings_toggle x=740 y=495 duration_ms=0
HAPSIM-RECORD-INPUT seq=5 kind=swipe id=p6_settings_rows x=628 y=2328 x2=628 y2=853 velocity=20000
HAPSIM-RECORD-DONE steps=6 frames=6 out=/tmp/o5/run3 manifest_sha256=2cd9…
HAPSIM-REPLAY-DONE steps=6 frames=6 out=/tmp/o5/out3 report_sha256=534f…
```

设备帧约 1256×2760，超过 D1 的 2,097,152 像素上限；录制按固定比例最近邻
缩放到应用窗口内的 418×920（`crop` 记录原矩形），PNG 落在 D1 剖面与
2 MiB 文件上限内。回放只校验帧的 `w`/`h` 与 PNG 尺寸；`crop` 是录制
来源的审计字段，回放**不重做裁切**。

## 5. 入库 fixture 与体积策略

`tests/fixtures/o5/` 仍是 P7-A 的**真实录制裁剪**（两帧，300×120，
322,759 B），`tests/fixtures/o5-synthetic/` 仍是 48×32 合成附加 fixture。
P7-B 六步链的全部帧合计约 9 MB，**不裁剪入库**（任务允许；避免再造一个
不代表完整链路的 fixture）；`p7a-replay.sh` 继续以两帧 fixture 为硬门禁
正例。

`repro.sh` 写出的大文件位于 `WORK`（默认 `/tmp/hapsim-o5-evidence`）；
仓库里的 `comparison.txt` 与 `fidelity/` 是一次完整运行的快照。
