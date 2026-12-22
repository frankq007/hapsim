# P0.6 运行时加载 spike + ArkUI 离屏首帧

目的：证明（或证伪）“在普通 Linux/WSL2 进程里、用镜像的 musl loader 和
完整 DT_NEEDED 闭包，`dlopen` AbilityRuntime / ArkUI，再由镜像自己的 Skia
把一帧光栅化出来”这条路可行。P0/P0.5 只验证了 ArkVM；本目录补运行时框架层
和图形栈的可行性数据。

```bash
./spike.sh libruntime      # libruntime.z.so（AbilityRuntime/appkit/samgr-ipc）
./spike.sh arkui           # libace_compatible.z.so（ArkUI/render/window）
./first-frame.sh [out.png] # 镜像 ArkUI/Rosen 录制画布 -> CPU Skia -> PNG
./selftest.sh              # 构建、出帧并校验像素
```

闭包提取到 `.work/sysroot-p06`，与 P0 的 `.work/sysroot` 分开。
首帧脚本额外提取 `/system/fonts/HarmonyOS_Sans.ttf` 作为文字 typeface。

## `dlopen` 结果（2026-12-20）

| 目标 | 闭包 | `dlopen` | 说明 |
|---|---|---|---|
| `libruntime.z.so` | 112 文件 / 39 MB | **成功** | `RTLD_LAZY` 下加载，`InitSyscapModule`、`BundleMgrHelper::PreConnect` 等符号可解析 |
| `libace_compatible.z.so` | 440 文件 / 284 MB | **成功** | 需提供 `GetHardwareModel`/`GetProductModel`（当时用 `LD_PRELOAD` 注入或由可执行文件导出；`LD_PRELOAD` 后来被否决为 shim 注入手段，见 DESIGN.md §18.1 第 10 项）；否则 `ark::ohos_device::GetHardwareModelString()` 对 NULL 取 `strlen` |

ArkUI 构造器不再崩溃的前提就是这两个 param 钩子。`first-frame.c` 用
`--export-dynamic` 直接导出；`spike.sh arkui` 构建 `hostshim.c` 成
`out/hostshim.so`，当时通过 `LD_PRELOAD` 注入（历史做法；P5 的 shim 注入
已定为 `LD_LIBRARY_PATH` 前置，见 DESIGN.md §18.1 第 10 项）。

## 同 SONAME shim 实验

把 `libsamgr_proxy.z.so`、`libipc_single.z.so` 用空 stub 编译后放在
`LD_LIBRARY_PATH` 最前面，再 `dlopen` `libruntime.z.so`：

- **只替换 `libipc_single`**：`dlopen` 明确失败
  `_ZN4OHOS11IPCSkeleton20ResetCallingIdentityEv: symbol not found`；
- **只替换 `libsamgr_proxy`**：`dlopen` 明确失败
  `_ZN4OHOS26SystemAbilityManagerClient11GetInstanceEv: symbol not found`；
- **两个都替换**：SIGSEGV（剩余符号/构造器路径）。

`libruntime.z.so` 共有 465 个未定义符号；与这两个 shim 直接相关的是
`OHOS::IPCSkeleton::{GetSelfTokenID,GetCallingTokenID,SetCallingIdentity,
ResetCallingIdentity}` 与 `OHOS::SystemAbilityManagerClient::GetInstance` 等。
这说明需要实现的符号面是**可枚举、有限**的。

## 离屏首帧（first-frame.c）

不经过 RenderService、samgr、EGL，也不需要 `/dev/dri`：

1. `dlopen(libace_compatible.z.so)`，闭包里同时带进
   `librender_service_client.z.so`、`librender_service_base.z.so`、
   `lib2d_graphics.z.so`（Skia）和 `libskia_canvaskit.z.so`；
2. `OHOS::Rosen::RSRecordCmdUtils::BeginRecording(RectI)` 创建
   `ExtendRecordingCanvas`（`RecordingCanvas` 是 `NoDrawCanvas`，只记录
   绘制指令，不需要 surface）；
3. 用 `RecordingCanvas::DrawColor/DrawRect/DrawCircle` 记录界面；
4. `FinishRecording()` 得到 `Drawing::RecordCmd`；
5. `Surface::MakeRasterN32Premul(360, 640)` 建 CPU 光栅 surface，
   `RecordCmd::Playback(Canvas*)` 回放；
6. 文字用镜像的 `Typeface::MakeFromFile` + `Font` + `TextBlob` 直接画到
   CPU canvas（原因见下），
   `Surface::GetImageSnapshot` → `Image::EncodeToData(PNG)` 写出
   `out/first-frame.png`。

`./selftest.sh` 的 `check-frame.py` 解 PNG、去滤波，校验顶栏/背景/底栏
颜色和两处文字像素。产物：

![first-frame](out/first-frame.png)

### 两个 ABI 细节

- **`std::shared_ptr` 返回值走 sret**：Itanium C++ ABI 对非平凡返回类型
  用隐藏指针（RDI）返回，`this` 在 RSI；按 C 结构体返回值调用会把宽度
  当指针写，表现为 SIGSEGV。`first-frame.c` 的所有 shared_ptr 返回都显式
  传输出槽。
- **录制画布里的文字在回放时被丢弃**：`DrawTextBlobOpItem` 用
  typeface id 反序列化 blob，而 id 通过
  `Typeface::RegisterCallBackFunc` 解析；该回调由完整 ACE/RS 初始化安装。
  本进程没有安装，`GetTextBlobFromCmdList` 返回空，文字 op 回放时静默跳过。
  因此首帧把形状留在 `RecordCmd` 里，文字直接画在 CPU canvas 上。

## 结论与边界

1. ELF 层注入顺序是对的——把 `hapsim/` 放在镜像目录之前，同名 SONAME
   会先命中 shim（DESIGN.md 的 launcher.conf 已按此修正）；
2. **空壳 shim 不够**，但 ArkUI 图形栈本身可以在镜像 musl 下运行；
3. 镜像的 `libdgles.z.so` 是模拟器专用 GLES（`/dev/teleport_express`、
   `/dev/express_sync`），普通 WSL2 没有这些设备。所以
   RenderService/EGL/GPU 路线**在本环境不可行**，CPU 录制+回放是可验证
   的替代路径；
4. 首帧目前是 Rosen/Drawing 层的绘制，**不是**声明式 ArkUI 组件的
   layout 结果。要跑 `@Entry` 页面的真实首帧，仍需要 P1 的
   ArkNativeEngine/`UIContent`/窗口与伪 SA——但绘制与光栅化这一段已经
   由镜像库打通，不再依赖预览器。

## 下一步

```bash
# 列出运行时依赖的未定义符号（按 shim 归属分组）
nm -D --undefined-only .work/sysroot-p06/system/lib64/platformsdk/libruntime.z.so

# 再看构造器（.init_array）调用了哪些 shim 符号
readelf -x .init_array .work/sysroot-p06/system/lib64/platformsdk/libruntime.z.so
```

补齐 samgr/ipc 初始化子集后，把 `UIContentImpl`/`AceContainer` 的
`RunPage` + `FlushBuild/FlushLayout` 接到本目录已经验证的
`RSRecordCmdUtils` + CPU Skia 回放上，即可从“手绘首帧”升级为
“真实 ArkUI 页面首帧”。
