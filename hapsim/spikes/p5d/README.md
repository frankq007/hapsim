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

## 10. P5-D2 路线评估：A（libwm 同 SONAME + 本地 Window）vs B（4606 SA stub）（2026-12-23）

本节是**只读评估**：用真实镜像取证，不改 D2 行为代码、不动 D1 契约、不加
外部依赖。证据命令全部列在 §10.6；产物只落在 `/tmp`，不入库。

### 10.1 环境与两条路线

- 运行时仍来自模拟器镜像：`version=7.0.0.130`、`api=26`、`x86_64`
  （`docs/RUNTIME-FROM-IMAGE.md` §6）；本机 `OHOS_SRC` 源码树是
  **OpenHarmony 7.0.0.21**（`base/startup/init/services/etc/param/ohos.para:32`），
  两者不是同一构建，§10.2 的 vtable 漂移即来自这里。
- **libwm 只在 p06 闭包里**：`.work/sysroot-p06/system/lib64/libwm.z.so`
  （2,927,784 B），**主 `.work/sysroot` 没有**。P5-D0/D1 的硬门禁用主
  sysroot，所以“把真实 libwm 接进运行链”不是免费项。
- A：提供同 SONAME `libwm.z.so`，只实现客户端真正 import 的入口
  （`Window::Create` 等）+ 一个本地 `Window` 派生对象；其余符号不转发时
  必须 fail-closed。
- B：让 P5-C 的本地 SAM 在 4606 上返回本地 `IWindowManager` stub；客户端
  仍是镜像的 `WindowAdapter`/`WindowManagerProxy`。

### 10.2 方案 A 证据

**导出面**。libwm 的 `.dynsym` 共 571 个定义符号，`OHOS::Rosen::Window::`
只有 21 个，且全是静态工厂/查询：

```text
$ nm -D --defined-only .work/sysroot-p06/system/lib64/libwm.z.so | c++filt \
    | grep -c 'OHOS::Rosen::Window::'
21
$ nm -D --defined-only …/libwm.z.so | c++filt | grep 'Window::Create'
T … Window::Create(std::__h::basic_string… const&, sptr<WindowOption>&,
                    shared_ptr<AbilityRuntime::Context> const&, WMError&, shared_ptr<RSUIContext> const&)   # 0x162130
T … Window::Create(std::__h::basic_string… const&, sptr<WindowOption>&, std::__h::… string&, …)          # 0x1621a0
T … Window::Create(sptr<WindowOption>&, …, sptr<IRemoteObject> const&, …)                                # 0x1627b0
```

`Show`/`Destroy`/`Hide`/`SetUIContent` **不是导出符号**：它们在
`interfaces/innerkits/wm/window.h` 里是**带内联默认实现的 virtual**
（`Destroy` 1644、`Show` 1668、`SetUIContentByName` 2559、`GetUIContent`
2612），客户端通过这些 slot 做虚调用，不需要符号。`libace_compatible.z.so`
实际从 libwm import 的 `Window*` 也只有 6 个（Create/Find/Get*），全表
并集见下。

**对象布局与 vtable 槽数**（用镜像同款 OHOS clang + 源码头编译探针，
`-Xclang -fdump-vtable-layouts` / `-fdump-record-layouts`）：

```text
sizeof(OHOS::Rosen::Window) = 24      # vptr + virtual RefBase(vptr, refs_)，无其它字段
HapsimProbeWindow vtable    = 506 entries = 3 header + 503 function slots
关键 slot（去掉 3 个 header 后的下标）：
  Destroy                   54
  Show(uint32_t,bool,bool)  57
  Hide(uint32_t,bool,bool)  61
  SetUIContentByName        162
  GetUIContent              167
```

镜像侧：`Window` 自身没有导出的 `_ZTV`（键函数全内联，被 strip）；
`WindowSceneSessionImpl` 的 vtable 有导出（8,392 B，主组 **692 slots**），
而它继承 `WindowSessionImpl : public Window`。本地 Window 基类 503 slots，
派生两层的增量约 189 —— 与镜像主组 692 的数量级一致。**只有 1 个 slot
能解出动态符号名**（`WindowSceneSessionImpl::SetPrivacyMode`），所以
“逐槽名字基线”在镜像侧不可得，D2 的 vtable 检查只能做槽数 + 少数可命名
slot。

**ABI 漂移（重要风险，已实测）**：镜像里 `WindowSceneSessionImpl::
SetPrivacyMode` 位于主组 function slot **108**（`vtable_check.py` 的
`extract_group` 实测）。§10.2 早期写的 **103** 来自
`(0x360−0x28)/8`，把 address point 减了两次，是算术笔误；D2 的
`native/wm/vtable_check.py --image-so` 实测为 **108**，基线文件
`native/wm/surface/vtable_image_baseline.txt` 已按 108 锁定。同一方法
在 7.0.0.21 头文件里是 slot **88**（dump index 91 − 3）。**镜像的
window.h 在该方法之前比源码树多 20 个 virtual**。结论：用当前
`OHOS_SRC` 头编译的本地 Window 对象，
**不能安全地交给镜像里预编译的 ACE/AbilityRuntime 做虚调用**；如果 D2
的调用方也是我们自己的 shim（同一份头），ABI 自洽，这一条不触发。

**可构建性**。A 的探针已实际编译、链接成功（`/tmp/libwm_probe2.z.so`，
199 KB），且 `Window::Create` 的 mangling 与镜像逐字节一致：

```text
本地：_ZN4OHOS5Rosen6Window6CreateERKNSt3__h12basic_string…
镜像：_ZN4OHOS5Rosen6Window6CreateERKNSt3__h12basic_string…
```

前提是 OHOS clang 的 libc++ 必须用 **`std::__h`** 命名空间：SDK 头默认
`__n1`（`llvm/include/libcxx-ohos/include/c++/v1/__config_site:13`），
一个仓库内 shadow 的 `__config_site`（仅把 `_LIBCPP_ABI_NAMESPACE` 改为
`__h`）放在 `-I` 最前即可，实测 mangling 从 `__n1` 变为 `__h`。不需要新
外部依赖。

**依赖闭包（关键对比）**：

```text
镜像 libwm 的 NEEDED = 39 项
  其中 26 项在主 .work/sysroot 里不存在（libwmutil/librender_service_client/
  libace_uicontent/libimage_native/lib2d_graphics/…）
传递闭包（p06+主 sysroot 解析）= 216 个 so、约 111.7 MiB，另有 7 个连 p06 都缺
A 的本地探针 NEEDED = libc++.so / libutils.z.so / libc.so       # 3 项，全在主 sysroot
```

**转发其余符号的成本**：全量 571 个导出；把 app 侧 8 个主要消费者
（`libace_compatible`、`libruntime`、`libabilityms`、`libappexecfwk_core`、
`libui_extension`、`libwindow_native_kit`、`libabilitykit_native`、
`libappkit_native`）的 undefined 与 libwm 导出求交，**并集 80 个**
（ACE 一个库只要 24 个；其中 WindowOption 的 setter/ctor 约 31 个）。
若“转发”实现为 dlopen 真实 libwm，则重新拖入 216-lib/111.7 MiB 闭包且
只有 p06 有该库；若只做本地实现，未实现的符号必须在加载期 fail-closed
（版本脚本 + 明确错误），不能静默返回成功。

**与门禁/构建的耦合**：A 的 shim 走 P5-A 的 `LD_LIBRARY_PATH` 前言注入
（§18.1 第 10 项），构建放在 `native/shims/build.sh` 体系；本地探针只有
3 个 NEEDED，**不引入 p06**，P3/P5-D0/D1 的主 sysroot 门禁保持不变。
新增成本是：WindowOption 等本地数据类的实现、`__config_site` 兼容头、
以及一份本地 vtable 基线检查。

### 10.3 方案 B 证据

**SA 4606 与客户端路径**：

```text
system_ability_definition.h:286   WINDOW_MANAGER_SERVICE_ID = 4606
sa_profile/4606.json              name: 4606
window_adapter.cpp:576-593        SystemAbilityManagerClient → GetSystemAbility(4606)
                                  → iface_cast<IWindowManager>(remoteObject)
window_manager_proxy.cpp:32-76    CreateWindow → SendRequest(TRANS_ID_CREATE_WINDOW)
```

**接口规模**（`wmserver/include/zidl/window_manager_interface.h`）：

```text
IWindowManager virtual 声明            138
  纯虚 (= 0)                          40
  带内联默认实现                      98
镜像 WindowManagerProxy vtable        1,352 B；主组 extract 到 151 slots
客户端 proxy 实际发 IPC 的 TRANS_ID   41   （window_manager_proxy.cpp 的 41 次 SendRequest）
```

**为什么 B 不能省掉真实 libwm**：B 只替换服务端。`Window::Create` →
`WindowSceneSessionImpl`/`WindowAdapter`/`Session`/`WindowManagerProxy` 仍然
在 libwm 里，要先把它们加载起来；那 26 个主 sysroot 缺失的 NEEDED 和
216-lib 闭包一个都不少。B 还需要客户端能把请求编码成**与镜像逐字节一致的
parcel**：

```text
CreateWindow（window_manager_proxy.cpp:32-76）
  WriteInterfaceToken(GetDescriptor())
  WriteRemoteObject(window->AsObject())          # 客户端 IWindow stub
  WriteParcelable(property.GetRefPtr())          # WindowProperty，字段多
  surfaceNode->Marshalling(data)                 # RSSurfaceNode，真实图形类
  WriteRemoteObject(token)
  reply: ReadUint32 windowId, WindowFlags, ApiCompatibleVersion
```

`WindowProperty`/`RSSurfaceNode` 的 Marshalling 需要真实类型实现；自己没有
这些类就只能继续加载 libwm/RS。**最小 Create/Show 路径**要处理的 code
至少包括 CreateWindow、AddWindow、RemoveWindow、DestroyWindow、
RequestFocus、GetAvoidArea、UpdateProperty（+ 注册/注销回调），即 41 个
code 里的 ~8 个；每个还有 reply 解析、`sptr<IRemoteObject>` 生命周期、
死亡回调与 `IWindow`/`IWindowManagerAgent` 回调对象。CDE/parcel 面明显
大于 A。

**fail-closed 弱点**：138 个 virtual 里 98 个有内联默认实现（不少返回
`WM_OK`）。B 的服务端 stub 若只回“成功”而不真正实现，客户端会**静默假
成功**；要区分“没实现”只能对 41 个 code 逐个返回受控负 errno，并保证
客户端不把默认 OK 当成功。这与 D1 的“每个失败都有类型化 token”口径冲突，
需要额外设计。

**与 P5-C 的衔接**：本地 SAM 已经有注册表（`native/shims/local_sa.cpp:247`
默认 180/401），加 4606 是机械改动；但 `iface_cast` 会把本地对象包成真实
`WindowManagerProxy`，所以本地对象实现的是 `IRemoteObject::OnRemoteRequest`
而不是 138 个 virtual。

### 10.4 对比

| 维度 | A：同 SONAME libwm + 本地 Window | B：本地 4606 IWindowManager stub |
|---|---|---|
| 是否仍需真实 libwm | 否（自包含），可选转发 | **是**（客户端全在 libwm） |
| 主 sysroot 可跑 | 是（探针 NEEDED 仅 3 项） | 否（26 个 NEEDED 缺，需 p06） |
| 依赖闭包 | 本地实现≈0；转发=216 libs/111.7 MiB | 与真实 libwm 相同 + 服务端 stub |
| 需要覆盖的 ABI | 21 个 Window 导出 + 用到的 WindowOption；本地 vtable 503 slots（自洽） | 138 virtual / 41 个 IPC code（实现 OnRemoteRequest） |
| parcel/CDE 复杂度 | 低（同进程直接调用） | 高（WindowProperty/RSSurfaceNode/回调 parcel 逐字节一致） |
| 与 D1 sink 耦合 | 直接：本地 Window::Show 可调 `hapsim_frame_sink_write` | 间接：先要让真实窗口客户端跑起来 |
| 与 P5-A/B/C 注入一致 | 是（LD_LIBRARY_PATH 前言 + 同 SONAME + 本地对象） | 是（扩展本地 SAM 注册表） |
| fail-closed | 可控（显式 override，其余拒绝） | 弱（98 个默认 `WM_OK`，易假成功） |
| 主要风险 | 头文件与镜像差 ~15 个 vtable slot（§10.2） | 客户端/服务端 parcel 漂移 + 仍绑 p06 |

### 10.5 结论

**主路径选 A（同 SONAME `libwm.z.so` + 本地 `Window` 派生对象）**，理由按
优先级：1) 只有 A 能在主 sysroot / 现有硬门禁上自洽运行，探针 NEEDED 仅
`libc++/libutils/libc`，不把 p06 的 111.7 MiB 闭包绑进 P3/P5-D0/D1；
2) A 与 P5-A/B/C 的注入模型完全一致（前置搜索路径 + 同 SONAME + 本地
对象），不需要新的注入点；3) A 的 CDE/parcel 面为零（同进程虚调用），B
必须逐字节复刻 41 个 IPC code 的 parcel 且仍加载真实 libwm；4) A 的
fail-closed 由我们自己的 override 决定，B 的 98 个默认 `WM_OK` 会把“没做”
伪装成成功；5) 与 D1 frame sink 的耦合点最直接：`Window::Show()` 里把
draw/帧配置交给现有 `native/framesink`。

**A 的实施前提（D2 范围）**：

1. D2 的调用方是**我们自己的** window facade（engine/runtime shim 侧），
   与本地 Window 对象用同一份头编译；D2 **不承诺**镜像预编译 ACE 能直接
   拿这个对象。镜像 ACE 兼容留给 D3 决策。
2. 构建补两个确定项：仓库内 shadow `__config_site` 把
   `_LIBCPP_ABI_NAMESPACE` 设为 `__h`；链接用 `-nostdlib++` + 镜像
   `libc++.so`/`libutils.z.so`，DT_NEEDED 只允许这三项。
3. 本地 shim 提供 `Window::Create`（用到的那一个重载）+ D2 路径用到的
   `WindowOption` 方法；其余符号不 dlopen 真实 libwm，加载期 fail-closed。
4. D2 的 “surface” 定义为 **D1 frame sink 句柄**，不是 `RSSurfaceNode`；
   `GetSurfaceNode()` 返回空并打类型化事件，绝不伪造 RS 对象。
5. 加一个像 `p5.sh` A0 的本地 vtable 基线检查：提交本地对象前 N 个 slot
   的名字/顺序基线，并把镜像 `WindowSceneSessionImpl` 主组的 **692** 与
   本地基类 **503** 作为数量校验；一旦镜像版本变化，检查先红，而不是
   运行时踩错 slot。

**D2 落地结果（2026-12-23，代码在 `native/wm/`）：** 上述前提 1–5 已全部
实现并成为硬门禁：`libwm.z.so` 的动态导出面只有 `WindowOption` 成员 +
`hapsim_wm_*`，不含任何 `Window::Create` 重载（Create 由 facade 在同库
内部调用，PM 2026-12-24 裁决 A 移除了同签名导出）；DT_NEEDED 恰为
`libc++/libutils/libc`（裸 `readelf` 断言 + 负例自测）；本地 vtable
（506 表项 / 503 函数表项）与镜像基线（主组 692、SetPrivacyMode 108）
由 `native/wm/vtable_check.py` 锁定，基线 3 处篡改自测全红；engine 经
`--with-wm`（conf `wm_on=1`）走 Create→Show→Destroy，Show 通过回调复用
`hapsim_frame_sink_write`，帧号/hash 与 D1 的 SINK-CALL/WRITE 一致；
surface 是 sink 句柄，`GetSurfaceNode()` 恒 null；三类失败
（`wm-create-failed`/`wm-show-failed`/`surface-unavailable`）exit 2 且
无 `PAGE-OK`/`FRAME-WRITE`。验收在 `tests/integration/p5d2.sh`，已接入
`run-all.sh`。**唯一偏差**：主 sysroot 没有镜像 `libwm.z.so`，镜像侧
vtable 用实测基线锁定，`--image-so` 只是可选额外核对；本阶段没有也不需要
p06 闭包。

**风险与退路**：
- R1（已实测）头文件漂移：镜像 `SetPrivacyMode` slot **108** vs 源码 88
  （§10.2 的 103 已更正）。
  这是 A 对**预编译镜像消费者**的硬风险。退路：(a) 若 D3 必须让 ACE 调
  本地 Window，先固定与镜像同版本的 window 头（按镜像 `7.0.0.130` 取源），
  再用 vtable 基线校验；(b) 否则回到 B，但必须接受真实 libwm + p06 闭包。
- R2 默认 virtual 返回 `WM_OK` 会造成假成功：D2 对调用路径上的方法全部
  override 为显式成功/`WM_ERROR_DEVICE_NOT_SUPPORT`，并用事件断言“未实现
  的方法不会被调用”。
- R3 `Window::Find`/`GetTopWindow*` 的全局身份需要最小本地表；没有表就
  返回空 + 类型化事件，不返回悬空对象。
- R4 若后续要求真实 `RSSurfaceNode`/RS，A 的“无图形闭包”优势消失，需
  重新评估 B 或引入 p06；这不是 D2 的目标。

### 10.6 复现命令

