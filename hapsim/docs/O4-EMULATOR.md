# O4：在真机模拟器上跑真实 HAP

> 状态：**P5-D4-O4 验证完成（2026-12-24）**。
> 结论：在 WSL2 + KVM + WSLg 的本机环境里，HarmonyOS 7.0.0.130 / API 26
> x86_64 模拟器真实安装、启动并渲染了本次构建的 ArkTS HAP；截图、UITree、
> 点击后的状态变化与 hilog 均已留证。**headless（`-noWindow`）在本机不可行**；
> 可行路径是窗口 + 强制 Mesa llvmpipe。
>
> 本文件描述 O4 的验证环境、脚本、证据与边界。§1–§6、§8–§10 是 O4 的
> 验证记录，其脚本不会被 `run-all.sh` 调用。**§7 是例外**：它描述已实现的
> 产品路径 `hapsim run --via-emulator`（默认关闭），其 fake-hdc 硬门禁
> `tests/integration/p5d3e.sh` 与真模拟器软门禁
> `tests/integration/p5d3e-real.sh` 已接入 `run-all.sh`。产品路径不改变
> `appStarted=false`（engine 路径）、D0/D1/D2 契约或既有引擎语义；例外
> 只在 `--via-emulator` 自己的 JSON/事件契约（DESIGN §19）。

## 1. 角色分工：hapsim 与模拟器各做什么

| 面 | hapsim（本仓） | 模拟器（O4 外部 oracle） |
|---|---|---|
| HAP 装配 | 负责：读 `module.json5`/资源/abc，产出装配结果 | 不参与 |
| 静态校验 | 负责：入口、权限、profile、签名链等静态判定 | 不参与 |
| 日志/退出码契约 | 负责：稳定的 event、typed error、exit code | 不参与 |
| 真实执行 | **不负责**：进程内不跑完整 ACE/RS | 负责：真实 HarmonyOS 完整栈执行 HAP |
| 渲染/像素 | 不负责（无真 GPU 路径） | 负责：真实窗口、真实合成、真像素 |
| UITree | 不负责 | 负责：`uitest dumpLayout` 的真实树 |
| 确定性 | 负责（可重放的部分） | 不保证；用 canonical 投影与像素区域比较来收敛 |

一句话：**hapsim 保留装配/静态/校验/契约面，O4 把“真跑”外包给模拟器**。
模拟器是“真值/像素 oracle”，不是 hapsim 进程内的 ACE 替代品。

## 2. 环境与版本（可复核）

完整清单与 SHA-256 在
[`tools/emulator/evidence/environment/versions.txt`](../tools/emulator/evidence/environment/versions.txt)
与 [`hashes.txt`](../tools/emulator/evidence/environment/hashes.txt)。

```text
host        WSL2 Linux 6.6.87.2-microsoft-standard-WSL2, 20 CPU / 15 GiB
            /dev/kvm 存在且用户在 kvm 组
            WSLg DISPLAY=:0 / WAYLAND_DISPLAY=wayland-0
            无 /dev/dri；有 /dev/dxg；Mesa 23.2.1（llvmpipe/d3d12）
emulator    HarmonyOS Emulator 26.0.1.200
            /opt/command-line-tools/emulator/Emulator
            sha256 ab78e1f785e34a9444294aa12ac6dbc2912933ddf34f9ee43e4647b2399dc750
instance    phone7
            HarmonyOS 7.0.0(26.0.1), softwareVersion 7.0.0.130, api 26.0.1
            x86_64, 4 vCPU, 4 GiB RAM, 1256x2760
base image  ~/Library/Huawei/Sdk/system-image/HarmonyOS-7.0.1/phone_all_x86/
            system.img   3,670,016,000 B  sha256 93188e74…81b363
            vendor.img     209,715,200 B  sha256 af77c45b…018e64
            sys_prod.img   838,860,800 B  sha256 5be1f092…ed53ab
            ramdisk.img      2,756,294 B  sha256 5fde3e04…c705057
            bzImage         10,248,256 B  sha256 afc278b6…14ceb3
guest       Linux 5.10.210 #1 SMP x86_64 Toybox
            product emulator 7.0.0.130(SP8DEVC00E999R4P11)
            UDID 454D5504C4E5805838360776889C1EEB84CA9A122531F7061931D00000000000
hdc         Ver 3.2.0f, target 127.0.0.1:5555（恰好一个）
toolchain   hvigorw 6.26.22, ohpm 26.0.1.220, bundled node v24.14.1
            SDK 26.0.1.130（HarmonyOS 26.0.1 Release, API 26）
signing     SDK 自带 OpenHarmony.p12（debug，口令 123456）、
            OpenHarmonyProfileDebug.pem、hap-sign-tool.jar
```

**实例副本优先**：`start.sh` 先把 `~/.Huawei/Emulator/deployed/phone7`
复制到 `$O4_WORK/deployed/phone7`，再改副本 `config.ini` 的 `instancePath`；
原实例的 qcow2/config SHA-256 在运行前记录，运行中不写。`--reset` 只删除副本。

