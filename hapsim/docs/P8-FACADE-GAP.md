# P8-A：ArkUI facade 真实使用面清单与宿主执行门禁

## 1. 状态、基线、边界

本批**只做清单与门禁**：从 `tools/apps/` 下三个真实 app 的已入库 HAP 构建产物
抽取 ArkUI 全局实际使用面，与 `arkts/` 现有 facade 做差集，并新增一个**真的在
host 引擎里执行**的逐页/逐 ability 门禁。**没有实现任何新的全局语义**：

- 不改 `arkts/bootstrap/bootstrap.js` 的 facade 行为，不新增组件/状态/事件/布局；
- 不改 D0 冻结契约、off path、golden、record/replay 契约，不改 app 的 `.ets`；
- 不新增 reason token；新增的事件 token 只在本文件与 README 行登记。

基线：`main` @ `1af0a41`。输入 HAP 的 sha256 由门禁逐个与同目录
`.hap.sha256` 核对：

| app | HAP | sha256 |
|---|---|---|
| complex | `tools/apps/complex/dist/entry-default-signed.hap` | `70e2f28cc4f121bc97846856cc9da4e46cb54dede1bbcf91a5e7eb253de5e937` |
| components | `tools/apps/components/dist/entry-default-signed.hap` | `424eaf47a6c3d134190507e1554b7ed90b45454f39098448aa0d286ea521d714` |
| multi-module | `tools/apps/multi-module/dist/entry-default-signed.hap` | `8289a3747b3bde26fd178b198b801f894df76378ab7397bf632f5671884d3581` |

**P8-A 不是 D0/D1 验收变更**。当前 strict 门禁是红的；run-all 用的是 baseline
棘轮（见 §6）。P8-B 每实现一个全局，必须同步删基线行，直到基线为空。

2026-12-26 复核修订：provenance 先抹掉注释、shape 改为编译后真实调用形态、
present 名字必须命中 `implemented.txt`/`runtime-provided.txt`（否则
`HAPSIM-P8-UNASSERTED-PRESENT`）、sentinel 改为逐 app 计数、baseline 拒绝重复
`(app,record,name)`；仍不新增任何 facade 语义、不改契约/HAP/P7 证据 sha。

## 2. 方法

### 2.1 输入与 per-record 解析

门禁用 Python `zipfile` 直接读 HAP，不信任工作区里的中间产物：

1. 校验 `<hap>.sha256`；
2. 从 `module.json` 取 `abilities[].srcEntry`，从
   `resources/base/profile/main_pages.json` 取 `pages`；两者各自映射成模块
   record：
   - page `pages/Index` → `entry.src.main.ets.pages.Index`
   - ability `./ets/entryability/EntryAbility.ets` →
     `entry.src.main.ets.entryability.EntryAbility`
3. 用 `ark_disasm` 反汇编 HAP 内的 `ets/modules.abc`；
4. 以 `.function ... &<record>&` 行作为当前 record，只收集
   `entry.src.main.ets.pages.*` 与 `entry.src.main.ets.entryability.*`，
   记录每条 record 里 `tryldglobalbyname 0x..., "NAME"` 的**首次出现顺序**
   与**调用次数**；
5. manifest 里的 page/ability 在 record 集合中缺失 → 门禁红
   （`HAPSIM-P8-RECORD-MISSING`）；反过来的意外 record 也红
   （`HAPSIM-P8-RECORD-UNEXPECTED`），不会静默漏页。

**覆盖口径**：gate 的输入是**已入库 HAP 的 manifest**，不是源码树。complex 的
committed HAP 只有 3 个 page（Index/Detail/Settings）+ 1 个 ability
（EntryAbility）。源码树里另有 P7-B 的 `pages/Fidelity.ets` 与
`entryability/FidelityAbility.ets`（保真度对照用），它们**没有打进**该 HAP，
因此不在 9 entries 内；`Fidelity.ets` 只用 `Column`/`Text`（均已实现），
`FidelityAbility` 只用 `JSON`/模块导入，不新增缺失名字。本文所有
“6 pages / 9 entries”都是 committed HAP 口径，**不表示**覆盖了源码树里的
每个 `.ets` 页。`check_record_coverage` 只核对 HAP manifest 与 HAP record
集合的一致性，不把源码文件当作输入。

源码 grep **只用于文档 provenance**，不用于判定“缺失”。

### 2.2 真执行探针

每个 app 生成一个 plain JS 源（es2abc 可编译，无装饰器），为该 app 的每条
record 生成一个函数；函数体对每个全局做**直接标识符引用**：

```js
try { var v = Button; if (typeof v === "undefined") missing.push("Button");
      else present.push("Button"); }
catch (e) { if (e && e.name === "ReferenceError") missing.push("Button");
            else throw e; }
```

不用 `typeof Button` 单独判定：`var v = Button` 走的是真实的
`tryldglobalbyname` 绑定，不存在时是真正的 `ReferenceError`。用
`HAPSIM_PAGE_SOURCE=<probe.js> arkts/page/build.sh` 编译，再复用
`evidence-o5/d1_frame.sh` 的 host pack/libffrt 处理生成 conf，把
`arkui_page_abc/_exports` 指向 probe abc，直接运行
`native/engine/out/hapsim_engine_ohos`。每次引擎调用 `timeout 30`，整段脚本
预算 110s，run-all 外层再包 `timeout 120`。

`arkuiRender()` 依次调用所有 record 函数并输出逐项事件；引擎 rc 不是唯一
判据（probe 自身不抛异常时 rc=0），门禁解析 stdout 的 `HAPSIM-P8-*` 事件。