```bash
cd hapsim
so=.work/sysroot-p06/system/lib64/libwm.z.so

# 1) 导出面/依赖
nm -D --defined-only "$so" | c++filt | grep -c 'OHOS::Rosen::Window::'
readelf -d "$so" | grep NEEDED
for lib in $(readelf -d "$so" | sed -n 's/.*NEEDED.*\[\(.*\)\]/\1/p'); do
  test -e ".work/sysroot/system/lib64/$lib" ||
  test -e ".work/sysroot/system/lib64/platformsdk/$lib" ||
  echo "missing-main $lib"; done

# 2) vtable（复用 p5 的解析器，脚本见 /tmp/dump_vtable.py 的同款逻辑）
python3 native/shims/vtable_check.py --so "$so" --dump 2>&1 | grep P5-VTABLE-DUMP

# 3) 本地 Window 探针（只读评估用，不入库）
#    头文件：$OHOS_SRC/foundation/window/window_manager/...（见 §10.2 的 include 列表）
#    编译：x86_64-unknown-linux-ohos-clang++ -std=c++17 -fno-exceptions -fno-rtti \
#          -Wno-c++11-narrowing -I<shadow __config_site> <includes> \
#          -c -Xclang -fdump-vtable-layouts        # 506 entries / Show slot 57
#          -c -Xclang -fdump-record-layouts        # Window sizeof=24
#    链接：-fPIC -shared -nostdlib++ -Wl,-soname,libwm.z.so \
#          -L$sys/system/lib64 -L$sys/system/lib64/chipset-pub-sdk \
#          -l:libc++.so -l:libutils.z.so           # NEEDED = 3

# 4) 接口规模
grep -c 'virtual ' $OHOS_SRC/foundation/window/window_manager/wmserver/include/zidl/window_manager_interface.h
grep -c 'SendRequest(' $OHOS_SRC/foundation/window/window_manager/wmserver/src/zidl/window_manager_proxy.cpp   # 41
```

## 11. P5-D3 阶段一：ArkUI 首帧可行性与路线门（2026-12-23）

本节是**只读评估**：只回答「首帧经真实 ArkUI 语义（`UIContent`/`JsAcePage`
+ `AceContainer`）写进 D1 sink 是否可行、走哪条路线」。不改 D0/D1/D2 已交付
契约、不改门禁、不加产品代码；所有探针源码/产物只在 `/tmp`，不入库。
base `aaefb95`（clean，`== origin/main`）。

### 11.1 结论

- **加载面**：三个入口都**不在主 sysroot**（`.work/sysroot`，49 个真实
  文件 / 46 MB）。它们只在镜像分区的
  `/system/lib64/platformsdk/`（`libwm.z.so` 在 `/system/lib64/`），本仓
  只有 P0.6 抽出的 `.work/sysroot-p06`（273 MB）副本。
  - `libace_compatible.z.so` 72,575,872 B、`NEEDED` 127 项，主 sysroot
    缺 **105** 项；完整传递闭包在 p06 内是 **388 个 so / 271.3 MiB**，
    主 sysroot 只能解析 37 个（含自身）就停在 105 个未解析项。
  - `libace_uicontent.z.so` 22,184 B、`NEEDED` 5 项，主 sysroot 只缺
    `libace_forward_compatibility.z.so`（22,456 B）。补上它后该 shim 能
    加载，但 `UIContent::Create` 在运行时 `dlopen("libace_compatible.z.so")`
    失败，**静默返回 null**（不报错、不崩溃）。
  - `libruntime.z.so` 691,200 B、`NEEDED` 34 项，主 sysroot 缺 **18**
    项；p06 闭包 80 个 so / 38.8 MiB。
- **驱动面**（在 p06 全闭包上实测，属于「主 sysroot 之外」的可行性上界）：
  - `UIContent::CreateWithAnyRuntime` 用 D2 的 `HapsimContext` **能建出
    对象**（非 null）。
  - `Initialize(window=nullptr, …)` 返回 **`UIContentErrorCode=2`
    （`NULL_POINTER`）**，不崩溃、不建容器、不出页面。该枚举是
    `uint16_t`，按 `int` 读要取低 16 位。
  - 把 **D2 的本地 `Window`** 传给镜像 ACE：`InitializeInner` 内
    **SIGSEGV**（`libace_compatible +0x34aaf5f`，`addr=0`）——镜像 ACE
    用 7.0.0.130 的 vtable 虚调用 7.0.0.21 头编译的对象，落到错 slot。
    §18.3 的 R1 从「风险」变为实测。
  - `RSCanvasNode::Create` 在没有 RS 时 **SIGSEGV**
    （`librender_service_client +0x2386e4`，`addr=0`），**不是**类型化
    错误，也不是假成功。
  - D2 落地后，shim 目录里的本地 `libwm.z.so` 只提供 ACE 需要的
    **4/17** 个 `Window`/`WindowOption` 符号（缺 13 个，含
    `WindowOption::SetWindowRect`）：`RTLD_NOW` 得到明确缺符号错误，
    `RTLD_LAZY` 在构造器崩溃。把本地 `libwm` 从搜索路径移走、让 p06
    真实 `libwm` 顶替后，`libruntime` + `libace_compatible` 都能
    `RTLD_NOW` 加载。**即 A 路线要么扩本地 libwm 到 17 个符号，要么加载
    p06 真实 libwm（后者再拖 39 项 NEEDED / 216-lib 闭包）。**
- **路线判定**：A（复用镜像 ACE 出首帧）**必须新增 p06 图形闭包硬依赖**，
  且还卡在窗口 ABI、真实 RS 与 ArkTS 1.2/static VM 上。按派发规则
  「若结论是必须依赖 p06 才能做首帧 → 立即停下报 PM」，**本阶段停在这里，
  不做 D3 实现**。推荐 B（自研 facade），见 §11.4/§11.5。

### 11.2 定位、大小与主 sysroot 缺失计数

镜像索引（`extract_sysroot.py index`）确认文件在分区里；本仓 `.work`
只有 p06 提取副本：

```text
/system/lib64/platformsdk/libace_compatible.z.so 72,575,872
/system/lib64/platformsdk/libace_uicontent.z.so      22,184
/system/lib64/platformsdk/libruntime.z.so           691,200
/system/lib64/libwm.z.so                          2,927,784
（另：/system/lib64/libace_compatible_components.z.so 7,773,760）
```

| 库 | 真实路径（p06） | 大小 | NEEDED | 主 sysroot 直接缺 | 传递闭包（p06） |
|---|---|---:|---:|---:|---|
| `libace_compatible.z.so` | `.work/sysroot-p06/system/lib64/platformsdk/` | 72,575,872 | 127 | **105** | 388 so / 271.3 MiB |
| `libace_uicontent.z.so` | 同上 | 22,184 | 5 | **1**（`libace_forward_compatibility`） | 12 so / 3.2 MiB |
| `libruntime.z.so` | 同上 | 691,200 | 34 | **18** | 80 so / 38.8 MiB |
| `libwm.z.so`（真实客户端） | `.work/sysroot-p06/system/lib64/` | 2,927,784 | 39 | 26（§10.2） | 216 so / 111.7 MiB |

sha256（p06 副本，与镜像字节一致）：

```text
libace_compatible.z.so 12363688f2e29d76393ebec028d2cfd035b596c04ff120141d52207dbecac377
libace_uicontent.z.so  95ae720756b6c2d448cfa1b89da8874e14f788a7437a8e2ffcdf4fdf15e47222
libruntime.z.so        0ee3ae031532988914392baf59b6e4bea3d749becdc92bb1b658c1b39ed32917
```

**入口形状（`nm -D`/反汇编）**：`libace_compatible.z.so` 里没有
`UIContent::Create` 的导出；入口在 `libace_uicontent.z.so` 的
**trampoline**：`GetAceLibName()` → `dlopen()` → `dlsym` 下列 C 符号：

```text
UIContent::Create(Context*, NativeEngine*)        -> OHOS_ACE_CreateUIContent
UIContent::Create(Context*, NativeEngine*, bool)  -> OHOS_ACE_CreateFormContent
UIContent::Create(Ability*)                       -> OHOS_ACE_CreateSubWindowUIContent
```

`GetAceLibName()` 读 param `persist.arkui.libace.og`（默认 true → 旧管线）
后返回 `libace_compatible.z.so`（新管线才返回镜像里不存在的
`libace.z.so`）。真正的实现类 `UIContentImpl`、`AceContainer`、
`JsAcePage`、`PipelineContext::FlushBuild/FlushLayout` 都在
`libace_compatible.z.so` 内；不存在名为 `libace_engine.so` /
`libwindow_manager.z.so` 的库（ACE 引擎本体就是 72 MB 的
`libace_compatible`）。

**P5 注入下的实际加载结果**（主 sysroot 18 项目录 + shim 前置；
`RTLD_LAZY`/`RTLD_NOW` 行为一致）：

```text
LOAD-FAIL libace_uicontent.z.so  :: Error loading shared library libace_forward_compatibility.z.so
LOAD-FAIL libace_compatible.z.so :: Error loading shared library librender_service_client.z.so
LOAD-FAIL libruntime.z.so        :: Error loading shared library libconnect_server_manager.z.so
```

结论：**主 sysroot 连 ACE 的入口 shim 都加载不了**；补一个 22 KB 的
`libace_forward_compatibility` 只能让入口 shim 加载，`Create` 仍然是
null（§11.3）。要真正拿到 `libace_compatible` 就进入 p06 的 388-lib
闭包。

### 11.3 驱动面探针（/tmp，只读）

探针源码与二进制只在 `/tmp/p5d3/`（`loadprobe.c`、`uicontent_probe.cpp`、
`rsprobe.c`），用镜像 loader + OHOS clang 构建，链接主 sysroot 的
`libc++.so`/`libutils.z.so`；**未入库、未接门禁**。

**(a) 主 sysroot + 只补 `libace_forward_compatibility`**

```text
PROBE-LOAD-OK  libace_uicontent.z.so
PROBE-CREATE-sym 0x…492a
PROBE-CONTENT 0
PROBE-RESULT null-content
```

`Create` 的 trampoline 对 `dlopen` 失败**静默返回 null**，没有 reason/
errno；调用方若不检查 null 就会把「ACE 没起来」当正常。

**(b) p06 全闭包，`Initialize(window=nullptr)`**

```text
PROBE-CONTENT 0x…6910          # UIContent 对象已建
PROBE-INIT-ERR raw=1677787138 code=2
PROBE-DONE
```

`code=2` 即 `UIContentErrorCode::NULL_POINTER`（`uint16_t`）。源码路径
一致：`InitializeInner` 只在 `window != nullptr` 时走
`CommonInitialize → CreateContainer`；无窗口就跳过，`RunPage` 找不到
container，返回 `NULL_POINTER`。**不崩、不假成功**，但也**到不了容器**。

**(c) p06 全闭包，把 D2 本地 `Window` 传进去**

```text
PROBE-WINDOW 0x…7670
PROBE-INIT-CALL window=0x…7670
PROBE-SIGNAL sig=11 addr=0 rip=libace_compatible.z.so+0x34aaf5f
             sym=UIContentImpl::InitializeInner
```

崩溃点在 `InitializeInner` 开头的 `window->GetWindowName()` 虚调用：
镜像 ACE 按 7.0.0.130 的 `window.h` 调 slot，本地对象按 7.0.0.21 头
构造，落到错 slot（null 调用）。**D2 的本地 Window 不能驱动镜像 ACE**，
与 §18.3 第 1 条一致，这次是实测。

**(d) 缺 RS 的行为：`RSCanvasNode::Create`**

```text
RS-DLOPEN ok
RS-CALL
RS-SIGNAL sig=11 addr=0 rip=librender_service_client.z.so+0x2386e4
```

**SIGSEGV（null 调用）**，不是类型化错误。P0.6 的结论（`RSCanvasNode::Create`
触发 `RSTransactionProxy`，需要 RS 连接）在这里表现为直接崩溃；即使
解决了窗口，原生 NG 渲染仍必须先有 RS 客户端桩（或真实 RS）。

**(e) 与 D2 shim 的冲突（重要）**

D2 之后 `native/shims/out/x86_64/` 里的本地 `libwm.z.so` 会被 P5 注入
到所有依赖之前。ACE 需要的 `Window`/`WindowOption` 符号共 17 个，本地
只提供 4 个（`Window::Create`、`WindowOption` 构造、`SetWindowType`、
`SetWindowMode`），缺 13 个：

```text
DLOPEN-NOW-FAIL libace_compatible.z.so:
  _ZN4OHOS5Rosen12WindowOption13SetWindowRectERKNS0_4RectE: symbol not found
```

把本地 `libwm.z.so` 从 shim 目录移走（保留 samgr/ipc shim，真实 libwm
由 p06 提供）后：

```text
DLOPEN-NOW-OK libruntime.z.so
DLOPEN-NOW-OK libace_compatible.z.so
dlopen_now exit=0
```

所以 A 路线与 D2 的「最小 libwm」直接冲突：要么把本地 libwm 扩到 17 个
符号并承担 `Window` 对象 ABI 漂移（见 c），要么加载真实 libwm（p06）。

**(f) 附带发现：符号互染**

探针用 `--export-dynamic` 导出 `HapsimContext` 的符号时，
`libace_compatible` 的静态初始化在 `libapp_context.z.so+0x4235c`
SIGSEGV（`Context::CONTEXT_TYPE_ID` 被可执行文件定义互染）。改用
`--export-dynamic-symbol` 只导出 `GetHardwareModel`/`GetProductModel`
后正常。D3 若做 A，Context/Window 桩必须以 hidden visibility 编译，不能
把本地 C++ 符号暴露给镜像库。

### 11.4 路线对比

**A = 复用镜像 ACE**（`libace_*` + 我们的 Context/窗口/sink 桩，把首帧从
ACE 渲染路径接出来）；**B = 不复用 ACE**，在 D0/D1/D2 面上自研等效 facade
（`UIContent`/`JsAcePage` 语义子集 + 自己的布局/绘制）。

| 维度 | A：镜像 ACE | B：自研 facade |
|---|---|---|
| 闭包依赖 | **p06 388 so / 271.3 MiB**；主 sysroot 缺 105 个直接 NEEDED | 零新增；只用主 sysroot |
| 主 sysroot 硬门禁 | **破坏**（必须让 P3/P5 门禁接受 p06） | 保持 |
| 窗口 | 真实 libwm（p06，216-lib）或本地 libwm 扩到 17 符号；两种都被 ABI/RS 咬住 | 沿用 D2 本地 Window（自洽） |
| Context | 必须 `AbilityContext`/`ExtensionContext` + `AbilityInfo`/`ApplicationInfo`/`HapModuleInfo`/`ResourceManager`（CommonInitialize 会解引用） | 沿用/扩展现有 `HapsimContext`，偏差可文档化 |
| RS/surface | **必须**；`RSCanvasNode::Create` 无 RS 直接 SIGSEGV | 不需要；D1 帧 sink 即 surface |
| 页面运行时 | 镜像 ACE 的 DeclarativeFrontend 面向 etsstdlib/ArkTS static；与 D0 的 1.1 JSNApi + 手写 facade 不是一条链 | 就是 D0 的 abc + facade，自洽 |
| 失败形态 | 弱：`Create` 静默 null、`Initialize` 只在有窗口时才有类型化错误、缺 RS 崩溃、缺符号是加载期错误 | 强：沿用 D0/D1/D2 的类型化 token，全路径可 fail-closed |
| 与真实 ArkUI 语义偏差 | 理论上最小（真引擎），实际因窗口/RS/运行时卡住，**不可达** | 大：自写布局/控件子集，需逐项文档化（同 D0 §8.7） |
| D3 之后是否被 D4 绑死 | **是**：D3 之后必然要真实 RS/WMS + static VM | 否：D4 可替换光栅/窗口，facade 接口不变 |
| `appStarted` | 仍 false | 仍 false |

### 11.5 推荐与量级

**推荐 B**，理由按决策规则排序：

1. 唯一能保持硬门禁在主 sysroot、不新增 p06 硬依赖的路线；
2. 失败面完全由我们掌控（每个失败都有类型化 token），A 有静默 null、
   加载期缺符号、构造器崩溃三种不同失败形态；
3. D0/D1/D2 已把树、像素、窗口做完，B 是**扩展现有契约**而不是新建
   图形栈；
4. A 的所谓「语义最真」在本机不可达：窗口 ABI 已实测崩溃、缺 RS 已实测
   崩溃、页面运行时还是 1.2/static 的另一条链。

量级（单人，含测试/文档；与 §6 的 D3「2–4 周」对比）：

| 路线 | 主要工作 | 估计 | 对比 2–4 周 |
|---|---|---|---|
| A | p06 闭包接入 + 门禁例外 2–3 人日；本地 window 头对齐/17 符号/ABI 基线 5–10；Context/AbilityInfo/ResourceManager 5–10；RS 客户端桩 15–30+；页面运行时（static VM 或自定义 frontend）20–40+ | **45–90+ 人日（9–18+ 周）**，且 RS/VM 部分不确定 | **3–5 倍以上，且仍被 p06 绑死** |
| B | UIContent/JsAcePage 语义子集 + FlushBuild/FlushLayout 状态机 5–8 人日；控件/布局从 Column/Text 扩到 Row/Stack/Image/Button 5–10；接 D1/D2、类型化失败、门禁与文档 3–5 | **13–23 人日（3–5 周）**；只做 hello 最小首帧可压到 **10–15 人日（2–3 周）** | **落在 2–4 周区间**（略偏高，取决于控件面） |

结论：spike 的 2–4 周估计对 **B** 基本成立；对 **A** 严重低估，
A 实质是 D4（真实 RS/WMS）加 static VM 的前置工程。

### 11.6 决策规则落点（待 owner 裁决）

- 硬门禁继续在主 sysroot；**不新增 p06 硬依赖**。
- fail-closed 优先：B 的失败有类型化 token；A 的 `Create` null/缺符号/
  崩溃混合，不满足现有口径。
- 偏差可文档化：B 的布局/控件子集偏差写入 D3 契约（同 D0 §8.7）。
- **需要 owner 明确一件事**：D3 的「ArkUI 首帧」是否接受 B 的
  「facade 语义子集」定义。若不接受、要求真实 ACE 渲染路径，则按本
  评估它是 p06 + 真实 RS/WMS + static VM 的 D4 级工程，不是 2–4 周的 D3；
  本阶段不自行改口径、不实现。

### 11.7 复现命令

