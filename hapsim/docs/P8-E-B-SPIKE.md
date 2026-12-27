# P8-E option B：真实 kit 模块注册 spike（不派生、不改 HAP）

> 结论：**FEASIBLE**。镜像 1.1 运行时自带的 `JSNApi::SetMockModuleList` +
> `SetBundleName` 的确能为**已入库 complex HAP** 的编译后记录解析
> `@ohos:hilog` / `@ohos:router`；真实 `onClick` 执行到 `router.pushUrl`，
> HAP 与源码均未改动。基线 `main` @ `9d8de9d`。本文件只是证据，不含实现；
> 可复现源码在 `spikes/p8e/`。

输入固定：

| 输入 | 值 |
|---|---|
| complex HAP | `tools/apps/complex/dist/entry-default-signed.hap` |
| HAP sha256 | `70e2f28c…de5e937`（与 `.hap.sha256` 一致，build.sh 校验） |
| 运行时 | 镜像 `system/lib64/platformsdk/libark_jsruntime.so`，sha256 `d991bcb6…060994d1` |
| 被测记录 | `@bundle:&entry/src/main/ets/pages/Index&`（及其兄弟 `Detail&`） |

app 的 `modules.abc` 仅从 HAP 以只读方式解出（`unzip -p`）到 `$P8E_WORK`；
HAP、`tools/apps/complex/` 源码均未写入。

## 1. 找到的运行时 API

全部按镜像导出符号 `dlsym`（mangled 名见 `spikes/p8e/probe.cpp`），对应当前
OpenHarmony `ets_runtime` 的 `panda::JSNApi` 声明；链接进
`libark_jsruntime.so`。

| 符号（去修饰） | 本 spike 用途 |
|---|---|
| `JSNApi::CreateJSVM(const RuntimeOption&)` | 建 VM |
| `JSNApi::SetBundleName(EcmaVM*, const std::string&)` | 使 mock 的 bundle 名与记录名匹配 |
| `JSNApi::SetMockModuleList(EcmaVM*, const std::map<std::string,std::string>&)` | **关键**：request → mock 记录 |
| `JSNApi::Execute(EcmaVM*, uint8_t*, int, const std::string&, const std::string&, bool, void*)` | 预执行 facade preload |
| `JSNApi::ExecuteModuleBufferSecure(EcmaVM*, uint8_t*, int, const std::string&, bool, void*)` | 执行 app 的 entry 记录 |
| `JSNApi::ExecuteModuleBuffer(EcmaVM*, const uint8_t*, int, const std::string&, bool)` | 执行兄弟页记录（`Detail`） |
| `JSNApi::GetExportObjectFromOhmUrl` / `HasPendingException` | 失败面与异常判定 |
| `JSNApi::SetHostResolveBufferTracker`（及 `…ForHybridApp`） | 候选：**本路径从不回调**（见 §5） |
| `JSNApi::SetAssetPath` / `SetModuleInfo` | 候选：本镜像直接 `SIGABRT`，不用 |
| `JSPandaFileManager::OpenJSPandaFileFromBuffer` / `GetInstance` | 候选：登记后仍不命中，不用 |

C++ 侧必须匹配镜像 libc++ 的 ABI 命名空间 `std::__h`：把 SDK 的
`libcxx-ohos/include/c++/v1` 复制一份，仅把 `__config_site` 的
`_LIBCPP_ABI_NAMESPACE __n1` 改为 `__h`，以
`-nostdinc++ -isystem <copy>` 编译并链接镜像 `libc++.so`。

## 2. 生效机制（4 步，全部在运行时既有模块机制内）

1. `SetBundleName(vm, "com.hapsim.p6complex")`。
2. `SetMockModuleList(vm, { "@ohos:hilog" →
   "@bundle:com.hapsim.p6complex/entry/ets/mocks/mockhilog", "@ohos:router" →
   "@bundle:…/mockrouter" })`。
