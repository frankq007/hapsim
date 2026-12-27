# P8：ArkUI facade 真实使用面、宿主执行门禁与 P8-B 首批 entry

> §1–§8 是 P8-A（只清单+门禁，零新语义，基线 `1af0a41`）。§9 是 P8-B 首批：
> complex `pages/Index` 的**真实 entry** 与首帧 facade；它不改 P8-A 的
> strict/baseline 语义、不改 D0/D1 默认路径、不改 HAP。

## 1. 状态、基线、边界

本批**只做清单与门禁**：从 `tools/apps/` 下三个真实 app 的已入库 HAP 构建产物
抽取 ArkUI 全局实际使用面，与 `arkts/` 现有 facade 做差集，并新增一个**真的在
host 引擎里执行**的逐页/逐 ability 门禁。**没有实现任何新的全局语义**：

- 不改 `arkts/facade/facade.js` 的 D0 分支行为（它由 `arkts/bootstrap/build.sh`
  拼在 `bootstrap.js` 前），不改 `arkts/bootstrap/bootstrap.js` 的 D0 专属代码；
  不新增组件/状态/事件/布局；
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
棘轮（见 §6）。P8-B 在 **D0/D1 生产 facade（`arkts/bootstrap`）** 每实现一个
全局，必须同步删这条基线；§9 的 entry 独立 facade 尚不进入产品路径，有自己
的 `tools/p8/entry-expected.tsv`，不要拿它改这份加载面基线。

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
红，避免 set 比较吞掉重复、掩盖漂移。这是 run-all 的绿色棘轮：P8-B 在 **D0/D1 生产 facade** 每实现
一个全局，实现 commit 同步删基线行，直到空；§9 的 entry 独立 facade 不改
这份基线（它有自己的 entry 基线）。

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
   `arkts/facade/facade.js` 的 D0 分支 `globalThis.Text = Text;`（`else`
   块内；不是 P8 分支 `if (isP8)` 块里的同名安装行），strict 输出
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

## 9. P8-B 首批：complex Index 的真实 entry 与首帧 facade

### 9.1 状态与范围

2026-12-26 实跑，代码为 HEAD `5098775` 之上的 P8-B 工作树（未提交）。范围**只有**
committed complex HAP（sha256 `70e2f28c…e937`，门禁每次核对 `.sha256`）的
`entry.src.main.ets.pages.Index` **静态首帧**：

- 不重建/修改 HAP，不改 app 的 `.ets`，不改 record/replay 与 golden；
- 不改 `arkts/facade/facade.js` 的 D0 分支（它由 `arkts/bootstrap/build.sh`
  拼在 `bootstrap.js` 前，即 `--with-arkui` 的 facade），因此 `--with-arkui`
  默认路径的输出/事件/abc 逐字节不变（`p5d0.sh` 绿）；
- 新增 facade 只能由 entry 门禁的新 token 启用，见 §9.6。

Detail/Settings、动态 ForEach、List 滚动/虚拟化、`setTimeout` 与
`aboutToAppear` **都没有做**（§9.4）。这不是“complex 页面可渲染”的声明，
只到 Index 一次的初始渲染。

### 9.2 VM 前置实验（先做；结论：同一 VM 可行）

在镜像 1.1 运行时上，同一个 VM 先 `JSNApi::Execute` 一个 plain script abc
（facade），再 `ExecuteModuleBufferSecure` committed HAP 的 `ets/modules.abc`
Index record。实测结论：

1. **ohm URL 必须原样使用 panda record key**：
   `@bundle:&entry/src/main/ets/pages/Index&`（首尾 `&` 是 key 的一部分）。
   候选 `@bundle:entry/src/main/ets/pages/Index`、
   `@bundle:com.hapsim.p6complex/entry/src/main/ets/pages/Index` 等返回
   `MODULE ok=0 pending=0` + `FAIL stage=module reason=record-not-found`
   （没执行，也没有异常），不是“执行成功”；个别候选还让运行时
   `Aborted`（SIGABRT），同样不能当证据。
2. **无 facade 时真实失败**：完全不装 facade 时第一次是
   `HAPSIM-P8-ENTRY-EXCEPTION name=ReferenceError
   message="ViewPU is not defined"`，`stage=1`（HAP record 执行）；
   facade bring-up 中（已装 `ViewPU` 等）接下来实际观测到
   `registerNamedRoute is not defined`；突变时另观测到 `FontWeight`
   （见下）。门禁从异常文本自行解析名字，不预置候选。
3. **有 facade 时**：`FACADE ok=1 pending=0` 后 `MODULE ok=1 pending=0`，
   `HAPSIM-P8-ENTRY-FRAME frame=1 n=22`。两个 abc（脚本 + 模块）在同一 VM
   上依次执行成立。

重复观测（两层，均实跑）：① 同时删 `FontWeight` 的安装行与 `REQUIRED`
条目（模拟 facade 一致地“忘了”一个首帧真要用的名字）→ facade 自检通过，
真实 HAP record 仍在执行期抛 `ReferenceError`，门禁给
`MISSING name=FontWeight stage=1`；② 只删首帧不调用的 `SubscriberManager`
安装行（`REQUIRED` 保留）→ facade 自检给
`HAPSIM-P8-FACADE-FAIL reason=missing-global name=SubscriberManager`，host
`FACADE ok=0`，entry 红。两种都恢复后 strict 绿。缺失/失败名来自运行时与
facade 的真实检查，不是门禁猜的。

### 9.3 实现集合（P8-B 首批：shared `arkts/facade/facade.js` 的 P8 模式，当时 17 个全局）

