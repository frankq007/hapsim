# P5-D spike：etsstdlib 加载 + 最小 ArkUI 页面 + 首帧可行性

状态：spike 完成（2026-12-23）。**不是 P5-D 实现**；只验证可行性、卡点与
分期。默认路径未改：开关默认关闭，`appStarted` 仍为 false，P1–P5-C 的门
保持原语义。

## 结论摘要

1. **镜像 `etsstdlib.abc` 无法在现有 1.1 JSNApi 上执行**（硬事实）：
   panda 文件版本 `0x07000100`（ArkTS static 1.2），1.1 的
   libpandafile 直接 `Invalid panda file index_section_off` + SIGABRT。
   镜像的 `etsstdlib.abc` 与 `etsstdlib_bootabc.abc` 是同一文件
   （1,991,776 B，md5 `bd851bdd…`）。真实消费者是 static VM
   （`ETS_BOOT_FILE`/es2panda），不是 `JSNApi`。按“加载 etsstdlib”字面
   理解 = 换运行时（**large**，会推翻 1.1 JSNApi 假设）。
2. **ArkUI/AbilityRuntime 本机可加载**：在镜像搜索顺序 + P5 shim
   （`HAPSIM_SHIM_DIR` 已设）下，`libruntime.z.so` 与
   `libace_compatible.z.so` 均可 `RTLD_NOW` 加载（exit 0）。静态初始化
   顺序不是卡点；UI kit 的 `UIContent`、`AceContainer`、`JsAcePage`
   符号都在。
3. **窗口是真卡点**：`libwm.z.so` 客户端存在，但
   `GetSystemAbility(4606)` 恒 `miss`（两次），`GetWindowStyleType=0`；
   `foundation.json` 声明的 4606 实现 `libwms.z.so` **在 system/sys_prod/
   vendor 三个分区都不存在**（全镜像索引 0 命中）。镜像里只有 SceneBoard
   的 ArkTS 应用包，没有原生 WMS 服务。
4. **渲染后端是第二个真卡点**：`render_service` 是独立 SA 进程
   （graphic.cfg，gid `composer_host`，bootevent `renderservice.ready`），
   需要 composer HDI/GPU；本机（WSL2）没有 `/dev/dri`、`/dev/mali0`、
   `/dev/teleport_express`。`librender_service.z.so` 在镜像里，但“把真实
   RS 跑起来”在本机不可行。
5. **建议：有条件 GO**。若“首帧”允许 = *软件渲染 + 假窗口 + 非 etsstdlib
   的页面执行*，则 P5-D 可分三期落地（见 §6）。若必须“真实 etsstdlib +
   真实 WMS + 真实 RS”，本镜像/本机 **no-go**：两处实现缺失，第三处
   （static VM）是换引擎级别的工作。

## 1. 实验开关（默认关闭）

- 入口是 CLI `--with-etsstdlib`；它**只**把 conf 键 `etsstdlib_abc` 写进
  `launcher.conf`（engine 只读 conf）：`${SYSROOT}/system/etc/etsstdlib.abc`。
- engine 顺序：`CreateJSVM` → `Enable` → 可选 etsstdlib
  （`Execute`，同一 JSNApi）→ bootstrap `ExecuteModuleBufferSecure`。
- 预检：读 panda 头，版本 > `0xff` 直接失败，不把 1.2 文件交给 1.1
  libpandafile（后者会 abort）；失败结果
  `reason=etsstdlib-unloadable` / exit 2，`appStarted=false`。
- 关闭时生成的 conf 不含 `etsstdlib_abc`，engine 不打任何
  `ETSSTDLIB` 行；`native/engine/selftest.sh` 断言了这两点。

复现（真实镜像；`/tmp/p5d/host` 是 P0.6 闭包 + dev sysroot 的 64 位
overlay，含 `libffrt.so` 的 host 覆盖）：