### 2.3 反作弊

- 探针里**每个 app** 额外加载一个不存在的名字
  `__hapsim_p8_absent_global__`；每个 app 必须恰好一条 `record=sentinel`
  的 MISSING（共 `len(APPS)=3` 条），任何 sentinel PRESENT →
  `HAPSIM-P8-SENTINEL-PRESENT`，每 app 的计数不符 →
  `HAPSIM-P8-SENTINEL-FAIL app=... missing=N present=M`，都直接红。不能靠
  一个 app 的正常掩盖另一个 app 的兜底。
- **present 必须有归属（实现且有断言，或运行时自带）**：每个 record 的每个
  `GLOBAL-PRESENT`（sentinel 除外）都必须出现在 `tools/p8/implemented.txt`
  （已实现且断言表覆盖）或 `tools/p8/runtime-provided.txt`（镜像运行时自带，
  不是 facade 安装）中；否则打印 `HAPSIM-P8-UNASSERTED-PRESENT app=...
  record=... name=...` 并红，baseline 模式同样适用。这样“把未实现的名字装成
  空对象/Proxy”或“先装名字后补语义”都会被挡住。
- `tools/p8/facade-assertions.tsv` 为当前 3 个已实现全局各写形态断言；
  `tools/p8/implemented.txt` 列出这 3 个名字。断言被编译进 probe，由引擎在
  facade 安装后真实求值；删除任一行 → 门禁打印
  `HAPSIM-P8-ASSERTION-MISSING name=<n>` 并红。
- 断言只描述现有 `ViewPU/Column/Text`，不引入新语义。

### 2.4 复现命令

```bash
# 使用面 TSV（app / record / kind / name / calls / pa-line / provenance）
python3 tools/p8/p8_surface.py extract

# strict：当前必须红
tests/integration/p8-facade-gate.sh

# 基线棘轮：run-all 使用的绿色模式
tests/integration/p8-facade-gate.sh --baseline tools/p8/expected-gap.tsv

# 断言删除突变自检
tests/integration/p8-facade-gate-mutation.sh
```

## 3. 数字

全部数字来自 2026-12-26 对本机已入库 HAP 的实跑（不是源码 grep，也不是硬编码）：

| 项 | 值 | 说明 |
|---|---:|---|
| app | 3 | complex / components / multi-module |
| page | 6 | committed HAP manifest：complex 3、components 2、multi-module 1 |
| ability | 3 | 每个 committed HAP 1 个 `EntryAbility` |
| entry（page+ability record） | 9 | 一次引擎运行覆盖一个 app 的全部 record；不含源码树里未入 HAP 的 Fidelity 页/ability |
| 全局面加载点 | 437 | 9 条 record 内 `tryldglobalbyname` 调用点 |
| app 全局并集 | 27 | 三个 app 的 per-record 并集 |
| merged（并入 ams） | 71 | ams 68 个名字 / 1690 调用点，重叠 24 → 27+68-24=71 |
| 运行时 present | 5 | `ViewPU, Column, Text, JSON, Reflect` |
| 缺失并集 | 22 | 27 - 5 |
| per-record 缺失行 | 59 | 同一名字在多个 record 缺失会重复计行 |
| complex 缺失 | 17 个名字 / 121 调用点 | 旧文档的“18”见下 |

逐 app 缺失：components 14 个名字 / 60 调用点；multi-module 5 个名字 / 5 调用点。

### 3.1 旧“18”的订正

`tools/apps/complex/evidence-o5/fidelity/capability-gap.md`（P7-B ②）写过
complex “18 个 facade 没有”。本次实测是 **17**。原因是旧表把运行时自带的
`Reflect` 算成缺失；`Reflect` 在本机镜像运行时里实测 present（探针直接
引用成功），不应计入缺失。**不要为了凑 18 把 `Reflect` 写成缺失。**

旧文用的是 app 内 gitignored 的重新构建 HAP，且是整 abc 的粗口径；P8 用的
是入库 HAP + per-record 解析，并把 ability record 一并纳入，所以名字总数
（22）与调用点（259 条 record 内加载点）不与旧表逐项相等；可比的结论只有
“运行时自带的不算 facade 差距”这一条。

### 3.2 运行时自带，不是 facade 责任

`JSON/Math/Boolean/Number/String/Map/Promise/console` 由镜像 ArkTS 运行时
自带；`Reflect` 同样自带且实测 present。它们出现在 ams 或 app 的加载面里，
但不属于 facade 缺口。`setTimeout` 实测缺失（不在本机运行时全局里），因此
仍在 22 个缺失中。

## 4. 全量表（71 个名字）

表说明：

- `app calls`：三个 app 的 9 条 record 内调用点之和；0 表示只在 ams 里出现。
- `ams calls`：`spikes/p5d/ams-globals.txt` 的 1690 点普查。
- `provenance`：源码优先（该 record 自己的 `.ets` 代码行）。查找前先抹掉
  `/* ... */` 块注释与 `//` 行注释（保留换行，行号不变）；名字只在注释里出现
  时**不算**源码使用，回退到构建产物 `ets/modules.abc` 的 record + 反汇编行。
  编译生成的名字（`ViewPU`、`ObservedProperty*PU`、`SubscriberManager`、
  `ViewStackProcessor`、`registerNamedRoute`、`Reflect` 等）同样走构建产物
  provenance；ams-only 名字写普查文件行号。