**GPU 路径**：默认
`LIBGL_ALWAYS_SOFTWARE=1 MESA_LOADER_DRIVER_OVERRIDE=llvmpipe GALLIUM_DRIVER=llvmpipe`。
guest `Log/qemu.log` 显示 `gl renderer:llvmpipe (LLVM 15.0.7, 256 bits)`，
guest `libdgles` 经 emulator 的 express-gpu（`/dev/teleport_express`）到达
host 的软件光栅。**不要**用默认 D3D12 路径，也不要 `-noWindow`：
两者在本机都会让 guest foundation 崩溃并触发 kernel panic（见 §9）。

## 3. 目录

```text
tools/emulator/
  common.sh            共享默认值、恰好一个 hdc target、实例副本、sha
  start.sh             复制实例并启动，等待 "Guest OS Boot Completed"
  stop.sh              Emulator -stop，必要时 SIGTERM/SIGKILL
  install.sh           hdc install -r，解析成功/失败
  launch.sh            aa start -a EntryAbility -b <bundle>（--stop 为强制停止）
  screenshot.sh        snapshot_display + file recv，校验 PNG magic
  dump.sh              uitest dumpLayout + file recv，校验 JSON
  click.sh             用 UITree bounds 的中心点击指定 inspector id
  collect.sh           UITree + PNG + hilog + 断言 + SHA256SUMS
  verify_uitree.py     canonical id|type|text、状态断言、bounds/center
  png_sample.py        纯 Python PNG 采样/比较（无图像库依赖）
  app/                 真实 ArkTS 源码、构建与签名脚本
  evidence/            已入库证据（见 §7）
docs/O4-EMULATOR.md    本文件
```

所有 `*.sh` 都是 `set -euo pipefail`；参数错误、工具缺失、target 数量不对、
guest 命令失败、传输失败、断言失败都返回**明确非零 rc**，没有静默回退。

## 4. 最小可用流程

```bash
cd tools/emulator
./start.sh
./install.sh app/dist/entry-default-signed.hap
./launch.sh
./collect.sh --out /tmp/o4/final-initial --state initial
./click.sh o4_button
./collect.sh --out /tmp/o4/final-clicked --state clicked
./stop.sh
```

实测时间：冷启动到 `Guest OS Boot Completed` **58.9 s**（脚本报 60，2 s 轮询）；
VM 起来后一次完整 cycle（force-stop → launch → initial collect → click →
clicked collect）**11.4 s**。安装本 HAP 约 1 s 级；`stop.sh` **1.0 s** 干净停机。

### 4.1 脚本退出码

| 脚本 | rc | 含义 |
|---|---|---|
| `start.sh` | 0 | 已 boot 且恰好一个 hdc target |
| | 2 | 用法错误 |
| | 3 | 缺工具/实例/显示 |
| | 4 | 该实例已在运行 |
| | 5 | boot 超时 |
| | 6 | 进程提前退出 |
| | 7 | hdc target 数不是 1 |
| `stop.sh` | 0 | 已停或本来就停 |
| | 5 | 只能 SIGKILL |
| `install.sh` | 0/2/3/6/7 | 成功/用法/缺文件/ target 数/guest 报安装失败 |
| `launch.sh` | 0/2/3/6/7 | 成功/用法/缺工具/target 数/guest 报失败 |
| `screenshot.sh` | 0/2/3/6/7/8 | 成功/用法/缺工具/target 数/guest 失败/传输或大小失败 |
| `dump.sh` | 0/2/3/6/7/8 | 成功/用法/缺工具/target 数/uitest 失败/JSON 无效 |
| `click.sh` | 0/2/3/6/8/9 | 成功/用法/缺工具/target 数/几何失败/点击失败 |
| `collect.sh` | 0/2/6/7/8/9 | 成功/用法/target 数/采集失败/传输失败/断言失败 |

`common.sh` 的 `o4_hdc_target` 只接受**恰好一个** target：0 个或多个都返回
rc 6，并打印原始 `hdc list targets`，绝不猜设备。

### 4.2 环境变量

| 变量 | 默认 | 用途 |
|---|---|---|
| `O4_CLT_ROOT` | `/opt/command-line-tools` | CLI 根 |
| `O4_EMULATOR` | `$O4_CLT_ROOT/bin/Emulator` | 模拟器可执行 |
| `O4_HDC` | `$O4_CLT_ROOT/sdk/default/openharmony/toolchains/hdc` | hdc |
| `O4_INSTANCE` | `phone7` | 实例名 |
| `O4_WORK` | `/tmp/o4` | 副本、日志、默认证据根 |
| `O4_DEPLOYED_ROOT` | `$HOME/.Huawei/Emulator/deployed` | 原实例父目录 |
| `O4_IMAGE_ROOT` | `$HOME/Library/Huawei/Sdk` | base image 根 |
| `O4_BUNDLE` | `com.hapsim.o4demo` | 演示应用 bundle |
| `O4_ABILITY` | `EntryAbility` | 入口 ability |
| `O4_EVIDENCE_DIR` | `$O4_WORK/evidence` | `collect.sh` 默认输出 |
| `O4_BOOT_TIMEOUT` | 300 | boot 等待秒数 |
| `O4_MAX_RUNTIME` | 14400 | 模拟器硬超时 |
| `O4_GPU_MODE` | `llvmpipe` | `llvmpipe`/`d3d12`/`auto` |