```bash
cd hapsim
# 1) 主 sysroot 缺项与闭包（只用 readelf，脚本在 /tmp）
P06=.work/sysroot-p06; MAIN=.work/sysroot
for so in libace_compatible libace_uicontent libruntime; do
  f=$P06/system/lib64/platformsdk/$so.z.so
  echo "$so NEEDED=$(readelf -d "$f" | grep -c NEEDED)"
  for lib in $(readelf -d "$f" | sed -n 's/.*NEEDED.*\[\(.*\)\]/\1/p'); do
    test -e "$MAIN/system/lib64/$lib" || test -e "$MAIN/system/lib64/platformsdk/$lib" ||
    test -e "$MAIN/system/lib64/chipset-pub-sdk/$lib" || test -e "$MAIN/system/lib64/chipset-sdk-sp/$lib" ||
    echo "  missing-main $lib"; done | wc -l
done
# 2) 入口 trampoline（dlopen 名字 + dlsym 符号）
so=$P06/system/lib64/platformsdk/libace_uicontent.z.so
strings "$so" | grep -E 'libace(_compatible)?\.z\.so|OHOS_ACE_Create'
nm -D --defined-only $P06/system/lib64/platformsdk/libace_compatible.z.so |
  c++filt | grep -E 'UIContentImpl|AceContainer::RunPage|JsAcePage::'

# 3) 加载矩阵（主 sysroot 失败 / p06 成功）
#    探针在 /tmp/p5d3/loadprobe.c，按 §11.2 的 18 项顺序设 LD_LIBRARY_PATH；
#    主 sysroot 下用 .so 绝对路径 dlopen，p06 下同样绝对路径即可。
/tmp/p5d3/loadprobe $P06/system/lib64/platformsdk/libace_compatible.z.so

# 4) UIContent 驱动探针（/tmp/p5d3/uicontent_probe.cpp）
#    编译：OHOS clang++ + native/wm/shadow(__h) + OHOS_SRC 头 + 主 sysroot libc++/libutils
#    运行：LD_LIBRARY_PATH=<p06 18 项目录>；mode=create 传 nullptr window，
#          mode=window 传 native/wm 的 HapsimLocalWindow；第三条参数是 libace_compatible 绝对路径。

# 5) 缺 RS 的崩溃点
#    /tmp/p5d3/rsprobe.c 调 RSCanvasNode::Create，LD_LIBRARY_PATH 同上。

# 6) 与 D2 shim 的冲突（可执行脚本，已入库）
spikes/p5d/run-dlopen-now.sh                       # 默认含本地 libwm -> 缺 SetWindowRect
HAPSIM_SHIM_DIR=/tmp/p5d3/shims-nolwm spikes/p5d/run-dlopen-now.sh   # 去掉本地 libwm -> OK
```

## 12. P5-D3-B 实现拆解（待 owner 裁决，2026-12-23）

本节**只写文档，不写代码**：把 §11.5 推荐的 B 路线（不复用镜像 ACE，在
D0/D1/D2 面上自研 facade 语义子集）拆成可排期的任务清单，供 owner 裁决
「D3 首帧是否接受 B 的 facade 语义子集」（§11.6）时直接排期使用。
base `d373adc`（clean，`== origin/main`）。A 路线（p06 绑定 + 镜像 ACE）
已由 PM 否决，本拆解不再讨论 A 的排期；B 的**首帧语义未定**，本文只列
候选与影响，不替 owner 决定。

> 术语对照：派发单所称「§16 现有 D0/D1/D2 契约」在仓库里对应
> `DESIGN.md` §18.1 第 23–25 项（P5-D0/D1/D2 的裁决与边界）与 §18.3
> （P5-D2 窗口契约）；`DESIGN.md` §16 本身是目录/命名对照，与本任务无关。
> 现有测试形态见 `tests/integration/p5d0.sh`、`p5d1.sh`、`p5d2.sh`，
> 门禁入口是 `tests/integration/run-all.sh`。

### 12.1 前置、口径与不变量

**状态**：B1–B6 全部未开始；本文件之外没有产品代码、测试或配置改动。
owner 未裁决前不实现 B2 的 flush/首帧行为。

> **2026-12-23 更新（item 103）**：owner 已否决 B（自研 facade 语义子集
> 当“ArkUI 首帧”），要求真实 ACE 渲染路径；B 的实现停止，首帧契约草案
> `d3-b2.1-contract-draft.md` 停在 DRAFT，转 §13（P5-D4）单独裁决。本节
> 以下内容保留为历史拆解，不再是排期依据。

**B 的硬不变量**（任何子任务都不得破坏，B5 逐条门禁化）：

1. **不改 D0/D1/D2 已交付契约**：`--with-arkui`、`--frame-*`、`--with-wm`
   的开关语义与 conf 键、§7.13 的事件字段与顺序、退出码、D1 帧文件格式、
   D2 的窗口/surface/事件契约（§18.3）逐字节保持。B 的新行为只在**自己的
   开关**打开时出现；开关关闭时输出与 D2 逐字节相同。
2. **`appStarted` 恒 false**：成功、失败、部分完成都一样，不新增
   `HAPSIM-APP-STARTED` 一类“真实启动”口径。
3. **只用主 sysroot**：不引入 p06 / `libace_compatible` /
   `libace_uicontent` / `libruntime` / `libwm`（镜像）/ RenderService /
   EGL/GLES / ICU / static VM / Skia。B 的 native 产物 DT_NEEDED 仍只允许
   `{libc++.so, libutils.z.so, libc.so}`（与 D2 同一断言）。
4. **fail-closed**：每个失败有类型化 token、exit 2（bootstrap 类失败沿用
   exit 1）、无 `PAGE-OK`/`FRAME-WRITE`；不静默 null、不假成功、不把
   “没实现”返回成成功。
5. **单一 sink**：像素仍只由 `native/framesink` 的
   `hapsim_frame_sink_write` 写；B 不新增第二个写帧实现，`--with-wm` 时仍
   经 D2 facade 的 Show 回到同一个 sink。
6. **不新增外部依赖**：不新增 vendored crate、不要求新 SDK 组件；构建/
   运行前提与 D2 相同（镜像 loader、主 sysroot、SDK clang、OHOS 头）。

**B 与既有模块的关系**：

- `arkts/bootstrap/bootstrap.js` 里的 `ArkUI` facade 是 B1 的落点：现有
  `arkuiRender()` 一次同步完成 build+layout+flush；B1 把它拆成显式
  UIContent/JsAcePage 生命周期与 `FlushBuild`/`FlushLayout` 状态机。
- `native/runtime-shim/runtime_shim.c` 的 `run_page_entry()` 是 B2 的落点：
  页面入口调用、draw 串提取、sink 交接、事件与失败映射都在这里。
- `native/framesink` 只复用；B3 若扩 draw list，必须先证明 D1 解析器向后
  兼容或显式升版本。
- `native/wm` 只复用；B2/B4 是否让首帧经过 D2 的 Show 由 owner 裁决
  （Q6），若经过则不改 §18.3 的窗口契约。
- `native/engine/event_sanitize` 是 B4.3 的落点：新事件字段一律走共享
  消毒器，且每行关键键恰一次。

### 12.2 任务总览、依赖与估时

| ID | 任务 | 依赖 | 估时（人日） | 最小线 |
|---|---|---|---:|---|
| B1 | UIContent/JsAcePage 语义子集 + FlushBuild/FlushLayout 状态机（hello: Column/Text） | D0；无 B2 | 4.5–6 | 是 |
| B2 | 接 D1 sink 的首帧路径（首帧定义落地：flush 时机、帧号、事件、PAGE-OK 关系） | B1；B2.1 需 owner 裁决 | 2.5–3.5 | 是 |
| B3 | 控件/布局扩展（Row/Stack/Image/Button 等；hello 之外） | B1.3、B2.2 | 2.5–4.5 | 否 |
| B4 | Context/窗口/失败 token 扩充与消毒 | B1；B4.2 需 Q6 | 1.5–3 | 仅 B4.3 |
| B5 | 测试门禁 `p5d3.sh` + `run-all`/计数、突变红清单 | B1/B2/B4.3 | 2–3.5 | 是 |
| B6 | 文档与偏差表（`arkts/page/README`、DESIGN §18、本 README） | 全部 | 1.5–2.5 | 仅 B6.1/B6.2 |
| **合计** |  |  | **14.5–23** | **10–15** |

依赖链（关键路径）：

```text
B1.1 -> B1.2 -> B1.3 -> B2.2 -> B2.3 -> B5.1/B5.2 -> B5.3
                          ^
                 B2.1（owner 裁决，阻塞 B2.2/B2.3 的语义断言）
B1.3 -> B3.1/B3.2/B3.3（最小线之外）
B1.3 -> B4.3；B2.1 -> B4.2；B1/B4.1（最小线之外）
所有 -> B6
```

估时口径与 §11.5 一致（单人、含测试/文档，给区间而非承诺）。合计
14.5–23 人日落在 §11.5 的 13–23 内；最小线 10–15 人日对应该节
「只做 hello 最小首帧可压到 10–15 人日」。

### 12.3 首帧语义：候选与待裁决点（不替 owner 决定）

§11.6 只要求 owner 回答一件事（是否接受 B 的 facade 语义子集），实际排期
还需要把「首帧」落到可断言的定义。以下是**候选**，本文不选：

| 候选 | 首帧时点 | 帧号/事件含义 | 主要影响 |
|---|---|---|---|
| F-layout | 第一次 `FlushLayout` 产出非空布局 | 首次布局成功即“首帧”；sink 写入可能稍后 | 最贴近“UIContent 首帧”的字面语义；但像素尚未落盘，“首帧成功”可能无文件 |
| F-sink | 第一次成功的 `hapsim_frame_sink_write`（D1 现状） | 写入文件即首帧，frame 从 1 起 | 与 D1/D2 现契约最一致；把 flush 叫作实现细节 |
| F-window | D2 `Window::Show` 写出帧（现有 SHOW/FRAME-WRITE） | 帧号必须与 SHOW/WRITE 一致 | 与 §18.3 窗口契约最一致；要求首帧必须带窗口（可能强制 `--with-wm`） |

需要 owner 逐条回答的问题（B2.1 把它们冻结成契约与断言）：

- **Q1 首帧定义**：F-layout / F-sink / F-window，还是其它？
- **Q2 一页几帧**：只允许一次 Build/Layout/Render（D0–D2 现状），还是允许
  多次 flush/重布局？若允许，B1 的状态机与 B2 的帧号必须从一开始就支持。
- **Q3 帧号**：从 1 起、每 UIContent 实例重置，还是进程内全局？与
  `HAPSIM-FRAME-SINK-CALL` / `FRAME-WRITE` / `HAPSIM-WM-SHOW` 的 `frame=`
  必须同号（现有约束，不建议改）。
- **Q4 `window-first-frame` 事件**：DESIGN §7.13 已列
  `HAPSIM-RUN window-first-frame width= height= frame_ms=`，D0–D2 都没有
  发。B 是否要发？`frame_ms` 从哪一刻算起？
- **Q5 PAGE-OK 关系**：`PAGE-OK` 表示“页面执行成功”还是“首帧成功”？现有
  顺序是 FRAME-WRITE → DESTROY → PAGE-OK；若新增 first-frame 事件，放在
  哪个位置？
- **Q6 窗口**：B 的 `UIContent::Initialize` 是否必须有窗口？复刻镜像
  `NULL_POINTER`（无窗口不建容器），还是允许无窗口 facade？首帧是否强制
  走 `--with-wm`？
- **Q7 空像素**：首帧是否要求非空像素（hello 的 text 必须落到像素上），
  还是 sink 返回成功即可？
- **Q8 控件面**：D3 只要求 hello 的 Column/Text，还是必须包含
  Row/Stack/Image/Button？Image 在主 sysroot 没有解码器，若必须渲染真实
  图片，会把 B 推到新依赖/D4。
- **Q9 用户页面与鉴真**：B 是否只接受仓库内构建的文档页面？若允许用户
  自带 page abc/entry，D0 的“manifest 不是鉴真”边界必须重评（签名或
  构建期绑定）。
- **Q10 Context 暴露**：页面是否需要 `getContext()`/`Context` 全局？若
  需要，只暴露安全只读字段（bundleName/processName，无系统能力）是否
  可接受？
- **Q11 多实例**：一个进程一个 UIContent，还是允许多个（与 D2 窗口名
  `hapsim-<instance>` 的关系）？
- **Q12 新失败 token**：B 的新失败（状态机非法迁移、未支持控件、布局
  失败等）允许新增 token，还是必须复用 D1/D2 现有 token？

Q1–Q12 的逐条推荐默认值、对 B1/B2/B5 验收断言的影响与待 owner 合并项见
`d3-b2.1-contract-draft.md`（DRAFT，2026-12-23，base `35ac86d`；未裁决）。

### 12.4 B1–B6 详细拆解

每项按「目标/范围（明确不做什么）— 子步骤与验收 — 依赖 — 文件面 —
产出 — 估时 — 风险与退路」记录。验收标准全部设计成可门禁化的断言
（事件行、字段、顺序、退出码、文件哈希、`nm`/`readelf`/`grep`），不写
“人工确认”。

#### B1 UIContent/JsAcePage 语义子集 + FlushBuild/FlushLayout 状态机

**目标/范围**：在现有 ArkTS facade 上提供**形状**接近
`UIContent`/`JsAcePage` 的生命周期对象与显式阶段迁移，让 hello 页面
（Column/Text）经过 `Build → Layout → Render` 三个阶段到达 draw list。
**不做**：不加载/不链接镜像 `UIContentImpl`/`AceContainer`/`JsAcePage`，
不实现 `GetAceLibName` 的 trampoline，不实现响应式状态、局部更新、
自定义组件、`If`/`ForEach`、测量/换行/flex/约束；不做真实 ArkUI 布局；
不新增页面 language 特性。

**子步骤**：

- **B1.1 UIContent/JsAcePage 对象骨架与状态枚举**
  - 内容：`create(config)` → `initialize(window?)` → `runPage(module, entry)`
    → `destroy()`；状态 `INIT → BUILD → LAYOUT → RENDER → DONE`；非法
    迁移、重复初始化、未初始化就 runPage 都是类型化失败。
  - 验收：`arkts/bootstrap/selftest.js` 覆盖每条合法/非法迁移（至少
    合法 1 条、非法 4 条）；非法迁移打印唯一失败行且不产生
    `PAGE-OK`；开关关闭时无新全局、无新事件行。
  - 估时：1.5–2 人日。
- **B1.2 FlushBuild：构建不可变节点树**
  - 内容：`FlushBuild` 只执行一次 `initialRender`/`observeComponentCreation2`
    并冻结节点树；保留现有 `unbalanced-pop`/`pop-mismatch`/`open-tree`/
    `empty-tree` 失败；`HAPSIM-VIEW-TREE` 仍每页恰一次。
  - 验收：hello 的 `n=2 types=Column>Text text="hello"` 与 D0 逐字段
    相同；重复 Build 按 Q2 裁决要么幂等、要么类型化拒绝（B2.1 冻结）。
  - 估时：1.5–2 人日。
- **B1.3 FlushLayout：独立的布局阶段**
  - 内容：把 D1 现有 `layoutNode` 的 Column/Text 规则提成显式
    `FlushLayout`，产出放置后的矩形/文本行；不改变 D1 的默认规则
    （padding=8、space=4、fontSize=16、8 像素整倍数）。
  - 验收：开关打开时 hello 的 draw 串与 D1 的 `HAPSIMDRAW 1` 逐字节
    相同（`cmp`），帧文件 SHA-256 相同；像素采样与 p5d1 基线一致。
  - 估时：1.5–2 人日。

**依赖**：D0（§18.1 第 23 项）；B1.2 依赖 B1.1，B1.3 依赖 B1.2；不依赖 B2。

**涉及模块与文件面**：`arkts/bootstrap/bootstrap.js`（主要）、
`arkts/bootstrap/selftest.js`、`arkts/page/hello.js`（如需一个显式走
新状态的 hello 变体，新增而不是改旧页面）、`arkts/page/build.sh`（只在
需要新页面时动）。

**产出**：代码（JS facade）；测试（`selftest.js` 新用例）；文档留 B6。

**估时**：4.5–6 人日。

**风险与退路**：
- 风险：把 facade 叫成 `UIContent` 会被误读为“真实 ArkUI”。退路：文档
  与事件命名明确 `scope=simulated`，对象形状是子集，不导出镜像符号。
- 风险：拆阶段后 D0/D1 输出漂移。退路：开关关闭路径不改一行；打开路径
  用 `cmp`/SHA-256 与 D1 基线锁定；若无法保持逐字节，退回在 facade 内部
  分阶段实现但对外 draw 串不变。

#### B2 接 D1 sink 的首帧路径

**目标/范围**：把 B1 的 Render 阶段接到唯一的 D1 sink（以及可选 D2
窗口），并让“首帧”成为可断言的契约：何时 flush、帧号从几起、事件顺序、
与 `PAGE-OK` 的关系。**不做**：不新增第二个 sink、不引入 surface/RS、
不改 D1/D2 的既有事件语义（只按 Q4/Q5 的裁决新增），不在 owner 裁决前
改变任何 flush 行为。

**子步骤**：

- **B2.1 首帧契约冻结（阻塞项）**
  - 内容：把 Q1–Q8 的裁决写成一页契约（事件名、字段、顺序、帧号、
    失败路径），并转成 B5 的断言；未裁决前 B2.2/B2.3 不开工。
  - 草案：`d3-b2.1-contract-draft.md`（Q1–Q12 推荐默认值 + B5 断言映射，
    DRAFT，待 PM 逐条批）。
  - 验收：契约里每条断言在 B5 有同名用例；没有“待定”字段。
  - 估时：0.5 人日（主要是等待裁决与复述，不含实现）。
