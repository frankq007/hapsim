# 用模拟器镜像的 so 作为 hapsim 运行时

> 状态：P0 + P0.5 已验证；P0.6 离屏 ArkUI 首帧已验证；P3 bootstrap
> 自检通过；P4 的 `main_module`/`main_function` 入口调用已验证（2026-12-22）
> 结论：**可以。** 不需要 DevEco 预览器，直接使用 HarmonyOS 7.0.1
> 模拟器镜像里的 x86_64 运行时，就能在普通 Linux/WSL2 内核上创建 ArkTS VM
> 并执行 `.abc`。

## 1. 为什么换掉预览器

原设计（`DESIGN.md` §7.3 方案 1/2）计划复用 `ide/tools/previewer` 与
`ability_simulator`。问题是：

- previewer 只是一套“页面预览”语义，Want/生命周期/SA 都要另补；
- previewer 的宿主产物不是设备同款运行时，行为差异需要长期对齐；
- 想升级 HarmonyOS 版本，要重新构建整个 OpenHarmony 宿主。

模拟器镜像本身已经包含**与真机同源的 x86_64 用户态**：
`libark_jsruntime.so`、ArkUI、AbilityRuntime、字体、资源、系统 abc 全在里面。
复用镜像 = 运行时与目标设备一致，hap 只需要“拉起一个应用进程”的薄层。

## 2. 镜像事实（phone7 / HarmonyOS 7.0.0.130）

`~/.Huawei/Emulator/deployed/phone7/` 里是 qcow2 覆盖层；
`hardware-qemu.ini` 指向真正的 base image：

```
disk.systemPartition.initPath=/home/frankq/Library/Huawei/Sdk/system-image/HarmonyOS-7.0.1/phone_all_x86/system.img
disk.vendorPartition.initPath=.../vendor.img
```

| 文件 | 内容 | 挂载点 |
|---|---|---|
| `system.img` (3.5G, ext2) | 完整 `/`，含 `/system` | `/` |
| `vendor.img` (201M, ext2) | 厂商库/固件 | `/vendor` |
| `sys_prod.img` (801M, ext2) | 产品定制 | `/sys_prod` |
| `ramdisk.img` (gzip cpio) | 早期 init、musl 命名空间配置 | `/`（boot） |

关键事实：

- `hw.cpu.arch=x86_64`，`info.json`：`apiVersion=26`、`abi=x86`；
- `/system/lib/ld-musl-x86_64.so.1`：musl 1.2.6 静态 PIE loader；
- `/system/lib64/libc.so -> ../lib/ld-musl-x86_64.so.1`；
- 全部库是 **OHOS musl x86_64**，与宿主 glibc 不兼容，但与
  OHOS SDK 自带的 `x86_64-linux-ohos` 工具链兼容；
- 应用侧 VM 是 `/system/lib64/platformsdk/libark_jsruntime.so`（12.5 MB），
  导出 `panda::JSNApi`；`/system/lib64/libarkruntime.so` 是内部 AOT/编译侧库，
  直接 `dlopen` 会崩，不需要它。

**版本与完整性以 [`spikes/p0/runtime-manifest.json`](../spikes/p0/runtime-manifest.json)
为唯一源**：它固定 `os=7.0.0.130`、`api=26`、三张 image 的 SHA-256、
loader 与 `libark_jsruntime.so` 的 SHA-256，以及 `etsstdlib.abc` 的格式结论。
`spikes/p0/env.sh` 在每次运行前校验已提取的 loader/ArkVM 哈希
（以及存在时的 `etsstdlib.abc`），可用 `HAPSIM_SKIP_RUNTIME_VERIFY=1` 跳过。
三张 image 的 SHA-256 由显式门禁 `spikes/p0/verify-runtime.sh` 校验
（哈希 4.5 GB，不放在每次启动路径上）。这与 `build/version.gni` 的 SDK
版本是两套版本，不能互相推导。

### 2.1 设备真实的库搜索顺序

镜像 ramdisk 的 `/etc/ld-musl-namespace-x86_64.ini` 给出了权威顺序：

```
/system/lib64
/vendor/lib64
/vendor/lib64/chipsetsdk
/vendor/lib64/chipset-sdk
/system/lib64/chipset-pub-sdk
/system/lib64/chipset-sdk
/system/lib64/platformsdk
/system/lib64/priv-platformsdk
/system/lib64/priv-module
/system/lib64/module
/system/lib64/module/data
/system/lib64/module/multimedia
/system/lib64/module/security
/lib64 ...
/system/lib64/llndk
/system/lib64/chipset-sdk-sp
/vendor/lib64/chipset-sdk-sp
/system/lib64/module/ani
```