- `shape` 是编译后全局的真实调用形态：
  - `component object`：组件命名空间对象，页面代码调用
    `Name.create(...)` / `Name.createWithLabel(...)` / `Name.pop()` 与
    modifier 静态方法（`fontSize`/`onClick` 等）；不是 JS 构造器。
  - `static object`：静态对象，调用 `Get()/delete()`（`SubscriberManager`）、
    `StartGetAccessRecordingFor()/StopGetAccessRecording()`（`ViewStackProcessor`）
    或 `show()`（`AlertDialog`），不用 `new`。
  - `constructor`：以 `new`/构造器调用创建（`ViewPU`、`ObservedProperty*PU`、
    `SynchedProperty*PU`、`LocalStorage`、`Scroller` 等）。
  - `function`：直接作为函数调用（`registerNamedRoute`、`setTimeout`、
    `loadDocument`、`getContext`）。
  - `enum/property`：枚举/属性命名空间（`FontWeight.Bold`、`ImageFit.Contain` 等）。
  - `runtime object`：镜像运行时自带的 ES/JS 对象（`JSON`/`Reflect`/`console`/`Math`），
    不是 facade 安装。
  - `internal object`：编译器内部对象（`__Common__`）。
- 分级：**A** = complex 页面跑起来必需；**B** = components/multi 额外覆盖；
  **C** = ams-only / 可选全覆盖。