## 5. 演示应用（真实 ArkTS，不是合成 fixture）

源码在 `tools/emulator/app/`，不是 `tests/hap/` 里的合成 fixture。
页面 `entry/src/main/ets/pages/Index.ets` 有：

- `Text` 标题与 bundle 名（inspector id `o4_title`/`o4_bundle`）；
- 一个 `Row` 色块 `#FF3366`（`o4_swatch`），用于像素采样；
- 计数 `Text`（`o4_count`）、`Button`（`o4_button`）、末次动作 `Text`
  （`o4_last`）；点击把 `@State count` 加一，并写 hilog
  `HAPSIM-O4-TAP count=N`；
- `EntryAbility` 在生命周期各点写 `HAPSIM-O4-ABILITY-CREATE`、
  `HAPSIM-O4-WINDOW-STAGE-CREATE`、`HAPSIM-O4-CONTENT-LOADED pages/Index` 等。

构建/签名：

```bash
cd tools/emulator/app
./build.sh --profile-type debug --device-id <guest UDID>
# 产物：dist/entry-default-signed.hap 与 .sha256
```

- 无第三方 har 依赖（`oh-package.json5` 的 `dependencies`/`devDependencies`
  均为空；`ohpm list` 只有根节点）。
- debug profile 的 `device-ids` 钉住 guest UDID；**release 签名的 HAP 会被
  模拟器拒绝**（`Release bundle cannot be installed`，code 9568402），所以
  验证用 debug 构建。
- HAP：`dist/entry-default-signed.hap`，61,828 B，
  sha256 `165b2d33a86d21c495d9fc7ae70e087f01440ac5f91fb9ea5afc5732018d282c`。
  小于 5 MB，随源码入库；可用 `build.sh` 重建。
- 图标由 `make_icons.py` 用纯 zlib 确定性生成，不依赖外部素材。

## 6. 证据与复现方法

已入库证据在 `tools/emulator/evidence/`：

```text
environment/versions.txt          版本
environment/hashes.txt            base image/实例/工具/签名材料 sha
environment/boot-success.txt      成功启动的命令、时间、GL 行、hdc、UDID
environment/headless-failure.txt  -noWindow 失败证据
environment/d3d12-failure.txt     默认 D3D12 失败证据
environment/successful-run/       Emulator.log/qemu.log/start.log
initial/                          初始态：uitree.json、uitree-canon.txt、
                                  screenshot.png、hilog.txt、pixel-check.txt、
                                  SHA256SUMS、pixel-diff-run1-vs-run{2,3}.txt
clicked/                          点击后同结构
```

关键 SHA-256：

```text
initial/uitree.json        0d735d5770b98d692314c1ccfdec16b9ce47f34ffdf52c5be308acb9c27061cd
initial/uitree-canon.txt   9965c156e23427a669ea30fb29f3d3283b13d49ccdff63b1f3bcf5cc0e131782
initial/screenshot.png     7896c5249467da788652b38f72e0391ecb744dd83ed4a9b326a1286ab90d91f5
clicked/uitree.json        8d26e5e7a9c628750731996bcd0f7925e13b1aadc5a9a7ce26ba5303c18e5ff4
clicked/uitree-canon.txt   93b9914149c8f01b91a3ee6a96481530a418e4940756664bedf2af24a6c0e22d
clicked/screenshot.png     64104b7780eda4e739738a67ff900a2310b68234e5d2ec595b91bda013bc7d31
```

### 6.1 UITree：比 canonical，不比原始字节

`uitest dumpLayout` 的原始 JSON 每次启动都会变 `hostWindowId`/`hashcode`/
`hierarchy`（ROOT28 → ROOT29 等），其余内容相同。因此断言落在
`uitree-canon.txt` 的稳定投影：

```text
id|type|text
```

初始态与点击态分别断言 `o4_count`、`o4_button`、`o4_last` 的文本。三轮
（run1/run2/run3）的 canonical 文件逐字节相同。`SHA256SUMS` 仍保留原始
`uitree.json` 的 sha 作为来源记录，但**不要**用原始 sha 判断复现性。

### 6.2 截图：区域比较

`png_sample.py` 用 `zlib` 解码 8-bit 非隔行 PNG（colour type 0/2/4/6），
不依赖 Pillow。比较同态截图的 `y >= 400` 区域（排除状态栏时钟），容差 2：