**顺序很重要。** 例如 `libutils.z.so` 在 `chipset-sdk-sp`（238 KB，含
`OHOS::LoadStringFromFile`）和 `module/arkts`（147 KB，ABI 不同）各有一份；
按“目录更深优先”去搜会拿错，导致 `dlopen` 崩溃。`extract_sysroot.py`
内置了这份顺序。

这里是**唯一的规范顺序**（18 项，`launcher.conf` 由 `hapsim-launch`
整段照抄，DESIGN 不再另列简称）；**不含 `ndk`**——把 NDK 树混进运行时
顺序会加载到不同 ABI 的同名库。要区分 **conf 声明的顺序**与**运行时
实际生效的路径**：`launcher.conf` 的 `env` 条目会被 engine 打印出来，
但 engine 只做 `conf_require`/`conf_count`/`conf_print`，**没有任何
`setenv`/`putenv`**，实际搜索路径仍由调用方设置 `LD_LIBRARY_PATH`。
`p3.sh` 的 libffrt host overlay 只在 dev sysroot 缺少
`lib64/libffrt.so` 时激活（把 `lib64/ndk/libffrt.so` 补到临时
`lib64/`），激活时向 stderr 打印一行
`p3: dev-sysroot libffrt host overlay active: ...`；真实镜像的 `lib64`
自带该文件，该分支不会触发。它是测试
环境细节，不是产品 conf 需要 `ndk` 的理由；让声明的顺序在 P5 真正
生效是开放待办。

## 3. 提取工具

`tools/image/extract_sysroot.py` 用 `debugfs` 直接读 ext2，无需 root/loop mount：

```bash
# 看镜像里有什么
python3 -I tools/image/extract_sysroot.py index \
  --images ~/.Huawei/Emulator/deployed/phone7 --grep 'libark'

# 解析某个 so 的 DT_NEEDED 闭包
python3 -I tools/image/extract_sysroot.py closure \
  --images ~/.Huawei/Emulator/deployed/phone7 \
  --root /system/lib64/platformsdk/libark_jsruntime.so

# 抽出可运行 sysroot
python3 -I tools/image/extract_sysroot.py extract \
  --images ~/.Huawei/Emulator/deployed/phone7 --out .work/sysroot \
  --closure /system/lib64/platformsdk/libark_jsruntime.so

# 生成闭包清单（打包/校验用，保留路径并带 sha256）
python3 -I tools/image/extract_sysroot.py manifest \
  --images ~/.Huawei/Emulator/deployed/phone7 \
  --root /system/lib64/platformsdk/libark_jsruntime.so \
  --out .work/arkvm-manifest.json
```

结果：**54 个条目 / 23 MB**（含 loader、libc++、ArkVM 及其依赖）。
`extract` 解出 **0 项**时以 **exit 2** 失败，stderr 打印
`reason=extract-empty`（典型输入是 `--images` 只有 qcow2 overlay、没有
raw `system.img`；修前会以 0 退出并打印 `extracted 0 entries`，是假成功）。
解出 1 项及以上仍 exit 0；`--include` 路径不存在仍是 exit 1
（`error: not found: ...`）。工具会保留镜像内相对符号链接，并自动把
`deployed/` 目录解析到 SDK 的
base image。`vendor.img` / `sys_prod.img` 从各自内部根 `/` 遍历后加上
`/vendor`、`/sys_prod` 前缀；`system.img` 中的同名空挂载点会被跳过。
（修复前索引只问 debugfs 要 vendor.img 里的 `/vendor`，静默得到 0 个
vendor 条目；现在索引为 12,633 条。）

## 4. 如何运行（P0）

两条硬约束：

1. 可执行文件必须用 OHOS SDK 的 clang 编成 `x86_64-unknown-linux-ohos`
   （musl），不能用宿主 gcc/glibc；
2. 解释器必须指向镜像里的 musl loader（编译时用
   `-Wl,--dynamic-linker=<sysroot>/system/lib/ld-musl-x86_64.so.1`），
   运行时用镜像的设备库顺序设置 `LD_LIBRARY_PATH`（P5 起由 launch 在
   最前面再前置 shim 目录，见 DESIGN.md §18.1 第 10 项）。

`spikes/p0/` 是完整示例：

```bash
./spikes/p0/build.sh        # 必要时自动提取 sysroot
./spikes/p0/run.sh hello.abc hello.abc
# HELLO-FROM-ABC
```

`hello.abc` 用 SDK 自带 es2abc 编译：

```bash
es2abc --output hello.abc hello.js
```

## 4.5 P0.5：按 `@bundle:` 记录执行 HAP 的 `ets/modules.abc`（已验证）