| global | shape | app calls | ams calls | provenance | 分级 | 最低语义需求 | 伴随能力 |
|---|---|---:|---:|---|---|---|---|
| `JSON` | runtime object | 9 | 63 | `tools/apps/complex/entry/src/main/ets/entryability/EntryAbility.ets:22` | A | 运行时自带；JSON.stringify/parse，用于日志与参数 | 无（ES 内建） |
| `ObservedPropertySimplePU` | constructor | 5 | 30 | `tools/apps/complex/dist/entry-default-signed.hap:ets/modules.abc record=entry.src.main.ets.pages.Detail pa-line=663` | A | 构造器 new(value, owner, name)；get/set/notifyPropertyHasChanged；简单值状态 | 观察（@State）、ViewPU |
| `SubscriberManager` | static object | 6 | 13 | `tools/apps/complex/dist/entry-default-signed.hap:ets/modules.abc record=entry.src.main.ets.pages.Detail pa-line=812` | A | 静态对象；Get(id)/delete(id)/id__(...)；订阅者登记与清理 | 观察、ViewPU 生命周期 |
| `Column` | component object | 59 | 37 | `tools/apps/complex/entry/src/main/ets/pages/Detail.ets:29` | A | 对象 create(options)/pop；纵向容器，子节点顺序入栈 | 布局（尺寸/间距）、子节点树 |
| `Text` | component object | 159 | 212 | `tools/apps/complex/entry/src/main/ets/pages/Detail.ets:30` | A | 对象 create(value, options)/pop；文本节点 | 布局/文本测量、字体 |
| `Button` | component object | 56 | 79 | `tools/apps/complex/entry/src/main/ets/pages/Detail.ets:51` | A | 对象 createWithLabel(label, options)/pop；按钮 + onClick | 事件（onClick）、布局、文本 |
| `HorizontalAlign` | enum/property | 5 | 2 | `tools/apps/complex/entry/src/main/ets/pages/Detail.ets:65` | A | 枚举 Start/Center/End；.alignItems() 参数 | 布局 |
| `FontWeight` | enum/property | 7 | 24 | `tools/apps/complex/entry/src/main/ets/pages/Detail.ets:33` | A | 枚举 Lighter/Normal/Regular/Medium/Bold/Bolder；.fontWeight() 参数 | 字体/布局 |
| `ViewPU` | constructor | 18 | 44 | `tools/apps/complex/dist/entry-default-signed.hap:ets/modules.abc record=entry.src.main.ets.pages.Detail pa-line=1494` | A | 函数构造器 (parent, localStorage, elmtId)；observeComponentCreation2(cb)/aboutToBeDeleted()；编译器把 finalizeConstruction 挂到 prototype | 观察/状态、生命周期 |
| `Reflect` | runtime object | 6 | 13 | `tools/apps/complex/dist/entry-default-signed.hap:ets/modules.abc record=entry.src.main.ets.pages.Detail pa-line=1508` | A | 运行时自带；编译器用 Reflect.set/get 挂 prototype 方法 | 无（ES 内建） |
| `registerNamedRoute` | function | 6 | 6 | `tools/apps/complex/dist/entry-default-signed.hap:ets/modules.abc record=entry.src.main.ets.pages.Detail pa-line=1578` | A | 函数 (builder, name, ...)；为 @Entry 页面注册路由构造器 | 路由、@Entry/@Component 编译产物 |
| `ObservedPropertyObjectPU` | constructor | 3 | 18 | `tools/apps/complex/dist/entry-default-signed.hap:ets/modules.abc record=entry.src.main.ets.pages.Index pa-line=1725` | A | 构造器 new(value, owner, name)；get/set/notify；对象值状态 | 观察、ViewPU |
| `setTimeout` | function | 1 | 0 | `tools/apps/complex/entry/src/main/ets/pages/Index.ets:28` | A | 函数 (cb, ms, ...args)；一次性定时器 | 事件循环/定时器 |
| `Row` | component object | 6 | 41 | `tools/apps/complex/entry/src/main/ets/pages/Index.ets:42` | A | 对象 create(options)/pop；横向容器 | 布局、子节点树 |
| `Image` | component object | 12 | 100 | `tools/apps/complex/entry/src/main/ets/pages/Index.ets:58` | A | 对象 create(src, options)/pop；图像节点 + 尺寸/ImageFit | $r 资源/媒体、布局/测量 |
| `List` | component object | 12 | 3 | `tools/apps/complex/entry/src/main/ets/pages/Index.ets:79` | A | 对象 create(options)/pop；可滚动列表 + ListItem | 滚动/手势、布局、子节点 |
| `ForEach` | component object | 9 | 15 | `tools/apps/complex/entry/src/main/ets/pages/Index.ets:80` | A | 对象 create(arr, itemBuilder, keyGen)/pop；把数组展开为重复子组件 | 布局、键/diff、子节点 |
| `ImageFit` | enum/property | 2 | 3 | `tools/apps/complex/entry/src/main/ets/pages/Index.ets:62` | A | 枚举 Contain/Cover/Fill/None/ScaleDown；.objectFit() 参数 | 布局/图像 |
| `ListItem` | component object | 18 | 34 | `tools/apps/complex/entry/src/main/ets/pages/Index.ets:81` | A | 对象 create(options)/pop；List 子项 | 布局、滚动 |
| `ViewStackProcessor` | static object | 6 | 318 | `tools/apps/complex/dist/entry-default-signed.hap:ets/modules.abc record=entry.src.main.ets.pages.Index pa-line=3275` | A | 对象；编译器栈记账 StartGetAccessRecordingFor(id)/StopGetAccessRecording()（本批 HAP 仅此两项） | 观察/布局、ViewPU |
| `Toggle` | component object | 5 | 0 | `tools/apps/complex/entry/src/main/ets/pages/Settings.ets:42` | A | 对象 create(options)/pop；开关 + onChange | 事件（onChange）、状态、布局 |
| `ToggleType` | enum/property | 1 | 0 | `tools/apps/complex/entry/src/main/ets/pages/Settings.ets:42` | A | 枚举 Checkbox/Switch/Button；Toggle({type}) | 布局/事件 |
| `Swiper` | component object | 10 | 7 | `tools/apps/components/entry/src/main/ets/pages/Detail.ets:36` | B | 对象 create(options)/pop；分页容器 | 滚动/手势、布局 |
| `FlexAlign` | enum/property | 3 | 23 | `tools/apps/components/entry/src/main/ets/pages/Detail.ets:45` | B | 枚举 Start/Center/End/SpaceBetween/SpaceAround/SpaceEvenly | 布局 |
| `Grid` | component object | 9 | 9 | `tools/apps/components/entry/src/main/ets/pages/Index.ets:65` | B | 对象 create(options)/pop；网格容器 + columnsTemplate | 布局/滚动 |
| `GridItem` | component object | 3 | 5 | `tools/apps/components/entry/src/main/ets/pages/Index.ets:67` | B | 对象 create(options)/pop；Grid 子项 | 布局 |
| `TextAlign` | enum/property | 1 | 16 | `tools/apps/components/entry/src/main/ets/pages/Index.ets:74` | B | 枚举 Start/Center/End；.textAlign() 参数 | 文本/布局 |
| `Flex` | component object | 0 | 151 | `spikes/p5d/ams-globals.txt:23` | C | 对象 create(options)/pop；弹性容器 | 布局 |
| `console` | runtime object | 0 | 121 | `spikes/p5d/ams-globals.txt:24` | C | 运行时自带（日志） | 无（运行时） |
| `If` | component object | 0 | 45 | `spikes/p5d/ams-globals.txt:28` | C | 对象 create(cond, thenBuilder, elseBuilder)/pop；条件渲染 | 布局、子节点 |
| `ItemAlign` | enum/property | 0 | 36 | `spikes/p5d/ams-globals.txt:32` | C | 枚举 Auto/Start/Center/End/Stretch/Baseline | 布局 |
| `FlexDirection` | enum/property | 0 | 18 | `spikes/p5d/ams-globals.txt:38` | C | 枚举 Row/RowReverse/Column/ColumnReverse | 布局 |
| `LocalStorage` | constructor | 0 | 17 | `spikes/p5d/ams-globals.txt:39` | C | 构造器；页面级 LocalStorage 状态容器 | 状态、页面路由 |
| `Scroll` | component object | 0 | 16 | `spikes/p5d/ams-globals.txt:41` | C | 对象 create(scroller, options)/pop；滚动容器 | 滚动/手势、布局 |
| `Math` | runtime object | 0 | 16 | `spikes/p5d/ams-globals.txt:42` | C | ES 内建 | 无（ES 内建） |
| `loadDocument` | function | 0 | 15 | `spikes/p5d/ams-globals.txt:43` | C | 函数 (url)；按需加载页面/组件 | 路由/模块加载 |
| `Number` | constructor | 0 | 14 | `spikes/p5d/ams-globals.txt:45` | C | ES 内建 | 无（ES 内建） |
| `TextOverflow` | enum/property | 0 | 12 | `spikes/p5d/ams-globals.txt:48` | C | 枚举 None/Clip/Ellipsis | 文本/布局 |
| `Stack` | component object | 0 | 11 | `spikes/p5d/ams-globals.txt:49` | C | 对象 create(options)/pop；层叠容器 | 布局 |
| `Panel` | component object | 0 | 8 | `spikes/p5d/ams-globals.txt:51` | C | 对象 create(options)/pop；半模态面板 | 面板/手势、布局 |
| `ButtonType` | enum/property | 0 | 8 | `spikes/p5d/ams-globals.txt:52` | C | 枚举 Capsule/Circle/Normal | 布局 |
| `Alignment` | enum/property | 0 | 8 | `spikes/p5d/ams-globals.txt:53` | C | 枚举 TopStart..BottomEnd | 布局 |
| `UIExtensionComponent` | component object | 0 | 7 | `spikes/p5d/ams-globals.txt:54` | C | 对象 create(options)/pop；嵌入式扩展组件 | 扩展 Ability/窗口 |
| `DialogAlignment` | enum/property | 0 | 7 | `spikes/p5d/ams-globals.txt:56` | C | 枚举 Top..Bottom | 对话框/窗口 |
| `Checkbox` | component object | 0 | 7 | `spikes/p5d/ams-globals.txt:57` | C | 对象 create(options)/pop；复选框 | 事件、状态、布局 |
| `AppStorage` | static object | 0 | 7 | `spikes/p5d/ams-globals.txt:58` | C | 静态对象；应用级状态容器（Get/Set/Link 等） | 应用级状态/持久化 |
| `RelativeContainer` | component object | 0 | 6 | `spikes/p5d/ams-globals.txt:60` | C | 对象 create(options)/pop；相对布局容器 | 布局 |
| `DialogButtonStyle` | enum/property | 0 | 6 | `spikes/p5d/ams-globals.txt:61` | C | 枚举 Default/Highlight | 对话框 |
| `__Common__` | internal object | 0 | 4 | `spikes/p5d/ams-globals.txt:63` | C | 编译器内部公共运行时对象（非页面 API） | 无（编译器内部） |
| `getContext` | function | 0 | 3 | `spikes/p5d/ams-globals.txt:64` | C | 函数；取得 Ability/应用上下文 | Ability/上下文 |
| `VerticalAlign` | enum/property | 0 | 3 | `spikes/p5d/ams-globals.txt:65` | C | 枚举 Top/Center/Bottom | 布局 |
| `Visibility` | enum/property | 0 | 2 | `spikes/p5d/ams-globals.txt:68` | C | 枚举 Visible/Hidden/None | 布局/渲染 |
| `SynchedPropertySimpleOneWayPU` | constructor | 0 | 2 | `spikes/p5d/ams-globals.txt:69` | C | 构造器；单向同步状态（@Prop） | 观察/同步（@Prop） |
| `String` | constructor | 0 | 2 | `spikes/p5d/ams-globals.txt:70` | C | ES 内建 | 无（ES 内建） |
| `Map` | constructor | 0 | 2 | `spikes/p5d/ams-globals.txt:71` | C | ES 内建 | 无（ES 内建） |
| `LazyForEach` | component object | 0 | 2 | `spikes/p5d/ams-globals.txt:72` | C | 对象 create(dataSource, itemBuilder, keyGen)/pop；按需创建子组件 | 布局、数据源、键/diff |
| `EdgeEffect` | enum/property | 0 | 2 | `spikes/p5d/ams-globals.txt:74` | C | 枚举 Spring/Fade/None | 滚动/手势 |
| `DialogButtonDirection` | enum/property | 0 | 2 | `spikes/p5d/ams-globals.txt:75` | C | 枚举 Auto/Horizontal/Vertical | 对话框 |
| `Color` | enum/property | 0 | 2 | `spikes/p5d/ams-globals.txt:76` | C | 枚举 White/Black/Blue/...（颜色常量） | 样式/渲染 |
| `Boolean` | constructor | 0 | 2 | `spikes/p5d/ams-globals.txt:77` | C | ES 内建 | 无（ES 内建） |
| `SynchedPropertyObjectTwoWayPU` | constructor | 0 | 1 | `spikes/p5d/ams-globals.txt:78` | C | 构造器；双向同步对象状态（@Link） | 观察/同步（@Link） |
| `Scroller` | constructor | 0 | 1 | `spikes/p5d/ams-globals.txt:79` | C | 构造器；滚动控制器（scrollTo 等） | 滚动/手势、布局 |
| `ScrollDirection` | enum/property | 0 | 1 | `spikes/p5d/ams-globals.txt:80` | C | 枚举 Vertical/Horizontal | 滚动/布局 |
| `Promise` | constructor | 0 | 1 | `spikes/p5d/ams-globals.txt:81` | C | ES 内建 | 无（ES 内建） |
| `PanelType` | enum/property | 0 | 1 | `spikes/p5d/ams-globals.txt:82` | C | 枚举 Minibar/Foldable/Temporary | 面板 |
| `PanelHeight` | enum/property | 0 | 1 | `spikes/p5d/ams-globals.txt:83` | C | 枚举 WrapContent | 面板/布局 |
| `ObservedObject` | constructor | 0 | 1 | `spikes/p5d/ams-globals.txt:84` | C | 构造器；@Observed 装饰器运行时包装 | 观察（@Observed） |
| `CustomDialogController` | constructor | 0 | 1 | `spikes/p5d/ams-globals.txt:85` | C | 构造器；自定义弹窗控制器 | 对话框、路由/窗口 |
| `Context` | constructor | 0 | 1 | `spikes/p5d/ams-globals.txt:86` | C | 构造器；应用/Ability 上下文 | Ability/窗口/资源 |
| `BarState` | enum/property | 0 | 1 | `spikes/p5d/ams-globals.txt:87` | C | 枚举 Off/On/Auto | 窗口/状态栏 |
| `AlertDialog` | static object | 0 | 1 | `spikes/p5d/ams-globals.txt:88` | C | 静态对象；show(...)；系统弹窗 | 对话框/窗口 |