- **B2.2 flush → sink 交接与帧号**
  - 内容：`FlushRender` 产出 `HAPSIMDRAW 1`，交给现有
    `hapsim_frame_sink_write`；`--with-wm` 时按 §18.3 走
    `Create → Show → Destroy`，Show 仍回调同一个 sink；帧号只由一处
    分配，`SINK-CALL`/`FRAME-WRITE`/`WM-SHOW`/首帧事件同号。
  - 验收：happy path 每次运行恰好一次 sink 写入；四条事件的 `frame=`
    全等；`hash=` 等于帧文件 SHA-256；无 `HAPSIM-FRAME-SINK-CALL` 重复。
  - 估时：1.5–2 人日。
- **B2.3 事件顺序、PAGE-OK 与失败路径**
  - 内容：按 Q4/Q5 安排首帧事件；失败路径不打印 `PAGE-OK`/
    `FRAME-WRITE`；`appStarted=false` 每行恰一次；所有路径的
    `SURFACE → CREATE → SHOW → FRAME-WRITE → DESTROY → PAGE-OK` 邻接关系
    保持或按裁决显式记录。
  - 验收：B5 用 `ordered()` 断言完整顺序；对每种失败（create/show/
    surface/build/layout/sink）断言无成功行、exit 码正确、`appStarted`
    恰一次且 false。
  - 估时：0.5–1 人日。

**依赖**：B1.3；B2.1（owner 裁决）阻塞 B2.2/B2.3；D2 的窗口契约
（§18.3）若 Q6 选 F-window。

**涉及模块与文件面**：`native/runtime-shim/runtime_shim.c/.h`（入口调用、
draw 提取、sink/窗口交接、事件）；`native/framesink`（只复用，不改）；
`native/wm`（只复用 `hapsim_wm_*`）；`native/engine/event_sanitize.*`
（字段消毒）。

**产出**：代码（C shim）；测试（B5）；文档（B2.1 契约，B6 落 DESIGN）。

**估时**：2.5–3.5 人日。

**风险与退路**：
- 风险：首帧定义裁决反复，B2 返工。退路：B2.1 先冻结；实现时把
  “首帧观测点”做成一个函数，切换定义不改数据通路。
- 风险：Show 与直接 sink 双写。退路：断言每次运行只有一次
  `FRAME-SINK-CALL`/`FRAME-WRITE`；`--with-wm` 分支不调用直接写。
- 风险：帧号跨窗口/实例漂移。退路：单一分配器 + 三事件同号断言；不通过
  就回到 D2 的单窗口单帧行为。
- 风险：Q6 选 F-window 后必须依赖 `--with-wm`。退路：文档明确该模式下
  `--with-wm` 是必需项；不静默降级。

#### B3 控件/布局扩展（hello 之外）

**目标/范围**：在 B1 的布局/绘制子集上增加 Row、Stack、Button、有限的
Text 样式与 Image 占位；保持确定性、无测量/换行/flex/约束。**不做**：
不是 ArkUI 布局；不做输入/点击/IME（Button 只有视觉）；不做真实图片
解码——主 sysroot 没有图片解码器，Image 只允许占位块+类型化事件，或按
Q8 推迟到 D4；不做列表/滚动/动画。

**子步骤**：

- **B3.1 Row/Stack 布局**
  - 内容：Row 水平堆叠（同样的 padding/space 规则），Stack 覆盖叠放
    （固定左上对齐）；与 Column 可嵌套。draw list 规则先文档后实现。
  - 验收：固定 fixture 的 draw 串稳定；同一页面两次运行 `cmp` 相同；
    嵌套 Column(Row(Text), Text) 的位置由断言锁定。
  - 估时：1–2 人日。
- **B3.2 Button/Text 属性/Image 占位**
  - 内容：Button = 实色矩形 + 居中 Text（无点击）；Text 允许
    color/fontSize 子集；Image 只画占位矩形并发
    `HAPSIM-WARN image-unsupported`（或按 Q8 直接类型化失败）。
  - 验收：Button/Text 的像素与 draw 行断言；Image 不产生“成功渲染”假象
    （有 WARN 或 FAIL，二者与 Q8 一致）；未知属性按 B3.3 处理。
  - 估时：1–1.5 人日。
- **B3.3 option/属性解析与 fail-closed**
  - 内容：组件 option 白名单；未知/非法值类型化；不允许“忽略后继续”的
    静默路径（除文档明确的 WARN 白名单）。
  - 验收：非法 option 的负例全部 exit 2 或带 WARN 且无 `PAGE-OK`（按
    Q12 口径）；白名单外属性不改变 draw 串。
  - 估时：0.5–1 人日。

**依赖**：B1.3；B2.2（可先用 D1 直写验证，再接窗口）。

**涉及模块与文件面**：`arkts/bootstrap/bootstrap.js`（组件/布局）、
`arkts/page/`（新 fixture 页面）、`native/framesink`（若新增 draw 原语，
必须向后兼容或升 `HAPSIMDRAW` 版本）、`native/runtime-shim`（解析）。

**产出**：代码、fixture、测试；文档在 B6。

**估时**：2.5–4.5 人日。**整个 B3 不在最小线内**。

**风险与退路**：draw list 扩展破坏 D1 解析（退路：新增行类型只被新版本
解析，旧页面不变；必要时 `HAPSIMDRAW 2` 并保留 v1）；Image 解码不可行
（退路：占位/推迟，明确不承诺真实图片）。

#### B4 Context/窗口/失败 token 扩充与消毒

**目标/范围**：补齐 B 路径需要的 Context/窗口交互与失败口径，保证所有
输出可消毒、可 fail-closed。**不做**：不实现真实 `AbilityContext`/
`ExtensionContext`/`AbilityInfo`/`ResourceManager`；不构造
`RSSurfaceNode`/RS 对象；不改变 D2 的 `HapsimContext` 既有字段语义。

**子步骤**：

- **B4.1 Context 暴露与可见性**
  - 内容：若 Q10 要求，facade 提供只读 `getContext()`/`Context` 安全对象
    （bundleName/processName；无系统能力）；任何 C++ 侧新增符号用 hidden
    visibility，避免 §11.3(f) 的符号互染。
  - 验收：页面读到的字段与 conf/实例一致；请求未实现能力是类型化失败/
    空值+WARN，不是假成功；`nm -D` 断言本地新增符号不外泄。
  - 估时：0.5–1 人日。
- **B4.2 与 D2 窗口的生命周期衔接**
  - 内容：按 Q6 决定首帧是否经过窗口；若经过，复用
    `Create → Show → Destroy` 与现有事件，不新增 RS/surface；若不经过，
    文档明确 `--with-wm` 与 B 首帧互斥/可叠加的规则。
  - 验收：两种模式的负例/正例都断言无 `HAPSIM-WM-UNIMPL`、无悬空窗口
    （失败仍 Destroy）、`GetSurfaceNode()` 仍 null。
  - 估时：0.5–1 人日。
- **B4.3 失败 token 与事件消毒**（最小线）
  - 内容：为状态机非法迁移、Build/Layout/Render 失败、未支持控件/属性
    定义 token（新增或复用按 Q12）；所有新字段走
    `hapsim_sanitize_event_value`，关键键每行恰一次。
  - 验收：每个 token 至少一个负例；事件行字段数固定、`appStarted=false`
    恰一次；注入 ` appStarted=true` 的伪造值不产生额外字段；exit 2。
  - 估时：0.5–1 人日。

**依赖**：B1；B4.2 依赖 B2.1/Q6；B4.3 依赖 Q12。

**涉及模块与文件面**：`arkts/bootstrap/bootstrap.js`、
`native/wm/context_stub.*`（如扩展）、`native/runtime-shim`、
`native/engine/event_sanitize.*`、`native/engine/launcher.c`（仅开关/conf
解析时）。

**产出**：代码、测试；文档在 B6。

**估时**：1.5–3 人日；最小线只含 B4.3（0.5–1）。

**风险与退路**：新增全局会 shadow 真实运行时（退路：`already-present`
fail-closed，保持 D0 规则）；新增 token 与既有消费者冲突（退路：复用
现有 token + `detail=` 细分，按 Q12）。

#### B5 测试门禁：`p5d3.sh` + run-all/计数 + 突变红清单

**目标/范围**：给 B 的每条可观测契约建立硬门禁，并证明门禁会红。
**不做**：不改产品代码；不放宽 D0/D1/D2 的门禁；不引入 p06 依赖。

**子步骤**：

- **B5.1 `p5d3.sh` 骨架与最小 happy path**（最小线）
  - 内容：构建 CLI/engine/页面；开关关闭时与 D2 输出逐字节相同；打开时
    断言 hello 的节点树、首帧事件、帧文件、像素、`appStarted=false`；
    断言只用主 sysroot（无 `libace*`/p06 路径）。
  - 验收：脚本单独可跑，成功打印 `HAPSIM-P5D3-OK`；缺 loader/运行时/
    es2abc 时按 p5d0–p5d2 惯例 exit 2 并说明。
  - 估时：1–1.5 人日。
- **B5.2 负例与突变红清单**（最小线）
  - 内容：覆盖 B1/B2/B4.3 的失败（非法迁移、Build/Layout 失败、sink
    失败、缺库、无窗口模式冲突），并至少列出 7 条突变：①失败仍打印
    `PAGE-OK`；②`appStarted=true`；③重复 sink 写入；④帧号偏移 1；
    ⑤事件顺序颠倒；⑥新增 p06/`libace` NEEDED；⑦跳过消毒注入伪造字段。
    每条突变必须让 `p5d3.sh` 变红。
  - 验收：突变自测在脚本内执行（类似 p5d2 的 baseline mutation），
    输出 `N/N rejected`；门禁不是橡皮图章。
  - 估时：0.5–1 人日。
- **B5.3 接入 `run-all` 与计数/离线门禁**（最小线）
  - 内容：在 p5d2 之后调用 `p5d3.sh | tail -1`；若 B 增加 Rust 单测/CLI
    契约，按 `run-all.sh` 的 test-count gate 精确更新 README 的唯一
    声明（当前 203 = 181 + 22）；不改计数就不许漂移；`CARGO_NET_OFFLINE=true
    cargo test --workspace --locked` 必须绿。
  - 验收：`run-all.sh` 打印 `HAPSIM-P1-P3-OK`，计数行与 README 一致；
    离线 locked 全绿；p5d3 在 p5d2 之后执行。
  - 估时：0.5–1 人日。

**依赖**：B1、B2、B4.3；可与实现并行写骨架，但断言在 B2.1 后冻结。

**涉及模块与文件面**：`tests/integration/p5d3.sh`（新）、
`tests/integration/run-all.sh`、`README.md`（仅计数声明，如变）、
`arkts/bootstrap/selftest.js`（如需宿主语义用例）。

**产出**：测试与门禁；无产品代码。

**估时**：2–3.5 人日。

**风险与退路**：门禁绑定实现细节（退路：只断言对外事件/文件，不断言
内部函数）；测试依赖本机镜像（沿用 p5d0–p5d2 的 exit 2 skip 语义，不把
skip 当 pass）；突变清单过长（退路：先保证 7 条核心，B3 扩展再加）。

#### B6 文档与偏差表

**目标/范围**：把 B 的契约、偏差和证据写进现有文档体系，保持“文档是
唯一口径”。**不做**：不新增产品承诺；不把未裁决项写成已裁决。

**子步骤**：

- **B6.1 `arkts/page/README.md`**（最小线）：新增 D3-B 小节，记录
  UIContent/JsAcePage 子集、阶段、首帧定义（裁决后）、控件/布局偏差
  续表（在第 9–15 条之后编号）。
  - 验收：文档中的事件/顺序/失败 token 与 p5d3 断言逐字对应；未裁决项
    明确标注。
  - 估时：0.5–1 人日。
- **B6.2 `DESIGN.md` §7.13/§18**（最小线）：事件表加新事件与 token；
  §18.1 新增 B 的裁决项（引用本文 §12）；新增/扩展首帧契约小节（编号
  待 B2.1）；同步 §12 的估时/状态。
  - 验收：文档中的每个事件名在代码里有唯一发出点；每个 token 在
    §7.13 表有行；门禁能 grep 到。
  - 估时：0.5–0.5 人日。
- **B6.3 本 README §12 的收尾**：把 §12 的“待裁决/未实现”改成实施结果，
  记录与计划的偏差、实际人日、B3 取舍；不删历史决策。
  - 验收：§12.1 状态、§12.2 估时、§12.3 问题都有“已裁决/已实现”标注。
  - 估时：0.5–1 人日。

**依赖**：全部实现与裁决。

**涉及模块与文件面**：`arkts/page/README.md`、`DESIGN.md`、
`spikes/p5d/README.md`。

**产出**：文档。

**估时**：1.5–2.5 人日；最小线只含 B6.1+B6.2（1–1.5）。

**风险与退路**：文档漂移（退路：每个断言引用 p5d3 用例名；B6 在 B5 之后
做）；把候选写成结论（退路：保留 §12.3 的问题编号与“待裁决”字样）。

### 12.5 最小可行子集（hello 最小首帧）

最小线 = **B1 全部 + B2 全部 + B4.3 + B5 全部 + B6.1/B6.2**；不含 B3、
B4.1、B4.2、B6.3。逐项估时：

| 子步骤 | 估时 |
|---|---:|
| B1.1 | 1.5–2 |
| B1.2 | 1.5–2 |
| B1.3 | 1.5–2 |
| B2.1 | 0.5 |
| B2.2 | 1.5–2 |
| B2.3 | 0.5–1 |
| B4.3 | 0.5–1 |
| B5.1 | 1–1.5 |
| B5.2 | 0.5–1 |
| B5.3 | 0.5–1 |
| B6.1 | 0.5–1 |
| B6.2 | 0.5 |
| **合计** | **10–15** |

说明：

- 这条线能交付的**是一个可门禁的 hello 首帧**：Column/Text 经过
  Build→Layout→Render、写出 D1 帧、事件顺序与 `appStarted=false` 固定。
- 它**不包含** Row/Stack/Image/Button、Context 全局、B 与窗口的新耦合
  方式、以及 §12.3 中除 Q1/Q2/Q6 之外的控件面承诺。
- 排期建议：单人 2–3 周（B1 第 1 周；B2+B5 第 2 周；B5/B6 收尾第 3 周），
  与 §11.5 的「10–15 人日（2–3 周）」一致。
- 裁决前置：Q1/Q2/Q6 未答时，B2.2/B2.3 不能开始；B1 可以先做（状态机
  形状不依赖首帧定义），但 B1.3 的验收需要 Q2 决定是否允许多次 flush。

### 12.6 本次文档提交的门禁

本提交只改文档（`spikes/p5d/README.md`），不新增/修改产品代码、测试或
构建配置。要求：

- `tests/integration/run-all.sh` 全绿，且 test-count 行仍为
  `203 = 181 unit + 22 CLI contract`（README 唯一声明不变）。
- 离线 locked 构建/测试绿：
  `CARGO_NET_OFFLINE=true cargo test --workspace --locked`。
- 不出现新的 `HAPSIM-` 事件、不改 `appStarted`、不动 `.work`。
- 本次提交不接入 `p5d3.sh`；B5 才新增它。

### 12.7 明确不做（B 的边界）

- **不改 D0/D1/D2 契约**：`--with-arkui`/`--frame-*`/`--with-wm` 的开关
  与 conf、§7.13 既有事件与字段、退出码、D1 帧格式、§18.3 窗口契约。
- **`appStarted` 仍 false**，任何路径都不新增“真实启动”。
- **不引入 p06/图形闭包**：`libace_compatible`/`libace_uicontent`/
  `libruntime`/镜像 `libwm`/RS/EGL/GLES/ICU/static VM/Skia 都不加载、不
  链接、不作为门禁前提。
- **不引入 A 路线或 4606 stub**，不做真实 WMS/RS。
- **不做真实 ArkUI**：控件/布局/属性/响应式/输入/IME/动画/滚动都是子集
  或不做；偏差逐条进 §12.8。
- **不做用户页面鉴真**：只处理仓库内构建的文档页面；若将来接受外部
  page abc，必须重评签名/构建期绑定（D0 的边界仍然有效）。
- **不新增外部依赖**，不改 vendor/Cargo.lock，除非 Q8 裁决要求图片解码
  （那会把 B 推进 D4，另立任务）。
- **不提交探针**：评估证据留在 `/tmp` 或现有 `spikes/p5d/*.sh`；B 的
  实施证据进 `tests/integration/p5d3.sh`。

### 12.8 首帧语义子集的偏离清单（逐条，留给 owner 裁决）

下表只列偏差与待答问题，**不替 owner 选择**；编号与 §12.3 对应。