前置：`.work/sysroot` 已是镜像 sysroot；`native/engine/build-ohos.sh`
产出 `native/engine/out/hapsim_engine_ohos`；把镜像的
`/system/etc/etsstdlib.abc` 放到 `.work/sysroot/system/etc/`（默认提取可能
不含它）；conf 用 `hapsim run --with-etsstdlib --config-only`（以及不带
开关的对照）生成。`/tmp/p5d/host` 只是本次 spike 的临时 overlay，路径可按
`--host` 换成自己的。

```bash
H=/tmp/p5d/host
LP="$H/lib64:$H/../vendor/lib64:$H/../vendor/lib64/chipsetsdk:$H/../vendor/lib64/chipset-sdk:$H/lib64/chipset-pub-sdk:$H/lib64/chipset-sdk:$H/lib64/platformsdk:$H/lib64/priv-platformsdk:$H/lib64/priv-module:$H/lib64/module:$H/lib64/module/data:$H/lib64/module/multimedia:$H/lib64/module/security:$H/../lib64:$H/lib64/llndk:$H/lib64/chipset-sdk-sp:$H/../vendor/lib64/chipset-sdk-sp:$H/lib64/module/ani"
# ON：conf 由 `hapsim run --with-etsstdlib --config-only` 生成
LD_LIBRARY_PATH="$LP" native/engine/out/hapsim_engine_ohos \
  /tmp/p5d/data2/run/p5d-on/launcher.conf --instance p5d-on \
  --bundle com.hapsim.bootstrap --headless
# OFF：同目录的 p5d-off conf（无 etsstdlib_abc）
```

实测输出（ON）：

```text
HAPSIM-ETSSTDLIB-FAIL reason=incompatible-version format=0x07000100 runtime=1.1 path=…/system/etc/etsstdlib.abc
HAPSIM-ENGINE-START-FAILED … runtime=arkvm appStarted=false bootstrapOnly=false reason=etsstdlib-unloadable
rc=2
```

实测输出（OFF）：

```text
HAPSIM-SA-CAPS real=2 stub=51 scope=registry-local methods="semantic hand-written, not wire-compatible"
HAPSIM-BOOTSTRAP-OK instance=p5d-off abc=…/system/framework/hapsim-bootstrap.abc
rc=0（appStarted=false bootstrapOnly=true）
```

直接验证 1.1 运行时对 1.2 文件的行为（不经过开关）：

```text
Invalid panda file index_section_off 66 or num_indexes 1986456
（随后 SIGABRT）
```

## 2. 加载面证据

**本 spike 没有在真实镜像上执行到任何页面**：ON 路径在 bootstrap 之前
就因 etsstdlib 格式失败，OFF 路径只跑 bootstrap（`appStarted=false`），
首帧未发生。下面验证的是“到首帧之前还缺什么”。

`spikes/p5d/run-dlopen-now.sh`：按镜像 18 项顺序 + P5 shims，用
`RTLD_NOW` 加载候选库；必须同时设 `HAPSIM_SHIM_MODE=prepend` 与
`HAPSIM_SHIM_DIR`（见卡点 B7）。

```bash
spikes/p5d/run-dlopen-now.sh   # 默认：libruntime + libace
```

```text
DLOPEN-NOW-OK …/platformsdk/libruntime.z.so
DLOPEN-NOW-OK …/platformsdk/libace_compatible.z.so
dlopen_now exit=0
```

对照：单独加载 `libace_compatible.z.so` 也 OK（390 个对象，含
`libappexecfwk_core`）。`libace_uicontent.z.so` 只在运行时被显式
`dlopen`，其导出确认了首帧入口的形状：

```text
OHOS::Ace::UIContent::Create(OHOS::AbilityRuntime::Context*, NativeEngine*)
OHOS::Ace::Platform::AceContainer::RunPage(int, shared_ptr<vector<uint8_t>> const&, string const&)
OHOS::Ace::Framework::JsAcePage::SetRootNode(RefPtr<NG::UINode> const&)
```

### 2.1 符号面（`nm -D` 对照）