**装饰器不是全局**：`@Entry`/`@Component`/`@State` 由 hvigor/es2abc 展开成
上面这些全局调用，自身不产生全局加载。它们编译到：

| 装饰器 | 编译产物（本批 HAP 实测） |
|---|---|
| `@Entry` | `registerNamedRoute` + 页面构造器；页面 record 的 `func_main_0` |
| `@Component` | `ViewPU` 子类（`ViewPU` 构造器 + `Reflect.set(ViewPU.prototype, "finalizeConstruction", ...)`） |
| `@State` | `ObservedPropertySimplePU`（值）/ `ObservedPropertyObjectPU`（对象） |
| 状态订阅/更新 | `SubscriberManager`（`Get`/`delete`/`id__`）、`ViewStackProcessor`（`StartGetAccessRecordingFor`/`StopGetAccessRecording`） |

## 5. 伴随能力与非全局面（只登记，不实现）

这些不是全局加载，未计入 22 个缺失：

- 模块 import：`router.pushUrl/pushUrl/back/getParams`（`@kit.ArkUI`）、
  `hilog`（`@kit.PerformanceAnalysisKit`）；
- 资源：`$r('app.string.*')`、`$r('app.media.*')`（编译进 resource index，
  不是全局）；
- Ability/窗口：`UIAbility`、`window`、`onWindowStageCreate` 等生命周期；
- 布局/渲染伴随面：尺寸、字体、文本测量、颜色、事件（`onClick`/`onChange`）、
  滚动/手势、状态栏。