| # | D0–D2 现状 | B 子集候选 | 与真实 ArkUI 的差 | 待答 |
|---|---|---|---|---|
| 1 | D1 一次 sink 写入即帧；D2 Show 写帧 | F-layout / F-sink / F-window 三选一 | 真实 ACE 的 first frame 由 RS/窗口驱动，B 没有 RS | Q1 |
| 2 | 一次 `arkuiRender()` 同步 build+layout+flush | 显式 `FlushBuild`/`FlushLayout`，默认一次；多次待定 | 真实引擎可多次 flush/局部更新 | Q2 |
| 3 | 帧号从 1 起，SHOW/WRITE 同号 | 保持同号；实例重置/进程全局待定 | 真实引擎帧号由 RS 产生 | Q3 |
| 4 | §7.13 列了 `window-first-frame`，D0–D2 未发 | 按裁决新增；`frame_ms` 起点待定 | 真实事件由窗口/呈现驱动 | Q4 |
| 5 | `PAGE-OK` 在 FRAME-WRITE/DESTROY 之后 | `PAGE-OK` 仍表示页面执行成功；首帧另有事件或沿用 | 真实 ACE 的页面成功与首帧不是同一信号 | Q5 |
| 6 | D2 窗口可选（`--with-wm`） | 首帧可无窗口（facade）或强制窗口（D2） | 镜像 `Initialize` 无窗口返回 `NULL_POINTER`（§11.3b） | Q6 |
| 7 | D1 要求节点树非空；像素由 text 落点验证 | 首帧是否必须非空像素待定 | 真实引擎可呈现空白帧 | Q7 |
| 8 | hello 只有 Column/Text | 最小线同左；B3 扩 Row/Stack/Button/Image | 真实 ArkUI 控件面远大于此 | Q8 |
| 9 | D1 布局是 Column padding/space，无测量 | B1 复用同一规则；B3 加 Row/Stack 简化规则 | 不是 ArkUI 布局（无测量/约束/flex） | Q8 |
| 10 | 无图片解码 | Image 只占位+WARN 或类型化失败 | 真实 Image 解码/绘制不存在 | Q8 |
| 11 | D2 的 `HapsimContext` 只满足 C++ 签名 | 可暴露只读 JS `Context`（bundleName/processName） | 无 AbilityInfo/ResourceManager/真实能力 | Q10 |
| 12 | 页面是仓库内 abc + 构建期 manifest，不是鉴真 | 仅文档页面；外部页面不承诺 | 真实应用安装/签名链不存在 | Q9 |
| 13 | 新失败用 D1/D2 token | 可新增状态机/控件/布局 token | 真实 ACE 的失败码体系不同 | Q12 |
| 14 | 一个进程一个页面/窗口 | 一个 UIContent（默认）或多实例待定 | 真实应用多窗口/多实例 | Q11 |
| 15 | surface = D1 sink 句柄，`GetSurfaceNode()` null | 保持 | 真实 `RSSurfaceNode` 不存在 | 不变量 |
| 16 | `appStarted=false` | 保持 | 真实启动信号不存在 | 不变量 |

### 12.9 实施顺序与提交建议

1. **裁决**：owner 回答 Q1/Q2/Q6（阻塞 B2/B4.2/B5 断言），其余问题可在
   B3 前回答。
2. **B1**（可先做）：B1.1 → B1.2 → B1.3，每个子步骤一个 commit；
   `selftest.js` 与 D1 逐字节回归先行。
3. **B2.1**：把裁决写成契约 + B5 断言（无产品代码）。
4. **B2.2/B2.3**：接 sink/窗口与事件；B5.1 同步长出 `p5d3.sh`。
5. **B4.3**：token 与消毒；B5.2 突变清单。
6. **B5.3**：接入 `run-all`，更新计数（如有 Rust 测试变化），离线 locked。
7. **B6**：文档收尾；B3/B4.1/B4.2 若不在本次范围，保持 §12.2 的
   “未开始”并另立任务。

提交信息建议沿用仓库风格（`P5-D3-B ...`），每个 commit 以
`Co-Authored-By: Claude Code <noreply@anthropic.com>` 结尾；B 的每个
子步骤都必须能单独通过 `p5d3.sh` 对应断言，否则不合并。

### 12.10 参考

- 路线与证据：本文件 §11（A/B 对比、p06 闭包、窗口 ABI 崩溃、RS 崩溃）。
- D0/D1/D2 契约：`DESIGN.md` §18.1 第 23–25 项、§18.3、§7.13。
- 现有门禁：`tests/integration/run-all.sh`、`p5d0.sh`、`p5d1.sh`、
  `p5d2.sh`；宿主语义 `arkts/bootstrap/selftest.js`。
- 现有 facade：`arkts/bootstrap/bootstrap.js` 的 `ArkUI` 段；
  页面 `arkts/page/hello.js`；C 侧入口
  `native/runtime-shim/runtime_shim.c::run_page_entry`。

## 13. P5-D4 可行性：真实 ACE 渲染路径选项矩阵（2026-12-23）

本节是**只读可行性研究**（item 109）：回答「在本机/WSL2 与现有门禁下，
让真实 ACE（`libace_compatible.z.so`）产生渲染结果有哪些可选路径、各自
代价与阻塞点」。**不改**产品代码/门禁/依赖/契约，**不改** DESIGN；所有
探针命令只读镜像/闭包，产物只落 `/tmp/p5d4/`，不入库。base `fb2928d`
（clean、`== origin/main`）。

背景：owner 已裁决（item 103）不接受 D3-B（自研 facade 语义子集当
“ArkUI 首帧”），要求真实 ACE 渲染路径，归 D4 单独裁决；D3-B 实现停止、
首帧契约草案停在 DRAFT。因此本节不评估 B 的排期，只评估真实 ACE 的
O1–O4 四条路径，外加一条由证据支持的 O5（录制/回放混合）。

术语：D0/D1/D2 的既有契约见 `DESIGN.md` §18.1 第 23–25 项、§18.3、
§7.13；硬门禁入口 `tests/integration/run-all.sh`（当前
`203 = 181 单元 + 22 CLI 契约`）。

### 13.1 事实基线（逐条命令与输出）

以下命令均在 `cd hapsim` 下执行；`MAIN=.work/sysroot`、
`P06=.work/sysroot-p06`、`IMG=~/.Huawei/Emulator/deployed/phone7`。

#### 13.1.1 `libwms.z.so` 与 D2 的 `libwm.z.so`

```text
$ find .work/sysroot .work/sysroot-p06 -name 'libwms*.so'
（无输出）
$ python3 -I tools/image/extract_sysroot.py index --images "$IMG" --grep 'libwms.z.so'
12633 entries from 3 images            # 0 命中
$ python3 -I tools/image/extract_sysroot.py index --images "$IMG" --grep 'wms'
12633 entries from 3 images
       652 /system/etc/param/wms.para
      1169 /system/etc/param/wms.para.dac
```

结论：`libwms.z.so` 在主 sysroot、p06、三张镜像分区（索引 12,633 项）**全部
不存在**；镜像只有 wms 的参数文件。这与 README §结论摘要第 3 条、§12 的
前提一致——镜像没有原生 WMS 服务库。

D2 的 `libwm.z.so` 是**我们源码自建**的，不是镜像产物：

```text
$ ls -l native/shims/out/x86_64/libwm.z.so
-rwxr-xr-x 1 frankq frankq 127624 … native/shims/out/x86_64/libwm.z.so
$ sha256sum native/shims/out/x86_64/libwm.z.so .work/sysroot-p06/system/lib64/libwm.z.so
8c5f4f21c560c1…  native/shims/out/x86_64/libwm.z.so
0f8b8331…        .work/sysroot-p06/system/lib64/libwm.z.so
$ readelf -p .comment native/shims/out/x86_64/libwm.z.so | grep -E 'clang|LLD'
OHOS (dev) clang version 15.0.4 …    Linker: LLD 15.0.4
$ nm -D --defined-only native/shims/out/x86_64/libwm.z.so | c++filt
OHOS::Rosen::WindowOption::{C1,C2,SetWindowName,SetWindowType,SetWindowMode}@@1.0
hapsim_wm_{create,show,destroy,version}@@1.0        # 合计 9 个（Window::Create 0）
$ readelf -d native/shims/out/x86_64/libwm.z.so | grep NEEDED
libc++.so / libutils.z.so / libc.so
```

（2026-12-24 复核更新：上列的 127,624 B、`8c5f4f21c560c1…`、导出 9 个是裁决 A
之后的新产物——`Window::Create` 改为同库内部绑定、不再导出（PM 2026-12-24
裁决 A）；旧快照曾记 127,936 B / `921f4f57…` / 导出 10 个（含 `Window::Create`
5 参）。）

镜像真实 `libwm.z.so` 只在 p06：2,927,784 B、sha `0f8b8331…`（§10.2）。
两者同名（SONAME `libwm.z.so`）但字节、导出面、NEEDED 完全不同。

#### 13.1.2 `render_service` 是独立进程/二进制，不是库

p06 没有 `/system/bin`，所以从镜像抽到 `/tmp/p5d4/img/` 取证：

```text
$ python3 -I tools/image/extract_sysroot.py index --images "$IMG" --grep 'render_service'
     58840 /system/bin/render_service
   9114128 /system/lib64/librender_service.z.so
  12616792 /system/lib64/librender_service_base.z.so
   4371584 /system/lib64/librender_service_client.z.so
     36344 /system/lib64/librender_service_proxy.z.so
$ file /tmp/p5d4/img/system/bin/render_service
ELF 64-bit LSB pie executable, x86-64, interpreter /lib/ld-musl-x86_64.so.1, stripped
$ readelf -h …/render_service | grep Type
Type: DYN (Position-Independent Executable file)
$ readelf -d …/render_service | grep NEEDED
librender_service.z.so / librender_service_base.z.so / libutils.z.so
libhilog.so / libipc_single.z.so / libc.so / libc++.so
```

服务实现的 `librender_service.z.so`（9,114,128 B）NEEDED 含图形/合成面：

```text
libskia_canvaskit.z.so / libEGL.so / libGLESv3.so / libcomposer.z.so
libvsync.z.so / libcreate_pixelmap_surface.z.so / libhyper_graphic_manager.z.so
librender_service_base.z.so / lib2d_graphics.z.so / libsurface.z.so / libpng.z.so …
$ readelf -d …/libcomposer.z.so | grep NEEDED
libdisplay_composer_hdi_impl_1.5.z.so / libsync_fence.z.so / libvsync.z.so /
libsurface.z.so / librender_service_base.z.so …
```

IPC/服务面实测符号（`nm -D -u`/`readelf -d`）：

```text
render_service（二进制）:  U OHOS::Rosen::RSRenderService::Run() / Init()
                          U OHOS::Rosen::RSRenderToComposerConnectionProxy(ctor)
                          U OHOS::PeerHolder(ctor) / IPCObjectStub(ctor) / BrokerRegistration::Register
librender_service.z.so:   U OHOS::HDI::Memorytracker::V1_0::IMemoryTrackerInterface::Get
                          U OHOS::HDI::Display::Graphic::Common::V1_0::{CM_ColorSpaceInfo,…}
                          U Rosen::VSyncReceiver/VSyncConnection/VSyncDistributor::*（数十个）
librender_service_base.z.so:
                          U OHOS::SystemAbilityManagerClient::GetInstance()@1.0
                          U OHOS::SystemAbilityManagerClient::GetSystemAbilityManager()@1.0
                          T OHOS::Rosen::RSRenderServiceProxy::CreateConnection(...)
```

`libipc_core.z.so` 在镜像里是符号链接：`/system/lib64/platformsdk/libipc_core.z.so
-> ./libipc_single.z.so`（索引 20 B）；所以实际的 IPC 库是 `libipc_single.z.so`。

闭包与 p06 缺口：

```text
$ python3 -I tools/image/extract_sysroot.py closure --images "$IMG" --root /system/bin/render_service
# 222 files, 97.9 MB
$ for n in librender_service.z.so libcomposer.z.so libdgles.z.so libzvulkan.z.so \
           libcreate_pixelmap_surface.z.so libdisplay_composer_hdi_impl_1.5.z.so; do
    find "$P06" -name "$n" -print -quit; done
（仅 libvsync.z.so 命中；以上均 MISSING）
```

结论：render_service 是独立 SA 进程（`graphic.cfg` 启动，`composer_host`
组），**p06 只有客户端/基座，没有服务端二进制、服务库与 composer/GPU
驱动**。要把真实 RS 跑起来，需要 p06 之外的图像服务闭包（上述 222 文件
仅是 NEEDED 闭包，还不含 dlopen 的 GPU 驱动）。

#### 13.1.3 本机图形可用性（WSL2）

```text
$ ls -l /dev/dri /dev/kgsl* /dev/nvidia*
ls: cannot access '/dev/dri': No such file or directory
ls: cannot access '/dev/kgsl*': No such file or directory
ls: cannot access '/dev/nvidia*': No such file or directory
$ command -v vulkaninfo eglinfo glxinfo
（均未安装）
$ ls /usr/lib/x86_64-linux-gnu/dri/ | grep -E 'swrast|llvmpipe|d3d12'
kms_swrast_dri.so  swrast_dri.so  d3d12_dri.so  …     # Mesa 23.2.1
$ ls -l /dev/dxg
crw-rw-rw- 1 root root 10, 125 … /dev/dxg        # WSLg d3d12 桥
$ ls /usr/share/vulkan/icd.d /usr/local/share/vulkan/icd.d
（系统级目录不存在）
$ find /opt -name '*_icd.json'
/opt/android-sdk/emulator/lib64/gles_angle/vk_swiftshader_icd.json
/opt/android-sdk/emulator/lib64/vulkan/vk_swiftshader_icd.json
/opt/android-sdk/emulator/lib64/vulkan/lvp_icd.json
```

**更正（2026-12-24 复核）**：不能把“系统级 `icd.d` 不存在”写成
“本机无 Vulkan ICD/无软件 GPU”。Android SDK 自带两个不同的软件 ICD
（SwiftShader、lavapipe），落盘 3 个 json——SwiftShader 在 `gles_angle`
与 `vulkan` 下各一份（§13.1.8；`find` 输出与本节的 3 个一致）：
`VK_ICD_FILENAMES=/opt/android-sdk/emulator/lib64/vulkan/vk_swiftshader_icd.json`
下 `vkCreateInstance` 成功、枚举到 1 个 `SwiftShader Device (Subzero)`；
`lvp_icd.json` 下枚举到 `llvmpipe (LLVM 21.1.8, 256 bits)`。真正的阻塞是
**镜像的 musl 进程加载不了 host glibc 的 GL 栈**（用镜像
`.work/sysroot/system/lib/ld-musl-x86_64.so.1` 跑的 dlopen 探针，本批复现）：

```text
$ LD_LIBRARY_PATH="$SYS/system/lib:$SYS/system/lib64:$V:/usr/lib/x86_64-linux-gnu" \
    ./musl_probe "$V/libvulkan.so.1" /usr/lib/x86_64-linux-gnu/libEGL.so.1 \
                 /usr/lib/x86_64-linux-gnu/libGL.so.1 "$V/libvk_swiftshader.so"
LOADED /opt/android-sdk/emulator/lib64/vulkan/libvulkan.so.1
FAIL …/libEGL.so.1: Error relocating …/libGLdispatch.so.0: __vfprintf_chk: symbol not found
FAIL …/libGL.so.1: Error relocating …/libGL.so.1: _glapi_tls_Current: initial-exec TLS resolves to dynamic definition in …/libGLdispatch.so.0
FAIL …/libvk_swiftshader.so: Error relocating …/libvk_swiftshader.so: __mbrlen: symbol not found
```

即：前端 `libvulkan.so.1` 能 `dlopen`，但其下任何软件 ICD/GL 实现都因
glibc↔musl 符号面不兼容而加载失败；再加上 guest 的 `libdgles` 只连
`/dev/teleport_express`。O1 的阻塞是“**无可达的软件 GLES**”，不是
“host 上没有软件 ICD”。


镜像是**模拟器专用 GPU**，不是软件光栅：

```text
$ python3 … index --grep 'libdgles|libzvulkan|SwiftShader|swiftshader'
   1731784 /system/lib64/libdgles.z.so
    878912 /system/lib64/libzvulkan.z.so
（SwiftShader / SwANGLE / lavapipe / llvmpipe：0 命中）
$ readelf -d /tmp/p5d4/img/system/lib64/libdgles.z.so | grep NEEDED
libsurface.z.so / libhicollie.z.so / libsec_shared.z.so / libc.so / libc++.so
$ strings -a /tmp/p5d4/img/system/lib64/libdgles.z.so | grep -E '/dev/'
/dev/express_sync
/dev/teleport_express
$ strings -a /tmp/p5d4/img/system/lib64/libzvulkan.z.so | grep -E '/dev/|Null Vulkan'
/dev/teleport_express
Null Vulkan Driver
$ strings -a /tmp/p5d4/img/system/lib64/libEGL.so | grep '_impl\.so'
libEGL_impl.so / libGLESv3_impl.so / libGLESv2_impl.so / libGLESv1_impl.so
$ cat /tmp/p5d4/img/system/etc/vulkan/icd.d/express_icd.arm64.json
{ "ICD": { "library_path": "/system/lib64/libzvulkan.z.so", "api_version": "1.3.275", … } }
```

结论：镜像的 EGL/GLES 是**前端 dispatch**，真正实现是 `libdgles.z.so`，
后者只连模拟器的 `/dev/teleport_express`、`/dev/express_sync`；Vulkan 的
唯一 ICD 是 `libzvulkan.z.so`（express 透传，驱动名 “Null Vulkan Driver”）。
本机没有 `/dev/dri`/`/dev/kgsl`/`/dev/nvidia`；host 侧有 WSLg 的 `/dev/dxg`
+ Mesa llvmpipe/d3d12，以及 Android SDK 的两个软件 Vulkan ICD（见上）。但
镜像进程是 musl，加载不了 host glibc 的 EGL/GL/software ICD；镜像自己的
EGL/GLES 实现只连 `/dev/teleport_express`。**没有证据表明镜像的 EGL/GLES
能在本机直接初始化**，因此不得声称 O1/O3 在本机可行。阻塞点应写成
“**无可达的软件 GLES**”，不是“host 无软件 GPU/无 Vulkan ICD”。

补充（重要）：即使只做“假 RS”，ACE 自己也直接 import 了 EGL/GL：

```text
$ nm -D -u .work/sysroot-p06/system/lib64/platformsdk/libace_compatible.z.so \
  | awk '{print $NF}' | grep -iE '^egl|^gl[A-Z]' | sort
eglChooseConfig eglCreateContext eglCreateWindowSurface eglDestroyContext
eglDestroySurface eglGetDisplay eglInitialize eglMakeCurrent eglSwapBuffers
glClear glClearColor glFinish glFlush glViewport        # 14 个
```