```bash
python3 -I tools/emulator/png_sample.py evidence/initial/screenshot.png \
  --diff /tmp/o4/final-initial/screenshot.png \
  --diff-region 0,400,1256,2760 --tolerance 2 --max-diff-pixels 0
```

三轮同态截图 **0 像素差**；整图差异只剩状态栏时钟 bbox（run1-vs-run2
`171,49-230,89`，run1-vs-run3 `201,49-230,88`）。像素断言还确认
`o4_swatch` 采样为 `#FF3366`、背景为 `#F2F4F8`（容差 2）。

## 7. 已实现的产品路径：`hapsim run --via-emulator`

> 状态：**已实现（2026-12-24）**。本节取代原先的“未来接口草案”；
> 草案里的步骤、typed error 与“不猜设备/不静默回退”的原则被保留，但
> 最终契约以本节的 CLI/事件/退出码为准。默认关闭，关闭时既有 engine
> 路径逐字节不变（`tests/integration/golden/` 的 golden 快照锁住）。

### 7.1 命令与开关

```bash
hapsim run <bundle> --hap <signed.hap> [--hap <more.hsp> ...] --via-emulator   [--emulator-dir DIR] [--device-id ID] [--hilog-tag TAG] [--evidence-dir DIR] [--hdc PATH]   [--instance NAME] [--data-root DIR] [--profile NAME|FILE] [--timeout SEC]
```

| 开关 | 默认 | 说明 |
|---|---|---|
| `--via-emulator` | off | 走模拟器执行路径；**不启动 engine** |
| `--emulator-dir DIR` | `$HOME/Huawei/Emulator` | hdc 推导根；只在 `--via-emulator` 下可用 |
| `--device-id ID` | 无 | 指定唯一 hdc target；不给时必须恰好一个 |
| `--hilog-tag TAG` | `HAPSIM_O4` | 采证的 hilog tag；只在 `--via-emulator` 下可用。TAG 必须匹配 `^[A-Za-z0-9_.-]+$` 且首字符不得为 `-`（guest 的 hilog 会把 `-r`/`-x`/`--help` 当自己的选项，采到错内容；非空；它进入 hdc 的单个 remote-shell 参数，所以不允许空格/分号/引号/`$` 等），非法值在任何 HAP 读取/hdc 调用前以 usage error、exit 2 拒绝 |
| `--evidence-dir DIR` | `<instance>/evidence` | 证据目录；相对路径按实例目录解析，词法规范化后必须留在实例根内 |
| `--hdc PATH` | 见 7.2 | 测试/产品 hook；只在 `--via-emulator` 下可用 |

`--via-emulator` 与 engine 开关**互斥**（fail closed，exit 2，错误同时
点名两个 flag）：`--with-arkui`、`--with-wm`、`--with-etsstdlib`、
`--frame-out`/`--frame-size`/`--frame-format`/`--frame-force`、
`--trace-sa`、`--config-only`、`--dry-run`。`--hap` 是必需的（预检需要
真实 HAP）。反向也成立：`--emulator-dir`/`--device-id`/`--hilog-tag`/
`--evidence-dir`/`--hdc` 不带 `--via-emulator` 是显式错误。

**重复 `--hap`（P6-2C，窄口径 HSP）**：只在 `--via-emulator` 下允许；
列表就是**安装顺序**，位置不决定角色。CLI 在任何 data root 写入或 hdc
调用之前预检每个包（`hapsim_hap::preflight_with(EmulatorPackage)`）。
单 `--hap` 也走这个预检：声明 `module.dependencies` 的 entry 不再于预检
exit 2，而是进入安装、由设备以 `install-failed`（exit 1）失败——这正是
“只给 entry 不装 HSP 就失败、无假绿”的真机矩阵第 1 项；`hapsim <hap>`
与 engine 路径的 P6-2B `hap-module-dependency` 拒绝逐字不变。然后要求：
- 恰好一个 `module.type != "shared"` 的包是 entry；它的 bundle/ability
  用于启动，它的路径与 sha 是顶层 `hap`/`hapSha256`；
- 其余每个包必须 `module.type == "shared"`（HSP）；
- 所有包 `app.bundleName` 相同（也等于位置参数 `<bundle>`）；
- 每个包的 `module.name` 匹配 `^[A-Za-z0-9_.]+$`（entry 与 HSP 都会
  进入回滚的 remote-shell 参数；单 `--hap` 无回滚命令，不额外限制）。

角色错误（0 个或多于 1 个非 shared 包、HSP module 名不是 token）是
`hap-package-role`；bundle 不一致是 `hap-bundle-mismatch`；两者都 exit 2、
零副作用。**不做依赖解析、不重排、不扫描同目录找 HSP**：entry 不是最后
一个包时只打一条 `HAPSIM-WARN emulator-entry-not-last`（stderr，不阻断、
不改 exit），然后照常按给定顺序安装，由设备失败并按反序回滚。