```bash
P06=.work/sysroot-p06
nm -D --defined-only $P06/system/lib64/platformsdk/libace_uicontent.z.so | c++filt | grep 'UIContent::Create'
nm -D --defined-only $P06/system/lib64/libwm.z.so | c++filt | grep 'Window::Create'
nm -D --defined-only $P06/system/lib64/libwm.z.so | grep -cE 'WindowManagerService|WMSHandler'   # 0
nm -D --defined-only $P06/system/lib64/platformsdk/libark_jsruntime.so | grep -c 'JSNApi7Execute' # 2
grep -ci libwms /tmp/hapsim-index.txt                                                             # 0
```

结论：客户端面（`libwm` 的 `Window::Create` / `WindowManager::GetInstance`）
在，服务面（`WindowManagerService`/`WMSHandler` 定义、`libwms.z.so` 文件）
不在；switch 需要的 `JSNApi::Execute` 在 1.1 库里存在，所以“把文件交给
1.1 执行”在符号层是通路的，失败点是格式/运行时，不是缺符号。

## 3. 卡点清单

| # | 卡点 | 证据 | 量级 | 是否推翻现有抽象 | 风险 |
|---|------|------|------|------------------|------|
| B1 | `etsstdlib.abc` 是 ArkTS static 1.2，1.1 JSNApi 拒绝 | 版本 `0x07000100`；`index_section_off` + SIGABRT；`/system/etc/etsstdlib.abc` == `/system/framework/etsstdlib_bootabc.abc`（md5 相同） | **large**：换 static VM/es2panda 或改运行时 | **是**（若 etsstdlib 必须）：JSNApi 1.1 假设作废 | 高：libark 1.1 的 ABI/对象模型与 1.2 不同 |
| B2 | 页面 abc 依赖 `ViewPU` 等 ArkUI 全局；裸 ArkTS 运行时没有 | 真实 HAP（ams）反汇编可见 `tryldglobalbyname "ViewPU"`；`es2abc` 直接编最小装饰器页面被拒（`SyntaxError: Decorators are not valid here`）；bootstrap 只提供 `globalThis` 最小面 | **medium-large**：在 bootstrap 里实现/转发 ViewPU 声明式 facade，或原生 declarative frontend | 否（bootstrap 可扩展）；若走 static VM 则同 B1 | 中：facade 与真实 ArkUI 语义偏差 |
| B3 | WindowManager SA 4606 不可达，镜像无 `libwms.z.so` | `HAPSIM-SHIM-SA-GET … saId=4606 result=miss`（2 次）；`GetWindowStyleType=0`；`foundation.json` 4606→`libwms.z.so`（run-on-create, CoreStartPhase）；全镜像索引 `libwms` 0 命中 | **large**（真实 WMS wire）；**medium**（拦截 libwm 客户端 + 本地 Window） | 部分：shim/local-SA 抽象成立，但 P5-C 的“stub 不是完整 IRemoteObject”边界要突破 | 高：libwm 客户端面大，Window/Surface 生命周期复杂；**未验证** `Window::Create` 在 4606 miss 时是返回错误还是崩溃——D2 的第一件事应是这个探针 |
| B4 | 首帧需要 RS 连接；声明式 `RSCanvasNode` 不是纯 CPU 路径 | P0.6 的 CPU Skia `RecordCmd` 可出图，但 `RSCanvasNode::Create` 需要 RSTransactionProxy/RS 连接 | **large**：实现 RS client stub（帧 sink）或绕开 NG 渲染节点 | 否（新增一层 render shim） | 高：stub 与真实 RS 行为偏差，布局/脏区难对齐 |
| B5 | `UIContent` 需要 `AbilityRuntime::Context`、`AbilityInfo`、`ResourceManager`、`HapModuleInfo` | `UIContent::Create(Context*, NativeEngine*)`；`libace` NEEDED `libruntime`、`libappexecfwk_core` 等 | **medium**：本地 Context/AbilityInfo 桩 + 最小 ResourceManager | 否（AbilityHost 扩展） | 中：Context 内部字段/虚表多，缺失可能晚崩溃 |
| B6 | 真实 `render_service` 需要 composer/GPU | `graphic.cfg`：独立 SA 进程、gid `composer_host`、`bootevent.renderservice.ready`；镜像没有 wayland/x11 后端，显示走 composer HDI；本机无 `/dev/dri`、`/dev/mali0`、`/dev/teleport_express` | **large**（本机不可行） | 是（若坚持真实 RS） | 高：WSL2 无 GPU/显示后端 |
| B7 | 手工把 shim 目录放上 `LD_LIBRARY_PATH` 时若不设 `HAPSIM_SHIM_DIR`，shim 会把自身当“真实库”重入 | 复现：同一 shim 目录 + 不设 `HAPSIM_SHIM_DIR` → 加载 `libappexecfwk_core` 在动态链接器符号解析里 100% CPU 自旋（90 s 未完成）；设 `HAPSIM_SHIM_DIR` 后 <1 s 成功 | **small**（文档/hardening） | 否 | 低：launch 正常路径已设；仅手工实验/第三方调用者会踩 |