3. 在宿主 bundle 根放一个 mock 模块包：
   `<bundleRoot>/entry/ets/modules.abc`，其记录名是**无 `&` 的裸斜杠名**
   `com.hapsim.p6complex/entry/ets/mocks/mockhilog|mockrouter`。
   用 es2abc 的多记录合并构建（与 app 自身 `modules.abc` 同一路径）：
   `es2abc "@filesInfo.txt" --merge-abc --output mock.abc`，
   filesInfo 行：`<src.ts>;<bare record>;esm;<rel path>;<pkg>`。
4. 把 `/data/storage/el1/bundle/` 重定向到 `$P8E_BUNDLE_ROOT/`：probe 以
   `-rdynamic` 导出 `open/fopen/access/stat`，dlopen 进来的 libark 绑定到它们；
   只有设置 `P8E_BUNDLE_ROOT` 时生效。这是宿主侧路径供给，不碰 HAP/运行时。

运行时确实走这条查找：正向日志出现
`add file: /data/storage/el1/bundle/entry/ets/modules.abc`；记录名写错时给出
`cannot find record 'com.hapsim.p6complex/entry/ets/mocks/mockhilog',please
check the request path.' /data/storage/el1/bundle/entry/ets/modules.abc'`。
（记录名若带 `&…&` 或路径里多一层 bundle 名都不会命中。）

## 3. 探针与命令

探针是 C++（`spikes/p8e/probe.cpp`），mock 是 ArkTS
（`spikes/p8e/mocks/*.ts`），drive 复用单一 facade
（`spikes/p8e/shells/click-drive.js` + `arkts/p8/build.sh`），没有手搓二进制。

```sh
cd hapsim
sh spikes/p8e/build.sh      # 校验 HAP sha、解出 app abc、编 probe/mock/preload
sh spikes/p8e/run-spike.sh  # 3 正向 + 1 负向，自带断言 → P8-E-SPIKE ALL PASS
```

单个用例的底层命令（click）：

```sh
P8E_BUNDLE_ROOT=$WORK/broot LD_LIBRARY_PATH="$SYS/system/lib64:…" \
  $SYS/system/lib/ld-musl-x86_64.so.1 $WORK/probe \
  $SYS/system/lib64/platformsdk/libark_jsruntime.so $WORK/app/modules.abc \
  '@bundle:&entry/src/main/ets/pages/Index&' - \
  --bundle-name com.hapsim.p6complex \
  --mock @ohos:hilog  @bundle:com.hapsim.p6complex/entry/ets/mocks/mockhilog \
  --mock @ohos:router @bundle:com.hapsim.p6complex/entry/ets/mocks/mockrouter \
  --preload $WORK/p8-item-preload.abc
```

## 4. 正向观察（`$WORK/logs/*.log`，逐字）

click（真实 `p6_item_0` 的 onClick，真 entry 记录）：

```
P8E-PROBE-SET bundle-name=com.hapsim.p6complex
P8E-PROBE-MOCK @ohos:hilog -> @bundle:com.hapsim.p6complex/entry/ets/mocks/mockhilog
P8E-PROBE-MOCK @ohos:router -> @bundle:com.hapsim.p6complex/entry/ets/mocks/mockrouter
P8E-DRIVE targetId=p6_item_0 nodes=22 target=yes click=function
P8E-MOCK-HILOG info HAPSIM_P6 HAPSIM_P6_NAV_DETAIL item=%{public}s
P8E-MOCK-ROUTER pushUrl pages/Detail
P8E-DRIVE click-returned r=undefined
P8E-PROBE-EXEC ok=1 pending=0 record=@bundle:&entry/src/main/ets/pages/Index&
```

tap（真实 `p6_home_tap`，证明 handler 本体执行、状态真的变）：