`spikes/p0/hap_host.c` 读取 HAP 目录（`run-hap.sh` 也可以先解包 `.hap`），
从 `module.json` 取 bundle / module / srcEntry，然后按 `@bundle:` 记录执行
`ets/modules.abc`：

```bash
./spikes/p0/run-hap.sh app.hap
./spikes/p0/run-hap.sh .work/hap/ams \
  --entry '@bundle:com.ohos.amsdialog/entry/ets/pages/PhonePage'
```

三个必须对齐的点：

1. **记录名是 ohm URL 去掉 `@bundle:` 后的斜杠形式**，例如
   `com.ohos.amsdialog/entry/ets/pages/PhonePage`。`ark_disasm` 把记录名
   显示成点号形式（`com.ohos.amsdialog.entry.ets.pages.PhonePage`），
   但 abc 里的字节是斜杠；实测只有斜杠形式能按 `@bundle:` URL 精确命中。
   用 es2abc 造 fixture 时必须
   `--record-name '<bundle>/<module>/<path without extension>'`。
2. **`SetAssetPath` 走设备端校验**：`ModulePathHelper::ValidateAbcPath`
   要求路径以 `/data/storage/el1/bundle/` 开头且包含 `.abc`，否则
   `LOG_FULL(FATAL)` 直接 `abort()`（此前表现为无信息的 SIGABRT）。
3. **调用链**：
   `SetBundle(vm,false)` → `SetBundleName` → `SetModuleName` →
   `SetAssetPath` → `ExecuteModuleBufferSecure(vm, buf, size, ohmUrl)`。

实测结果（`spikes/p0/selftest-p05.sh`）：

- 自造 HAP fixture：入口 `print` 输出可见，`HAPSIM-EXEC-OK`，正常退出 0；
- 入口抛未捕获异常时退出 1，而不是静默成功；
- 镜像自带真实 HAP（`amsdialog`）的 `PhonePage` 记录能执行到 `func_main_0`，
  但其依赖的 `console` / `ViewPU` 未注入，未捕获 `ReferenceError` 按设计
  上报 exit 1。这正是 P5/P6 要补 ArkNativeEngine / ArkUI 全局的原因；
  它同时证明记录确实被执行，而不是“找不到记录”的假成功。

关于导出检查：`GetExportObjectFromOhmUrl(vm, url, name)` 在这个 1.1 运行时上
对不存在的 `name` 也返回非空模块对象，无法证明某个具名导出存在。因此
`hap_host` **不提供** `--check-export` 门禁；P0.5 的验收依赖入口自己打印的
标记（`HAPSIM-P05-ENTRY-EXECUTED`）与 `HAPSIM-EXEC-OK`。

关于 `etsstdlib.abc`：镜像里的 `/system/etc/etsstdlib.abc` 与
`/system/framework/etsstdlib_bootabc.abc`（内容相同，1.9 MB）是
**ArkTS 静态（1.2）格式**（文件版本 `1.0.7`），`libark_jsruntime`（1.1）
的 libpandafile 会报 `Invalid panda file index_section_off` 并拒绝。
1.1 的内建对象编译在 `libark_jsruntime` 里（`print`、`globalThis` 等
可直接用），不需要加载该文件；因此 P0.5 直接执行 HAP 记录。
`console`、`ViewPU` 等属于 ArkNativeEngine / ArkUI 注入的全局，见 §8。

P5-D spike（2026-12-23）把上述格式结论做成了**默认关闭**的失败关闭开关：
`--with-etsstdlib` / conf `etsstdlib_abc` 让 engine 在 bootstrap 前尝试
`JSNApi::Execute` 该文件，但先读 panda 头，版本 > `0xff` 时以
`reason=etsstdlib-unloadable` / exit 2 拒绝，不触发 libpandafile 的
abort。可用性、窗口/首帧卡点与分期见 `spikes/p5d/README.md` 与
DESIGN §18.1 第 22 项。

## 4.6 P0.6：框架库 dlopen 与离屏 ArkUI 首帧（已验证）

`spikes/p06/` 把闭包提取到独立的 `.work/sysroot-p06`，验证 ELF 层与图形栈：

| 库 | 闭包 | 结果 |
|---|---|---|
| `libruntime.z.so` | 112 文件 / 39 MB | `DLOPEN-OK`，`InitSyscapModule`、`BundleMgrHelper::PreConnect` 可解析 |
| `libace_compatible.z.so` | 440 文件 / 284 MB | `DLOPEN-OK`（需导出 `GetHardwareModel`/`GetProductModel`），`BadgeModel::GetInstance` 可解析 |

ArkUI 构造器崩溃的根因不是 shim 顺序，而是
`ark::ohos_device::GetHardwareModelString()` 对 `GetHardwareModel()` 的
返回值（NULL）调用 `strlen`。提供固定返回值即可完成加载。