B7 的细节值得留在仓库里：自旋时 `/proc/<pid>/maps` 冻结（372 行）、单线程
`R`、`utime` 约 100 ticks/s；`strace -f -c`（作为父进程）显示大量
`futex`；SIGPROF 采样落在 `ld-musl` 的符号名 hash/memcmp 循环。根因是
`hapsim_shim_real_open` 的“跳过自己”只在 `HAPSIM_SHIM_DIR` 或同 inode
时生效；把 shim 拷到另一个目录（不同 inode）再前置就会自递归。产品路径
（launch 注入）不受影响。

## 4. 静态初始化顺序

- `libruntime` 的 NEEDED 面包含 `libappexecfwk_core`、`libace_napi`、
  `libace_uicontent`、`libsamgr_proxy`、`libipc_single` 等；在正确的
  shim 环境下整闭包一次加载成功（390 对象），没有初始化顺序卡点。
- 单独加载 `libappexecfwk_core` 在 **B7 的坏环境下**会自旋；修正环境后
  正常。不要把那次自旋当成 appexecfwk 的问题。
- `render_service` 不在 foundation.json 的 SA 列表里：它由
  `graphic.cfg` 作为独立进程拉起并自注册，因此“本地注册表 stub 10”
  不等于真实 RS。

## 5. 现有抽象是否要推翻

- **P5-A/B/C 的注入模型（同 SONAME + `LD_LIBRARY_PATH` 前置）成立**，
  P5-D 可继续用；窗口侧建议再加一个 `libwm` 客户端 shim + 本地 4606 SA。
- **AbilityHost（bootstrap-only 生命周期）不够**，但不需要推翻：需要
  扩成 AppRunner（页面 abc / UIContent / 窗口 / 帧 sink）。首帧路径会
  **绕过**现有 AbilityHost（它只有 init/register/launch/destroy），不是
  直接复用它。
- **JSNApi 1.1 假设**：只有在“必须执行镜像 etsstdlib”时才被推翻；否则
  保留 1.1，页面走 bootstrap 提供的 ArkUI facade。
- **`appStarted` 口径不变**：本 spike 没有证明任何“真实启动信号”；
  首帧事件也只能是新的独立裁决点。

## 6. go/no-go 与建议分期

**有条件 GO**（采用软件渲染 + 假窗口 + 非 etsstdlib 页面执行的首帧定义）；
**no-go**（若首帧必须 = 真实 etsstdlib + 真实 WMS + 真实 RS）。

建议把 owner 提的 `D1 render → D2 window → D3 first frame` 前面加一个
决策门，并把 render 拆成“帧 sink”与“真实 RS”两条：

- **P5-D0（新，2–3 天）页面执行路线**：在 1.1 ArkTS 运行时上证明最小
  `ViewPU`/`@Component` facade 能建出一棵节点树并调用本机 frame sink；
  或明确选择移植 static VM（则回到 B1 的 large 评估）。**不过此门不进
  D1**。
