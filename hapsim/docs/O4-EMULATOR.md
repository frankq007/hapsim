# O4：在真机模拟器上跑真实 HAP

> 状态：**P5-D4-O4 验证完成（2026-12-24）**。
> 结论：在 WSL2 + KVM + WSLg 的本机环境里，HarmonyOS 7.0.0.130 / API 26
> x86_64 模拟器真实安装、启动并渲染了本次构建的 ArkTS HAP；截图、UITree、
> 点击后的状态变化与 hilog 均已留证。**headless（`-noWindow`）在本机不可行**；
> 可行路径是窗口 + 强制 Mesa llvmpipe。
>
> 本文件只描述 O4 的验证环境、脚本、证据与边界。它**不改变** hapsim 的产品
> 代码、门禁、`appStarted=false`、D0/D1/D2 契约或 DESIGN。所有脚本都**不会**
> 被 `tests/integration/run-all.sh` 调用。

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

## 7. 未来接口草案：hapsim 调 emulator

这是**草案**，本批未实现、未冻结、不被门禁调用。目标是让 hapsim 把“真跑”
当成一个 typed 的外部 oracle，而不是把模拟器细节散落在各处。

### 7.1 输入

```text
hap_path           已签名 HAP 的绝对路径
hap_sha256         期望 sha256（不匹配即失败，不继续）
bundle / ability   com.hapsim.o4demo / EntryAbility
instance           phone7（脚本内部复制，不写原实例）
expected_image     os/api/abi + system.img/vendor.img/... 的 sha256
evidence_dir       证据输出目录（必须为空或新建）
timeout_boot       默认 300 s
timeout_total      默认 900 s
```

### 7.2 前置条件（任一不满足即 fail-closed）

1. `hdc list targets` **恰好一个**；0 个或多个 → `E_TARGET_COUNT`，不猜。
2. Emulator 与 base image 的 sha256 与 pin 一致；不一致 → `E_IMAGE_MISMATCH`。
3. `hap_sha256` 与文件一致；不一致 → `E_HAP_MISMATCH`。
4. 窗口路径有 `DISPLAY` 或 `WAYLAND_DISPLAY`；没有 → `E_NO_DISPLAY`。
5. 目标实例未被占用；已运行 → `E_ALREADY_RUNNING`。

### 7.3 步骤与输出

```text
start → boot marker → install → launch → wait_ui
      → dump UITree → screenshot → hilog
      → [optional click] → dump again → stop
```

输出一个证据清单：每步的 rc、耗时、UITree canonical 文件、PNG 路径与 sha、
hilog 片段路径、以及最终的 typed 结果。成功 = 所有断言通过；否则带具体
错误码和非零 rc。

### 7.4 失败 → 事件/退出码映射

| 条件 | typed error | 退出码 |
|---|---|---|
| 参数非法 | `E_USAGE` | 2 |
| 缺工具/实例/显示 | `E_ENV` | 3 |
| 实例已运行 | `E_ALREADY_RUNNING` | 4 |
| boot 超时 | `E_BOOT_TIMEOUT` | 5 |
| 进程提前退出 | `E_PROCESS_EXIT` | 6 |
| hdc target 不是 1 | `E_TARGET_COUNT` | 6 |
| guest 命令失败 | `E_GUEST_CMD` | 7 |
| 安装失败 | `E_INSTALL` | 7 |
| 传输/JSON/PNG 失败 | `E_TRANSFER` | 8 |
| UITree/像素断言失败 | `E_ASSERT` | 9 |

**没有 silent fallback**：不允许“换一个设备”“用默认坐标”“失败就跳过截图”
“空 hilog 也算通过”。要么拿到证据，要么带 typed error 失败。

### 7.5 与 hapsim 契约的关系

- 模拟器结果只作为 oracle 证据；不改变 `appStarted=false`、D0/D1/D2。
- 门禁不调用这些脚本；O4 是显式验证/诊断路径。
- 如果未来要接硬门禁，必须先固定镜像 sha、HAP sha、超时与 typed error
  映射，并单独裁决；本批不预判。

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
| 安装后立刻 `aa start` 偶尔 UI 未就绪，需要重试/再启动 | 本批一次观察；脚本以 UITree 断言判定就绪 |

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
