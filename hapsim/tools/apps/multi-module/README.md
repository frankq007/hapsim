# P6-2B 多模块 demo：entry HAP + shared HSP

状态：**评估用 demo（2026-12-24）**。用 DevEco 命令行工具链构建一个真实的
两模块应用：`entry`（HAP）依赖 `library`（HSP，`module.type=shared`）。entry
首页从 HSP 导入常量与函数，因此缺少 HSP 时应用无法加载页面，而不是显示空白
标签。

本目录不是 gate：`tests/integration/run-all.sh` 不调用它。构建与签名只依赖
`/opt/command-line-tools`（hvigorw/ohpm/SDK/node/java）和 `/dev/kvm` 模拟器，
由人手动运行。评估结论与实测矩阵见
[docs/P6-MULTI-MODULE.md](../../../docs/P6-MULTI-MODULE.md)。

## 结构

```text
tools/apps/multi-module/
  AppScope/app.json5                 bundle com.hapsim.p6multi
  build-profile.json5                modules: entry + library；SDK 26.0.0
  build.sh                           构建 entry HAP + library HSP 并分别签名
  entry/                             HAP（mainElement=EntryAbility，pages/Index）
    oh-package.json5                  dependencies: { library: file:../library }
    src/main/module.json5             type=entry，deliveryWithInstall=true
    src/main/ets/pages/Index.ets      import { MULTI_LABEL, buildLabel } from 'library'
  library/                           HSP（module.type=shared）
    oh-package.json5                  main: src/main/ets/Index.ets
    hvigorfile.ts                     hspTasks
    src/main/module.json5             type=shared
    src/main/ets/Index.ets            导出 MULTI_LABEL/buildLabel
  dist/                               签名 HAP/HSP、.sha256、build.log（可重建）
  evidence/                           预检/安装/启动/失败矩阵的命令输出与证据
```

## 构建

```sh
# 需要模拟器 UDID（hdc shell bm get -u）；debug profile 会把它写进 device-ids
O4_DEVICE_ID=<udid> tools/apps/multi-module/build.sh
```

`build.sh` 先 `ohpm install --all`（把本地 `library` 链进 `entry/oh_modules`），
再 `hvigorw assembleHap` + `assembleHsp`，最后用 SDK 自带的 OpenHarmony
release 证书和 debug profile 分别签名 entry HAP 与 library HSP。**必须两个都
签名**：模拟器拒绝未签名/ release 类型 bundle。

产物：

```text
dist/entry-default-signed.hap      entry HAP
dist/library-default-signed.hsp    shared HSP
dist/entry-default-unsigned.hap    hvigor 原始产物（不入库）
dist/library-default-unsigned.hsp  hvigor 原始产物（不入库）
dist/build.log                     hvigor + ohpm 输出
```

## 运行（P6-2C 窄口径）

`run --via-emulator` 接受重复 `--hap`；列表就是安装顺序，设备上必须
**HSP 先、entry 后**。CLI 不解析依赖、不重排：

```sh
hapsim run com.hapsim.p6multi \
  --hap dist/library-default-signed.hsp \
  --hap dist/entry-default-signed.hap \
  --via-emulator --hilog-tag HAPSIM_P6MULTI \
  --data-root /tmp/hapsim-multi --instance p6multi
```

成功时 stdout 是一个 JSON，`packages` 按顺序记录两个包的 role/sha/install，
`appStarted=true`，UITree 含 `FROM-HSP-LIBRARY`。只给 entry（或把 entry
放在 HSP 前）不会假绿：设备安装失败 → `install-failed`、exit 1、无证据
文件；已经装上的包会按反序回滚（entry 在前时另打
`HAPSIM-WARN emulator-entry-not-last`）。回滚不区分本次新装与原有安装。
引擎路径（`run --hap` 不带 `--via-emulator`）仍只接受单个 HAP。

## O5 步骤脚本样本

`dist/o5-steps.txt` 是 P7-B ③ 的非 complex app 样本：`hapsim record
--unattended` 在入口 HAP 同目录自动发现它（也可用 `--steps-file` 显式指定），
录制一帧并断言 `P6 MULTI-MODULE HOME` 与 HSP 提供的
`P6-LIBRARY: FROM-HSP-LIBRARY`。真实运行事件与卸载证明见
[../complex/evidence-o5/unattended.txt](../complex/evidence-o5/unattended.txt)。

## 关键事实

- 一个 HAP 只带一个 `module.json`，其 `module.type` 是 `entry` 或 `feature`；
  HSP 的 `module.type` 是 `shared`。没有“单文件多 module”形态。
- entry 的 `module.dependencies` 会列出 HSP：
  `[{"moduleName":"library","versionCode":1000000}]`。HAR 依赖被编进 HAP，
  不会出现在这里。
- 两个包的 `pack.info` 各自只列自己的一个 module；HSP 依赖不在 `pack.info`
  里，`module.dependencies` 才是权威信号。
- 安装顺序必须是 **HSP 先、entry 后**；反过来 entry 的安装会失败
  （`hdc install` 仍返回 rc=0，只有消息里报依赖缺失）。卸载整个 bundle 一次
  移除两者；只 `bm uninstall -m library` 会让 entry 启动后立即退出。