- **P5-D1（1–2 周）render 依赖/帧 sink**：先做 CPU Skia + 自有帧 sink
  （PNG/原始 RGBA + `HAPSIM-FRAME-*` 事件）；真实 `render_service` 只作为
  对照，不在 WSL2 上作为验收路径。产出：单色/矩形帧。
- **P5-D2（1–2 周）窗口**：优先拦截 `libwm` 的 `Window/WindowManager`
  客户端入口，返回本地 Window（surface 由 D1 的帧 sink 提供）；本地
  4606 SA 作为备选（需要更完整的 IWindowManager vtable）。产出：
  `Window::Create/Show` 不崩、能拿到 surface。
- **P5-D3（2–4 周）ArkUI 首帧**：`UIContent`/`JsAcePage` + Context 桩 +
  ViewPU facade + `FlushBuild/FlushLayout`，把首帧写进 D1 的 sink；
  产出：最小 hello-world 页面的第一帧。`appStarted` 仍 false；若出现
  真实启动信号，只提交裁决建议，不改口径。

## 7. 复现命令与文件

```bash
# 加载面
spikes/p5d/run-dlopen-now.sh
# 窗口面：SA 4606 miss + style 0（输出在 out/window-probe.log）
spikes/p5d/run-window-probe.sh
# 单库隔离（可选）：RTLD_NOW / RTLD_LAZY
HAPSIM_DLOPEN_LAZY=1 spikes/p5d/run-dlopen-now.sh <abs lib path>
# 采样（可选）：定位自旋 RIP；必须配 HAPSIM_DLOPEN_SAMPLER
HAPSIM_DLOPEN_SAMPLER=$PWD/spikes/p5d/out/libsampler.so \
  HAPSIM_DLOPEN_TIMEOUT=8 spikes/p5d/run-dlopen-now.sh <abs lib path>
```

- `window_probe.c` / `run-window-probe.sh`：WindowManager 客户端探测。
- `dlopen_now.c` / `run-dlopen-now.sh`：RTLD_NOW/LAZY 加载矩阵；列对象、
  可选 sampler。
- `sampler.c`：SIGPROF RIP 采样（spike 工具，不进产品）。
- `spikes/p5d/out/`：运行产物（日志/二进制），不入库。

> 备注：`run-dlopen-now.sh` 与 `run-window-probe.sh` 都显式设置
> `HAPSIM_SHIM_MODE=prepend` / `HAPSIM_SHIM_DIR`，复刻 launch 的注入契约；
> 手工跑 shim 时也必须这样，否则会触发 B7。

## 8. P5-D0 结论：页面执行路线（2026-12-23）

owner 已按 §6 的「有条件 GO」裁到 D0→D3；本节只记录 D0（页面执行路线决策
门）的结果。**D0 只证明页面执行路线成立/不成立，不做 D1 像素。**

### 8.1 结论：1.1 facade 路线**成立（有条件）**

最小 hello 页面已在**镜像 1.1 运行时**上跑通：

```text
HAPSIM-ARKUI-FACADE-OK globals=ViewPU,Column,Text sink=log scope=simulated appStarted=false
HAPSIM-VIEW-TREE n=2 types=Column>Text text="hello" appStarted=false
HAPSIM-FRAME-SINK-CALL frame=1 nodes=2 types=Column>Text sink=log appStarted=false
HAPSIM-ARKUI-PAGE-OK module=com.hapsim.Bootstrap entry=arkuiRender appStarted=false
rc=0（appStarted=false bootstrapOnly=true）
```

`appStarted` 仍 false；默认路径（开关关闭）输出逐字节不变（开关打开前
bootstrap/engine 不打任何 ARKUI 行）。验收：`tests/integration/p5d0.sh`。

### 8.2 硬发现：1.1 VM 一个进程只执行一个 abc