> **P8-D 更新**：P8 模式在 P8-D 时是 **20 个全局**（不含 P8-E 才加入的
> `Toggle`/`ToggleType`）——在下面 17 个之上增加 `If`、
> `SynchedPropertySimpleOneWayPU`、`SynchedPropertySimpleTwoWayPU`；`ViewPU`
> 也从“只建一次树”升级为 elmtId 依赖记录 + partial update，`ForEach` 可变、
> `If` 可切换、生命周期可调用。语义与门禁以 [§11](#11-p8-d自己的-viewpu-语义partial-update结构控制生命周期)
> 为准；本节保留 P8-B 首帧的当时范围作为历史。
>
> **P8-E 更新**：P8-E 的 kit mock 链把 `Toggle`/`ToggleType` 加进 roster，
> P8 模式到 **22 个全局**（complex Settings 页的真实使用面）。
>
> **P8-F 更新**：P8 模式现在是 **27 个全局**——P8-E 的 22 个再加
> `Grid`/`GridItem`/`Swiper`/`FlexAlign`/`TextAlign`（第二次 committed app
> components 的真实使用面，见 [§13](#13-p8-fcomponents-app-覆盖gridgriditemswiperflexaligntextalign)）。
> 本节与下表仍是 P8-B 当时的 17 名历史记录，不回填。名单以
> `tools/p8/facade-required.txt` 与门禁打印的 `HAPSIM-P8-FACADE-OK globals=`
> 为准，不再手写第二份。提交 `4c2ea0f` 的信息写的是 “20 → 25”，但那时
> `Toggle`/`ToggleType` 已进入 roster，实际是 **22 → 27**；按 PM 决定提交
> 信息不改写，订正只落在文档与下面的 roster 门禁里。

> **P8-C 更新**：以下语义现已移入唯一实现 `arkts/facade/facade.js`；
> `arkts/p8/preload.js` 只是选择 P8 模式的薄壳，`tools/p8/entry_host.*`
> 已删除。执行者是产品 engine/runtime-shim（见 §10）。

facade 是**普通 script**（`es2abc` 不加 `--module`），由 engine 在
`ExecuteModuleBufferSecure` 之前用 `JSNApi::Execute` 执行。它只安装
下列名字，**没有** `{}`/Proxy 兜底：未实现的名字保持不存在，运行时照常抛
`ReferenceError`。安装完成后、打印 FACADE-OK 之前，facade 用自己的
`REQUIRED` 清单逐项检查 `typeof globalThis[name] !== "undefined"`：缺任何
一项打印 `HAPSIM-P8-FACADE-FAIL reason=missing-global name=<n>` 并抛错
（host 报 `FACADE ok=0`）。`HAPSIM-P8-FACADE-OK globals=` 由同一份
`REQUIRED` 生成，不存在第二份手写名单；这挡住了“首帧不调用某个全局，
删掉它的安装行 entry 仍绿”的台账错位。

| 全局 | 首帧语义 | 来源 |
|---|---|---|
| `ViewPU` | 构造器；`observeComponentCreation2` 立即回调一次；`forEachUpdateFunction` 按数组顺序逐项调用 itemGen；`aboutToBeDeleted` no-op | D0 已有，P8-B 独立脚本重新声明 |
| `Column`/`Text` | 节点 create/pop；`Text.create` 记录文本 | D0 已有 |
| `Row`/`Button`/`Image`/`List`/`ForEach` | 节点 create/pop；`Button.createWithLabel`；`Image` 无配对 pop（编译产物如此），用 auto-close 处理；modifier 方法记录值 | 本批新增 |
| `ListItem` | `create(builder, true)` 只进入 item builder 一次；忽略 deep-render 的再入 create，pop 由 itemGen 关闭，得到每项一个节点 | 本批新增 |
| `ObservedPropertySimplePU`/`ObservedPropertyObjectPU` | 构造器 + get/set/notify，无观察者登记 | 本批新增 |
| `SubscriberManager` | `Get/delete/id__/add` 最小静态对象；首帧不调用，但同一 record 的 `aboutToBeDeleted` 会加载 | 本批新增 |
| `ViewStackProcessor` | `StartGetAccessRecordingFor`/`StopGetAccessRecording`/`GetElmtIdToAccountFor`/`AllocateNewElmetIdForNextComponent` | 本批新增 |
| `FontWeight`/`HorizontalAlign`/`ImageFit` | 枚举值 | 本批新增 |
| `registerNamedRoute` | 调用 builder → `initialRender()` → flush 出树 | 本批新增 |

渲染面故意保守：modifier（`id/width/height/fontSize/fontColor/fontWeight/
backgroundColor/onClick/padding/objectFit/alignItems`）只**记录**到当前节点，
不测量、不布局。`onClick` 仍不派发（P8-D 用页面编译出的 setter 驱动状态，
不点按钮）。`aboutToAppear` 默认 preload 不调用；P8-D 的 fixture 驱动以
`lifecycle: true` 显式开启，见 §11。

complex Index 的 15 个缺失名中，本批覆盖 14 个；`setTimeout` 仍未实现，
且**首帧路径没有执行它**（它只出现在 `aboutToAppear` 的定时器设置里）。

### 9.4 当时仍未实现（P8-B 清单；P8-D 已补齐的部分见 §11）

P8-D 已把下面第 2 条（动态 ForEach 增删）、`aboutToAppear`（fixture 路径）
以及状态重渲染补上；其余仍是当前限制：

- Detail、Settings 两个页面（Settings 还缺 `Toggle`/`ToggleType`）；
- ~~动态 ForEach：只按初始数组顺序构建一次~~ → P8-D 清空并重建 rows（§11）；
- List 虚拟化与滚动、手势；
- 布局/测量、字体/颜色实际渲染、资源（`$r`）、`router`/`hilog`；
- `onClick` 等**事件派发**（P8-D 用编译 setter 驱动，不派发点击）；
- `setTimeout`/事件循环：**没有执行**；complex `aboutToAppear` 因此不调
  （fixture 的无依赖 `aboutToAppear`/`aboutToDisappear` 会执行）；
- `SubscriberManager` 的订阅登记仍是最小静态对象（partial update 由
  ObservedProperty/SynchedProperty 的依赖表完成，不靠它）。

### 9.5 entry 门禁与 P8-A 加载点门禁的区别

| | P8-A `p8-facade-gate.sh` | P8-B/P8-C `p8-facade-entry.sh` |
|---|---|---|
| 对象 | 3 个 committed HAP 的 9 条 page/ability record | complex HAP 的 `Index` 一条 record |
| 执行方式 | 生成 probe 脚本，逐全局 `try { var v = NAME }` | 产品 CLI `hapsim run --entry-ohm/--entry-preload-abc`；engine 先跑 preload script，再以 `ExecuteModuleBufferSecure` 执行 HAP `ets/modules.abc` |
| 判定 | per-record MISSING 普查 + present 归属 + 断言表 + sentinel | pending 异常 + UITree 节点下限（`n>=22`）+ 文本/顺序断言 |
| 当前状态 | **strict 红（59 行 / 22 唯一）**，baseline 绿；P8-C**未改动**其基线/断言表 | strict 绿；baseline 绿 |
| 红意味着 | 加载面仍有未实现/未归属的全局（跨 3 app） | 真实 entry 抛错、树为空/过小、标题或行文本缺失/错序、baseline 漂移 |

P8-A strict 仍红是**另一个断言对象**：它统计 3 个 app 的加载面，且 P8-C 按
spec 不更新它的 `implemented.txt`/`expected-gap.tsv`（P8-A 的 probe 仍是
host engine 的加载面普查，不因 shared facade 改变）。不能把 entry 绿解释成
P8-A 缺口已关闭。P8-C 后 strict 仍是 59 行 / 22 唯一，未增加。

entry 门禁固定断言（常量在 `tools/p8/p8_entry.py`，来源是 committed
`Index.ets` 首帧）：

- `n >= 22`（P8-C 产品入口守卫；空 `Column`/`Text` 只有 2–3 个节点，必红）；
- 文本含标题 `P6 COMPLEX HOME`；
- 恰好 5 行 `OPEN alpha/bravo/charlie/delta/echo`，顺序与数组一致；
- 至少出现 `OPEN alpha`。

实跑树：`n=22`，原始 `text=` 字段（逗号分隔、每个值带引号）为
`"P6 COMPLEX HOME","P6-LOCALE:","P6-ASYNC: pending","P6-COUNT: 0","TAP (0)","OPEN alpha","OPEN bravo","OPEN charlie","OPEN delta","OPEN echo","SETTINGS"`
（顺序即上方断言的标题/5 行/其它固定文本）。为可读，本文别处用 `|`
连接同一序列，但 baseline 的 `tree_text` 保留原样并对它取 sha256。

### 9.6 默认路径不变与反作弊

- `bootstrap.js` 现在调用 shared `arkts/facade/facade.js` 的 D0 模式（3 全局
  + frame sink），但 `--with-arkui` 不带新开关时没有新全局、没有新事件，
  `p5d0.sh`/`p5d1.sh` 逐字节断言仍绿（§10）。
- 新 facade 只在 conf 带 `entry_ohm` 时由 engine 执行；执行成功打印独立的
  `HAPSIM-P8-FACADE-OK globals=… appStarted=false`，不与 D0 的
  `HAPSIM-ARKUI-FACADE-OK` 混用；`globals=` 就是自检用的 `REQUIRED`
  清单（见 §9.3）。
- 无 `{}`/Proxy 兜底。突变自检分两组、都要求 `cp` 恢复后 strict 绿：
  ① 删 `FontWeight` 的安装行 + `REQUIRED` 条目 → 真实 record 抛
  `HAPSIM-P8-ENTRY-MISSING name=FontWeight`；② 只删 `SubscriberManager`
  的安装行（首帧不调用它）→ facade 自检红
  `HAPSIM-P8-FACADE-FAIL reason=missing-global name=SubscriberManager`。
  两组分别证明“entry 不靠 facade 自检也能抓到首帧缺失”和“台账自检能抓到
  首帧不调用的安装缺失”。
- baseline `tools/p8/entry-expected.tsv` 是实跑观测值，不手填：`state=ok`
  时比对 `record`、`ohm`、`tree_n=22` 与原始 `text=` 字段的 sha256；
  `tree_text` 是该字段的逐字节副本（`sha256(tree_text) ==
  tree_text_sha256`），树文本变了也算漂移。读取时与 P8-A 一样拒绝重复
  key：`HAPSIM-P8-ENTRY-BASELINE-MISMATCH expected=duplicate-key
  observed=<key>`，exit 1。

### 9.7 复现命令

```bash
# strict：真实 entry + 首帧断言（当前绿）
tests/integration/p8-facade-entry.sh

# 棘轮（run-all 使用）
tests/integration/p8-facade-entry.sh --baseline tools/p8/entry-expected.tsv

# 两组突变自检（FontWeight 走真实 ReferenceError；SubscriberManager 走
# facade REQUIRED 自检；/tmp 备份 + cp 恢复）
tests/integration/p8-facade-entry-mutation.sh

# baseline 重复 key 负例（只做自测，不进 run-all）
tests/integration/p8-facade-entry-baseline-negative.sh
```

退出码：0 绿；1 entry/断言/baseline 漂移；2 前置缺失（sysroot、HAP/sha、
es2abc、cargo、baseline）。120 s wrapper 超时映射成显式红，不是成功。

## 10. P8-C：把真实 HAP entry 产品化（消灭第二份 facade）

P8-B 用测试专用 C host（`tools/p8/entry_host.c`）证明了 Index record 能在
镜像 1.1 运行时执行；P8-C 按“先产品化，后补功能”把它变成产品路径。

### 10.1 架构

- **唯一 facade 实现**：`arkts/facade/facade.js`，函数
  `hapsimFacadeInstall(mode, options)`。
  - `mode="d0"`：安装 `ViewPU`/`Column`/`Text` 并返回共享 tree core；
    `bootstrap.js` 保留 D0 专属的 frame sink、layout/draw 与失败措辞。
  - `mode="p8"`：安装 27 个全局（P8-C 的 17 + P8-D 的 `If`/
    `SynchedPropertySimpleOneWayPU`/`SynchedPropertySimpleTwoWayPU` + P8-E 的
    `Toggle`/`ToggleType` + P8-F 的
    `Grid`/`GridItem`/`Swiper`/`FlexAlign`/`TextAlign`）、跑
    `REQUIRED` 自检并打印
    `HAPSIM-P8-FACADE-OK`，以及 `HAPSIM-VIEW-TREE`/`HAPSIM-P8-ENTRY-FRAME`。
  - 两个 build script（`arkts/bootstrap/build.sh`、`arkts/page/build.sh`）
    把 shared 源码拼到 `bootstrap.js` 前；`arkts/p8/build.sh` 拼到薄壳
    `arkts/p8/preload.js` 前。`arkts/p8/facade.js` 与 `entry_host.*` 已删除。
- **engine/runtime-shim entry 模式**（默认关闭）：CLI 写 conf 键
  `entry_ohm`（原样 ohm URL）与 `entry_preload_abc`；engine 顺序为
  `CreateJSVM` → 可选 etsstdlib（entry 模式拒绝）→ `JSNApi::Execute`
  preload → `ExecuteModuleBufferSecure(classpath=提取的 HAP
  ets/modules.abc, entry_ohm)`。**不求 main 导出、不调 main(args)**；成功
  即模块执行且无 pending。关闭时 conf 无任何新键。
- **CLI**：`hapsim run --hap … --entry-ohm OHM --entry-preload-abc ABC`
  （`--config-only`/`--dry-run` 可检查 conf/plan）。`hapsim-run` 在实例
  目录下提取 `ets/modules.abc`；ohm 与 preload 路径原样写入，不做点转斜杠。
- **门禁** `tests/integration/p8-facade-entry.sh` 不再构建测试 host，而是
  构建并调用真实 `target/debug/hapsim`，从 CLI 入口跑到首帧。

### 10.2 D0 与 P8 的差异如何用 `mode` 编码

| 行为 | D0 | P8 |
|---|---|---|
| 安装全局 | 3 | 27 + REQUIRED 自检（P8-C 时 17，P8-D 时 20，P8-E 时 22，P8-F 时 27；complex 首帧只用到其中 17 个） |
| `observeComponentCreation2` 的 id | `this.elmtId_` | 递增 `nextElmtId++` |
| `Text.create` 文本 | 总是 `String(value)` | 仅 string/number |
| 树文本 | `sanitizeToken`（空格→下划线风格） | `quote()`（保留空格，只中和 CR/LF/TAB/引号） |
| frame sink / draw | 有 | 无 |

### 10.3 失败分型（全部 `appStarted=false`）

| reason | exit | 触发 |
|---|---:|---|
| `entry-abc-missing` | 2 | HAP 无 `ets/modules.abc`（CLI） |
| `entry-preload-missing` | 2 | preload abc 空/缺失/不可读 |
| `entry-preload-invalid` | 2 | preload 非 panda abc |
| `entry-preload-failed` | 1 | preload `Execute` 失败或有 pending（如 REQUIRED 抛错） |
| `entry-record-missing` | 2 | 运行时 `Cannot find module … which is application Entry Point` |
| `entry-module-failed` | 1 | record 求值失败（如 `ReferenceError`）或无法证明成功 |

`entry-abc-missing` 由 `tests/integration/p8-facade-entry-abc-missing.sh`
端到端负向验证：用 `tests/hap/installable-v1.hap`（有 `module.json`、无
`ets/modules.abc`）走真实 CLI，断言退出码等于 `tools/reason-exits.tsv`
允许的 2，且拒绝发生在写 `launcher.conf` 之前。其余五个 `entry-*` 分类
token 仍无测试引用，已在 `tools/reason-exits.tsv` 标注为
“classifier-only (no test reference)”，不假装有覆盖。

成功发 `HAPSIM-ENTRY-OK`（不是 `HAPSIM-BOOTSTRAP-OK`），fd 3 为
`reason=ok appStarted=false bootstrapOnly=false`。记录异常时
`native/runtime-shim` 在 stderr 打印 `HAPSIM-ENTRY-EXCEPTION
name=… message="…"`，门禁从 `message` 的 `X is not defined` 读出缺失全局，
因此突变组 1 仍得到 `HAPSIM-P8-ENTRY-MISSING name=FontWeight`。

### 10.4 仍然只有一份的与仍然未共享的

- 组件/tree/state/枚举/`ListItem`/`ViewPU` 语义：**只有一份**（shared）。
- D0 专属的 frame sink、`utf8Hex`、`layoutNode`、`buildDrawList` 仍在
  `bootstrap.js`：它们只服务 `--frame-out`/D1，与 entry 无关；P8 模式
  不安装、不引用。
- 仍未实现：Detail/Settings、List 虚拟化/滚动、`setTimeout`、事件派发、
  真实布局与渲染。动态 ForEach、if/else、`@Prop`/`@Link` 与生命周期已由
  P8-D 补齐（见 §11；complex 的 `aboutToAppear` 仍是 GAP，因为其真实实现
  依赖 hilog/setTimeout）。
- 仍未类型化：`HAPSIM-ENTRY-EXCEPTION` 只区分“缺模块/Cannot find module”
  与“其它模块异常”；其它异常不细分 JS 错误类型（仍带 message 供阅读）。

### 10.5 复现命令（P8-C）

```bash
tests/integration/p8-facade-entry.sh
tests/integration/p8-facade-entry.sh --baseline tools/p8/entry-expected.tsv
tests/integration/p8-facade-entry-mutation.sh
tests/integration/p8-facade-entry-baseline-negative.sh
tests/integration/p8-facade-gate.sh; echo rc=$?
tests/integration/p8-facade-gate.sh --baseline tools/p8/expected-gap.tsv
tests/integration/p5d0.sh
tests/integration/p5d1.sh
cargo test --workspace
python3 tools/docs-token-check.py
```

## 11. P8-D：自己的 ViewPU 语义（partial update、结构控制、生命周期）

P8-C 只让真实 record 跑到 **Index 首帧**：`initialRender()` 里的
`observeComponentCreation2` 建出一次树就结束，状态改写后的局部刷新、if/else、
ForEach 增删、`@Prop`/`@Link` 与生命周期都没有被执行门禁覆盖。P8-D 在
**同一份** `arkts/facade/facade.js` 里补齐这些语义，并把门禁落到产品 CLI 的
`--entry-ohm`/`--entry-preload-abc` 路径上；没有第二份 facade，没有测试专用
host，默认关闭的入口开关不变。

### 11.1 语义与实现

- **ViewPU 基础**：构造函数建 `childrenByElmtId_`、`dirt_`、`updating_`；
  `initialRender()` 就是编译产物里的 build；门禁驱动的
  `registerNamedRoute(...).pop()` 只做 `aboutToAppear`（可选）→
  `initialRender()` → `flush()` → `options.drive(instance, flush, teardown)`。
- **observeComponentCreation2 的创建/更新两条路**：首次调用分配稳定
  `elmtId`，建 node 并注册 `{owner, updateFn, node, ifBranchId}`；更新调用
  复用同一个 node / elmtId，类型不一致报 `update-type`。每个 updateFn 自己
  `StartGetAccessRecordingFor`/`StopGetAccessRecording`，所以依赖记录到的是
  **组件自己的 elmtId**。
- **参数约定**（与真实 panda 编译产物一致）：隐藏的 `this`/`newTarget`/
  `acc` 占 a0–a2，声明参数从 a3 开始；因此 `(elmtId, isInitialRender)` 落在
  a3/a4，ForEach 的第二个参数就是 row 的 elmtId。这是用编译后的真实 record
  实测出来的，不是猜的。
- **状态**：
  - `@State` → `ObservedPropertySimplePU` / `ObservedPropertyObjectPU`；
  - `@Prop` → `SynchedPropertySimpleOneWayPU`（带 `.reset`）；
  - `@Link` → `SynchedPropertySimpleTwoWayPU`（`get()` 记自己的依赖，
    `set()` 写回 source，`syncPeerHasChanged`/`resetSource` 双向同步）。
  - `set()` 只在值变化时 `markDependentsDirty`：把读过该 property 的
    **每个** elmtId 标进 owner 的 `dirt_`，然后
    `owner.updateDirtyElements()`（只跑脏的 updateFn；每轮 `dirt_` 快照，
    上限 64 轮，超限 `update-loop`）。因此一次 `set()` = 一次局部重渲染，
    兄弟节点不受影响。
- **结构控制**：
  - `If` + `ifElseBranchUpdateFunction(branchId, build)`：branch 未变直接
    返回；变了先清空分支子树（并 purge 其 elmtId），设置 branchId 再重建。
  - `ForEach`：`forEachUpdateFunction` 先清掉旧 row 子树再逐项跑 itemGen，
    数组增/删都会重建行，且被删除行的 elmtId 被释放。
- **生命周期**：`ViewPU.create` 在 `lifecycleEnabled` 时对 child 调
  `aboutToAppear`；teardown 先 `aboutToDisappear` 再
  `aboutToBeDeletedInternal`（`purgeDependencyOnElmtId`/`aboutToBeDeleted`，
  `SubscriberManager.Get()` 永远返回可用对象，teardown 的 `delete` 不会因
  空指针失败）。

### 11.2 fixture：真实 ArkTS app，不是手写假产物

`tools/apps/viewpu/` 是 P8-D 的 fixture，与 `tools/apps/complex` 同一套
SDK/ets-loader/es2abc 工具链编译，提交的是**构建出来的 unsigned HAP**
（`dist/entry-default-unsigned.hap`，33146 B，
sha256 `d4c0ba65277fbb3368dfa8a4e4947fc0289a762382900cd6f678b5e2f7f9eae6`
+ `.sha256` 边车 + `build.log`）。`build.sh` 用 `hvigorw assembleHap` 重建，
来源只有本目录的 `AppScope/`、`entry/`；README 记录命令、默认工具路径与
provenance。门禁**只跑已提交的 HAP**，从不在测试时现编或塞假页面。

fixture 覆盖 complex 没有的形状：`@State show`（if/else）、`@State label`
（`@Prop` 到 child）、`@State value`（`@Link` 到 child）、`@State rows`
（ForEach `concat`/`slice`）、`aboutToAppear` 写 `phase`、
`aboutToDisappear` 写 `disappeared`。页面不 import 任何设备模块。

### 11.3 门禁、token 与棘轮

`tests/integration/p8-facade-viewpu.sh`（120 s 超时，rc 124 显式红）驱动
`tools/p8/p8_viewpu.py`。后者先校验两份 HAP 的 `.sha256`，构建产品 CLI/
engine 一次，再用 shared facade 拼两个 **driver 薄壳**
（`arkts/p8/driver-complex.js`、`arkts/p8/driver-viewpu.js`，只加
`options.drive` 与 `options.updates`），分别跑 complex 与 fixture，逐帧
比对 UITree 快照，并打印更新事实与等价性 token：

```text
HAPSIM-P8-VIEWPU-UPDATES flush=2 seq=8,9 ids=8,9 counts=8:1,9:1 dirty=8,9 dependents=8,9 created=0
HAPSIM-P8-VIEWPU-FIRST n=22
HAPSIM-P8-VIEWPU-STATE n=22 text="P6-COUNT: 1"
HAPSIM-P8-VIEWPU-LIST-ADD n=24
HAPSIM-P8-VIEWPU-LIST-REMOVE n=20
HAPSIM-P8-VIEWPU-IF-ELSE n=17 text="BRANCH other"
HAPSIM-P8-VIEWPU-PROP-LINK n=17 text="PROP beta|CHILD beta|LINK 5"
HAPSIM-P8-VIEWPU-LIFECYCLE aboutToAppear=appeared aboutToDisappear=1
HAPSIM-P8-VIEWPU-FOREACH elmtId=12
HAPSIM-P8-VIEWPU-ROWIDS step=reorder ids=three:23,one:14,two:16
HAPSIM-P8-VIEWPU-TRACE-EQUIV frames=4
HAPSIM-P8-VIEWPU-OK frames=11
```

`HAPSIM-P8-VIEWPU-UPDATES` 只在 `options.updates === true` 时由 facade
打印（生产 preload 不传该选项，零记录零输出）。`seq` 是 updateFn 调用顺序
（保留重复），`ids`/`counts` 是其多重集，`dirty` 是本轮排空的 `dirt_`
集合，`dependents` 是属性实际记录的依赖集；`created` 是初始建树次数，
单独计数。门禁对每个 drive flush 要求
`ids == dependents == dirty` 且每个 id 恰好运行 1 次：多出 id 打印
`reason=over-render ids=… extra=…`，缺少打印
`reason=under-render … missing=…`，两者都走 `ASSERT-FAIL` + `STRICT-RED`。

complex 4 帧（首帧 → `count=1` → `items+foxtrot` → `slice(0,4)`），fixture
7 帧（首帧 → `show=false` → `value=5` → `label='beta'` → `rows+four` →
`slice(0,2)` → keyed reorder `['three','one','two']`）。驱动用的是**编译出来的
setter**（`instance.count = 1`、
`instance.items = instance.items.concat([...])`），不是直接改内部字段，
所以走的就是 `@State` 生成的 `ObservedProperty*.set()` 路径。

- `--baseline tools/p8/viewpu-expected.tsv`：逐 key 比对每帧 `n` 与
  `text=` 字段的 sha256、ohm、record、lifecycle；重复 key 直接拒绝
  （`BASELINE-MISMATCH expected=duplicate-key`）。item 190 另加
  `*_frameN_updates` 与 `*_drive_updates` 棘轮：首帧（初始建树）与
  teardown 不进入这些 key，因此生命周期顺序不影响计数；complex pristine
  drive 固定为 elmtId `8,9,11,11`（`8:1,9:1,11:2`）。文本 sha 不变。
- trace 等价：同一份 `driver-complex.js` 源、同一操作序列，只把
  `TRACE_UPDATES` 字面量分别编译为 false/true 各跑一遍；ON 必须有
  `UPDATES` 行、OFF 必须没有，且每步 `n`/`text=` 逐字节相同，否则打印
  `TRACE-DELTA step=N` 并以 `trace-delta step=N` 红。这就是“观测不改变
  执行”的证明。
- 突变（五个方向）：(1) under-mark——注释 `markDependentsDirty` 里唯一的
  `owner.dirt_[id] = true;`，红（`state-count-text` +
  `under-render … missing=8,9`）；(2) over-mark——保留该行并额外
  `owner.dirt_[Number(id) + 1] = true;`，文本快照不变、旧门禁会漏，但
  update-id 断言必须红（`over-render ids=8,9,10 extra=10`）；(3)
  ignore-array-change——keyed diff 在更新时提前返回，树保持旧行/旧序，红
  `fixture-add`；(4) delete-not-applied——既不清除被删 key 也不重排子节点，
  红 `residue=three`；(5) over-mark-forEach——在 ForEach 更新里额外标脏一个
  无关 Text elmtId，文本不变但精确多重集断言红 `foreach-multiset`。五个方向
  都用 `/tmp` 备份 + `cp` 还原，还原后各自必须重新绿，并各打印一行
  `MUTATION-OK direction=…`。基线负例在 /tmp 副本里追加重复
  `fixture_frame1_n`，要求 exit 1。

### 11.4 GAP：真实 record 优先，driver 不假装

- **complex Index 的 `aboutToAppear` 不能调**：其真实实现 `import hilog`
  并调用 `setTimeout`，而宿主 facade 既没有 hilog，也没有事件循环/
  `setTimeout`。P8-D **不**给 complex 注入假 hilog 或假定时器，也不改
  已提交 HAP；`driver-complex.js` 因此只做状态/列表驱动，不调
  `aboutToAppear`。生命周期语义改由 fixture 覆盖（fixture 无设备依赖，
  `aboutToAppear`/`aboutToDisappear` 是被真实调用的）。这是**已知 GAP**，
  记录在此而不是用假实现掩盖。
- **结构语义以真实编译产物为准**：`If`/`ForEach`/`@Prop`/`@Link` 的行为按
  complex 与 fixture 的实际 record 对齐；若以后发现的真实 record 行为与
  当前实现不同，以真实 record 为准改 facade，并把差异补进本节。
- P8-D 时仍不在范围的内容由 P8-E 接手：Detail/Settings 页、点击派发、
  router 页面栈与 List 滚动（见 §12）。**仍不在范围**：List 虚拟化、真实
  布局/渲染、`setTimeout`/定时器语义、真实 hilog 服务。第二个 committed
  app（components）的 Grid/GridItem/Swiper/FlexAlign/TextAlign 覆盖见 §13。

### 11.5 复现命令（P8-D）

```bash
tests/integration/p8-facade-viewpu.sh
tests/integration/p8-facade-viewpu.sh --baseline tools/p8/viewpu-expected.tsv
tests/integration/p8-facade-viewpu-mutation.sh
tests/integration/p8-facade-viewpu-baseline-negative.sh
# 上述 P8-C 命令仍须全绿；新门禁与突变也进了 run-all
```


## 12. P8-E：运行时 kit 注册、七步交互链与语义边界

### 12.1 机制（无符号拦截、无文件系统映射）

调查结论与完整映射规则写在 [DESIGN.md](../DESIGN.md) §20.1。产品只走
运行时自己的面：`JSNApi::SetBundleName(bundle)` +
`SetMockModuleList({@ohos:hilog→@bundle:<bundle>/<module>/ets/mocks/mockhilog,
@ohos:router→…mockrouter})`，再在同一個 VM 上用 `ExecuteModuleBuffer` 预执行
这两个 mock 记录。app 的 import 命中模块缓存，**不会**打开 `/data`；strace
无 `/data` open，`/data` 不存在的宿主上也成功。尖刺里的 `-rdynamic` +
`open/fopen/access/stat` 重定向是探针，**没有**进入 runtime-shim。

`SetAssetPath`（需要 `/data/storage/el1/bundle/` 前缀 + `.abc`，
非法输入 abort）、`SetHostResolveBufferTracker`（这条 entry 路径从不
回调）、`JSPandaFileManager` 的 buffer 注册（2 参数构造跳过
`TranslateClasses`，执行时 `GetSpanFromId` abort）都被否掉；P8-E 的
`entry_mocks_abc` 只由上述三件套消费。

### 12.2 mock 语义边界（逐 API）

`@ohos:router` 只有 `pushUrl` / `back` / `getParams`：

| API | 语义 | 其他 |
|---|---|---|
| `pushUrl({url, params})` | 入栈 + 记录 nav，返回已 resolve 的 `Promise<void>`；页面记录由引擎在同一 VM/abc 执行 | 目标是真实 sibling record；参数经 `getParams()` 到达 Detail 的 `aboutToAppear` |
| `back()` | 栈非空弹栈；空栈**显式 no-op**，仍记录 `nav=back` | 返回 `void` |
| `getParams()` | 栈顶 params，空栈 `{}` | |
| `replaceUrl` / `clear` / `push` / `pop` / `getLength` / `getState` | **不存在**：调用得到运行时 `TypeError`（类型化红） | 原 P8-E C 条目里的 `replaceUrl` 按最新 owner 约束收窄为类型化红 |

`@ohos:hilog` **只是可观测 sink**：每次调用打印
`HAPSIM-P8-CHAIN-HILOG <level> <tag> <message>`，支持
`%{public}s/d/i/f/j` 和裸 `%s/%d`；不碰文件/socket/hilog 服务；
`isLoggable/setMinLogLevel/...` 是文档化的 no-op。

两个 mock 在每次调用复查模块求值设置的注册标记；标记缺失即抛错，由
facade 归类为 `EVENT-IMPORT-MISSING`，绝不返回一个“看起来能用”的空对象。

### 12.3 可复现构建

`arkts/mocks/build.sh` 由 `mockhilog.ts`/`mockrouter.ts` 经 filesInfo +
`es2abc --merge-abc @filesInfo` 生成双记录 abc；输出与 checkout 路径无关。
规范构建的 sha256 提交在 `arkts/mocks/mockkits.sha256`，**每次构建都重算
并比对**（`mock-abc-drift` 红）；abc 不入库。边车是**按
`<bundle>/<module>` 分键**的：一行一个 canonical 构建
（`<sha256>  <bundle>/<module>`），`build.sh` 用当前 bundle/module 作 key
查表，**键缺失即拒绝构建**（不回退到某一行或默认值），所以 complex
（`com.hapsim.p6complex/entry`）与 components
（`com.hapsim.p6components/entry`）各占一行、各自被同一机制校验（P8-F 起；
P8-E 首版是无键的单行，见 DESIGN §20.4 与 §13.4）。`--no-verify` 只给突变
演练用，演练后用规范构建重新验证。

### 12.4 七步链与 P6 canonical 映射

步骤是 [P7-B-NOTES.md](P7-B-NOTES.md) §1.1 的六步链，并在
`01-home-initial` 之后插入 P6 的 `02-home-tap`（点一次 `p6_home_tap`）：

| 链步骤 | 动作 | 映射的 P6 canonical | canonical 差异（全部带 reason） |
|---|---|---|---|
| `01-home-initial` | 首帧快照 | `01-home-initial` | 2：`p6_home_locale` 资源字符串未解析；`p6_home_async` pending（见 §12.5） |
| `02-home-tap` | tap `p6_home_tap`（真实 handler，`P6-COUNT`/`TAP` 0→1）→ 快照 | `02-home-tap` | 2：资源字符串、async |
| `03-detail` | tap `p6_item_0` → 执行 Detail 记录 → 快照 | `03-detail` | 0 |
| `04-home-back` | tap `p6_detail_back` → `router.back()` → 恢复首页树 | `04-home-return` | 2：资源字符串、async（count/TAP 已与 canonical 一致） |
| `05-settings` | tap `p6_home_settings` → 执行 Settings 记录 → 快照 | `05-settings` | 14：资源字符串 + 12 个视口外行 + tail（全量构建） |
| `06-settings-toggle` | tap `p6_settings_toggle`（`onChange(!isOn)`）→ 快照 | `06-settings-toggle` | 同上 |
| `07-settings-scrolled` | `scrollList('p6_settings_rows', 13)` → 快照 | `07-settings-scrolled` | 14：资源字符串 + 13 个视口上方行 |

七个链步骤与七个 P6 canonical 目录 **1:1** 对应，不再有 UNMAPPED
canonical。结构比较用快照的 id-bearing 投影（`id|type|text`，无 inspector
id 的容器/ForEach/ListItem 不进入 canonical），逐节点按 id 顺序比对；每个
canonical 节点必须在观察序列中按序出现。差异只允许上面列出的 reason，
其它任何差异都是 `CANON-FAIL`。

### 12.5 生命周期与文档化差异

- **Index 的 `aboutToAppear` 仍然不跑**：真实实现调用 `setTimeout`，宿主
  facade 没有事件循环。因此链里 `P6-ASYNC: pending`，canonical 录到的是
  `done`（reason `async-timer-not-modeled`）。P8-E 不注入假定时器。
- **Detail/Settings 的 `aboutToAppear` 跑**：driver 在 entry 记录执行后
  （step 1）才打开 `pageLifecycle`，所以 sibling 记录的
  `registerNamedRoute` 会调用 `aboutToAppear`；Detail 正是从这里用
  `router.getParams()` 取到 `item=alpha`，HILOG 行
  `HAPSIM_P6_DETAIL_APPEAR item=alpha` 是证据。
- `$r('app.string.*')` 返回对象而非字符串，宿主 facade 没有资源管理器，
  两个 locale 节点的 text 为空（reason `resource-string-not-resolved`）。
- 链在打开 Detail 前先点 `p6_home_tap`（新增 `02-home-tap` 快照），因此
  `P6-COUNT`/`TAP` 在 `02-home-tap` 与 `04-home-back` 都是 1，与 canonical
  `02-home-tap`/`04-home-return` 一致；此前 `03-home-back` 的
  `p6-tapped-tap-first` 差异已消失。

### 12.6 List 滚动：全量构建 + offset，不是虚拟化

`facade.scrollList(appId, offset)` 只把 List 节点的 `scrollOffset` 设为
offset；25 个 ListItem（24 行 + tail）始终全部在树里。驱动打印

```
HAPSIM-P8-CHAIN-SCROLL app=p6_settings_rows offset=13 built=25     mode=full-build-offset virtualization=none appStarted=false
```

门禁断言 `built=25`、第 06/07 步 raw node 数相同、两步投影相同（offset 不
进入投影），并且第 07 步按可见窗口（行 13..23 + tail）对 canonical 07 比较。
**没有**虚拟化、行回收或真实滚动布局；这是已知边界，不是假装。`offset=13`
只是本 facade 自己记录的滚动偏移，**没有外部 oracle**：P6 canonical UITree
没有 offset 字段，门禁只断言 `built=25` 以及树/投影不变，因此一个错误但
自洽的 offset 不会被 canonical 比较抓到。对设备录到的三个窗口（05/07 与
`evidence-midscroll` 的中间滚动）的
核对、候选窗口规则与“为何暂不实现”见 §12.9（B 工作流 STOP）。

### 12.7 门禁、负例与突变

```bash
tests/integration/p8-facade-chain.sh                       # strict + 基线 + 3 负例 + 2 突变
tests/integration/p8-facade-chain.sh --baseline tools/p8/chain-baseline.tsv
python3 tools/p8/p8_chain.py --emit-baseline               # 人工刷新基线（审查后提交）
python3 tools/p8/p8_chain.py --negative event-missing     --expect-red HAPSIM-P8-CHAIN-EVENT-MISSING
python3 tools/p8/p8_chain.py --negative event-import-missing     --expect-red HAPSIM-P8-CHAIN-EVENT-IMPORT-MISSING
python3 tools/p8/p8_chain.py --mocks-abc <gutted.abc> \
    --expect-red HAPSIM-P8-CHAIN-EVENT-IMPORT-MISSING --expect-no-echo
```

- strict 另断言：真实 handler 的 7 条 HILOG 行（新增
  `HAPSIM_P6_TAP count=1`）、3 个 router 事件
  （`pushUrl pages/Detail`、`back`、`pushUrl pages/Settings`）、Detail
  文本 `P6-DETAIL-ITEM: alpha`、**三次**点击导致的变化
  （`CLICK-CHANGE proof=home-tap`：`P6-COUNT` 0→1、`TAP` 0→1；
  `proof=nav-item`；`proof=toggle`）、SCROLL 一致性。
- 负例有三个：(1) `event-missing`；(2) 驱动把注册标记清掉后的
  `event-import-missing`；(3) **产品形态的“没有可用 mock”演练**——从
  提交的 mock 源码出发，删掉注册标记并把 hilog/router 的导出体清空，用
  `arkts/mocks/build.sh --no-verify` 构建一个 gate-only abc，再以
  `--mocks-abc` 跑整条链。handler 自己的 `TypeError` 必须变成
  `HAPSIM-P8-CHAIN-EVENT-IMPORT-MISSING`（或 `CHAIN-FAIL` 的
  step-threw），rc≠0，且 `--expect-no-echo` 断言**零**
  `HAPSIM-P8-CHAIN-HILOG`、**零** `HAPSIM-P8-CHAIN-ROUTER` 行：空壳 mock
  不能伪造成功回显；任何回显都会打印
  `HAPSIM-P8-CHAIN-MUTATION-FAIL reason=echo` 并失败。源码用 `/tmp`
  备份 + `cp` 还原，随后用**规范构建**
  （sha 校验）重建 abc 并再跑 strict+基线绿。`spikes/p8e` 里“完全不注册”
  的字面运行只是调查证据，不是产品路径；CLI/plan 的
  `--entry-chain requires --entry-mocks-abc` 守卫**不放宽**，gutted abc
  就是产品形态下对“没有可用 mock”的等价演练。
- 突变：(1) `h.onClick({})` 改成 `void 0`（派发 no-op）→ tap 返回 ok 但
  没有 nav → `CHAIN-FAIL reason=nav-missing`；(2) mock `pushUrl` 不再入栈
  也不再记录 nav → 同样 `nav-missing`。两者都用 `/tmp` 备份 + `cp` 还原，
  还原后 strict+基线必须重新绿；mock 还原后用**规范构建**（sha 校验）
  再跑一遍。门禁输出 `HAPSIM-P8-CHAIN-MUTATION-OK mutation=…`。
- 门禁最后一行：`HAPSIM-P8-CHAIN-GATE-OK strict=1 baseline=1 negatives=3
  mutations=2`。
- P8-C entry 门禁现在带 `--entry-mocks-abc` 运行：严格模式要求
  `HAPSIM-P8-MOCKS-OK`，基线仍比对原 `tree_text_sha256`，因此“注册开启时
  首帧字节不变（n=22、同 text sha）”是被断言的，不是口头声明。
- **P8-F 扩展**：同一产品路径/同一份 facade 现在也跑第二个 committed app
  （components，bundle `com.hapsim.p6components`），覆盖
  Grid/GridItem/Swiper/FlexAlign/TextAlign 与真实 `pushUrl`/`back`；见
  §13。complex 的七个快照、基线、负例与突变不受影响。

### 12.8 动态 ForEach：keyed diff（reorder 已设备验证）

P8-D 的 `ViewPU.forEachUpdateFunction` 已从“清空子节点再全量重建”改为
**按 key 的 diff**：

1. 首次渲染为每个 item 建行，并按 `keyGen(array[i], i)`（编译产物传入的
   第 4 个参数，例如 complex 的 `(item) => item`、fixture 的
   `(row) => row`）记录 `key -> 行节点`。
2. 更新时对每个新 key：旧集合里有的**复用**原节点及其下所有 elmtId，不重
   跑 item builder；旧集合没有的调用 item builder 新建（新 elmtId）。
3. 旧集合里消失的 key 用 `clearSubtree` 删除子树、注销 elmtId 与 handler，
   树里不留节点/文本残留。
4. 最后把 ForEach 的 `children` 按新 key 顺序重排（纯移动，不重建）。

因此一次 `this.rows = ...` 仍然只让 ForEach 的 updateFn 运行一次，更新轨迹
的 multiset 恰好是 `{forEachElmtId: 1}`；新增行的创建属于
`isInitialRender=true` 的 `created`，不是 partial-update 的 `run`。survivor
的 updateFn 一次都不跑（`dirty` 只落在 ForEach elmtId 本身）。

**已设备观测（2026-12-27，phone7 模拟器）。** 为定论这一点新增了
`tools/apps/foreach-reorder`：keyed ForEach（key = item）三行
`['one','two','three']`，item builder 每次执行打一条 `HAPSIM_FR_BUILDER
key=<item>`，按钮的真实 onClick 设为 `['three','one','two']`。用产品
`record` 路径在同一 boot 内录了两遍（第二遍前 `aa force-stop` + `hilog -r`），
每遍 capture 首帧 → dump UITree → 点 `fr_reorder` → 再 capture；证据见
[tools/apps/foreach-reorder/evidence/](../tools/apps/foreach-reorder/evidence/)
（NOTES.md、两次 run 的 per-step UITree/canon/hilog、首帧与重排后设备截图、
SHA256SUMS）。

观测结果是 **移动（MOVE）**：

- 存活行的 inspector hashcode 不变：`fr_row_one=27:15`、`fr_row_two=27:16`、
  `fr_row_three=27:17` 在重排前后是同一批节点 id（第二遍窗口前缀 27→28
  不同，节点本地编号仍为 15/16/17）；只有 `List` 内顺序与 bounds 变了
  （`three` 从第 3 行到第 1 行，`one`/`two` 各下移一行）。
- item builder 不重跑：每个 run 的两次 capture 的 hilog 切片逐字节相同，
  都恰好是首帧那 3 行、时间戳相同；点击后没有任何新的
  `HAPSIM_FR_BUILDER` 行。三个 key 全部存活，没有新增 key 的 builder
  调用可看。
- 两遍录制的 manifest sha256 相同（`ca7adf5f…`），per-step canonical UITree
  与 frame sha 相同；raw UITree 仅 hostWindowId/hashcode 前缀不同。

因此上表的“复用并移动”现在有设备证据支持，本 facade 的 keyed 模型与真机
在该行为上一致；门禁与基线无需改动。设备只观测了 reorder（三个 key 全部
存活、数组长度不变）；add/remove/delete 的“新建/删除”语义仍属本 facade
的文档化模型，没有设备观测。

门禁（`p8_viewpu.py`）现在断言：fixture 的 add/remove/reorder 三个 flush
的 ids/counts/dirty/dependents/seq 精确等于 `{ForEach elmtId: 1}`；驱动用
`facade.elmtIdForAppId('v_row_<key>')` 打印的 `ROWIDS` 证明
`one/two` 在 add/remove/reorder 后 elmtId 不变、`four` 新建、被删除的
`three/four` 解析为 -1 且无文本残留、reorder 后 `three` 是新建 elmtId。

已知边界：被删行的 elmtId 会从 `registry`/`handlers` 注销，但它留在
`@State` 属性 `dependentElmtIds_` 里的历史依赖记录不会被回溯清除；
`updateDirtyElements` 对已注销的 elmtId 会安全跳过，而当前 fixture 的行
只在构建时读数组、其 Text 不注册对 `rows` 的依赖，所以本批没有可观测影响。
若未来的 app 在行 builder 里让某个子节点依赖该数组本身，删除后需要另行
清理依赖表——这不在本模型已断言的范围。

### 12.9 List 窗口化：证据不足，B 工作流 STOP（不改产品语义）

`facade.scrollList` 仍是 §12.6 的“全量构建 + offset”，语义**未改**。下面是
按规格要求对 committed 设备证据做的现象核对与规则推导，结论是：已录的两步
**不足以**在 facade 能获得的数据上钉死唯一窗口规则。

**观测现象**（`tools/apps/complex/evidence/run1|run2/05-settings`、
`07-settings-scrolled/uitree.json`；两 run 逐字节一致，见
`evidence/consistency.txt`）：

| 步骤 | List 子项 | 行 id | tail | 子项数 | node_count |
|---|---|---|---|---|---|
| 05-settings（offset 0） | 行 0..11 | `p6_settings_row_0..11` | **无** | 12 | 19 |
| 07-settings-scrolled（触底） | 行 13..23 + tail | `p6_settings_row_13..23` | **有** | 12 | 19 |
| 中间滚动（`evidence-midscroll` 03，o=104/103 px） | 行 0..11，行 0 顶部被裁到 29/30 px | `p6_settings_row_0..11` | **无** | 12 | 19 |

几何（两 run 相同）：List bounds `[70,772][1186,2410]`，高 1638 px
（=468 vp，density 3.5）；每行 133 px（=38 vp），行距 147 px（=42 vp，
含 `List({space:4})`）。05 的第 11 行被 List 下边缘裁到 21 px；07 的第 13
行被上边缘裁到 21 px，即**部分可见的行也被构建**。内容总高
`25*133 + 24*14 = 3661 px`，最大滚动 `3661-1638 = 2023 px`；`e2e.sh` 在
看到 tail 后又滑 2 次把 List **夹到底部**，07 正是最大滚动
（2023 px = 13.76 行）。因此设备实际 offset 是 2023 px，而不是链里记的
13；链的 `offset=13` 是本 facade 自己选的行索引，恰好等于
`25 - 12`（触底时的首个构建下标），**没有设备 oracle**。

**能复现两步的规则**：窗口 = 与 `[S, S+H]` 相交的 item（部分可见也算），
`H=1638 px`、行距 147 px。对“按行对齐”的 offset，它等价于“固定 12 项、
从 offset 开始”：05（S=0）→ 0..11；07（S=2023，触底）→ 13..24。容量
12 也被两步共同钉死：容量 13 会让 05 多出 row_12、07 多出 row_12（13
项），与录制不符。

**为什么仍 STOP**：

1. **容量 12 不可由 facade 从 committed 记录算出。** 编译后的 Settings
   List 只记录 `List.create({space:4})`、`.width('100%')`、
   `.layoutWeight(1)`；行高 38 记录在子 Text 上，但 List 的**解析高度**
   （468 vp）是 Column 里 `layoutWeight(1)` 的布局结果，记录里没有。没有
   468 vp（或等价的行容量）就无法算出“12”，而做布局不在 facade 的语义
   范围（§2/§12.6）。
2. **中间 offset 的窗口起点未被钉死。** 07 是触底态，`start=offset`、
   `start=clamp(offset, 0, total-12)`、`start=bottom-12` 在 05/07 上给出
   完全相同的结果；只有 0 与触底两个采样点。`offset=13` 又只是链自己选的
   值，设备上没有“13 行”的观测。因此“滚动到 offset=5 时构建哪 12 项、
   顶部半行是否算”没有证据，多个规则都能复现两步。（2026-12-27 已补录
   一个非触底样本：亚行 offset 使 `ceil`/`round` 出局，但 `floor` 与几何
   相交仍不可分、触底规则也未被杀死，故结论仍是 STOP；见下节。）

**需要的额外证据**（任一项都不能靠猜）：(a) 一次**非触底**的中间滚动录制
（例如只滑 1 次后的 UITree + 截图），用来看首个构建行与部分可见行的关系，
以及 `start` 是否等于 offset（**已补录**，见下节）；(b) 一个让 facade 能
从记录直接拿到 List 视口高度/行容量的输入（例如提交一个显式
`.height(...)` 的 List fixture HAP，或一份行高/视口探针），否则只能把 12
当常量硬编码——那会是 gate-only/设备专用语义；(c) 两个相差一行的 offset
录制，钉死容量边界（11/12/13）。

**2026-12-27 追加证据 (a)：一次非触底中间滚动。**
`tools/apps/complex/evidence-midscroll/` 用产品 `record` 路径在同一 boot 内
录了两遍（第二遍前 `aa force-stop` + `hilog -r`）。步骤文件
`dist/o5-steps-midscroll.txt`（sha `091aca95…`）只做最小链：首帧 →
点 `p6_home_settings` → 设置页首帧 → **一次** `swipe p6_settings_row_0 200`
→ 再采集。swipe 几何由记录工具从行 0 的 bounds（`[70,772][1186,905]`）
算出：水平中心 `x=628`，y 从 898（95%）到 778（5%），所以手指只走 120 px
（0.82 行距；第 5 个参数是 uitest 的 velocity，不是 duration）；目标是**单行
节点**而不是 List，因为工具的行程是目标高度的 90%——List 会走 1474 px
（约 10 行），行节点才 <1 行。两次实测 offset 由**首个构建行滚前/滚后
bounds** 反推（不用 swipe 位移）：`905−801/802 = 104/103 px = 0.7075/0.7007`
行，远景未触底。

| run | offset | 行集合 | 子项数 | tail | 行 0 可见 | 行 11 可见 |
|---|---|---|---|---|---|---|
| 1 | 104 px | `p6_settings_row_0..11` | 12 | 无 | 29 px（裁剪） | 125 px（裁剪） |
| 2 | 103 px | `p6_settings_row_0..11` | 12 | 无 | 30 px（裁剪） | 124 px（裁剪） |

两遍的 canonical（`id|type|text`）在 02/03 之间逐字节相同（`e78b0e86…`），
即亚行滚动不改变 id 集合；两遍的 03 **帧** sha 不同（fling 停点差 1 px）。

**候选规则在新样本上的输出**（o 为 px，行距 `S=147`，行高 133，
`H=1638`，`N=25`，`C=12`）：

| 规则 | 05 (o=0) | 07 (o=2023，触底) | 新 (o≈104) | 三样本后 |
|---|---|---|---|---|
| `start=floor(o/S)`，12 项 | 0..11 | 13..24 | **0..11** ✓ | 存活 |
| `start=ceil(o/S)`，12 项 | 0..11 | 14..25（越界） | **1..12** ✗ | **死** |
| `start=round(o/S)`，12 项 | 0..11 | 14..25（越界） | **1..12** ✗ | **死** |
| `start=offset`（原始，builder 取整） | 0..11 | 13..24 | 0..11 | 存活（≡floor） |
| `start=clamp(o,0,13)`（px 字面） | 0 | 13 | **13..24** ✗ | **死** |
| `start=clamp(floor(o/S),0,13)` | 0..11 | 13..24 | 0..11 | 存活（≡floor；o≤2023 时 clamp 不生效） |
| 几何相交 `[o,o+H]`（部分可见也算） | 0..11 | 13..24 | **0..11** ✓ | 存活 |
| 触底规则（非触底时 start=0） | 0..11 | 13..24 | 0..11 | 存活，未被杀死 |

读法与剩余不确定：

- **ceil / round 被新样本杀死。** 小数部分 ≥0.5 时二者都等于
  `floor+1`；本样本 `o/S=0.7075`，它们预测 `1..12`，设备建的是 `0..11`。
  这对**加了底部 clamp 的 ceil/round 也成立**：o=104 时 clamp 不生效，所以
  07 上“越界后靠 clamp 救回”的退路在非触底样本上没有了。
- **floor 与几何相交在本样本上不可分。** 行高 133 < 行距 147，几何
  `start` 对小数部分 < `133/147≈0.905` 的 offset 恒等于 `floor(o/S)`；只有
  当视口顶落在 14 px 行间空隙里，`floor` 会点到一个已经整行滚出的行。
  0.707 没探到该区间；(c) 里“相差一行”的录制以外，还需要一个
  `frac(o/S)∈[0.905,1)` 的样本才能分开二者。
- **几何容量不是恒定 12。** 对 o∈[0,2023]，相交规则 1946 个 offset 给 12
  项、78 个给 **13** 项（例如 o=127，底边刚够到下一行顶而顶行仍部分可见）。
  05/07/新样本都落在 12，所以三个样本钉的是“这些 offset 上是 12”，不是
  “永远是 12”。
- **触底规则未被杀死。** 新样本 offset <1 行，start 本来就是 0；要杀死它
  需要一次**≥2 行**的非触底滑动。

结论：新样本把 ceil/round 家族和 px 字面的 clamp 读法排除，并确认**上下
两端的部分可见行都属于窗口**，但仍留下 `floor≡几何`（外加行间空隙细化）与
触底规则片段，**没有唯一规则**，因此不写实现、不改产品语义。B 仍停在报告：
链门禁保持 `built=25` `virtualization=none`，canonical 差异仍是 §12.4 的
14 项。要收口还差两个便宜样本：一次 ≥2 行的非触底滑动（杀死触底规则、让
start>0），和一个 `frac(o/S)∈[0.905,1)` 的 offset（分开 floor 与几何）。
均未在本批录制。

## 13. P8-F：components app 覆盖（Grid/GridItem/Swiper/FlexAlign/TextAlign）

§9–§12 的门禁都只跑 committed complex HAP。components HAP（bundle
`com.hapsim.p6components`，module `entry`，pages `Index`/`Detail`）用的是
另一套组件面：**Grid + GridItem + Swiper + Image**（complex 用
List + Toggle），另有 `TextAlign`、`FlexAlign` 两个 enum。P8-F 在**同一份**
`arkts/facade/facade.js` 里补上这五个全局，并新增一条产品路径门禁
`tests/integration/p8-facade-components.sh`（驱动
`tools/p8/p8_components.py` + `arkts/p8/driver-components.js`）。

### 13.1 范围与门禁形状

- **不改 HAP、不改 app 的 `.ets`**；components HAP 的 sha256 每次由门禁与
  `dist/entry-default-signed.hap.sha256` 核对
  （`424eaf47…d714`，见 §1 表）。
- **同一份 facade、同一条产品路径**：`hapsim run com.hapsim.p6components
  --hap … --entry-ohm '@bundle:&entry/src/main/ets/pages/Index&'
  --entry-preload-abc <driver-components.abc> --entry-mocks-abc <mocks>
  --entry-chain`。engine 仍用运行时自己的 `SetBundleName` +
  `SetMockModuleList` 预执行 mock 记录（§12.1，无符号拦截、无文件系统
  映射）；sibling `pages/Detail` 由 engine 在同一 VM/abc 执行。
- **mock 构建按 bundle 分键**：`arkts/mocks/build.sh` 的 sha256 边车从
  P8-E 的单行改为按 `<bundle>/<module>` 分键（见 §13.4、DESIGN §20.4），
  本 app 的键是 `com.hapsim.p6components/entry`，规范构建
  `dfe4ae81…f27c`。门禁每次构建都比对该键；`--no-verify` 仍只给突变演练。
- **driver 与 chain 同协议**：`__hapsimP8Step` 返回 `ok` / `nav:push:<ohm>`
  / `error:<token>` / `done`。三个快照 `01-home-initial`、`02-detail`、
  `03-home-back`；失败先打印 `HAPSIM-P8-COMPONENTS-ASSERT-FAIL`，再以
  `error:<token>` 由 engine 打印 `HAPSIM-P8-CHAIN-FAIL reason=<token>`。
- **components app 没有 Toggle/List**：门禁不要求它们；complex 的
  Toggle/List 覆盖仍由 §12 的链门禁负责。

### 13.2 逐全局语义与观测事实

committed 源码与编译产物的真实调用面（`arkts/facade/facade.js` 实现）：

| 全局 | 实现语义 | 观测到的 UITree / 门禁事实 |
|---|---|---|
| `Grid` | `component("Grid")`：`create/pop` 容器；`columnsTemplate/columnsGap/rowsGap` 等属性记录在节点上 | `cmp_grid` 是 `Grid` 节点；其下 `ForEach` 有 **60** 个 `GridItem`（`HAPSIM-P8-COMPONENTS-GRID cells=60`）；`columnsTemplate='1fr 1fr 1fr'`、`columnsGap=6`、`rowsGap=6`、`layoutWeight=1` 被读回断言 |
| `GridItem` | `component("GridItem")`：`create(builder,false)/pop`；首个参数是空 builder，`create` 不调用它（既非 label 也非 options） | 每个 cell 是 `GridItem>Text`；60 个 id `cmp_cell_0..59`，文本 `CMP-CELL-0..59` |
| `Swiper` | `component("Swiper")`：`create/pop` 容器；`index/autoPlay/loop/indicator` 记录在节点上 | `cmp_swiper` 是 `Swiper`，恰好 **2** 个 `Column` 子节点；`index=0`、`autoPlay=false`、`loop=false`、`indicator=true` 被读回断言；含 `cmp_slide_0/1` 两段文本 |
| `FlexAlign` | `{ Center: 1 }` —— committed app 只读 `Center` | 两个 slide 的 `Column.justifyContent === FlexAlign.Center`（值 1）；`HAPSIM-P8-COMPONENTS-SWIPER justify=center` |
| `TextAlign` | `{ Center: 1 }` —— committed app 只读 `Center` | 60 个 cell `Text.textAlign === TextAlign.Center`（值 1）；`HAPSIM-P8-COMPONENTS-GRID textalign=center` |

首帧实跑（`home_n=127`）：`Column > Text(ImageFit/标题) > Image > Text >
Button > Grid > ForEach > (GridItem > Text) × 60`。Detail（`detail_n=9`）：
`Column > Text > Text > Swiper > (Column > Text) × 2 > Button`。

真实 handler / 路由证据（全部来自 mock 记录，不是字符串匹配）：

```text
HAPSIM-P8-CHAIN-HILOG info HAPSIM_CMP HAPSIM_CMP_NAV_DETAIL
HAPSIM-P8-CHAIN-ROUTER pushUrl url=pages/Detail
HAPSIM-P8-CHAIN-HILOG info HAPSIM_CMP HAPSIM_CMP_DETAIL_APPEAR
HAPSIM-P8-CHAIN-HILOG info HAPSIM_CMP HAPSIM_CMP_BACK_DETAIL
HAPSIM-P8-CHAIN-ROUTER back url=-
```

`02-detail` 的快照是 engine 执行真实 `pages/Detail` record 后得到的；
`03-home-back` 先 `router.back()`，再由 facade `pageBack()` 恢复下页树，
门禁断言它的 id|type|text 投影与 `01-home-initial` **完全相同**
（`restored=1`，`home_not_restored` 是类型化红）。`Detail` 的
`aboutToAppear` 从 `router.getParams()` 取参数并打印
`HAPSIM_CMP_DETAIL_APPEAR`（此 app 无参数，仍证明生命周期与 kit 调用真实
发生）。

### 13.3 记录但不解释的属性（inert-but-used）

以下属性被 compiled record 调用，facade 只在当前节点上**记录值**（或按
现有语义记录 options 对象），不测量、不布局、不渲染。门禁对其中加粗的项
读回断言；其余列在此，绝不静默丢弃：

- `Grid`：**columnsTemplate / columnsGap / rowsGap**，以及通用
  `width/height/layoutWeight`
- `Swiper`：**index / autoPlay / loop / indicator**，以及 `width/height`
- `Text`：**textAlign**，以及 `fontSize/fontColor/fontWeight/backgroundColor/
  width/height`
- `Column`：**justifyContent**，以及 `width/height/padding/backgroundColor/
  alignItems`
- `Image`：**width/height/objectFit**（`ImageFit.Contain`）
- `Button`：`width/height/fontSize/onClick`（onClick 由 driver 的真实派发
  路径调用）

`padding({...})` 与 `{ space }` 仍是记录（数字 `space` 会存进
`node.space`），不参与布局。`Image.create({...$r...})` 的 resource 对象
不被解析：节点保留类型与 id，但没有真实图片资源（见 §13.5）。

### 13.4 与 complex 的差异、仍未覆盖的部分

- **Grid 没有虚拟化/滚动语义**：门禁只证明 60 个 cell 全部构建、
  `ForEach` 在 Grid 内工作；`swipe:cmp_grid` 的真实滚动、`cmp_cell_59`
  可见性不在本批（P6 o5 证据是模拟器侧，不是本门禁）。
- **Swiper 没有翻页/手势/indicator 渲染**：`index/loop/autoPlay/
  indicator` 只是记录值；两页幻灯片是普通 `Column` 子树，不会真正切换。
- **布局/测量/绘制、真实字体颜色、Image 资源**仍不做；与 §9.4/§11.4
  的边界相同。
- **没有 `Toggle`/`List`**：本 app 不加载，门禁不覆盖；complex 覆盖在 §12。
- **`setTimeout`/事件循环**仍未实现（§12.5），本 app 的
  `aboutToAppear` 只用 hilog，不需要它；entry 记录本身的
  `aboutToAppear` 仍按 chain 的做法在 lifecycle OFF 下不执行，driver 在
  第一帧后才打开 `pageLifecycle`，以便 Detail 的 `aboutToAppear` 真实运行。
- **enum 只暴露被使用的成员**：`FlexAlign`/`TextAlign` 都只有 `Center`
  （值为运行时的真实数字 1）。其它成员不存在；若未来 committed app 读
  其它成员，会以真实 `ReferenceError`/`undefined` 暴露，而不是被空对象
  兜底。

P8-F 后 P8 模式 `REQUIRED` 为 **27** 个全局（P8-D 的 20 + P8-E 的
`Toggle`/`ToggleType` + `Grid`、
`GridItem`、`Swiper`、`FlexAlign`、`TextAlign`），
`HAPSIM-P8-FACADE-OK globals=` 由同一清单生成，名单提交在
`tools/p8/facade-required.txt` 并由门禁逐项核对。P8-C entry 基线
（`n=22`、同 `tree_text_sha256`）未改变；P8-D viewpu 基线在 2026-12-27
的动态 ForEach 批次里新增了第 7 帧 keyed reorder（共 11 帧），frame 1–6
的键不变（见 §12.8）。P8-A 的
`implemented.txt`/`expected-gap.tsv`/`facade-assertions.tsv`
**未触碰**，strict 仍按设计报告 59 行 / 22 唯一（见 §13.6）。

### 13.5 复现命令与突变

```bash
# strict + 基线（run-all 使用）
tests/integration/p8-facade-components.sh \
    --baseline tools/p8/components-baseline.tsv

# 人工刷新基线（审查后提交；不要手填）
python3 tools/p8/p8_components.py --emit-baseline

# 直接从产品 CLI 跑（与 wrapper 相同的参数面）
python3 tools/p8/p8_components.py            # strict
```

门禁最后一行：`HAPSIM-P8-COMPONENTS-OK steps=3 frames=5 home_n=127
cells=60 detail_n=9 slides=2 nav=1 hilog=3 router=2 appStarted=false`；
基线行：`HAPSIM-P8-COMPONENTS-BASELINE-OK steps=3 cells=60`；roster 行：
`HAPSIM-P8-ROSTER-OK count=27 file=tools/p8/facade-required.txt`（把 facade
自己打印的 `FACADE-OK globals=` 与提交的
[tools/p8/facade-required.txt](../tools/p8/facade-required.txt) 逐名比对，
多、少、重复都红）；wrapper 行：
`HAPSIM-P8-COMPONENTS-GATE-OK strict=1 baseline=1 mutations=3`。基线
`tools/p8/components-baseline.tsv` 与 chain 一样拒绝重复 key
（`BASELINE-MISMATCH expected=duplicate-key`）。

突变（均实跑；`/tmp` 备份 + `cp` 还原，禁止 git checkout/reset）：

1. **Grid 从 REQUIRED 安装行消失**：删 `globalThis.Grid = Grid;`，facade
   自己的 REQUIRED 自检必须红
   `HAPSIM-P8-FACADE-FAIL reason=missing-global name=Grid`（never green）。
2. **TextAlign.Center 被删**（`var TextAlign = {};`）：编译产物仍能建树
   （modifier 记录 `undefined`），只有 driver 的语义检查能抓到，红
   `HAPSIM-P8-CHAIN-FAIL reason=textalign-global`。
3. **TextAlign 同时从 `REQUIRED` 数组与安装行删除**：facade 自己的自检这
   时是绿的（它只查 `REQUIRED` 里列的东西），只有提交的 roster 单元能抓到，
   红 `HAPSIM-P8-ROSTER-FAIL … missing=TextAlign`，rc 1。

三个方向都恢复后重跑基线必须重新绿。120 s 内层超时与 run-all 的 300 s
上限都映射成显式红，不是成功。

### 13.6 P8-A census → covering gate（22 行覆盖映射）

> **这是覆盖映射，不是台账重写。** `tools/p8/implemented.txt`、
> `expected-gap.tsv`、`facade-assertions.tsv` 在 P8-F 批次保持字节不变；
> P8-A strict 仍按设计报告 `missing=59 unique=22`。本表只回答“这 22 个
> 唯一 census 名字现在由哪条门禁实际看守”。

| # | census 名字 | 当前覆盖门禁 | 覆盖事实 |
|---:|---|---|---|
| 1 | `Row` | P8-C entry 首帧 + P8-E chain | entry baseline `n=22` + text sha；七步快照 |
| 2 | `Button` | P8-C entry 首帧 + P8-E chain | 首帧断言 `OPEN alpha…`；chain 点击/快照 |
| 3 | `Image` | P8-C entry 首帧 + P8-E chain | 首帧树；chain 投影 |
| 4 | `ImageFit` | P8-C entry 首帧 + P8-E chain | 首帧树；chain 投影 |
| 5 | `FontWeight` | P8-C entry 首帧 + P8-E chain | entry mutation 走真实 `ReferenceError`；chain 快照 |
| 6 | `HorizontalAlign` | P8-C entry 首帧 + P8-E chain | 首帧树；chain 快照 |
| 7 | `List` | P8-C 首帧 + P8-E chain + P8-D ForEach | chain `SCROLL built=25`；P8-D 动态 ForEach |
| 8 | `ListItem` | P8-C 首帧 + P8-E chain + P8-D ForEach | chain 25 行；P8-D rows 增删 |
| 9 | `ForEach` | P8-C 首帧 + P8-E chain + P8-D ForEach | 首帧 5 行；chain scroll；P8-D add/remove |
| 10 | `Toggle` | P8-E chain | `06-settings-toggle` 真实 `onChange` |
| 11 | `ToggleType` | P8-E chain | Settings Toggle 构造 |
| 12 | `ObservedPropertySimplePU` | P8-D viewpu | partial update / update-id 断言 |
| 13 | `ObservedPropertyObjectPU` | P8-D viewpu | 数组 set + ForEach keyed diff（§12.8） |
| 14 | `SubscriberManager` | P8-D viewpu + P8-C entry mutation | teardown 路径；REQUIRED 自检 drill |
| 15 | `ViewStackProcessor` | P8-D viewpu | 依赖记录 elmtId |
| 16 | `registerNamedRoute` | P8-E chain | Detail/Settings sibling record 执行 |
| 17 | `FlexAlign` | **P8-F components**（语义，非仅 shape） | Detail 两 slide `justifyContent=Center` |
| 18 | `TextAlign` | **P8-F components**（语义，非仅 shape） | 60 cell `textAlign=Center` 读回 |
| 19 | `Grid` | **P8-F components**（语义，非仅 shape） | `cmp_grid` + 60 GridItem + 属性 |
| 20 | `GridItem` | **P8-F components**（语义，非仅 shape） | 60 个 `GridItem>Text` cell |
| 21 | `Swiper` | **P8-F components**（语义，非仅 shape） | `cmp_swiper` + 2 slides + 属性 |
| 22 | `setTimeout` | **未覆盖，文档化待办** | GAP §12.5 `P6-ASYNC`：不注入假定时器，单独决策 |

`ViewPU`/`Column`/`Text` 不在 22 个“缺失”名单里（P8-A 已把它们算作
implemented），因此不占行；它们的回归由 P8-C/P8-D 的基线保证。本批新增的
五个 components 名字不是 shape-only：`p8_components.py` 逐 cell/逐 slide
读回节点属性与计数，去掉 enum 成员或 Grid 安装会按 §13.5 类型化红。