`libEGL.so` 用 `dlopen("libEGL_impl.so")` 找实现；p06 里连该符号链接与
`libdgles.z.so` 都没有。**“假 RS”不会自动去掉 GLES 依赖**：任何触发
`eglCreateContext/eglMakeCurrent` 的 ACE 路径都需要一个可用的 GLES 实现；
是否存在完全绕开 EGL 的首帧路径，本阶段**未证明**。

#### 13.1.4 p06 图形闭包重测

```text
$ find .work/sysroot-p06 -name '*.so' | wc -l
439                       # .so 名条目 = 387 常规文件 + 52 符号链接
$ find .work/sysroot-p06 -name '*.so' -type f | wc -l
387
$ find .work/sysroot-p06 -name '*.so' -type l | wc -l
52
$ find .work/sysroot-p06 -name '*.so' -type f -printf '%s\n' \
    | awk '{s+=$1} END{printf "%d B = %.2f MiB\n",s,s/1048576}'
283087048 B = 269.97 MiB
$ find .work/sysroot-p06 -type f | wc -l
389
$ find .work/sysroot-p06 -type f -printf '%s\n' \
    | awk '{s+=$1} END{printf "%d B = %.2f MiB\n",s,s/1048576}'
284796228 B = 271.60 MiB
$ du -sb .work/sysroot-p06
284851429                # = 271.66 MiB（du 含目录项开销）
```

口径说明（避免与 §11 的“388 so / 271.3 MiB”矛盾）：

- **439 是 `.so` 名条目数，不是常规文件数**：其中 387 个常规文件、52 个
  符号链接。`find … -printf '%s'` 对符号链接打印的是链接目标字符串长度，
  所以只能用 `-type f` 求文件实测大小（283,087,048 B = 269.97 MiB）。
- **§11 的 388 个 so** 是另一口径：`find -type f -name '*so*'` = 387 个
  `.so` 常规文件 + 加载器 `system/lib/ld-musl-x86_64.so.1` = 388；它**不含**
  52 个符号链接。**§11 的 271.3 MiB** 是 ACE 全镜像闭包 284.5 MB 的 MiB
  表示（`284.5e6/1048576 = 271.3`），不是本目录的 `du`（271.66 MiB）。
- 本节统一用两种单位并标明：**目录/文件实测用 MiB（二进制）**；
  `extract_sysroot.py closure` 的输出用十进制 **MB**（§13.1.5/§13.2）。

关键项（`find … -name <n> -printf '%p(%s)\n'`）：

| 项 | p06 | 大小 |
|---|---|---:|
| `libEGL.so` | 有 | 341,624 |
| `libGLESv3.so` | 有 | 314,256 |
| `libvulkan.so` | 有 | 534,328 |
| `libsurface.z.so` | 有 | 787,008 |
| `lib2d_graphics.z.so` | 有 | 1,977,424 |
| `libskia_canvaskit.z.so` | 有 | 12,317,392 |
| `librender_service_client.z.so` | 有 | 4,371,584 |
| `librender_service_base.z.so` | 有 | 12,616,792 |
| `libGLESv2.so` | **缺** | — |
| `libEGL_impl.so`/`libGLESv3_impl.so` | **缺**（dlopen 名字） | — |
| `libdgles.z.so`（真实 GLES 实现） | **缺** | — |
| `libvulkan_swapchain.so` | **缺** | — |
| `libzvulkan.z.so`（Vulkan ICD） | **缺** | — |
| `libcomposer.z.so` | **缺** | — |
| `librender_service.z.so`（服务实现） | **缺** | — |
| `/system/bin/render_service` | **缺**（p06 无 bin） | — |

结论：p06 是 P0.6 的 **ArkRuntime 闭包**，不是图形闭包。EGL/GLES/Vulkan 只是
被 `libace_compatible`/`libskia` 的 NEEDED 拉进来的前端，**实现（dgles）、
ICD（zvulkan）、合成（composer）与服务（render_service）都不在**。

**p06 体积口径（2026-12-24 复核）**：p06 里的 `.so` 实体文件集合（387 个
`.so` 常规文件 + 加载器 `system/lib/ld-musl-x86_64.so.1`，共 388 个实体
文件）与 `libace_compatible.z.so` 的全镜像传递闭包**完全重合**——388 个
`.so` 实体文件、284,454,152 B = 271.28 MiB；`.so` 的 `closure-only = 0`
（闭包里有、p06 没有的 `.so` 为 0），`.so` 的 `so-only = 0`（p06 里有、
ACE 闭包不用的 `.so` 为 0）。所以 p06 的 `.so` 面不是“ACE 闭包 + 一堆别的”，
它就是 ACE 闭包本身。将来若把 p06 接进硬门禁，实际引入的 `.so` 体积就是
ACE 闭包体积（388 实体文件/284,454,152 B），不会更大也不会更小。（解包出的
p06 sysroot 另带 1 个非 `.so` 字体 `system/fonts/HarmonyOS_Sans.ttf`，
不属于 ACE 闭包。）§13.1.5 末尾的 440 文件/284.5 MB 是 `extract_sysroot.py
closure` 的另一计数口径：它会把链接器用的符号链接别名和实体文件一起计入
（`closure()` 的注释即如此），所以是 440 条条目 = 388 个 `.so` 实体文件 +
52 个符号链接别名，两种口径不矛盾。

#### 13.1.5 `libace_compatible` 在主 sysroot 的补集现实性

```text
$ readelf -d "$P06/system/lib64/platformsdk/libace_compatible.z.so" | grep -c NEEDED
127
$ # 主 sysroot 逐项判存（含 platformsdk/chipset-*/ndk）
missing = 105
$ # 105 项的 p06 解析大小合计
87,556,872 B = 83.5 MiB      # 32.5（图形 8 项）+ 51.0（其它 97 项）
$ # 105 项是否都在 p06：not_in_p06=0
$ python3 -I tools/image/extract_sysroot.py closure --images "$IMG" \
    --root /system/lib64/platformsdk/libace_compatible.z.so | tail -1
# 440 files, 284.5 MB
```

105 个直接缺项按面分类（同一条命令的输出，去重后按大小）：

| 分类 | 数量 | 体积 | 代表项 |
|---|---:|---:|---|
| 图形/渲染 | 8 | 32.5 MiB | `librender_service_base` 12.6 MB、`libskia_canvaskit` 12.3 MB、`librender_service_client` 4.4 MB、`lib2d_graphics` 2.0 MB、`libimage_native` 1.4 MB、`libsurface` 0.8 MB、`libEGL` 0.34 MB、`libGLESv3` 0.31 MB |
| 其它（框架/媒体/UI 等） | 97 | 51.0 MiB | `libscene_session` 3.3 MB、`libscene_session_manager` 3.1 MB、`libwm` 2.9 MB、`libappexecfwk_*`、`libability_manager`、`libmedia_*` … |

前 12 大缺项：

```text
12616792 librender_service_base.z.so     12317392 libskia_canvaskit.z.so
 4371584 librender_service_client.z.so    3265904 libscene_session.z.so
 3093608 libscene_session_manager.z.so    2927784 libwm.z.so
 2092040 libappexecfwk_base.z.so          2080240 libappexecfwk_core.z.so
 1977424 lib2d_graphics.z.so              1905768 libintl_util.z.so
 1579720 libapp_manager.z.so              1567792 libappkit_native.z.so
```

“最小集”是否现实：**只让 ACE 加载**，补 105 个直接 NEEDED（83.5 MiB）即可
（它们全在 p06）；但完整解析闭包是 440 文件/284.5 MB（=271.3 MiB），而且
**加载成功 ≠ 能出帧**：仍缺 render_service 服务端、composer、GLES 实现
（§13.1.2/13.1.4）。把这份 284.5 MB（271.3 MiB）闭包变成 P3/P5-D0/D1 的
硬依赖，会直接破坏“硬门禁只在主 sysroot”的既定口径。另：ACE 从镜像
`libwm` import 24 个符号，而 D2 本地 `libwm` 只提供其中 4/17 个
Window/WindowOption 符号（§11.3e），所以 O2/O3 还要么加载真实 `libwm`
（**全镜像闭包 268 条目 = 216 个实体文件 + 52 个符号链接别名，
126.1 MB**；`closure()` 把符号链接别名和实体一起计入（§13.1.4），所以
216 是实体数、268 是实体+链接别名；与 §10.2 是同一批文件，§10.2 的
111.7 MiB 本批未复现），要么把头文件对齐到 7.0.0.130 再扩本地库。

#### 13.1.6 ACE 渲染面是否有可拦截的稳定客户端入口

先量化 ACE 的未定义面与去向：

```text
$ nm -D -u "$ace" | wc -l
3459
$ # ACE undefined 被 librender_service_client.z.so 定义解析
485
$ # 被 librender_service_base.z.so 定义解析
156
$ # 被真实 libwm.z.so 定义解析
24
$ nm -D -u "$ace" | grep -c '@1.0'
550
```

按类计数（`nm -D | c++filt | grep -c`）：`PipelineContext` 734、
`RSUIContext` 38、`RSUIDirector` 34、`RSInterfaces` 5、`RSRenderNode` 1、
`RenderThread` 1；`RenderServiceClient`/`RosenRenderEngine`/`RSIPC` 均为 0
（ACE 不直接用这些名字；`RSRenderServiceClient` 定义在
`librender_service_base.z.so`）。

**口径说明**：上面的类计数来自 `nm -D`（**含 ACE 自己定义的符号**，例如
`PipelineContext` 734 是 ACE 内的定义，不是“未定义数”）；而 485/156/24 是
`nm -D -u`（**未定义**）里分别由 `librender_service_client` /
`librender_service_base` / 真实 `libwm` 解析的数量。两者分母不同，不能把
734 读成“ACE 缺 734 个 PipelineContext 符号”。

**候选入口 1（证据最强）：SA 10 的 IPC 边界。** ACE 的渲染客户端经
`librender_service_client`/`librender_service_base` 拿 RS 服务：

```text
$ grep -n 'RENDER_SERVICE' $OHOS_SRC/foundation/systemabilitymgr/samgr/interfaces/innerkits/samgr_proxy/include/system_ability_definition.h
36:    RENDER_SERVICE                                   = 10,
$ # $OHOS_SRC/foundation/graphic/graphic_2d/rosen/modules/render_service_base/src/platform/ohos/rs_render_service_connect_hub.cpp
137:        auto samgr = SystemAbilityManagerClient::GetInstance().GetSystemAbilityManager();
141:        auto remoteObject = samgr->GetSystemAbility(RENDER_SERVICE);
        renderService = iface_cast<RSRenderServiceProxy>(remoteObject);
        auto [conn, renderConn] = renderService->CreateConnection(token_, needRefresh);
```

本仓 P5 已经有同 SONAME 的 `libsamgr_proxy.z.so`/`libipc_single.z.so` 本地
shim，本地 SA 注册表在 `native/shims/local_sa.cpp:247` 目前是
`{180 ability_manager, 401 bundle_manager}`；加 SA 10 是机械改动。但返回值
必须满足客户端校验：`remoteObject->IsProxyObject()`、`AsObject()->
AddDeathRecipient()`，并实现 `OnRemoteRequest`。

服务端接口规模（源码枚举，`CodeUnderlyingType`）：

| 接口 | code 数 | 说明 |
|---|---:|---|
| `RSIRenderServiceInterfaceCode` | 3 | `CREATE_CONNECTION=0`, `REMOVE_CONNECTION=1`, `REGISTER_RENDER_PROCESS_CONNECTION=2` |
| `RSIClientToServiceConnectionInterfaceCode` | 162 | 服务面命令 |
| `RSIClientToRenderConnectionInterfaceCode` | 48 | 渲染面命令（含 `COMMIT_TRANSACTION=0x0`, `CREATE_NODE=0x2`, `CREATE_NODE_AND_SURFACE=0x3` …） |

代理类在镜像里实测存在（`librender_service_base.z.so` 定义）：

```text
T …RSRenderServiceProxy::CreateConnection(sptr<RSIConnectionToken> const&, bool)@@1.0
T …RSRenderServiceProxy::RemoveConnection(…)
T …RSRenderServiceProxy::RegisterRenderProcessConnection()
…RSClientToServiceConnectionProxy::*（182 个定义）
…RSClientToRenderConnectionProxy::*（64 个定义）
…RSTransactionProxy::*（31 个定义）
```

**候选入口 2：整库替换 `librender_service_client.z.so`。** 需要实现 ACE
实际 import 的 485 个符号（+ base 的 156 个），且镜像里**没有导出
`RSUIDirector` 等类的 vtable**：

```text
$ for f in $(find "$P06" -name '*.so'); do
    nm -D --defined-only "$f" | grep -q '_ZTVN4OHOS5Rosen12RSUIDirectorE' && echo "$f"; done
（无输出）
```

没有 vtable 意味着不能靠“派生 + 覆盖虚函数”拦截；只能整库同 SONAME 替换
或在 IPC 层拦。独立符号级 interposition 又会被同库内部绑定/版本脚本咬住。
这是 O2 的主要工程量来源。

**候选入口 3：EGL/GLES 边界。** `libEGL.so` 通过 `dlopen` 找
`libEGL_impl.so`/`libGLESv*_impl.so`（§13.1.3），镜像把四个名字都指到
`libdgles.z.so`。可以做同 SONAME 的 CPU 实现，但这实质是“写一个 GLES
驱动”，远大于“假 RS”。

关键精确 mangling（`nm -D -u` 原样）：

```text
_ZN4OHOS5Rosen12RSUIDirector6CreateENS_4sptrINS_13IRemoteObjectEEENSt3__h10shared_ptrINS0_11RSUIContextEEE
_ZN4OHOS5Rosen12RSInterfaces11GetInstanceEv
_ZN4OHOS5Rosen13RSSurfaceNode6CreateERKNS0_19RSSurfaceNodeConfigENS0_17RSSurfaceNodeTypeEbbNSt3__h10shared_ptrINS0_11RSUIContextEEE
_ZN4OHOS5Rosen13RSSurfaceNode24CreateNodeInRenderThreadEv
_ZN4OHOS5Rosen20RSRenderServiceProxy16CreateConnectionERKNS_4sptrINS0_18RSIConnectionTokenEEEb
```

**结论（不许猜）**：SA 10 的 IPC 拦截点是**实测存在且与现有 shim 架构一致**
的稳定客户端入口；但它只覆盖“RS 服务端”这一层，**不覆盖** (a) ACE 自己的
14 个 EGL/GL import、(b) 窗口对象 ABI（本地 `Window` 在镜像 ACE 里实测
SIGSEGV，§11.3c）、(c) 页面运行时（镜像 ACE 面向 static ArkTS/etsstdlib，
不是 D0 的 1.1 JSNApi）。因此 O2 的“拦截点”成立，但“仅靠拦截就能出真像素”
**不成立**，除非同时解决 EGL/GLES 与窗口/页面三件事。

#### 13.1.7 版本漂移量化

```text
$ readelf -d "$ace" | grep -i soname
Library soname: [libace_compatible.z.so]
$ nm -D -u "$ace" | grep -c 'NSt3__h'
780
$ nm -D -u "$ace" | grep -c 'NSt3__n1'
0
$ cat native/wm/shadow/__config_site | grep ABI_NAMESPACE
#define _LIBCPP_ABI_NAMESPACE __h
$ grep ABI_NAMESPACE /opt/command-line-tools/sdk/.../libcxx-ohos/include/c++/v1/__config_site
#define _LIBCPP_ABI_NAMESPACE __n1
$ grep software.version $OHOS_SRC/base/startup/init/services/etc/param/ohos.para
const.product.software.version=OpenHarmony 7.0.0.21
$ cat /home/frankq/Library/Huawei/Sdk/system-image/HarmonyOS-7.0.1/phone_all_x86/info.json
{ "apiVersion":"26", "abi":"x86", "version":"7.0.0.130" }
$ cat /opt/command-line-tools/sdk/default/openharmony/native/oh-uni-package.json
"apiVersion": "26", "version": "26.0.1.130"
```

| 漂移点 | 实测 | 风险 |
|---|---|---|
| libc++ ABI 命名空间 | 镜像 780 处 `std::__h`、0 处 `__n1`；仓库 shadow 也是 `__h` | **不漂移**，mangling 可对齐 |
| SONAME/符号版本 | `libace_compatible.z.so`；550 个未定义符号带 `@1.0` | 本地替换库必须把定义放进版本节点 `1.0` |
| 产品版本 | 镜像 7.0.0.130 / api 26；源码树 7.0.0.21；SDK 26.0.1.130 | 头文件/枚举/布局可能差一个构建 |
| 窗口 vtable | `SetPrivacyMode` 镜像主组 slot **108** vs 源码 **88**（D2 实测基线） | 镜像 ACE 虚调用本地 `Window` 会踩错 slot（§11.3c 已 SIGSEGV） |
| 虚表导出 | `RSUIDirector`/`RSRenderServiceClient` 等无 `_ZTV` 导出 | 不能派生拦截，只能整库替换或 IPC 拦截 |
| RS IPC 枚举 | 源码 3/162/48 个 code；镜像 7.0.0.130 的枚举值未逐项核对 | 假 RS 若按 7.0.0.21 编码，可能与镜像客户端错位；需探针按镜像反汇编核对 |

#### 13.1.8 O4 的本机模拟器环境

```text
$ file /opt/command-line-tools/emulator/Emulator
ELF 64-bit LSB pie executable, x86-64, … dynamically linked, stripped
$ /opt/command-line-tools/bin/Emulator -version
HarmonyOS Emulator :26.0.1.200
$ /opt/command-line-tools/bin/Emulator -list -details | python3 -c '…'
mate80  x86_64 6.1.0.125 api 24 … running false
phone1  x86_64 6.1.0.125 api 24 … running false
phone7  x86_64 7.0.0.130 api 26.0.1 … running false
$ ls -l /dev/kvm; id
crw-rw---- 1 root kvm 10, 232 … /dev/kvm
uid=1000(frankq) … groups=…,109(kvm),…
$ command -v hdc; /opt/command-line-tools/sdk/default/openharmony/toolchains/hdc -v
/opt/command-line-tools/sdk/default/openharmony/toolchains/hdc
Ver: 3.2.0f
```