### 7.2 hdc 解析顺序

1. `--hdc PATH`（必须是可执行普通文件；不可用即 `hdc-missing`，不回退）；
2. `$HAPSIM_HDC`（同样 fail closed）；
3. `<emulator-dir>/../command-line-tools/sdk/default/openharmony/toolchains/hdc`；
4. `PATH` 上的 `hdc`。

都没有 → `HAPSIM-EMU-FAIL reason=hdc-missing`（exit 2）。

### 7.3 步骤

```text
HAP 预检（既有 hapsim_hap::preflight_with，hap-* 错误契约不变）
  → data root / 实例目录（与 run 相同的数据根契约）
  → evidence 目录（创建 0700，逐级 lstat）
  → hdc 解析
  → hdc list targets（argv，无 host shell）
  → [START]
  → 按给定顺序逐包 hdc -t <id> install -r <pkg>   [INSTALL pkg=i/n ...]
    每包都必须看到 install bundle successfully（hdc rc=0 不算成功）；
    任一包失败 → 反序卸载本次已安装的包（best-effort）→ [ROLLBACK ...]
    → install-failed、无采证、exit 1
  → [INSTALL ok]（全部安装成功后一条汇总事件）
  → hdc -t <id> shell "aa force-stop <bundle>"              （best-effort 冷启动）
  → hdc -t <id> shell "aa start -a <ability> -b <bundle>"   [LAUNCH]
  → 固定 settle（默认 3 s，HAPSIM_EMU_SETTLE_MS 可调，受 --timeout 约束）
  → 就绪等待：轮询 uitest dumpLayout，直到输出含 DumpLayout saved to 且
    dump 描述一个真实窗口（至少一个 attributes.type 非空的节点；不再要求
    应用内容里出现 bundle 字样）（默认上限 15 s，HAPSIM_EMU_READY_MS 可调；
    超时 collect-failed）
  → snapshot_display + file recv          （screenshot.png）
  → uitest dumpLayout + file recv         （uitree.json，JSON 必须可解析）
  → hilog -x -T <tag>                     （hilog.txt，允许为空；tag 默认
    HAPSIM_O4，--hilog-tag 覆盖；首字符不得为 `-`）
  → 清理 guest 临时文件（best-effort）     [COLLECT]
```

回滚命令只由常量与已校验 token 组成：**每个包都用模块级
`bm uninstall -n <bundle> -m <module>`**（P6-2B 真机证据验证过 HSP 只移除
该 module；P6-2C 矩阵同样验证 entry 的模块级卸载只移除 entry，见
`tools/apps/multi-module/evidence/hapsim/09-p6-2c-module-uninstall/`，
运行中的反序 entry→HSP 卸载见 `08-p6-2c-rollback/`）。不用 bundle 级
`hdc uninstall <bundle>`：它一次删除整 bundle，会让反序回滚里先前的 HSP
步骤变成“卸载已不存在的包”的假失败。只回滚**本次已成功安装**的包，按
相反顺序；失败包本身不卸载。单 `--hap` 没有回滚路径，因此不要求其
`module.name` 是 token；n≥2 时每个包都是回滚候选，全部在 hdc 之前校验。

设备选择与 O4 脚本一致：跳过 `[Empty]` 与整行 `[...]` banner；0 个 →
`emulator-not-running`；多个且无 `--device-id` → `device-ambiguous`；
`--device-id` 必须精确命中一个已连接 target，否则
`emulator-not-running`（0 个）或 `device-ambiguous`（不在列表），**绝不
猜设备**。安装/启动只认成功标记（`install bundle successfully` /
`start ability successfully`，大小写不敏感）。启动前对目标 bundle 做
best-effort `aa force-stop`：`install -r` 可能仍在拆除旧进程，紧接着的
`aa start` 会丢失启动请求；force-stop 的失败不视为 launch-failed。启动
成功后必须等到目标应用真正拥有窗口（UITree 报告该 bundle）才采证，避免
第二次运行时截到 launcher。`aa start` rc≠0 立即 `launch-failed`；rc=0 但
缺成功标记是 aa 异步 stop/start 的竞态（开机后偶尔丢请求），最多重试
3 次（每次间隔 0.5 s），仍失败才 `launch-failed`。

### 7.4 stdout / stderr / 退出码

- **`run_emulator` 接管后，stdout 恒为一个 JSON 文档**（无论是否 `--json`），
  至少含：`schemaVersion: 1`、`viaEmulator: true`、`bundle`、`module`、
  `ability`、`hap`（绝对路径）、`hapSha256`、`device`、`evidenceDir`、
  `evidence`（每文件绝对路径 + sha256）、`hilogLines`、`hilogTag`（本次采集
  用的 tag，默认 `HAPSIM_O4`，显式 `--hilog-tag` 时是传入值）、`appStarted`、
  `exitCode`；失败时另有 `failureReason` 与 `failureDetail`。