**离屏首帧**：`spikes/p06/first-frame.c` 不经过 RenderService/samgr/EGL：

1. `RSCanvasNode` 的 `RSCanvasNode::Create` 会触发
   `RSTransactionProxy`（需要 RS 连接），因此改用更底层的
   `RSRecordCmdUtils::BeginRecording(RectI)`——它直接创建
   `ExtendRecordingCanvas`（`RecordingCanvas` 是 `NoDrawCanvas`，只记录）；
2. `RecordingCanvas::DrawColor/DrawRect/DrawCircle` 记录界面；
3. `FinishRecording()` → `Drawing::RecordCmd`；
4. `Surface::MakeRasterN32Premul` 建 CPU surface，
   `RecordCmd::Playback` 回放；
5. `Typeface::MakeFromFile` + `Font` + `TextBlob` 画文字；
6. `Image::EncodeToData(PNG)` 输出 `spikes/p06/out/first-frame.png`。

`spikes/p06/selftest.sh` 校验 PNG 尺寸、顶栏/背景/底栏颜色与文字像素。
两个 ABI 坑：`std::shared_ptr` 返回值走 sret（隐藏指针在 RDI）；录制画布
里的文字 op 依赖 `Typeface::RegisterCallBackFunc`，独立进程没有安装该
回调，回放时文字被丢弃，所以首帧把文字直接画在 CPU canvas 上。

同 SONAME shim 实验（空的 `libsamgr_proxy` / `libipc_single`）：只替换其一时
`dlopen` 明确报缺符号（`IPCSkeleton::ResetCallingIdentity` /
`SystemAbilityManagerClient::GetInstance`），两个都替换时 SIGSEGV。
符号面可枚举（`libruntime.z.so` 共 465 个未定义符号），留给 P5
（P3 的 bootstrap 只在 ArkTS 侧注册 SA，不经过这些 native shim）。

**P5-A 已补齐（2026-12-23）**：`native/shims/` 按闭包导入面实现两个同
SONAME shim（8 + 104 个符号，两库同换），上面两个失败模式都不再出现：
`libruntime.z.so` 可加载，`BundleMgrHelper::PreConnect()` 调用
`SystemAbilityManagerClient::GetInstance()` /
`GetSystemAbilityManager()` 时命中 shim（`HAPSIM-SHIM-HIT`），
`LD_BIND_NOW=1` 也无缺符号；`GetSystemAbilityManager` 返回 NULL，所以
framework 走“服务不可用”分支，并未真正连到 SA。细节与限制见
DESIGN §7.3.2 的 P5-A 段与 `native/shims/README.md`。

**GPU 边界**：镜像的 `libdgles.z.so` 是模拟器专用 GLES，依赖
`/dev/teleport_express`、`/dev/express_sync`；普通 WSL2 没有这些设备，
所以 RenderService/EGL/GPU 路线在本环境不可行。CPU 录制 + Skia 回放
是当前可验证的路径。

当前首帧是 Rosen/Drawing 层绘制，**还不是**声明式 ArkUI 组件的
layout 结果；真实 `@Entry` 页面首帧仍要等 P5/P6 的 ArkNativeEngine /
`UIContent` / 伪 SA。复现：
`./spikes/p06/spike.sh libruntime`、`./spikes/p06/spike.sh arkui`、
`./spikes/p06/selftest.sh`。

## 4.7 P4：engine 调用 `main_module` / `main_function`（正常路径已验证）

`native/engine` 的 runtime 构建把 `classpath_abc`、`main_module`、
`main_function` 与 Bootstrap argv 交给 `native/runtime-shim`。该层是仓内
**唯一**直接使用 ArkVM ABI 的代码；engine 只看到
`HapsimRuntimeConfig` / `HapsimRuntimeResult`。调用链（符号名由
`nm -D` 核实，见下）：

```
dlopen(ark_lib)
CreateJSVM(RuntimeOption{})                      # 零值 64 KiB buffer
EnableUserUncaughtErrorHandler(vm)               # 可选，缺失只 WARN
ExecuteModuleBufferSecure(vm, abc, size, ohmUrl, false, NULL)
GetExportObjectFromOhmUrl(vm, ohmUrl, main_function)
entry->IsFunction(vm)                            # 成员调用 rdi=this、rsi=vm；缺失/非函数 -> entry-missing
ArrayRef::New(vm, argc)                          # 先建数组
for i in argv: StringRef::NewFromUtf8(vm, argv[i], -1)
               ArrayRef::SetValueAt(vm, array, i, str)
entry->Call(vm, entry, {array}, 1, false)        # 成员调用：this=entry、thisObj=entry、argv={array}、argc=1、isNew=false
HasPendingException(vm)                          # 缺失 -> unverified
```