P8-B 若要真的跑起页面，组件构造器之外必须同时补观察（`ObservedProperty*PU`
/`SubscriberManager`）、布局/测量与资源加载；只补构造器会让页面在下一个缺失
全局处继续 `ReferenceError`。

## 6. 门禁

### 6.1 文件、模式、退出码

| 文件 | 作用 |
|---|---|
| `tools/p8/p8_surface.py` | `extract`（TSV 普查）/ `gate`（probe + 引擎 + 断言） |
| `tools/p8/facade-assertions.tsv` | 已实现全局的形态断言（TSV：name<TAB>JS 表达式[<TAB>detail]） |
| `tools/p8/implemented.txt` | 当前 facade 已实现的全局（本批恰 3 个） |
| `tools/p8/runtime-provided.txt` | 镜像运行时自带、不是 facade 安装的全局（本批 `JSON`、`Reflect`）；present 时必须命中此表或 `implemented.txt` |
| `tools/p8/expected-gap.tsv` | 59 行基线（`app<TAB>record<TAB>name<TAB>calls`；重复 `(app,record,name)` 直接拒绝） |
| `tests/integration/p8-facade-gate.sh` | strict 默认；`--baseline` / `--assertions` |
| `tests/integration/p8-facade-gate-mutation.sh` | 断言删除突变自检 |

退出码：0 绿（baseline 完全一致、断言全 ok、无 unasserted present、sentinel
逐个正确）、1 红（缺失/漂移/断言失败/`UNASSERTED-PRESENT`/sentinel 失败/
probe 失败）、2 前置缺失（sysroot/engine/cli/es2abc/ark_disasm/基线/断言表/
implemented/runtime-provided）。前置缺失**不伪装成功**。

### 6.2 strict 当前红

`tests/integration/p8-facade-gate.sh` 逐个打印缺失（每个 app 一个 sentinel
MISSING 行另计）并 exit 1。截取：

```text
HAPSIM-P8-ENTRY app=complex record=entry.src.main.ets.pages.Index globals=20 present=5 missing=15 appStarted=false
HAPSIM-P8-GLOBAL-MISSING app=complex record=entry.src.main.ets.pages.Index name=ObservedPropertySimplePU calls=2 appStarted=false
HAPSIM-P8-GLOBAL-MISSING app=complex record=entry.src.main.ets.pages.Index name=ViewStackProcessor calls=1 appStarted=false
...
HAPSIM-P8-ASSERT name=ViewPU status=ok detail=constructor-observeComponentCreation2
HAPSIM-P8-ASSERT name=Column status=ok detail=object-create-pop
HAPSIM-P8-ASSERT name=Text status=ok detail=object-create-pop
HAPSIM-P8-FACADE-GAP apps=3 entries=9 pages=6 abilities=3 sites=437 globals=27 missing-unique=22 appStarted=false
HAPSIM-P8-FACADE-GATE-STRICT-RED missing=59 unique=22 appStarted=false
```

### 6.3 baseline 绿

```text
HAPSIM-P8-FACADE-GATE-BASELINE-OK missing=59 unique=22 appStarted=false
```

`--baseline` 要求观察到的 `(app, record, name, calls)` 四元组集合与基线**逐行
相等**：出现新缺失、调用数变化、或某个基线名字意外 present 都 exit 1，并打印
`HAPSIM-P8-BASELINE-NEW` / `HAPSIM-P8-BASELINE-STALE`。基线里有重复的
`(app, record, name)` 行时直接以 `HAPSIM-P8-BASELINE-BAD ... detail=duplicate-key`
红，避免 set 比较吞掉重复、掩盖漂移。这是 run-all 的绿色棘轮：P8-B 每实现
一个全局，实现 commit 同步删基线行，直到空。

### 6.4 断言、present 归属与 sentinel

- `implemented.txt` 中每个名字必须在断言表里至少有一行；缺失 →
  `HAPSIM-P8-ASSERTION-MISSING name=<n>`，红；
- 断言表达式由引擎求值，任一失败 → `HAPSIM-P8-ASSERT ... status=fail`，红；
- 每个 record 的每个 PRESENT（sentinel 除外）必须属于
  `implemented.txt ∪ runtime-provided.txt`，否则
  `HAPSIM-P8-UNASSERTED-PRESENT app=... record=... name=...`，strict 与
  baseline 都红；