CLI 支持无窗口与截图（`-help` 实测）：

```text
Emulator [-start <name> [-instancePath <path> -imageRoot <path> -bootMode <mode>
          -noWindow -streamOutput]]
         [-instance <name> [-screenshot [-screenshotPath <path> -screenid <id>] …]]
         [-stop <name>] [-list [-details]] [-version]
```

构成：`~/.Huawei/Emulator/deployed/phone7/` 是 qcow2 覆盖层（`system.img.qcow2`、
`vendor.img.qcow2`、`userdata.img.qcow2` 等），另有实例描述 `config.ini`
（`os.osVersion=HarmonyOS 7.0.0(26.0.1)`、`os.apiVersion=26.0.1`、
`os.softwareVersion=7.0.0.130`、`hw.cpu.arch=x86_64`）与
`hardware-qemu.ini`（`hmVersion=7.0.0.130`、`hw.ramSize=4096`）。base image
在 `~/Library/Huawei/Sdk/system-image/HarmonyOS-7.0.1/phone_all_x86/`
（`system.img` 3.5G ext2 等，`docs/RUNTIME-FROM-IMAGE.md` §3）。

注意：**实例目录里没有 `phone7.ini`**；同名文件在上一级
`~/.Huawei/Emulator/deployed/phone7.ini`，内容是两行：`hvd.ini.encoding=UTF-8`
与 `path=/home/frankq/.Huawei/Emulator/deployed/phone7`。
`isRunning=false` 取自 `-list -details` 的 JSON 字段（上面精简输出里写作
`running false`；原始键名是 `isRunning`），不是来自实例目录里的 ini。

**能否起来（2026-12-24 已验证：窗口 + llvmpipe 可以，headless 不行；见 §13.6）**：

- 工具本身在 WSL2 可运行（`-version`/`-list`/`-help` 均 exit 0）。
- CPU 虚拟化可用：`/dev/kvm` 存在，用户在 `kvm` 组。
- 显示：WSLg `DISPLAY=:0`、`WAYLAND_DISPLAY=wayland-0`。窗口路径实测可启动
  （`./start.sh`，guest 约 60 s 打印 `Guest OS Boot Completed`）；`-noWindow`
  路径实测**失败**（surfaceless EGL 选不到 config，guest foundation 崩溃 +
  kernel panic，详见 §13.6 与 `tools/emulator/evidence/environment/`）。
- GPU 路径：host 无系统 Vulkan ICD（`/usr/share/vulkan/icd.d` 等目录不存在），
  但 `/opt/android-sdk/emulator/lib64/` 下有 3 个 `*_icd.json`（vulkan/ 2 个 +
  gles_angle/ 1 个；见 §13.1.3 的更正）；关键不是 ICD 有无，而是镜像里的 musl
  进程加载不了 host
  的 glibc GL（同 §13.1.3）。可行路径是让 host GL 走 Mesa 软件光栅：
  `LIBGL_ALWAYS_SOFTWARE=1 MESA_LOADER_DRIVER_OVERRIDE=llvmpipe
  GALLIUM_DRIVER=llvmpipe`，emulator 的 express-gpu 以 llvmpipe 初始化后，
  guest 的 `libdgles` 经 `/dev/teleport_express` 可达。
- 已按“实例副本优先”跑过完整一轮（原实例未改动），结果、证据与 sha 见 §13.6。

与 myapksim 目标的关系：O4 是**换环境真跑**——真实 HarmonyOS 7.0.0.130
完整栈在模拟器里跑真实 HAP，能给出真像素/真 UITree；但它不是 hapsim 进程内
的 ACE，sim 保留的仍是装配/静态/校验面。差距：无 hapsim 的 sink/事件契约、
无确定性回放保证、依赖外部模拟器与 hdc；反过来它能当“真值/像素 oracle”。

### 13.2 选项矩阵

统一口径：所有估时为**单人、含测试/文档、区间而非承诺**；工程量基准引用
§11.5（A = 9–18+ 周）与 §12.2（B = 14.5–23 人日）。

| # | 路线 | 依赖闭包/体积 | 本机能否跑（证据） | 工程量 | 硬门禁/p06 | fail-closed | 退路 |
|---|---|---|---:|---|---|---|---|
| O1 | 全真实：p06 + 真 render_service + 软件 GPU | ACE 全镜像闭包 440 文件/284.5 MB（p06 已有 388 实体文件/271.28 MiB（387 `.so` + musl loader））+ RS 222 文件/97.9 MB + 服务/合成 | **不可行**：无可达的软件 GLES（host 软 ICD 在 `/opt/android-sdk`，但镜像 musl 进程加载不了 host glibc GL；dgles 只连 teleport）；p06 无 RS 服务 | 12–24 周（且须先有可用的软件 GLES） | 破坏（p06 硬依赖） | 弱 | O2/O4 |
| O2 | 真 ACE + 假 RS（本地渲染面） | ACE 全镜像闭包 440 文件/284.5 MB（p06 已有 388 实体文件/271.28 MiB（387 `.so` + musl loader））+ 真 libwm 闭包 268 条目（216 实体 + 52 链接别名）/126.1 MB（与 §10.2 同一批文件；§10.2 的 111.7 MiB 本批未复现）或窗口头对齐；**仍缺 GLES** | **未证**：SA10 拦截点实测存在；EGL 14 个 import 未解；窗口 ABI 已 SIGSEGV | 15–30+ 周 | 破坏（p06 硬依赖） | 中（我方假 RS 可类型化；ACE 侧静默 null/崩溃） | O4/O5 |
| O3 | 真 ACE + 本地 WMS + 真 RS | O2 + WMS（镜像缺，须自建）+ composer/GPU | **不可行**：WMS 全分区缺失 + 无可达软件 GLES | 30–60+ 周 | 破坏（p06 硬依赖） | 弱 | O2/O4 |
| O4 | 换环境：本机模拟器跑真实 HAP | 产品零新增；用已装 emulator + images + hdc | **已验证（2026-12-24）**：窗口 + llvmpipe 启动 ~60 s，安装/启动/截图/UITree 全通；headless 路径失败（§13.6） | 0.5–1 周（验证） | 不破坏（产品不变） | N/A（外部 oracle） | O5/O2 |
| O5 | 真机录制 + 本机确定性回放 | 录制 fixture（体积待测）；回放复用 `native/framesink` | 回放可行（p06 spike 已证）；录制依赖 O4 | 3–6 周 | 保持（主 sysroot；无 p06 运行时依赖） | 强（确定性 + 类型化） | O4/O2 |

#### O1 全真实（p06 + 真 render_service + 软件 GPU）

- **依赖闭包**：ACE 全镜像闭包 440 文件/284.5 MB（=271.3 MiB；p06 已有 387
  个 `.so` 常规文件/269.97 MiB）；render_service 的 NEEDED 闭包 222
  文件/97.9 MB（=93.4 MiB，与 p06 有重叠）；再加 `/system/bin/render_service`、
  `librender_service.z.so`、`libcomposer.z.so`、`libdisplay_composer_hdi_impl_1.5`、
  `libvsync`、`libcreate_pixelmap_surface`。总量会超过 350 MiB，且需要把
  p06/镜像服务变成硬依赖。
- **“软件 GPU”证据**：镜像没有 SwiftShader/lavapipe/llvmpipe；唯一 GLES 实现
  `libdgles.z.so` 只连 `/dev/teleport_express`；Vulkan ICD 只有
  `libzvulkan.z.so`（Null Vulkan Driver/express）。host Mesa 是 glibc
  用户态，不能注入 musl OHOS 进程。**要“软件 GPU”，等于新写一个
  EGL/GLES 后端**——这本身就是 O2/独立工程，不是 O1 的免费项。
- **本机**：不可行（无可达软件 GLES；且 p06 缺 RS 服务端）。
- **工程量**：在“已有一个软件 GLES”前提下 ≥12–24 周（§11.5 的 A 9–18 周
  + 服务/合成/HDI 3–6 周）；现实是**没有该前提**，所以标记为“阻塞，不可估”。
- **门禁/口径**：必须让 P3/P5-D0/D1 接受 p06，破坏“硬门禁只在主 sysroot”；
  `appStarted=false` 仍不变。
- **fail-closed**：弱。`UIContent::Create` 静默 null、缺符号是加载期错误、
  缺 RS 直接 SIGSEGV（§11.3）。
- **退路**：O2 或 O4。
- **owner 能看懂的代价**：本机落不了地；没有“多少周”的诚实数字；验收能
  看到真 ACE 像素，但前提是先有软件 GPU 与完整服务闭包。

#### O2 真 ACE + 本地渲染面（“真 ArkUI 代码、假 RS”）

- **拦截点证据**：SA 10（`RENDER_SERVICE=10`）→ `GetSystemAbility(10)` →
  `iface_cast<RSRenderServiceProxy>` → `CreateConnection` → 两个连接
  （3 + 162 + 48 个 IPC code）。本地 samgr shim 已有 180/401，加 10 是机械
  改动；但本地对象要伪装 proxy（`IsProxyObject`/`AddDeathRecipient`）并实现
  `OnRemoteRequest`。**没有导出 vtable**（§13.1.6），所以不能派生拦截，只能
  走 IPC 或整库替换。
- **实测缺什么**：
  1. **GLES**：ACE 直接 import 14 个 EGL/GL 符号；`libEGL.so` dlopen
     `libEGL_impl.so`，p06 没有该实现，镜像唯一实现是 teleport-only 的
     `libdgles`。假 RS 不会消掉这条依赖，**未证明**有绕开 EGL 的首帧路径。
  2. **窗口**：D2 本地 `Window` 传给镜像 ACE 已实测 SIGSEGV（slot 108 vs 88）；
     要么加载真实 `libwm`（closure 的 268 条 = 216 个实体文件 + 52 个符号
     链接别名；实体 126,077,512 B = 120.2369 MiB（合计 126,079,465 B =
     120.24 MiB = 126.1 MB），工具对链接计目标字符串长度共 1,953 B；216 是
     实体数、268 是实体+链接别名，与 §10.2 是同一批文件；§10.2 的
     111.7 MiB 本批未复现，保留在 §10.2、本批不回归），要么把窗口头固定到
     7.0.0.130 并扩本地库到 ACE 需要的 24 个符号。
  3. **页面运行时**：镜像 ACE 面向 static ArkTS/etsstdlib，与 D0 的 1.1
     JSNApi + 手写 facade 不是一条链；要用真实页面还得先解决页面输入。
- **本机**：未证。拦截点存在，但上述三项都未打通。
- **工程量**：15–30+ 周。依据：§11.5 的 A 9–18 周（窗口/Context/RS/VM）
  + 假 RS 服务端 4–8 周（3/162/48 code 的子集与 parcel 逐字节对齐）
  + 窗口头对齐/扩本地 libwm 2–4 周；EGL 若必须自写再 +4–8 周。
- **门禁/口径**：p06 变成硬依赖，违反当前口径；需要 owner 明确改口径。
- **fail-closed**：我方假 RS 可以对未实现 code 返回受控负 errno；但 ACE 侧
  仍有“`Create` 静默 null / 缺符号 / 构造器崩溃”三种失败形态，整体只能是
  “中”。
- **退路**：O4/O5；若 owner 不接受 p06，则 O2 不可选。
- **owner 能看懂的代价**：本机目前落不了地；15–30+ 周；验收**可能**看到
  真 ACE 布局像素，但 GLES/窗口/页面三处仍是桩或未解；失败故事不如 D0–D2。

#### O3 真 ACE + 本地 WMS + 真 RS

- **依赖闭包**：O2 的全部 + 真实 WMS + 真实 render_service + composer HDI
  + GPU。
- **实测缺什么**：`libwms.z.so` 在三张镜像分区全部不存在（§13.1.1）；镜像
  只有 `wms.para` 参数；真实 RS 需要 composer/HDI/GPU（§13.1.2/13.1.3），
  本机 GPU 证据为负。**两个硬阻塞**：WMS 缺失 + GPU 缺失。
- **本机**：不可行（不是“未证”，是“缺件 + 无 GPU”）。
- **工程量**：30–60+ 周（自建 WMS 兼容 7.0.0.130 窗口 ABI 是未知量；再加
  O2 的全部）。
- **门禁/口径**：破坏（p06 硬依赖）；且 WMS 是新服务面。
- **fail-closed**：弱（同 O1/O2 的 ACE 侧）。
- **退路**：O2/O4。
- **owner 能看懂的代价**：本机落不了地；30–60+ 周；验收理论上是“全真”，
  但两个缺件都不是本仓能短期补的。

#### O4 换环境真跑（本机 HarmonyOS 模拟器）

- **依赖闭包**：产品零新增；使用已安装的 emulator 26.0.1.200 + phone7
  images（7.0.0.130/api 26/x86_64）+ hdc 3.2.0f。
- **真实组件**：完整 HarmonyOS 栈由模拟器提供（ACE/render_service/WMS/
  composer/GPU 全部在 guest 内），不需要 p06，也不需要本仓实现任何图形件。
- **本机能否跑（2026-12-24 已验证，§13.6）**：工具可运行、`/dev/kvm` 可用、
  CLI 支持 `-noWindow`/`-streamOutput`/`-screenshot`。**窗口 + 强制 Mesa
  llvmpipe 可跑，headless（`-noWindow`）不可行**；host 无系统级 Vulkan ICD
  （`/usr/share/vulkan/icd.d` 等不存在），`/opt/android-sdk` 有软件 ICD，但
  镜像 musl 进程加载不了 host glibc 的 GL；无 `/dev/dri`。guest GPU 经
  emulator 的 express-gpu 透传。可行/阻塞点见 §13.1.3 与 §13.1.8。
- **工程量**：验证已完成并在 0.5–1 周内；若迁移到 Windows/macOS DevEco
  另估。
- **门禁/口径**：不影响产品门禁；`appStarted=false` 与 D0–D2 契约不变。
- **fail-closed**：N/A（外部环境）；对 hapsim 是“只读 oracle”。
- **退路**：O5（把 O4 的产物固化成 fixture）/ O2。
- **owner 能看懂的代价**：本机已验证能起（窗口 + llvmpipe；headless 不行）；
  没有桩（跑的是真系统）；验收能看到真 HAP 的真像素与真 UITree，但**不是
  hapsim 产出的**——它是另一套环境。

#### O5 真机录制 + 本机确定性回放（证据支持的补充路线）

- **依据**：`spikes/p06/` 已用镜像 `RSRecordCmdUtils` + CPU Skia 拿到离屏
  首帧（`spikes/p06/README.md`；`first-frame.sh`）；emulator CLI 有
  `-streamOutput`（导出帧到共享内存）。两者组合可以把“真实 ACE 的一次
  渲染”录成 fixture，再在 hapsim 里确定性回放。
- **依赖闭包**：录制产物（大小待测，预计 MB 级）；回放复用现有
  `native/framesink`，**运行时不依赖 p06**；若回放改用 p06 Skia，则重新
  引入 p06，不建议。
- **本机能否跑**：回放可行（p06 spike 已证 CPU 路径）；录制依赖 O4 启动。
- **工程量**：3–6 周（录制管线 1–2 周、命令流/像素 fixture 格式 1–2 周、
  回放与类型化失败 1–2 周）。
- **门禁/口径**：保持主 sysroot；fixture 作为测试资产入库（需 owner 认可
  provenance/许可/确定性）；`appStarted=false` 不变。
- **fail-closed**：强（fixture 校验 + 现有 sink 的类型化失败）。
- **退路**：O4（直接看）/ O2。
- **owner 能看懂的代价**：本机可落地（录制需 O4）；3–6 周；不是桩（录制时
  是真 ACE）；验收能看到**真 ACE 布局/像素的确定性回放**，但“真”发生在
  录制时，不是 hapsim 运行时。

### 13.3 推荐排序与 owner 拍板

按派发口径排序：**保持硬门禁在主 sysroot > 不新增 p06 硬依赖 >
fail-closed 优先 > 偏差可文档化 > 工程量**。

1. **O4（首选，若 owner 接受“外部环境出真像素”）**——唯一不碰产品门禁、
   不引入 p06、工程量最小（0.5–1 周验证）且能给出真 ACE 像素/UITree 的路
   线；缺点是“真”不在 hapsim 进程内。host GPU 路径已在 2026-12-24 验证
   （窗口 + llvmpipe；headless 失败），见 §13.6。
2. **O5（次选，若 owner 要“真 ACE 证据 + hapsim 确定性”）**——录制一次
   真 ACE，回放留在主 sysroot；门禁与 fail-closed 都最好，工程量 3–6 周；
   缺点同样是“真”发生在录制时，且 fixture 的 provenance/许可需要 owner 定。
3. **O2（唯一进程内真 ACE 路线，但违反当前口径）**——SA 10 拦截点实测存在，
   但 p06 硬依赖 + EGL/GLES 未解 + 窗口 ABI 已崩 + 页面运行时未通；
   15–30+ 周且失败面大。只有 owner 明确愿意改“p06 不入硬门禁”的口径才考虑。
4. **O1（不可行）**——无可达的软件 GLES（见 §13.1.3）；p06 还缺 RS 服务端。
   比 O2 更差。
5. **O3（不可行）**——O1 + WMS 缺失；两个硬阻塞。

**需要 owner 拍板的核心问题（4 条）**：

1. **“真实 ACE 渲染路径”必须在 hapsim 进程内执行，还是允许“真实
   HarmonyOS 模拟器产出的真像素/真 UITree + hapsim 保留装配/静态/校验面”？**
   这决定 O2/O1/O3 与 O4/O5 的取舍。