**证据边界**：`nm -D libark_jsruntime.so` 只证明上述 mangled 符号名存在，
不证明参数个数/寄存器用途。`FunctionRef::Call` 的 C ABI 是 6 个参数
（成员函数隐含 `this`，再加 `vm`、`thisObj`、`argv`、`argc`、`bool isNew`）；
反汇编
`.work/sysroot/system/lib64/platformsdk/libark_jsruntime.so` 的
`_ZN5panda11FunctionRef4Call...`（`0x8ed100`）可见：

```
8ed111 mov %r8d,0x14(%rsp)   ; argc
8ed145 mov %r9d,%ebx         ; isNew
```

因此 caller 必须传第六个参数；`runtime_shim.c` 传 `false`，fake VM 把收到
的值写进 trace 的 `isnew` 行并由 selftest 断言为 0。真实镜像的**正常路径**
由 `tests/integration/p3.sh` 覆盖：engine 通过
`@bundle:com/hapsim/Bootstrap` 调用 `main(args)`，bootstrap 注册并查询 53 个
SA，`HAPSIM-SA-REGISTRY-OK sas=53` / `HAPSIM-SA-QUERY-OK count=53` 均从这次
调用产生。

记录的对应关系：`main_module` 的 `.` 换成 `/` 就是 abc 记录名，ohm URL 为
`@bundle:` + 该记录名。bootstrap 用
`es2abc --module --merge-abc --record-name com/hapsim/Bootstrap` 编译，
因此 launcher.conf 的 `main_module = com.hapsim.Bootstrap` 解析为
`@bundle:com/hapsim/Bootstrap`，`main_function = main` 命中
`export function main(args)`。`SetAssetPath` 未使用：它要求设备端
`/data/storage/el1/bundle/` 路径（§4.5、§5.1），而 engine 的
ExecuteModuleBufferSecure 路线不需要它。

**已知限制（诚实记录）**：本镜像的 `GetExportObjectFromOhmUrl` 对不存在的
具名导出会回退到默认/首个导出，而不是返回空。实测 `main_function = main`
缺失、abc 只导出 `other` 时，`FunctionRef::Call` 实际执行了 `other`
（stdout `OTHER-CALLED`），engine 随后报 `reason=ok`；双导出时
`main_function = second` 执行 `SECOND`。因此真镜像上无法证明“导出缺失”，
`bootstrap-entry-missing` 的判定与验收**只在 fake VM 上可证**，由
`native/engine/tests/stub_runtime.c`
（可注入 `HAPSIM_STUB_ENTRY_MISSING` / `HAPSIM_STUB_ENTRY_NOT_FUNCTION`）
覆盖；`p3.sh` 只验证正常入口，不验证入口缺失。

**模块求值失败（顶层 throw）**：实测模块顶层 `throw` 时
`ExecuteModuleBufferSecure` 返回 false、留下 pending 异常，且具名导出随后
不可解析。这与 record 不存在在现有公开符号上完全同形；runtime-shim 按
“先解析入口”的优先级把两者都归为 `bootstrap-entry-missing`（exit 2、
`bootstrapOnly=false`），保住“缺模块 → exit 2”的验收。只有**导出仍可解析**
而 `Execute` 返回 false 时才是 `bootstrap-failed`（exit 1、
`bootstrapOnly=true`）。fake VM 的 `HAPSIM_STUB_MODULE_THROW=1` 锁住这条
口径。

## 5. 逆向到的 ABI（HarmonyOS 7.0.0 x86_64）

### 5.1 入口

`libark_jsruntime.so` 导出：

```c++
panda::JSNApi::CreateJSVM(const panda::RuntimeOption&) -> EcmaVM*
panda::JSNApi::Execute(EcmaVM*, const uint8_t* buf, int size,
                       const std::__h::string& entry,
                       const std::__h::string& filename,
                       bool needUpdate, void* data) -> bool
panda::JSNApi::SetBundle(EcmaVM*, bool)
panda::JSNApi::SetBundleName(EcmaVM*, const std::__h::string&)
panda::JSNApi::SetModuleName(EcmaVM*, const std::__h::string&)
panda::JSNApi::SetAssetPath(EcmaVM*, const std::__h::string&)
panda::JSNApi::ExecuteModuleBufferSecure(EcmaVM*, uint8_t*, int32_t,
                                         const std::__h::string&, bool, void*)
panda::JSNApi::GetExportObjectFromOhmUrl(EcmaVM*,
                                         const std::__h::string& ohmUrl,
                                         const std::__h::string& name)
panda::JSNApi::EnableUserUncaughtErrorHandler(EcmaVM*)
panda::JSNApi::HasPendingException(const EcmaVM*) -> bool
panda::JSNApi::PrintExceptionInfo(const EcmaVM*)
panda::JSNApi::DestroyJSVM(EcmaVM*)
```