- 每个 app 必须恰好一条 `record=sentinel` 的 MISSING，且不能有 sentinel
  PRESENT；present →
  `HAPSIM-P8-SENTINEL-PRESENT app=... record=sentinel name=...`，计数不符 →
  `HAPSIM-P8-SENTINEL-FAIL app=... missing=N present=M`，红。

### 6.5 突变红（四条，均已实跑）

1. **断言删除**（`tests/integration/p8-facade-gate-mutation.sh`）：把
   `Text` 行从断言表复制件中删掉，`--assertions <tmp> --baseline ...` 必须
   exit 1 且日志含：

   ```text
   HAPSIM-P8-ASSERTION-MISSING name=Text
   ```

   再用原断言表跑 baseline 必须 exit 0 且含
   `HAPSIM-P8-FACADE-GATE-BASELINE-OK`。脚本最后打印
   `HAPSIM-P8-MUTATION-OK mutation=Text-assertion-removed
   assertion-missing-rc=1 restored-rc=0`。

2. **安装突变**（手工执行，不提交）：临时删除
   `arkts/bootstrap/bootstrap.js` 的 `globalThis.Text = Text;`，strict 输出
   6 条 `HAPSIM-P8-GLOBAL-MISSING ... name=Text`（每个 page record 一条）与
   `HAPSIM-P8-ASSERT name=Text status=fail`，`missing-unique` 从 22 变 23。
   用 `/tmp` 备份恢复后 `cmp` 逐字节一致；`git status` 不显示该文件的改动。

3. **UNASSERTED-PRESENT 自测**（临时文件，不提交）：把 `implemented.txt`
   复制成只含 `ViewPU/Column`、断言表复制件删掉 `Text` 行，baseline 模式
   exit 1，并逐 record 打印：

   ```text
   HAPSIM-P8-UNASSERTED-PRESENT app=complex record=entry.src.main.ets.pages.Index name=Text
   ...（6 个含 Text 的 page record）
   ```

   该次日志无 `BASELINE-NEW/STALE`、无 `ASSERTION-MISSING`，证明红来自
   “present 但无断言覆盖”；换回正式 `implemented.txt` + 断言表后 baseline 绿。
   另把 `runtime-provided.txt` 复制成只含 `JSON`，6 条 `Reflect` present
   全部变成 `HAPSIM-P8-UNASSERTED-PRESENT`（rc=1），证明该文件也是硬约束。

4. **sentinel 逐 app 自测**（不提交）：
   - 合成事件直接调用 `check_sentinel`：三 app 全 MISSING → 空；少一个 app
     的 MISSING → `HAPSIM-P8-SENTINEL-FAIL app=multi-module`；某 app PRESENT
     → `HAPSIM-P8-SENTINEL-PRESENT` + `SENTINEL-FAIL`；
   - 真实的端到端兜底：临时在 bootstrap 的 facade 安装处加
     `globalThis.__hapsim_p8_absent_global__ = {};`，baseline 模式 exit 1，
     输出 3 条 `HAPSIM-P8-SENTINEL-PRESENT app=...` 与 3 条
     `HAPSIM-P8-SENTINEL-FAIL app=... missing=0 present=1`；`/tmp` 备份恢复后
     `cmp` 一致，`git status` 无 `arkts/` 改动。

### 6.6 run-all 接入

在 `tests/integration/run-all.sh` 的 image sysroot 分支内（P5-D1 之后）：
`timeout 120 p8-facade-gate.sh --baseline ... | tail -1` 与
`timeout 120 p8-facade-gate-mutation.sh | tail -1`。两段合计约 1s。

### 6.7 逐 record 基线（59 行）