- **`packages`（P6-2C，additive，schemaVersion 仍为 1）**：按给定/安装
  顺序记录每个 `--hap`：`role`（`entry`/`hsp`，由 `module.type` 决定）、
  `hap`（绝对路径）、`hapSha256`、`module`（包自身的 `module.name`）、
  `install`（`ok`/`failed`/`skipped`）；只有尝试过回滚的包另有
  `uninstall`（`ok`/`failed`）。顶层 `hap`/`hapSha256` 保持 entry 包的值，
  现有消费方不受影响。单 `--hap` 也带长度为 1 的 `packages`，其行为与
  既有字段不变。
- **接管前的失败不进入上一条契约**：flag 组合/解析、HAP 预检、profile 解析
  等发生在 `run_emulator` 之前的错误沿用既有 CLI 错误契约——带 `--json` 时
  stdout 是既有 error 文档（`{"error":…,"schemaVersion":1}`，**没有**
  `viaEmulator` 键），不带 `--json` 时 stdout 为 0 字节；调用方不能假设
  exit 2 时 stdout 一定有 JSON。
- **所有 `HAPSIM-EMU-*` 事件走 stderr**。这与非 `--json` 的 engine 事件
  流（走 stdout）不同：模拟器模式选择“stdout 纯净”，因为它的结果本身
  就是给 agent 的单个文档。
- 成功事件顺序固定：`START` → `INSTALL ok` → `LAUNCH ok` → `COLLECT ok`。
  多包时每包另有 additive 行
  `HAPSIM-EMU-INSTALL pkg=<i>/<n> module=<m> ok`，全部成功后再发既有的
  汇总 `INSTALL ok device=<id>`；回滚时每包一条
  `HAPSIM-EMU-ROLLBACK pkg=<i>/<n> module=<m> ok|failed`。值按既有消毒
  规则。单 `--hap` 不新增 per-package 行，stderr 与旧版一致。
  任何失败只发一个 `HAPSIM-EMU-FAIL reason=<token> detail=<sanitized>`；
  已成功的事件保留（例如安装成功后才失败）。
- 安装失败沿用 `install-failed`（exit 1）；多包时 `failureDetail` 以
  `package <i>/<n> module=<m> role=<r>:` 开头，并附 hdc 输出摘要与
  `rollback: pkg=… ok|failed` 摘要。单包 detail 仍是
  `hdc install rc=<rc>`，与旧版逐字一致。`appStarted` 恒 false，且不
  创建任何证据文件（证据目录本身可能已按计划存在但为空）。
- 模拟器模式**不打印** engine 的 `HAPSIM-RUN exit` 行（没有 engine，
  伪造字段会撒谎）。

| reason | exit | 条件 |
|---|---|---|
| `hdc-missing` | 2 | hdc 不存在/不可执行 |
| `evidence-dir-invalid` | 2 | 逃出实例根、符号链接、非本人所有、组/其他可写、已有同名文件 |
| `config` | 2 | 数据根/实例目录不可用、HAP 读取失败等配置问题 |
| `emulator-not-running` | 1 | `list targets` 为 0，或指定 id 未连接 |
| `device-ambiguous` | 1 | 多个 target 且未给 `--device-id`，或指定 id 不在列表 |
| `install-failed` | 1 | 任一包安装 rc≠0 或缺成功标记（多包时 detail 点名包序号/module 与 hdc 输出摘要；已装包先反序回滚） |
| `launch-failed` | 1 | `aa start` rc≠0 或缺成功标记 |
| `collect-failed` | 1 | 启动后窗口未就绪（超时）、截图/传输/PNG 校验、UITree 传输/JSON、hilog 任一失败 |

`appStarted=true` 只在“安装 + 启动 + 三项证据采集全部成功”时出现；其余
一律 false。`aa force-stop` 是启动前的内部固定步骤，不是 CLI 选项。

### 7.5 证据目录与权限

```text
<instance>/evidence/            0700
  screenshot.png                0600  PNG（校验 8 字节签名）
  uitree.json                   0600  可解析 JSON
  hilog.txt                     0600  可为空（hilogLines=0）
```

- 文件一律 `O_CREAT|O_EXCL|O_WRONLY|O_NOFOLLOW`、0600；`umask 000` 也不会
  放宽（`p5d3e.sh` 断言）。
- 目录逐级 `lstat`：必须是真实目录、本人所有、非组/其他可写；新建即
  0700。`file recv` 的目标就是预先 `O_EXCL` 创建的同一路径。
- 采集是 **all-or-nothing**：任一步失败会删除本次已创建的文件，失败文档
  `evidence: {}`；证据目录本身保留（可能为空）。已有的同名文件在安装前
  就被拒绝（`evidence-dir-invalid`），不覆盖。
- `evidence-dir-invalid` 在解析/校验证据目录时失败，此时失败文档的
  `evidenceDir` 是空串（`""`）；调用方不得据此拼接路径。进入采证之后的
  失败则保留已解析的绝对路径。