**`Execute` 的返回类型已核实为 `bool`（置信度高）**。所用库与命令：

- 库：`.work/sysroot/system/lib64/platformsdk/libark_jsruntime.so`
  （镜像 HarmonyOS 7.0.0.130 / api 26，x86_64），
  sha256 `d991bcb6585fe629817250a73ff41ee3236230b17d9767c8c1f3388d060994d1`
  （与 `spikes/p0/runtime-manifest.json` 一致）。
- `nm -D libark_jsruntime.so | grep JSNApi7Execute`：目标 mangled 名
  `_ZN5panda6JSNApi7ExecuteEPNS_10ecmascript6EcmaVMEPKhiRKNSt3__h12basic_stringIcNS6_11char_traitsIcEENS6_9allocatorIcEEEESE_bPv`
  恰好出现 **1 次**（另有 1 个不同重载
  `Execute(const EcmaVM*, const string&, const string&, bool, const ExecuteTypes&)`）。
  符号名不含返回类型，因此返回类型由反汇编推定。
- `objdump -d --start-address=0x907240 --stop-address=0x907b30`：整个函数只有
  一个 `ret`（`0x9077d8`），其前一条是 `mov %r14d,%eax`。`r14b` 在
  `0x907763` 由 `sete %r14b` 从一个内部 executor 调用的整数结果置位
  （该结果为 0 时走成功路径、非 0 时跳到异常/日志路径）；成功路径返回
  true、失败路径返回 0。返回寄存器被显式赋值这一事实排除了 `void`，再结合
  下面同签名的公开源码，判定返回类型为 `bool`。
- 公开源码旁证（同签名，非本镜像构建）：
  `arkcompiler_ets_runtime` 的 `ecmascript/napi/include/jsnapi_expo.h`
  声明 `static bool Execute(EcmaVM *vm, const uint8_t *data, int32_t size,
  const std::string &entry, const std::string &filename = "", bool
  needUpdate = false, void* fileMapper = nullptr);`；
  `ecmascript/napi/jsnapi_expo.cpp` 的同一重载在 executor 失败时
  `return false;`、成功时 `return true;`。

结论：`bool` 只表示 **executor 是否报告成功**，不区分未捕获 JS 异常与其它
executor 失败，也不提供异常对象/堆栈；异常判定仍要靠
`HasPendingException`（以及 `PrintExceptionInfo`/`GetAndClearUncaughtException`
取详情与清理）。因此它不能替代 `pending`。另注意真实参数顺序是
`entry, filename`（上文已按源码修正）；P1–P3 给两者传同一个
`abc_path`，所以旧文档的 `filename, entry` 命名没有改变行为。

**可选符号缺失的后果**（engine 在 stderr 每项一行
`HAPSIM-WARN bootstrap-symbol-missing symbol=<name> <consequence>`）：

| 符号 | 缺失后果 | 是否影响「成功」判定 |
|---|---|---|
| `HasPendingException`（`pending`） | `bootstrap-exception-undetectable` | **是**：无法排除未捕获异常，fd 3 报 `reason=bootstrap-unverified`（exit 0），不打印 `HAPSIM-BOOTSTRAP-OK` |
| `EnableUserUncaughtErrorHandler`（`enable`） | `uncaught-handler-unregistered` | 否：只影响用户未捕获错误处理器的注册 |
| `PrintExceptionInfo`（`print_ex`） | `exception-details-unavailable` | 否：失败时少打印异常详情 |
| `GetAndClearUncaughtException`（`clear_ex`） | `exception-not-cleared` | 否：失败后少一次清理 |
| `DestroyJSVM`（`destroy`） | `vm-not-destroyed` | 否：只影响 VM 清理 |

`CreateJSVM`/`Execute` 缺失仍是致命错误（`reason=symbols`、exit 3）。

`RuntimeOption` 没有导出构造函数。实测 `CreateJSVM` 只读取这些偏移：

| 偏移 | 类型 |
|---|---|
| `0x2c` | int32（api version，`-1` 忽略） |
| `0x30` / `0x48` / `0x78` | `std::__h::string` |
| `0x60` / `0x68` | int32 |
| `0x70..0x73` | bool/enum |

全零的 64 KiB 缓冲区就是合法的默认选项（零字节被当作空 SSO 字符串），
`CreateJSVM` 会返回可用的 VM。

### 5.2 libc++ 字符串布局

镜像的 libc++ 是华为 fork，命名空间 `std::__h`，使用经典（非 alternate）布局，
`basic_string` 为 24 字节：