| app | record | global | calls |
|---|---|---|---:|
| complex | `entry.src.main.ets.pages.Index` | `ObservedPropertySimplePU` | 2 |
| complex | `entry.src.main.ets.pages.Index` | `ObservedPropertyObjectPU` | 1 |
| complex | `entry.src.main.ets.pages.Index` | `setTimeout` | 1 |
| complex | `entry.src.main.ets.pages.Index` | `SubscriberManager` | 1 |
| complex | `entry.src.main.ets.pages.Index` | `Row` | 3 |
| complex | `entry.src.main.ets.pages.Index` | `Image` | 6 |
| complex | `entry.src.main.ets.pages.Index` | `Button` | 24 |
| complex | `entry.src.main.ets.pages.Index` | `List` | 6 |
| complex | `entry.src.main.ets.pages.Index` | `ForEach` | 3 |
| complex | `entry.src.main.ets.pages.Index` | `HorizontalAlign` | 1 |
| complex | `entry.src.main.ets.pages.Index` | `FontWeight` | 1 |
| complex | `entry.src.main.ets.pages.Index` | `ImageFit` | 1 |
| complex | `entry.src.main.ets.pages.Index` | `ListItem` | 6 |
| complex | `entry.src.main.ets.pages.Index` | `ViewStackProcessor` | 2 |
| complex | `entry.src.main.ets.pages.Index` | `registerNamedRoute` | 1 |
| complex | `entry.src.main.ets.pages.Detail` | `ObservedPropertySimplePU` | 1 |
| complex | `entry.src.main.ets.pages.Detail` | `SubscriberManager` | 1 |
| complex | `entry.src.main.ets.pages.Detail` | `Button` | 8 |
| complex | `entry.src.main.ets.pages.Detail` | `HorizontalAlign` | 1 |
| complex | `entry.src.main.ets.pages.Detail` | `FontWeight` | 1 |
| complex | `entry.src.main.ets.pages.Detail` | `registerNamedRoute` | 1 |
| complex | `entry.src.main.ets.pages.Settings` | `ObservedPropertySimplePU` | 1 |
| complex | `entry.src.main.ets.pages.Settings` | `ObservedPropertyObjectPU` | 1 |
| complex | `entry.src.main.ets.pages.Settings` | `SubscriberManager` | 1 |
| complex | `entry.src.main.ets.pages.Settings` | `Row` | 3 |
| complex | `entry.src.main.ets.pages.Settings` | `Toggle` | 5 |
| complex | `entry.src.main.ets.pages.Settings` | `List` | 6 |
| complex | `entry.src.main.ets.pages.Settings` | `ForEach` | 3 |
| complex | `entry.src.main.ets.pages.Settings` | `ListItem` | 12 |
| complex | `entry.src.main.ets.pages.Settings` | `Button` | 8 |
| complex | `entry.src.main.ets.pages.Settings` | `HorizontalAlign` | 1 |
| complex | `entry.src.main.ets.pages.Settings` | `FontWeight` | 2 |
| complex | `entry.src.main.ets.pages.Settings` | `ToggleType` | 1 |
| complex | `entry.src.main.ets.pages.Settings` | `ViewStackProcessor` | 4 |
| complex | `entry.src.main.ets.pages.Settings` | `registerNamedRoute` | 1 |
| components | `entry.src.main.ets.pages.Index` | `ObservedPropertyObjectPU` | 1 |
| components | `entry.src.main.ets.pages.Index` | `SubscriberManager` | 1 |
| components | `entry.src.main.ets.pages.Index` | `Image` | 6 |
| components | `entry.src.main.ets.pages.Index` | `Button` | 8 |
| components | `entry.src.main.ets.pages.Index` | `Grid` | 9 |
| components | `entry.src.main.ets.pages.Index` | `ForEach` | 3 |
| components | `entry.src.main.ets.pages.Index` | `HorizontalAlign` | 1 |
| components | `entry.src.main.ets.pages.Index` | `FontWeight` | 1 |
| components | `entry.src.main.ets.pages.Index` | `ImageFit` | 1 |
| components | `entry.src.main.ets.pages.Index` | `GridItem` | 3 |
| components | `entry.src.main.ets.pages.Index` | `TextAlign` | 1 |
| components | `entry.src.main.ets.pages.Index` | `registerNamedRoute` | 1 |
| components | `entry.src.main.ets.pages.Detail` | `SubscriberManager` | 1 |
| components | `entry.src.main.ets.pages.Detail` | `Swiper` | 10 |
| components | `entry.src.main.ets.pages.Detail` | `Button` | 8 |
| components | `entry.src.main.ets.pages.Detail` | `HorizontalAlign` | 1 |
| components | `entry.src.main.ets.pages.Detail` | `FontWeight` | 1 |
| components | `entry.src.main.ets.pages.Detail` | `FlexAlign` | 2 |
| components | `entry.src.main.ets.pages.Detail` | `registerNamedRoute` | 1 |
| multi-module | `entry.src.main.ets.pages.Index` | `ObservedPropertySimplePU` | 1 |
| multi-module | `entry.src.main.ets.pages.Index` | `SubscriberManager` | 1 |
| multi-module | `entry.src.main.ets.pages.Index` | `FlexAlign` | 1 |
| multi-module | `entry.src.main.ets.pages.Index` | `FontWeight` | 1 |
| multi-module | `entry.src.main.ets.pages.Index` | `registerNamedRoute` | 1 |

## 7. 分级建议与 P8-B 顺序

- **A（22 个名字）**：complex 必需。其中 `ViewPU/Column/Text` 已实现，
  `JSON/Reflect` 是运行时自带；真正要做的是其余 17 个名字（即 complex 的
  缺失集）。
- **B（5 个）**：components/multi 额外需要：`Swiper, FlexAlign, Grid,
  GridItem, TextAlign`。
- **C（44 个）**：仅 ams 普查出现；不在 P8-B 首批。

建议 P8-B 顺序：**先补观察/状态类（`ObservedPropertySimplePU`、
`ObservedPropertyObjectPU`、`SubscriberManager`、`ViewStackProcessor`、
`registerNamedRoute` 以及 `ViewPU` 的 `finalizeConstruction`/`aboutToBeDeleted`
接线），再补组件类（`Row/Button/Image/List/ListItem/ForEach/Toggle` 等）**。
理由：编译产物的 `initialRender` 先经过 ViewPU/状态/栈记账，再进入组件
`create/pop`；只补组件构造器，页面仍会在状态初始化处第一个 `ReferenceError`
终止。事件/布局/测量/资源伴随能力必须与对应组件同批推进，否则“全局 present”
不等于“页面可渲染”。本批不实现。

## 8. 已知边界

- probe 执行的是“从真实 HAP record 生成的逐全局加载入口”，**不是** app 页面
  `initialRender` 的真实渲染；本批没有任何语义，任何真实页面都会在第一个缺失
  全局处终止，所以 gate 用逐项 try/catch 报全量缺失。文档与提交里不得写成
  “已经执行了页面 build/渲染”。
- ability record 只做全局加载面普查，不执行 `onCreate`/`onWindowStageCreate`
  生命周期，也不触碰 `UIAbility`/window（见 §5）。
- 探针只加载标识符，不调用构造器/方法；若 P8-B 的 facade 构造器有副作用，
  门禁需要在实现批同步扩展调用形态（断言表是入口）。
- 缺失结论来自 host engine 实测；源码 grep 只出现在 provenance 列。