2. 若必须在进程内：是否接受 **p06 成为硬依赖**（破坏“硬门禁只在主
   sysroot”），并接受 ACE 侧的**非 fail-closed** 失败形态（静默 null/
   崩溃）？是否愿意为 **GLES/EGL 软件后端** 或真实 GPU 单独立项？
3. 若接受 O4/O5：**模拟器录制的 provenance/许可/确定性**要求是什么？
   （是否需要固定 emulator 版本、image sha、录制脚本与 fixture sha 入库？）
4. 若走 O4：**参考环境**是 Ubuntu/WSL2 的无窗口 emulator（`-noWindow
   -streamOutput`），还是必须 Windows/macOS DevEco（GPU 支持更确定）？

### 13.4 复现命令（只读，产物仅 /tmp）

```bash
cd hapsim
MAIN=.work/sysroot; P06=.work/sysroot-p06; IMG=$HOME/.Huawei/Emulator/deployed/phone7

# 1) libwms 全分区 + D2 libwm 自建
find "$MAIN" "$P06" -name 'libwms*.so'
python3 -I tools/image/extract_sysroot.py index --images "$IMG" --grep 'libwms'
sha256sum native/shims/out/x86_64/libwm.z.so "$P06/system/lib64/libwm.z.so"
readelf -p .comment native/shims/out/x86_64/libwm.z.so | grep -E 'clang|LLD'

# 2) render_service 形态（p06 无 bin，抽到 /tmp）
mkdir -p /tmp/p5d4/img
python3 -I tools/image/extract_sysroot.py extract --images "$IMG" --out /tmp/p5d4/img \
  --include /system/bin/render_service --include /system/lib64/librender_service.z.so \
  --include /system/lib64/libcomposer.z.so --include /system/lib64/libEGL.so \
  --include /system/lib64/libGLESv3.so --include /system/lib64/libdgles.z.so \
  --include /system/lib64/libzvulkan.z.so --include /system/lib64/libvulkan.so
file /tmp/p5d4/img/system/bin/render_service
readelf -d /tmp/p5d4/img/system/bin/render_service | grep NEEDED
python3 -I tools/image/extract_sysroot.py closure --images "$IMG" --root /system/bin/render_service | tail -1

# 3) 本机 GPU 与 musl 加载能力
ls -l /dev/dri /dev/kgsl* /dev/nvidia* /dev/dxg
find /opt -name '*_icd.json' 2>/dev/null
command -v vulkaninfo eglinfo glxinfo
ls /usr/lib/x86_64-linux-gnu/dri/ | grep -E 'swrast|d3d12'

# 3b) 用镜像同款 musl loader 试加载 host GL/Vulkan（复现 §13.1.3 的更正）
SYSROOT=$PWD/.work/sysroot
cat > /tmp/p5d4/musl_probe.c <<'EOF'
#include <dlfcn.h>
#include <stdio.h>
int main(int argc, char **argv) {
  for (int i = 1; i < argc; i++) {
    void *h = dlopen(argv[i], RTLD_NOW);
    if (h) { printf("LOADED %s\n", argv[i]); }
    else   { printf("FAIL %s: %s\n", argv[i], dlerror()); }
  }
  return 0;
}
EOF
CC=/opt/command-line-tools/sdk/default/openharmony/native/llvm/bin/x86_64-unknown-linux-ohos-clang
$CC -O2 -Wall -Wl,--dynamic-linker=$SYSROOT/system/lib/ld-musl-x86_64.so.1 \
  /tmp/p5d4/musl_probe.c -o /tmp/p5d4/musl_probe -ldl
V=/opt/android-sdk/emulator/lib64/vulkan; L=/usr/lib/x86_64-linux-gnu
LD_LIBRARY_PATH=$SYSROOT/system/lib:$SYSROOT/system/lib64:$V:$L /tmp/p5d4/musl_probe \
  $V/libvulkan.so.1 $L/libEGL.so.1 $L/libGL.so.1 \
  $V/libvk_swiftshader.so $V/libvulkan_lvp.so
# 期望：libvulkan.so.1 LOADED；其余 FAIL（__vfprintf_chk / initial-exec TLS /
# __mbrlen / __isnan）。这就是“镜像 musl 进程加载不了 host glibc GL”。

# 4) p06 图形闭包
find "$P06" -name '*.so' | wc -l
find "$P06" -name '*.so' -printf '%s\n' | awk '{s+=$1} END{printf "%d %.2f MiB\n",s,s/1048576}'
for n in libEGL.so libGLESv3.so libvulkan.so libdgles.z.so libzvulkan.z.so \
         libcomposer.z.so librender_service.z.so; do
  printf '%-26s ' "$n"; find "$P06" -name "$n" -print -quit | grep -q . && echo present || echo MISSING; done

# 5) ACE 补集
ace=$P06/system/lib64/platformsdk/libace_compatible.z.so
readelf -d "$ace" | grep -c NEEDED
for lib in $(readelf -d "$ace" | sed -n 's/.*NEEDED.*\[\(.*\)\]/\1/p'); do
  test -e "$MAIN/system/lib64/$lib" || test -e "$MAIN/system/lib64/platformsdk/$lib" ||
  test -e "$MAIN/system/lib64/chipset-pub-sdk/$lib" || test -e "$MAIN/system/lib64/chipset-sdk-sp/$lib" ||
  echo "$lib"; done | wc -l
python3 -I tools/image/extract_sysroot.py closure --images "$IMG" --root "$ace" | tail -1

# 6) 拦截点符号
nm -D -u "$ace" | wc -l
nm -D -u "$ace" | awk '{print $NF}' | grep -E 'RSUIDirector6Create|RSInterfaces11GetInstance'
nm -D -u "$ace" | awk '{print $NF}' | grep -iE '^egl|^gl[A-Z]' | sort
nm -D --defined-only "$P06/system/lib64/librender_service_base.z.so" | c++filt \
  | grep -E 'RSRenderServiceProxy|RSClientToRenderConnectionProxy|RSClientToServiceConnectionProxy' | head
grep -n 'RENDER_SERVICE' $OHOS_SRC/foundation/systemabilitymgr/samgr/interfaces/innerkits/samgr_proxy/include/system_ability_definition.h
grep -n 'GetSystemAbility(RENDER_SERVICE)' $OHOS_SRC/foundation/graphic/graphic_2d/rosen/modules/render_service_base/src/platform/ohos/rs_render_service_connect_hub.cpp

# 7) 版本漂移
nm -D -u "$ace" | grep -c 'NSt3__h'; nm -D -u "$ace" | grep -c 'NSt3__n1'
readelf -d "$ace" | grep -i soname; nm -D -u "$ace" | grep -c '@1.0'
cat native/wm/shadow/__config_site | grep ABI_NAMESPACE

# 8) 模拟器（O4 批次已实际启动；以下命令由 tools/emulator/*.sh 封装）
file /opt/command-line-tools/emulator/Emulator
/opt/command-line-tools/bin/Emulator -version
/opt/command-line-tools/bin/Emulator -list -details
ls -l /dev/kvm; id
/opt/command-line-tools/sdk/default/openharmony/toolchains/hdc -v
cd tools/emulator
./start.sh                       # 窗口 + llvmpipe，约 60 s 起来
./install.sh app/dist/entry-default-signed.hap
./launch.sh
./collect.sh --out /tmp/o4/final-initial --state initial
./click.sh o4_button             # 用 UITree bounds 的中心点击，不写死坐标
./collect.sh --out /tmp/o4/final-clicked --state clicked
./stop.sh
# 完整结果、sha 与失败对照见 §13.6；脚本均 set -euo pipefail、无静默回退、
# 不会被 run-all 门禁调用。
```

### 13.5 边界（本次不做什么）

- 本节 13.1–13.4 的**可行性批次（2026-12-23）**不启动模拟器 VM，模拟器结论
  当时标注“未验证”。**O4 验证批次（2026-12-24）**已在“实例副本优先”的前提下
  实际启动、安装、点击、截图、停 VM，结果见 §13.6；不改动用户原实例。
- 不改产品代码/门禁/依赖/契约，不改 DESIGN；不安装系统包，不构建任何
  native 产物入库。
- 不在没有 GPU 证据时声称 O1/O3 可行（§13.1.3 是负证据）。
- 不冻结任何 D4 契约；本节的“推荐”只是排序与拍板问题，不是裁决。
- `appStarted=false`、D0–D2 契约、`run-all` 的 `203 = 181 + 22` 均不变。

### 13.6 O4 验证结果（2026-12-24）

**结论**：O4 在本机（WSL2 + KVM + WSLg）**真跑成功**。真实 HarmonyOS
7.0.0.130/API 26 x86_64 模拟器里安装并启动了本次构建的真实 ArkTS HAP，
应用真实渲染出窗口，`snapshot_display` 抓到 1256×2760 PNG，`uitest
dumpLayout` 抓到真实 UITree，点击按钮后计数/按钮/末次动作三处文本都改变，
hilog 有应用自己的 `HAPSIM-O4-*` 行。**headless（`-noWindow`）在本机不可行**，
可行路径是窗口 + 强制 Mesa llvmpipe。`appStarted=false`、D0/D1/D2 契约与
`run-all` 的 `203 = 181 + 22` 均未改动。

**环境与版本**（完整清单与 sha 见 `tools/emulator/evidence/environment/`）：

```text
host        WSL2 Linux 6.6.87.2, 20 CPU/15 GiB, /dev/kvm + kvm 组,
            WSLg DISPLAY=:0 / WAYLAND_DISPLAY=wayland-0, 无 /dev/dri
emulator    HarmonyOS Emulator 26.0.1.200
            /opt/command-line-tools/emulator/Emulator
            sha256 ab78e1f7…99dc750, 137,816,248 B
instance    phone7, HarmonyOS 7.0.0(26.0.1), software 7.0.0.130,
            api 26.0.1, x86_64, 4 vCPU / 4 GiB / 1256×2760
base image  ~/Library/Huawei/Sdk/system-image/HarmonyOS-7.0.1/phone_all_x86/
            system.img 3,670,016,000 B sha256 93188e74…81b363
            vendor.img 209,715,200 B sha256 af77c45b…018e64
            sys_prod.img 838,860,800 B sha256 5be1f092…ed53ab
            ramdisk.img 2,756,294 B sha256 5fde3e04…c705057
            bzImage 10,248,256 B sha256 afc278b6…14ceb3
guest       Linux 5.10.210 #1 SMP x86_64 Toybox
            product emulator 7.0.0.130(SP8DEVC00E999R4P11)
            UDID 454D5504…00000000
hdc         Ver 3.2.0f, target 127.0.0.1:5555 (exactly one)
toolchain   hvigorw 6.26.22, ohpm 26.0.1.220, bundled node v24.14.1,
            SDK 26.0.1.130 (API 26 Release)
signing     OpenHarmony.p12 (debug), OpenHarmonyProfileDebug.pem,
            hap-sign-tool.jar; debug profile pins the guest UDID
```

**跑法**：实例先复制到 `/tmp/o4/deployed/phone7` 并把 `config.ini` 的
`instancePath` 指向副本；原实例
`~/.Huawei/Emulator/deployed/phone7` 的 qcow2/config sha 在运行前记录
（`evidence/environment/hashes.txt`），未被改动。

```bash
cd tools/emulator
./start.sh                      # 默认 LIBGL_ALWAYS_SOFTWARE=1
                                # MESA_LOADER_DRIVER_OVERRIDE=llvmpipe
                                # GALLIUM_DRIVER=llvmpipe
./install.sh app/dist/entry-default-signed.hap
./launch.sh
./collect.sh --out /tmp/o4/final-initial --state initial
./click.sh o4_button
./collect.sh --out /tmp/o4/final-clicked --state clicked
./stop.sh
```

**时间**（墙钟）：Emulator.log 首行 `2026-12-24 00:33:07.045` → `Guest OS
Boot Completed` `2026-12-24 00:34:05.922` = **58.9 s**（`start.sh` 以 2 s 轮询
报 `boot_seconds=60`）。VM 起来后一次完整 cycle（force-stop → launch →
initial collect → click → clicked collect）实测 **11.4 s**；其中 launch 后
UI 就绪约 2 s、click 后等待 2 s。安装本 HAP 本身约 1 s 级。`stop.sh`
实测 **1.0 s** 干净停机（`Emulator -stop rc=0`，之后 `hdc list targets`
为 `[Empty]`）。

**GPU 路径证据**（guest `Log/qemu.log`）：

```text
egl_window_linux.c(egl_init:226)  EGL initialized with provided display: 1.5
express_gpu_render.c(static_value_prepare:648)  gl vendor:Mesa
express_gpu_render.c(static_value_prepare:675)
  gl version:OpenGL ES 3.0 (4.5 (Core Profile) Mesa 23.2.1-1ubuntu3.1~22.04.4)
express_gpu_render.c(static_value_prepare:685)
  gl renderer:llvmpipe (LLVM 15.0.7, 256 bits)
```

guest `libdgles` 经 emulator 的 express-gpu（`/dev/teleport_express`）到达
host 的 llvmpipe。host 的 Vulkan ICD 情况与 musl 加载失败见 §13.1.3 的更正；
那些 ICD 存在与否不是本路径的阻塞点，软件 GLES 才是。

**产物与 sha**（入库：`tools/emulator/evidence/`）：

```text
app/dist/entry-default-signed.hap   61,828 B
  sha256 165b2d33a86d21c495d9fc7ae70e087f01440ac5f91fb9ea5afc5732018d282c
app/dist/entry-default-unsigned.hap 24,910 B（构建中间物）
app/dist/build.log                  构建日志
app/                                真实 ArkTS 源码 + build.sh（可重建）
har 依赖                            无（oh-package.json5 无 dependencies）

evidence/initial/                  初始态（count=0）
  uitree.json          5,740 B  sha256 0d735d57…27061cd
  uitree-canon.txt              sha256 9965c156…0e131782
  screenshot.png     153,621 B  sha256 7896c524…90d91f5
  hilog.txt                     sha256 66d5ef6b…1dad785
  pixel-check.txt               sha256 f5d0a15c…c6c60a1
  pixel-diff-run1-vs-run2.txt / pixel-diff-run1-vs-run3.txt
evidence/clicked/                  点击后（count=1）
  uitree.json          5,742 B  sha256 8d26e5e7…18e5ff4
  uitree-canon.txt              sha256 93b99141…c0e22d
  screenshot.png     152,468 B  sha256 64104b77…13bc7d31
  hilog.txt                     sha256 bba7b240…34d48a1
  pixel-check.txt               sha256 f5d0a15c…c6c60a1
evidence/environment/              versions / hashes / boot-success /
                                   headless-failure / d3d12-failure /
                                   successful-run/{Emulator,qemu,start}.log
```

UITree 关键内容（`--canon` 的稳定投影 `id|type|text`）：

```text
初始：o4_count|Text|HAPSIM-O4-COUNT: 0
      o4_button|Button|TAP ME (0)
      o4_last|Text|HAPSIM-O4-LAST: none
点击：o4_count|Text|HAPSIM-O4-COUNT: 1
      o4_button|Button|TAP ME (1)
      o4_last|Text|HAPSIM-O4-LAST: tap-1
```

hilog 片段（应用 DOMAIN 0xF001 TAG HAPSIM_O4）：`HAPSIM-O4-ABILITY-CREATE`、
`WINDOW-STAGE-CREATE`、`CONTENT-LOADED pages/Index`、`HAPSIM-O4-TAP count=1`。

**复现性**：跑了 3 轮（run1/run2/run3；run3 由本批脚本重新 force-stop +
relaunch + `click.sh` 驱动）。三轮的 `uitree-canon.txt` **逐字节相同**
（初始 `9965c156…`、点击 `93b99141…`）。**原始 `uitree.json` 不能按字节比**：
`hostWindowId`/`hashcode`/`hierarchy` 每次启动递增（如 ROOT28 → ROOT29），
其余字段一致；所以断言落在 `id|type|text` 投影上。截图比较用纯 Python
PNG 解码器：排除状态栏时钟区域后，三轮同态截图 **0 像素差**（容差 2）；
整图差异只剩时钟 bbox，run1-vs-run2 为 `171,49-230,89`，run1-vs-run3 为
`201,49-230,88`（分钟位变化），方法与输出在 `pixel-diff-*.txt`。像素断言
还确认色块采样 `#FF3366`、背景 `#F2F4F8`（容差 2）。

**失败对照（同一台机，为什么不是别的路）**：

```text
headless -noWindow   rc=5, 120 s 内无 Boot Completed。
  qemu.log: no GBM device available; surfaceless EGL initialized: 1.5;
            Failed to choose EGL config: 0x3000
  kernel.log: foundation 崩 → sysrq → Kernel panic
  另一次变体 Emulator CLI 自身 Segfault（core dumped）。
  → evidence/environment/headless-failure.txt, /tmp/o4/headless-evidence/
默认 D3D12（不强制 llvmpipe）
  qemu.log: gl renderer:D3D12 (Intel UHD Graphics 770);
            eglCreateContext failed: EGL_BAD_MATCH（反复）
  kernel.log: foundation 崩 → sysrq → Kernel panic
  → evidence/environment/d3d12-failure.txt, /tmp/o4/phone7/Log.d3d12/
release 签名 HAP
  hdc install 拒绝：“Release bundle cannot be installed”，code 9568402。
  → 改用 debug 构建 + debug profile（device-ids 钉 guest UDID）。
host 软件 Vulkan/GL（musl 进程）
  libvulkan.so.1 LOADED；libEGL.so.1/libGL.so.1/libvk_swiftshader.so/
  libvulkan_lvp.so 均因 glibc 符号/TLS 失败（§13.1.3）。
```

**边界与不做**：本批只验证，不改产品代码、门禁、契约或 DESIGN；不装系统包；
脚本不被 `run-all` 调用；失败一律显式 rc，无静默回退。角色分工、未来
“hapsim 调 emulator”的最小接口草案、安全/许可/来源与 fixture 政策见
`docs/O4-EMULATOR.md`。