- 事件值消毒与 engine 相同（见 DESIGN §7.13 / §19）：控制字符去掉、
  安全集外替换 `_`、截到 64 UTF-16 code unit；hostile device id/detail
  不能注入空格、第二行或 `appStarted=`。

### 7.6 验收

| 脚本 | 角色 |
|---|---|
| `tests/integration/p5d3e.sh` | **硬门禁**，fake hdc，永远可跑：成功流 + 事件顺序 + JSON/hash/权限、hilog tag 默认/显式/非法（argv 与证据）、设备 0/多/显式、hostile token 在 hdc 前 exit 2、安装/启动/采集失败矩阵（后续步骤不得发生）、evidence 逃逸/绝对逃逸/符号链接、双向 flag 互斥、off 路径 golden 逐字节、umask 000、消毒；**P6-2C**：多包正序（argv 顺序 = 给定顺序、每包标记、JSON packages 角色/sha/顺序、只启动 entry）、只给 entry 的依赖失败、entry 在前只 WARN 且失败、失败包之前的包反序回滚（含三包 util→library 顺序）、角色/bundle/token/非 emulator 多 `--hap` 在 hdc 前 exit 2 |
| `tests/integration/p5d3e-real.sh` | **软门禁**，真模拟器：前置（Emulator、hdc、`/dev/kvm`、签名 HAP、DISPLAY/WAYLAND）缺失时 stderr 打 `HAPSIM-EMU-SKIPPED reason=…` 并 exit 2；`run-all.sh` 消费者在 `HAPSIM_ALLOW_EMU_SKIP=1` 时 exit 0，否则 exit 2，**都不打印** `HAPSIM-P1-P3-OK`。前置存在时真跑两次并通过 |

`run-all.sh` 用 `HAPSIM_EMU_FORCE_MISSING=1` 自钻两个分支
（`HAPSIM-EMU-GATE-DRILL-OK`），所以 skip 断言不依赖本机；没有模拟器的
机器上 run-all 默认 exit 2 是**预期**的“skip 不是 pass”。P1–P5 的其他
硬门禁不受影响。

### 7.7 已知限制

- 需要窗口 + 软件 Mesa（`llvmpipe`）；`-noWindow` 在本机不可行（§9）。
  软门在无显示器的机器上直接 skip。
- 依赖 OpenHarmony/hdc 语义（`snapshot_display`、`uitest dumpLayout`、
  `hilog -T`、`aa start`）；不是 Android adb。
- 启动后有一个固定 settle 加一个有界 UITree 就绪轮询（默认 3 s + 15 s，
  `HAPSIM_EMU_SETTLE_MS`/`HAPSIM_EMU_READY_MS` 可调）；设备很慢时可以
  调大，超时按 `collect-failed` 失败。就绪判据是“dump 含至少一个带 type
  的节点（窗口存在）”。旧判据要求 dump 里出现 bundle 字符串，实际依赖
  `uitest dumpLayout -b` 在 `attributes.bundleName` 的回显（框架实现细节，
  不是应用文本）；P6-1B 改为只看窗口是否被填充，不再依赖该回显。真实
  dump 的形状是顶层 `type=""`、带 type 的 `root` 在 `children[0]`。
- 同一 device 上请串行运行 `run --via-emulator`：guest 临时文件
  （`GUEST_PNG`/`GUEST_UITREE`/`GUEST_READY`）是固定常量，不支持并发。
- `hilog.txt` 用 `hilog -x -T <tag>` 采集，tag 默认 `HAPSIM_O4`（O4 demo
  的 tag，保持兼容）；非 O4 应用可用 `--hilog-tag TAG` 覆盖。tag 须匹配
  `^[A-Za-z0-9_.-]+$` 且首字符不得为 `-`（guest hilog 会把 `-r`/`-x`/
  `--help` 当自己的选项）。tag 不匹配
  应用日志时文件为空但合法（`hilogLines=0`）。需要多个 tag 或更细的抓取
  窗口时仍可由上层脚本另行抓取（例：`tools/apps/complex/e2e.sh` 另抓早/
  晚期快照）。同一 device 串行的要求不因 tag 可配而改变。
- 不点击、不做像素/文本断言（真实脚本只断言 UITree 含应用标题与 bundle、
  hilog 非空）。截图 SHA 两次运行可能不同（状态栏时钟），这是预期；两次
  运行的可复现性只锁“结构/权限/字段/UITree 文本”。