这是 D0 最重要的新事实，直接决定页面 abc 的形态：

- 同一 `EcmaVM` 上第二次 `ExecuteModuleBufferSecure` 对**任何** buffer 都
  失败（`ok=false` + pending exception），包括只有一个 `print()` 的脚本；
  与两个 buffer 的 record 名、是否先调用 `main` 无关。
- `Execute`、`ExecuteModuleBuffer`、`ExecuteModuleFromBuffer`、
  `ExecuteSecureWithOhmUrl`、`ExecuteSecure`，以及先
  `SetModuleName`/`SetModuleInfo`/`SetExecuteBufferMode`，都改变不了这个
  结果。可重跑的最小证明：`spikes/p5d/two_abc_probe.c`，由
  `spikes/p5d/run-two-abc-probe.sh [secure|buffer|frombuffer|ohm|script]`
  用 es2abc 编两个小 abc、按镜像 loader 编译并运行；默认不接门禁。依赖
  镜像 sysroot（loader + `libark_jsruntime.so`）与 SDK 的 OHOS clang /
  es2abc（可用 `HAPSIM_IMAGE_SYSROOT`/`OHOS_SDK`/`ES2ABC` 覆盖），日志写到
  `spikes/p5d/out/two-abc.log`。实测：
  `TWO-ABC first ok=1 pending=0` → `TWO-ABC second mode=secure ok=0
  pending=1` → `TWO-ABC-OK first-executed second-rejected`。
- 镜像里的真实应用同样是一个 `ets/modules.abc` 承载所有模块；es2abc
  `--merge-abc` 只把**一个**输入文件编成一条 record（import 依赖仍是
  external module request，不会合并）。

因此「bootstrap 之后执行另一个人页面 abc」在 1.1 上不可行。D0 采用与真实
应用一致的形态：**页面与 bootstrap 合进同一个 app abc/record**
（`arkts/page/build.sh` 合成 `hapsim-arkui.abc`，record
`com.hapsim.Bootstrap` 同时导出 `main` 与 `arkuiRender`），只执行一次。

顺带发现：facade 全局由 `Bootstrap.main` 在运行时装，晚于模块实例化，所以
页面类不能是 top-level `class extends ViewPU`（会在实例化时
`ReferenceError`）；D0 在 `arkuiRender()` 内部创建类。这是与真实 ArkUI
（etsstdlib 在 app abc 实例化前就装好全局）的语义偏差之一，已列在
`arkts/page/README.md`。

### 8.3 装饰器：es2abc 直接拒编

```text
$ es2abc --module --merge-abc --record-name com/hapsim/Hello hello.js
SyntaxError: Decorators are not valid here. [hello.js:1:1]
```

D0 的可行路线 = **等价手写**：`hello.js` 是编译器本应生成的形式
（`ViewPU` 子类 + `observeComponentCreation2` + `Column`/`Text` 构建器），
由同一 es2abc 编译；生成/校验步骤见 `arkts/page/README.md` 与
`arkts/page/build.sh`（后者用 `ark_disasm` 生成 `<abc>.exports`
`LOCAL_EXPORT` manifest，并断言 `main`/`arkuiRender` 都在其中，缺一即构建
失败）。

### 8.4 页面需要的 facade 最小集

本页 abc 实际 `tryldglobalbyname` 只有 3 个：**`ViewPU`、`Column`、`Text`**
（`ark_disasm` 可复现）。facade 只装这三个 + 宿主 sink。真实 ams HAP 的
`tryldglobalbyname` 清点为 **68 个去重名字 / 1690 次调用**（含
`ViewStackProcessor`、`Flex`、`Image`、`Button`、`If`/`ForEach`、状态类
`ObservedProperty*PU` 等）；完整清单（每名字频次、来源 HAP 哈希、一行复现
命令）见 `spikes/p5d/ams-globals.txt`，逐项「D0 实现/延后」见
`arkts/page/README.md`。D0 不假装覆盖它们——缺哪个就在执行时报
`ReferenceError` → 类型化 `arkui-page-failed`。

