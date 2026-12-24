# O5 录制/回放证据（P7-A，2026-12-24）

本目录只存**小文件**：一次真模拟器两遍录制 + 两次主机回放的比较结果与
复现脚本。帧/MANIFEST 原件较大（每帧约 1.5 MB），不入库；重新生成的
命令见下。

## 1. 本次实跑

- 设备：phone7 模拟器（Emulator 26.0.1.200，hdc 3.2.0f），
  `O4_DEPLOYED_ROOT=/tmp/o4m/deployed`，窗口 + 软件 Mesa。
- 应用：`tools/apps/complex`（`com.hapsim.p6complex`）。本次按 guest UDID
  重签，运行用 HAP sha256
  `09c4a58433662e9ee8cca17256d1d3f9b5d73716fea9cb2dbe854e165d62afce`；
  该签名产物**不入库**，仓库里的 `dist/` 已还原为 P6 证据引用的
  `70e2f28c…`，`repro.sh` 会按当时 UDID 重新构建。
- 脚本：内置两步 `capture:01-home-initial;click:p6_home_tap;capture:02-home-tap`。
- 结果：两遍 `record` 的 manifest/帧/canonical/`input/events.json`
  逐字节一致；模拟器**停止后**两遍 `replay` 输出逐字节一致，且输出
  PNG 与录制帧逐字节相同。canonical 断言 `P6-COUNT: 0` → `P6-COUNT: 1`。
  完整 sha 与 `cmp` 结论见 [comparison.txt](comparison.txt)（每个比较
  对象列两侧 sha 与 `cmp` rc）。
- **环境身份的口径**：manifest 的 `environment.emulator/uitest/signTool`
  与 `systemImage.sha256` 可以是 `unknown`/空（record 探测失败时不伪造
  版本），所以入库 fixture **不能仅凭仓库内容独立重建来源**；`replay`
  证明的是 fixture 自洽 + 材料化确定性，不是来源真实性。上面的
  Emulator/hdc 版本只是本次证据说明，不进 fixture。两遍一致也只证明
  同一环境内的确定性；来源由本文件的人工两遍录制记录与镜像/版本钉住
  支撑。

首次实跑暴露的两个确定性边界（已修，见
[docs/P7-A-O5-DESIGN.md](../../../docs/P7-A-O5-DESIGN.md) §1.2/§1.4）：

- 原始 UITree dump 含窗口 id（`hashcode`/`hierarchy`/`hostWindowId` 随
  启动变化），因此 manifest **不带** `rawSha256`（路径仍记录，原始文件由
  `SHA256SUMS` 覆盖）；canonical 已去掉这些字段，其 sha 必填。
- `hilog -x` 是环快照，日志不参与 manifest 身份；日志仍落盘并由
  `SHA256SUMS` 覆盖，回放把 `logs/` 当作可选证据。

## 2. 复现

前置：`DISPLAY`/`WAYLAND_DISPLAY`、可读 `/dev/kvm`、DevEco
command-line-tools、已部署的 phone7 实例。

```bash
# 只复算入库 fixture（不需要设备）：两遍 replay + 逐字节比较
tools/apps/complex/evidence-o5/repro.sh --replay-only /tmp/hapsim-o5-replay

# 完整两遍录制 + 两遍回放（需要设备）
# 默认 O4_DEPLOYED_ROOT=/tmp/o4m/deployed；输出目录默认 /tmp/hapsim-o5-evidence
tools/apps/complex/evidence-o5/repro.sh
```

完整分支会：起模拟器 → 按 guest UDID 重新构建/签名 → 连录两遍 →
**停模拟器** → 主机回放两遍 → `cmp`/`diff` 比较 → 写 `comparison.txt`
→ 停模拟器。缺设备/hdc/显示等前置时打印 `HAPSIM-RECORD-SKIPPED
reason=…` 与缺失项并 **exit 2**，不伪装成功。record 本身没有自动门禁，
也不接 `run-all`。

单独手工跑：