```
P8E-MOCK-HILOG info HAPSIM_P6 HAPSIM_P6_TAP count=%{public}d
HAPSIM-VIEW-TREE … text="…","P6-COUNT: 0","TAP (0)",…   ← click 前
HAPSIM-VIEW-TREE … text="…","P6-COUNT: 1","TAP (1)",…   ← click 后
```

nav（push 后执行兄弟记录 `Detail`，facade 渲染第二页）：

```
P8E-PROBE-EXEC ok=1 pending=0 record=@bundle:&entry/src/main/ets/pages/Index&
HAPSIM-VIEW-TREE n=28 … "P6 DETAIL","P6-DETAIL-ITEM: unknown","…region=east","…status=ready","BACK"
P8E-PROBE-SECOND ohm=@bundle:&entry/src/main/ets/pages/Detail& ok=1 pending=0
```

## 5. 负向与候选淘汰

- 不注册 mock（同一记录、同一 click）：
  `P8E-DRIVE click-threw name=TypeError message=Cannot read property info of
  undefined`（运行时同时打印 `Throw error: Cannot read property info of
  undefined`），且无任何 `P8E-MOCK-*` 行 —— 证明正向输出不是伪造的回显。
- `SetHostResolveBufferTracker`：`P8E-PROBE-TRACKER-INSTALLED` 后执行整条
  链路，`P8E-TRACKER-CALL` 计数 **0**；本构建该路径不查 tracker，故只能走
  磁盘 mock 包。
- `SetAssetPath` / `SetModuleInfo`：调用即 `SIGABRT`（`rc=134`，core dumped，
  无 `P8E-PROBE-SET` 行），不可用。
- `JSPandaFileManager::OpenJSPandaFileFromBuffer` 登记：打印了登记名，运行时
  仍按文件路径 `fopen`，未命中，未采用。

## 6. 若进入实现：集成面

- **runtime-shim（native）**：在 `Execute`/`ExecuteModuleBufferSecure` 之前
  做 `SetBundleName` + `SetMockModuleList`；值固定为
  `@bundle:<bundle>/<module>/<record>`。以宿主进程导出（或等价供给）bundle
  根映射，把 `/data/storage/el1/bundle/<module>/ets/modules.abc` 指到临时
  目录；**不改 HAP、不重打包**。
- **mock 包构建**：`@ohos:hilog`/`@ohos:router` 各一个 ArkTS 文件，es2abc
  filesInfo 合并；记录名必须是裸斜杠名、模块目录与值里的 module 段一致。
- **router**：ArkTS 实现持有页栈与待用参数；`pushUrl(url, params)` 记录参数、
  由引擎对该页记录（如 `@bundle:&entry/src/main/ets/pages/Detail&`）执行
  `ExecuteModuleBuffer`；`getParams()` 返回本次 push 的参数（本 spike 返回
  `{}`，所以 Detail 显示 `P6-DETAIL-ITEM: unknown`，实现时必须接通）；
  `back()` 弹栈。
- **hilog**：实现即“可观察 sink”，把 level/tag/format 写成事件行，供门禁
  断言；同样经 mock 包注册，无需 native NAPI。
- 引擎侧新增的是**供给与调用顺序**（mock 包位置、bundle 根、兄弟记录执行、
  页栈），不是新的模块解析器。

## 7. 边界与未决

- 仅验证了 `@ohos:hilog`、`@ohos:router` 两个 kit；机制是否覆盖更多 kit 未测。
- mock 包必须放在 `<bundleRoot>/<module>/ets/modules.abc`，路径由运行时推导，
  本次未找到改路径的 API（`SetAssetPath` 崩溃）。
- `getParams` 语义、Promise/异步时序需在正式实现里对齐 P6；本 spike 只证明
  导入解析与调用可达。
- 宿主进程需支持 `/data/storage/el1/bundle/` 重定向（`-rdynamic` 符号绑定）；
  这是宿主约束，不涉及 HAP/镜像改动。