### 8.5 类型化失败（都不会被当成成功）

| 场景 | 事件 | engine reason | exit |
|---|---|---|---|
| 开关打开但 page abc 缺失 | `HAPSIM-ARKUI-FAIL reason=page-missing` | `arkui-page-missing` | 2 |
| page abc 非 panda | `... reason=page-invalid` | `arkui-page-invalid` | 2 |
| 构建期 export manifest 缺失/不可读 | `... reason=page-invalid detail=manifest-missing` | `arkui-page-invalid` | 2 |
| export manifest 无可解析行 | `... reason=page-invalid detail=manifest-parse` | `arkui-page-invalid` | 2 |
| 配置的 page entry 不在 manifest / 与 abc 不匹配 | `... reason=page-entry-missing` | `arkui-page-entry-missing` | 2 |
| page entry 抛异常 | `... reason=page-failed` | `arkui-page-failed` | 2 |
| facade 安装失败（已存在同名全局/无 `print`） | `... reason=facade-init detail=already-present\|no-print`（bootstrap 未完成） | `bootstrap-failed` | 1 |
| sink 缺失/抛异常 | `... reason=sink-call detail=missing\|throw` → page-failed | `arkui-page-failed` | 2 |

全部 `appStarted=false`，且失败路径不打印 `HAPSIM-ARKUI-PAGE-OK`/
`HAPSIM-BOOTSTRAP-OK`。entry 预检的**唯一导出真相源是构建期
`LOCAL_EXPORT` manifest**（`arkts/page/build.sh` 对 abc 跑 `ark_disasm`，
把 module record 的 `LOCAL_EXPORT` 行写成 `<abc>.exports`，一行一个
`export_name`，原子写、与 abc 同目录安装；构建时要求非空且含 `main`、
`arkuiRender`）。launcher 先查 manifest（缺失/不可读 → `manifest-missing`，
无可解析行 → `manifest-parse`，都 page-invalid 且绝不执行），再按整行
精确匹配 entry（去 CR/首尾空白，UTF-8 原样）判 `page-entry-missing`；最后
用 abc 字符串表交叉核对（完整条目：ULEB128 标签 + 精确字节 + NUL），挡住
manifest 与 abc 不匹配。

**为什么不能只看字符串表**：字符串表条目只证明「这个名字在表里」，不能
证明「它是导出」——`initialRender`、`hello`（`Text("hello")` 字面量）与
`ViewPU` 都是合法表条目。真实镜像的 `GetExportObjectFromOhmUrl` 对**不
存在**的导出名会回退到默认/首个导出，旧的长度标签精确匹配会放行这三个
名字并打印完整假 `PAGE-OK`（已复现）。manifest 是唯一的导出声明，字符串
表只作交叉核对，不再有任何「读字符串表猜导出」的路径。

### 8.6 到 D1 的量级

- 页面执行面（本 D0）：**small–medium**，已完成。
- P5-D1（CPU Skia + 自有帧 sink，PNG/RGBA）：**medium（约 1–2 周）**。
  节点树契约已定（`HAPSIM-VIEW-TREE`），D1 只需把同一棵树栅格化；
  真实 RS 仍不作为 WSL2 验收路径。**已完成（2026-12-23）：最终选择自写
  光栅而非 CPU Skia，证据与理由见 §9。**
- 仍**不**推翻 1.1 JSNApi 假设；不需要 static VM。若未来要求执行镜像
  `etsstdlib.abc`，才回到 B1 的 large 评估。

### 8.7 仍缺 / 留给 D1+

- facade 只有 hello 页最小集；控件/状态/布局是 D1–D3。
- 帧 sink 是日志 sink，无像素、无 surface。（**P5-D1 已补**：`--frame-out`
  写 CPU 像素文件，见 §9；窗口/surface 仍属 D2/D3。）