```
long : word0 = (cap << 1) | 1   // LSB=1
       size @8
       data @16
short: byte0 = size << 1        // LSB=0
       data @1
```

（用 `JSRuntimeOptions::ParseInt(const string&, int*)` 的反汇编交叉验证。）

SDK 自带的 libc++ 命名空间是 `std::__n1`，与镜像不兼容，所以
`spikes/p0/arkvm_host.c` 用 C 手工构造这两个字符串，而不引入 C++ 头文件。

### 5.3 其他 C++ ABI 约束（P0.6 实测）

- **非平凡返回值走 sret**：`std::shared_ptr<T>` 和含 shared_ptr 的类由
  Itanium C++ ABI 通过隐藏指针（第一个整数参数 RDI，`this` 顺延到 RSI）
  返回。用 `struct { void *p, *ctrl; }` 当普通返回值声明会把这 16 字节写进
  调用者栈，表现为 SIGSEGV；`spikes/p06/first-frame.c` 一律显式传输出槽。
- **按值的非平凡参数按引用传递**：`shared_ptr` 参数实际是临时对象的地址，
  例如 `Font::SetTypeface(shared_ptr<Typeface>)` 传 `&shared_ptr`。
- **镜像库以 `std::__h` 链接**，所以 dlsym 的名字必须用 `__h` 形式；
  POD 方法（`DrawRect(const RectF&)`、`DrawColor(uint32_t, BlendMode)`）
  不含 STL 类型，最容易跨 ABI 调用。

## 6. 已验证 / 未验证

| 能力 | 状态 |
|---|---|
| 镜像索引、闭包提取、symlink 还原 | ✅ |
| musl loader 在 WSL2 内核直接运行 | ✅ |
| `dlopen(libark_jsruntime.so)`（含全部依赖与构造器） | ✅ |
| `CreateJSVM(默认 RuntimeOption)` | ✅ |
| `Execute` 简单脚本（`print` 输出） | ✅ |
| 死循环 abc → 超时（证明真的执行） | ✅ |
| `DestroyJSVM` | ✅ |
| `SetAssetPath` 设备路径校验（`ValidateAbcPath`） | ✅（P0.5） |
| `@bundle:` 记录执行 HAP `ets/modules.abc` | ✅（P0.5；fixture 干净通过；真实 HAP 执行到入口后因缺少全局而 exit 1） |
| `GetExportObjectFromOhmUrl` 取导出 | ⚠️ 调用可用，但对缺失名字会回退到默认/首个导出（实测会执行它并报 ok），不能证明具名导出存在（P4 的 entry-missing 只在 fake VM 上可证，见 §4.7） |
| 未捕获异常 → exit 1 | ✅（需先 `EnableUserUncaughtErrorHandler`，否则顶层 throw 被默认处理器吞掉） |
| 非法/空 abc → exit 2（预检 header） | ✅（P0；magic 合法但结构损坏的 abc 仍可能在 runtime 内 abort） |
| `dlopen(libruntime.z.so)`（完整闭包） | ✅（P0.6；`RTLD_LAZY`，导出符号可解析） |
| 同 SONAME 空 shim 替换 samgr/ipc | ❌ 缺符号（只替换其一）/ SIGSEGV（都替换）；符号面可枚举，需实现初始化子集 |
| `dlopen(libace_compatible.z.so)`（完整闭包） | ✅（P0.6；需导出 `GetHardwareModel`/`GetProductModel`） |
| `RSRecordCmdUtils` + CPU Skia 离屏首帧 | ✅（P0.6；`spikes/p06/out/first-frame.png`，selftest 校验像素） |
| `RecordCmd` 中的文字 op 回放 | ❌ 静默丢弃（缺 `Typeface::RegisterCallBackFunc`）；首帧改为直接画在 CPU canvas |
| RenderService / EGL / GPU 渲染 | ❌ 镜像 GLES 依赖模拟器专用 `/dev/teleport_express`、`/dev/express_sync` |
| 镜像 `etsstdlib.abc`（静态 1.2 格式） | ❌ 1.1 运行时拒绝；1.1 内建对象在 runtime 内 |
| `console` / `ViewPU` / `@ohos:*` NAPI 模块 | ❌ 裸 VM 未注入，需 ArkNativeEngine / ArkUI |
| `libarkruntime.so`（AOT/编译器侧） | ❌ 直接 dlopen SIGSEGV；不需要 |
| ArkUI 图形栈（离屏录制/回放/编码） | ✅（P0.6；声明式页面 layout 待 P5/P6） |
| AbilityRuntime / BundleManager 初始化 | 待接入（samgr/ipc shim 符号子集，P5） |
| hilog 守护进程/参数服务 | 缺失，仅产生 `HiLogAdapter_init` 噪声 |
| appspawn 语义（sandbox、权限、模块预加载） | 待实现 |