- **窄口径 HSP（P6-2C）**：`--via-emulator` 接受重复 `--hap`，列表即安装
  顺序；entry 必须在设备上最后安装才能成功（HSP 先装、entry 后装），但
  CLI 不重排、不解析 `module.dependencies`、不扫描同目录：顺序由调用方
  负责，entry 在前只 WARN，失败由设备报出并按反序回滚。不做 bundle 级
  包数据模型/版本管理；engine 路径（`run --hap` 不带 `--via-emulator`）
  仍只接受单个 HAP，多 `--hap` 是 usage error（exit 2）。`hapsim <hap>`
  与 engine 路径的 P6-2B 拒绝不变（HSP → `hap-shared-module`，依赖声明
  → `hap-module-dependency`）。**回滚不区分“本次新装”与“设备原有安装”**：
  `install -r` 会覆盖，回滚按“本次已装”处理，可能移除运行前已存在的
  同名包；本批不做 `bm dump` 预探测。同一 device 串行不变。
- 原始 deployed 实例不被写：`start.sh` 复制实例到 `$O4_WORK`；e2e 前后
  比较 `config.ini`/`hardware-qemu.ini`/`huawei-settings.cfg` 的 sha 与
  qcow2 的 mtime/size。

## 8. 安全、许可与来源

- **固定来源**：Emulator 可执行与 base image 的 sha256 在
  `evidence/environment/hashes.txt`；使用前应比对。本批未下载任何东西，
  未安装系统包。
- **不写用户环境**：实例复制到 `$O4_WORK`；原实例 qcow2/config 运行前
  记录 sha。`stop.sh` 只停本实例。
- **签名材料**：使用 SDK 自带的 debug p12/pem 与 `hap-sign-tool.jar`；
  不随仓库分发私钥；`build.sh` 从本机 SDK 读取。debug profile 钉住的是
  模拟器固定测试 UDID，不是用户真机。
- **产物许可**：HAP 源码、生成的图标、截图、UITree 与日志均由本仓构建/
  采集，随本仓许可；不含第三方 har 或外部素材。模拟器/镜像本身仍受其
  原始许可约束，不入库。
- **fixture 政策**：`tests/hap/` 的合成 fixture 不能冒充真实应用；本文件
  的 O4 应用是真实 ArkTS 应用，证据明确标注为模拟器真跑产物。

## 9. 已知限制与失败对照

| 限制 | 证据 |
|---|---|
| `-noWindow`（headless）不可行：surfaceless EGL 选不到 config（`0x3000`），guest foundation 崩 → kernel panic；另一变体 Emulator 自身 segfault | `environment/headless-failure.txt`, `/tmp/o4/headless-evidence/` |
| 默认 D3D12：`eglCreateContext` `EGL_BAD_MATCH`，foundation 崩 → panic | `environment/d3d12-failure.txt`, `/tmp/o4/phone7/Log.d3d12/` |
| release 签名 HAP 被拒：code 9568402 | `hashes.txt`/本文 §5；改用 debug |
| host 软件 Vulkan/GL 不能被镜像 musl 进程加载（libvulkan 可加载，GL/SwiftShader/lvp 因 glibc 符号/TLS 失败） | `spikes/p5d/README.md` §13.1.3 |
| 原始 UITree 的 window id 每次启动变化 | 本文 §6.1；canonical 比较 |
| 状态栏时钟使整图像素不稳定 | 本文 §6.2；排除 `y < 400` |
| 只有软件光栅，不是硬件加速；boot 约 60 s | `environment/boot-success.txt` |
| 只验证 x86_64 phone7；Windows/macOS DevEco 的原生 GPU 路径**未在本机验证** | 控制组，不作结论 |
| 安装后立刻 `aa start` 偶尔 UI 未就绪（第二次运行可能截到 launcher） | 产品路径启动前 best-effort `aa force-stop`，并轮询 UITree 直到窗口就绪（dump 含带 type 的节点，默认 15 s）；`p5d3e.sh` 有 `ready-missing` 失败用例 |

## 10. 重建与复核

```bash
# 1) 重建 HAP（需要 SDK 与本机签名材料）
cd tools/emulator/app
./build.sh --profile-type debug --device-id <guest UDID>

# 2) 复核已入库 HAP
sha256sum dist/entry-default-signed.hap
# 期望 165b2d33a86d21c495d9fc7ae70e087f01440ac5f91fb9ea5afc5732018d282c

# 3) 起 VM、装、跑、收证据、停
cd ..
./start.sh
./install.sh app/dist/entry-default-signed.hap
./launch.sh
./collect.sh --out /tmp/o4/recheck-initial --state initial
./click.sh o4_button
./collect.sh --out /tmp/o4/recheck-clicked --state clicked
./stop.sh

# 4) 断言 canonical 与像素（排除状态栏）
diff evidence/initial/uitree-canon.txt /tmp/o4/recheck-initial/uitree-canon.txt
diff evidence/clicked/uitree-canon.txt /tmp/o4/recheck-clicked/uitree-canon.txt
python3 -I png_sample.py evidence/initial/screenshot.png \
  --diff /tmp/o4/recheck-initial/screenshot.png \
  --diff-region 0,400,1256,2760 --tolerance 2 --max-diff-pixels 0
```

更完整的失败对照与可行性矩阵见
[`spikes/p5d/README.md`](../spikes/p5d/README.md) §13（尤其 §13.6）。