```bash
HDC=/opt/command-line-tools/sdk/default/openharmony/toolchains/hdc
hapsim record --via-emulator --out /tmp/o5/run1 \
  --hap tools/apps/complex/dist/entry-default-signed.hap \
  --bundle com.hapsim.p6complex --hdc "$HDC" \
  --hilog-tag HAPSIM_P6 --profile config/profiles/phone.json
hapsim replay --bundle com.hapsim.p6complex \
  --manifest /tmp/o5/run1/manifest.json --out /tmp/o5/out1
cmp /tmp/o5/out1/frames/0001-01-home-initial.png \
    /tmp/o5/run1/frames/0001-01-home-initial.png
```

## 3. 事件样本

```text
HAPSIM-RECORD-START bundle=com.hapsim.p6complex out=/tmp/o5/run1 hap_sha256=09c4... device_sha256=6460...
HAPSIM-RECORD-LOG seq=1 lines=6 truncated=0
HAPSIM-RECORD-STEP seq=1 id=01-home-initial frame=1 w=418 h=920 sha256=926f... ui_sha256=4ab7...
HAPSIM-RECORD-INPUT seq=1 kind=click id=p6_home_tap x=455 y=1199 duration_ms=0
HAPSIM-RECORD-LOG seq=2 lines=7 truncated=0
HAPSIM-RECORD-STEP seq=2 id=02-home-tap frame=2 w=418 h=920 sha256=4461... ui_sha256=3a23...
HAPSIM-RECORD-DONE steps=2 frames=2 out=/tmp/o5/run1 manifest_sha256=c72d...
HAPSIM-REPLAY-START bundle=com.hapsim.p6complex manifest=/tmp/o5/run1/manifest.json manifest_sha256=c72d...
HAPSIM-REPLAY-FRAME seq=1 sha256=926f... ok
HAPSIM-REPLAY-UITREE seq=1 canon_sha256=4ab7... ok
HAPSIM-REPLAY-FRAME seq=2 sha256=4461... ok
HAPSIM-REPLAY-UITREE seq=2 canon_sha256=3a23... ok
HAPSIM-REPLAY-DONE steps=2 frames=2 out=/tmp/o5/out1 report_sha256=2bb1...
```

设备帧约 1256×2760，超过 D1 的 2,097,152 像素上限；录制按固定比例
最近邻缩放到应用窗口内的 418×920（`crop` 记录原矩形），因此 PNG 落在
D1 剖面与 2 MiB 文件上限内。这是设计 §1.1 上限与完整设备帧尺寸的
已知冲突，回放按 manifest 的 `w/h/crop` 复算。

## 4. 入库 fixture：真实录制裁剪

全窗口帧在 D1 stored-deflate 剖面下约 **1.54 MB/帧**（418×920，两帧就
超过设计给的 <1 MiB 预算），所以入库 fixture 不是全窗口，也不是合成
数据，而是**从本次真实录制裁剪**：

- 归一化 crop `[0,320,300,440]`（300×120），折算设备坐标
  `[0,960,901,1320]`；同时覆盖 `P6-COUNT` 行与 `TAP` 按钮，两帧唯一
  变化的像素 `[142,341]-[175,406]` 全在区域内。
- 每帧 144,198 B；`tests/fixtures/o5/` 总计 322,759 B。
- manifest 的帧尺寸/`crop`/`maskRects`/sha 与 `finalState.frameSha256`
  按裁剪重写；canonical、`input/events.json`、`hap.sha256`
  （`09c4a584…`，本次真实签名 HAP）沿用同一录制。
- 复现：`python3 -I tools/o5/crop_fixture.py --recording /tmp/o5/run3
  --out tests/fixtures/o5 --crop 0,320,300,440 --force`。

`tests/fixtures/o5-synthetic/` 是 48×32 的**合成**附加 fixture
（`tools/o5/make_fixture.py`），只用于 PAM/RGBA 与尺寸边界，不再作为
主正例，也不冒充真实 ACE 证据。`repro.sh` 仍可重放全窗口录制（大文件
不入库）；真实渲染只发生在 `record` 时的模拟器上，`replay` 不重跑 ACE，
也不改变 `appStarted=false`。