## 7. 对 hapsim 架构的影响

1. **`hapsim_engine` 变成 musl 程序**：用 OHOS SDK clang 构建，
   以镜像 loader 为解释器；不再依赖宿主 glibc。
2. **运行时层直接来自镜像**：`libark_jsruntime.so`、ArkUI、AbilityRuntime
   按设备搜索顺序加载；不再构建 OpenHarmony host sysroot。
3. **“伪系统”下移**：很多框架依赖在 native 侧（param、hilog、samgr 代理），
   需要 native shim，而不是原来设想的纯 ArkTS 伪框架。
4. **镜像即版本**：`DIST` 记录镜像 `version=7.0.0.130`、`api=26`、
   `abi=x86_64`、镜像文件 SHA-256。
5. **预览器降级为对照实现**，只用于 UI 行为差分，不再是启动链的一环。

### 7.1 再分发边界

当前 P0/P0.5 只在本机从用户自己的模拟器镜像中提取运行时，不随仓库分发。
若后续 `hapsim_dist` 要打包镜像里的 so，必须先确认 Huawei 模拟器镜像的
再分发许可；在此之前，DIST 只记录 manifest 的版本与 SHA-256，由安装步骤
从用户本地镜像提取。这一点优先于“可分发”的目标表述。

**P3 现状（2026-12-21；2026-12-24 复核）**：`native/engine` 的 OHOS 构建
执行 `arkts/bootstrap` 编译出的 `hapsim-bootstrap.abc`，注册并查询 53 个注册
项。ArkTS 侧只有 `Bootstrap`/`SamgrHost`/`FakeSAs`。其中 2 个是手写 SA
（`ability_manager`=180、`bundle_manager`=401，描述符
`ohos.aafwk.AbilityManager` / `ohos.appexecfwk.BundleMgr` 取自真实接口
头文件），语义化方法名、registry-local、**不是 wire-compatible**；
其余 51 个是占位 id 9000–9099 的空壳 stub。手写 SA 只能在 bootstrap
注册表里按真实 id/name 找到，真实 framework 要等 P5 的同 SONAME native
shim 才能调到（事件名 `HAPSIM-SA-HANDWRITTEN-OK`）。
`arkts/bootstrap/selftest.js` 另行校验 53 项注册表、9000–9099 占位 id
与真实 id 不相交、`window_manager` 的 `id=9000`/name，以及
register/UNIMPL 消息的净化。它还没有加载
AbilityRuntime/ArkUI，因此真实 HAP 页面仍停在 P0.5 的记录执行阶段。

**P4 现状（2026-12-22）**：engine 的 runtime 构建不再用 `Execute` 跑
脚本，而是按 launcher.conf 的 `main_module`/`main_function` 调用
`com.hapsim.Bootstrap.main(args)`（§4.7）。`bootstrap.js` 已改成
ES module（`export function main`），编译时 `--merge-abc` 且记录名为
`com/hapsim/Bootstrap`。argv 逐元素原样传入；成功事件为
`HAPSIM-BOOTSTRAP-OK` + fd 3 `reason=ok appStarted=false
bootstrapOnly=true`（方案 A；B/C 只需改 engine 的
`emit_bootstrap_success` 一处加文档/测试）。

## 8. 下一步

1. **先做 ELF 注入链**：`libruntime.z.so` → `libsamgr_proxy.z.so` /
   `libipc_single.z.so`，`libappkit_native.z.so` → `libabilityms.z.so` /
   `libapp_manager.z.so` 都是 native 直接调用，ArkTS 伪 SA 拦不住。
   用同 SONAME shim，并在 exec 前把 shim 目录以 `LD_LIBRARY_PATH` 前置
   注入（P5 的前置；见 DESIGN.md §18.1 第 10 项与 §7.3.2）；
2. 接 ArkNativeEngine 等价初始化：注入 `console`/timer/`requireNapi`，
   让真实 HAP 的依赖模块也能求值（当前真实 HAP 因此以 exit 1 结束）；
3. ✅ 已用 `RSRecordCmdUtils` + CPU Skia 拿到离屏首帧（`spikes/p06/`）；
   下一步把真实 ArkUI 页面的 `FlushBuild/FlushLayout` 结果接到同一条
   录制/回放管线上（P6），RenderService/GPU 路线在无模拟器设备的
   WSL2 上不可用；
4. 补 native param/hilog shim，消除运行期噪声并支持 `@ohos.systemParameter`；
5. 以 appspawn 的 `appspawn_preload.json` / `appspawn_systemLib.json`
   为清单，逐步补齐 NAPI 模块预加载。