- 一个 abc/record 的合并是 D0 的务实形态；真实一个 app abc 多条 record
  需要镜像构建链的 filesinfo/npm-entry-list 路径（本仓没有 ethers 构建
  系统），D0 不引入。

## 9. P5-D1 光栅后端裁决：自写最小光栅（2026-12-23）

D1 要在 CPU 上把 D0 的节点树画成像素。首选按任务要求评估镜像
`libskia_canvaskit.z.so` 的 CPU 路径；结论是**可用但不采用**，产品侧改用
`native/framesink` 的自写光栅。下面是决策证据。

### 9.1 Skia 可用性证据（真实库，非镜像外依赖）

库与符号：

```text
$ ls -l .work/sysroot-p06/system/lib64/libskia_canvaskit.z.so
-rw-r--r-- 1 … 12317392 … libskia_canvaskit.z.so
$ nm -D --defined-only …/libskia_canvaskit.z.so | c++filt | grep -E \
    'SkBitmapDevice::makeSurface|SkCanvas::drawRect|SkSurfaces::WrapPixels|SkPaint::setColor'
SkBitmapDevice::makeSurface(SkImageInfo const&, SkSurfaceProps const&)
SkCanvas::drawRect(SkRect const&, SkPaint const&)
SkSurfaces::WrapPixels(SkImageInfo const&, void*, unsigned long, SkSurfaceProps const*)
SkPaint::setColor(unsigned int)
$ readelf -d …/libskia_canvaskit.z.so | grep NEEDED
 (NEEDED) libhitrace_meter.so   (NEEDED) libsec_shared.z.so
 (NEEDED) libbacktrace_local.so (NEEDED) libhilog.so
 (NEEDED) libbegetutil.z.so     (NEEDED) libexpat.z.so
 (NEEDED) libjsoncpp.z.so       (NEEDED) libEGL.so
 (NEEDED) libGLESv3.so          (NEEDED) libhmicuuc.z.so
 (NEEDED) libc.so               (NEEDED) libc++.so
```

CPU 探针（`/tmp` 下一次性编译，不进产品）：`SkImageInfo::Make` +
`SkSurfaces::WrapPixels` 建 RGBA surface，`drawRect` 画背景
`(16,16,20)` 与色块 `(10,89,247)`，写出的像素与预期逐字节一致；把同一
探针与 `libark_jsruntime.so` 同进程共载后混合绘制也成功（shim 注入下无自
旋、无额外 stub）。

### 9.2 为什么不采用（产品依赖层面）

1. **不在主 sysroot。** 该 so 不在硬门禁使用的 `.work/sysroot`，只在
   `.work/sysroot-p06`（P0.6 graphics 闭包，273 MB）。把它接进产品等于让
   P3/P5-D0 的硬门禁依赖 p06 的存在。
2. **依赖闭包大。** `NEEDED` 含 EGL/GLESv3/ICU 等；要在无 GPU 的 WSL2 上
   稳定加载需要额外的 stub/lazy 处理，失败面远大于收益。
3. **混 libc++。** ArkTS 宿主进程已加载镜像 libc++；再加载另一套
   graphics 闭包会把两个 libc++ 放进同一进程，ABI 风险不可控。
4. **确定性/可复现性。** 自写光栅无外部库、无字体文件、纯 CPU，同一输入
   的字节稳定；Skia 的版本/线程/字体回退都会引入变量。

### 9.3 采用的自写光栅

`native/framesink/`：`HAPSIMDRAW 1` 解析 + 实色矩形填充 + 8×8 ASCII 点阵
字体（`frame_font8x8.h`，由 Lat7 VGA8 PSF 生成）+ RGBA8/PAM/PNG（stored
deflate）编码 + 内置 SHA-256 + realpath 容器校验。非 ASCII 码点显式
`HAPSIM-WARN frame-text-non-ascii` 并画占位块。约 300 行，零新增依赖。

验收与像素断言见 `tests/integration/p5d1.sh`；接口与失败 token 见
DESIGN §7.13 与 §18.1 第 24 项。
