# 能力差距表：complex 页面 vs host D1 facade（P7-B ②）

结论：**host 引擎不能渲染 complex 既有页面**。D1 facade（`arkts/page/`）只实现
`ViewPU` + `Column` + `Text` 三个全局；complex 的页面 abc 实际加载 21 个全局，
其中 17 个 facade 没有（旧文写 18，误含运行时自带的 `Reflect`；三 app 并集
缺失 22，见 [P8-FACADE-GAP.md](../../../../../docs/P8-FACADE-GAP.md) §3），
任何一页都会在执行期以 `ReferenceError` 失败（引擎归类
`arkui-page-failed`，exit 2），在产生帧之前终止。本表是保真度证据，不是
“facade 支持了这些组件”的声明。

## 1. 核查方法

complex 的 `entry-default-signed.hap` 内 `ets/modules.abc` 由 hvigor 编译，
facade 侧的 `arkts/page/build.sh` 用 `es2abc`（拒绝装饰器语法）编译手写
`ViewPU` 形式，两者不是同一种输入。核查用 `ark_disasm` 统计 app abc 的
`tryldglobalbyname` 调用点（模块导入如 `@kit.ArkUI` 的 `router`、
`@kit.PerformanceAnalysisKit` 的 `hilog` 不是全局加载，单列在 §3）：

```bash
unzip -p tools/apps/complex/dist/entry-default-signed.hap ets/modules.abc > /tmp/modules.abc
/opt/command-line-tools/sdk/default/openharmony/toolchains/ark_disasm \
  /tmp/modules.abc /tmp/modules.pa
grep -o 'tryldglobalbyname 0x[0-9a-f]*, "[^"]*"' /tmp/modules.pa \
  | sed 's/.*"\(.*\)"/\1/' | sort | uniq -c | sort -rn
```

本次实跑（HAP 在 app 内 `.work/dist` 重新签名，gitignored；sha256 见当趟
`build.log`；含 P7-B 新增 Fidelity 页/ability）：

```text
118 Text                 40 Button               30 Column
 18 ListItem             12 ViewPU               12 List
  6 ViewStackProcessor    6 Row                   6 Image
  6 ForEach               5 Toggle                5 JSON
  4 registerNamedRoute    4 SubscriberManager     4 Reflect
  4 ObservedPropertySimplePU   4 FontWeight        3 HorizontalAlign
  2 ObservedPropertyObjectPU   1 setTimeout        1 ToggleType
  1 ImageFit
```

## 2. 逐项差距

| complex 用到的组件/能力 | 使用位置 | facade 状态 | 后果 |
|---|---|---|---|
| `ViewPU` | 所有页面 | **支持**（纯构造函数 + `observeComponentCreation2`/`initialRender`） | 只有一次初始渲染，无响应式 |
| `Column` | 所有页面 | **部分**：仅 `create/pop` 与数字 `space`/`padding` | 无对齐、尺寸、背景、flex、子节点约束 |
| `Text` | 所有页面 | **部分**：仅字符串值与数字 `fontSize` | 无颜色/字重/换行/省略/测量 |
| `Row` | Index 语言行、Settings 开关行 | 未实现 | `ReferenceError` |
| `Button` | Index TAP/列表行/设置入口、Detail/Settings 返回 | 未实现 | `ReferenceError` |
| `Image` + `ImageFit` | Index 徽标 | 未实现 | `ReferenceError` |
| `List`, `ListItem`, `ForEach` | Index 5 行列表、Settings 24 行列表 | 未实现 | `ReferenceError`；无滚动/虚拟化 |
| `Toggle`, `ToggleType` | Settings 开关 | 未实现 | `ReferenceError` |
| `@State`（`count`/`asyncValue`/`items`/`item`/`switchOn`/`rows`） | 所有页面 | 未实现（无状态类） | 无响应式、无重渲染 |
| `ObservedPropertySimplePU`/`ObservedPropertyObjectPU`/`SubscriberManager` | 装饰器编译产物 | 未实现 | `ReferenceError` |
| `ViewStackProcessor` | 装饰器编译产物 | 未实现 | `ReferenceError` |
| `setTimeout` 异步状态更新 | Index `aboutToAppear` | 未实现（无重渲染路径） | 计时器即使执行也不会更新已画节点 |
| `aboutToAppear` 生命周期 | Index/Detail/Settings | 未实现（只有 `initialRender`） | 初始化逻辑不运行 |
| `registerNamedRoute` | 装饰器编译产物 | 未实现 | `ReferenceError` |
| `FontWeight`/`HorizontalAlign` 枚举 | 页面修饰符 | 未实现 | `ReferenceError` |
| JSON/Reflect（运行时提供） | `router` 错误日志；装饰器编译产物 `Reflect.set/get` | 运行时提供（非 facade 责任，旧文误把 `Reflect` 算进缺失） | 不适用 |

## 3. 模块/资源/运行时能力

| 能力 | complex 用法 | facade/engine 状态 | 后果 |
|---|---|---|---|
| `router.pushUrl/back/getParams` | 首页↔详情/设置、参数传递 | 未实现 | 多页面导航不可用 |
| `hilog`（`@kit.PerformanceAnalysisKit`） | 所有交互日志 | 未实现（facade 用 `print`） | 日志语义不同 |
| `$r('app.string.*')` 多语言资源 | 首页/设置页文案 | 未实现 | 资源文案无法解析 |
| `$r('app.media.*')` media 资源 | 首页徽标 | 未实现 | 图片无法加载 |
| `UIAbility`/`window.WindowStage`/`loadContent` | `EntryAbility` | 不适用（engine 有自己的 bootstrap） | ability 生命周期不模拟 |
| 真实字体/字号（vp × density） | 所有 Text | 未实现：8×8 位图字体，按原始 px | 字形、度量和换行都不同 |
| 状态栏/窗口 inset | 页面在系统状态栏下布局 | 未实现 | ACE 内容整体下移 136 设备像素（录制时遮罩为黑），D1 从 y=0 开始 |
| Column 默认水平居中 | Fidelity 页未设 `alignItems` | 未实现（facade 总是左对齐） | ACE 文本水平居中，D1 左对齐（本次对照的主差异之一） |
| inspector id / UITree | `.id('p6_*')` | 未实现（D1 只产出 draw list） | D1 无 UITree，不能参与 O5 canonical 比对 |
| 装饰器语法 `@Entry/@Component/struct` | 所有页面 | 不支持（`es2abc` 直接拒绝） | 页面必须改写为手写 `ViewPU` 才能进 facade |

## 4. 为什么对照页是 Column/Text-only

既有三页（Index/Detail/Settings）每一项都落在“未实现”上，无法作为两侧同页
对照。P7-B 新增 `entry/src/main/ets/pages/Fidelity.ets`（真 ACE）与
`tools/apps/complex/fidelity/page.js`（D1 facade 形式）描述**同一个**只含
Column/Text 的页面，用 `FidelityAbility` 显式启动（默认 EntryAbility 与既有
页面行为不变）。这是为保真度对照新增的页面，不改变任何既有页面。

## 5. 实测差异（同一页面、同一 418×920 归一化应用窗口）

| 口径 | 差异像素 | 差异率 | 显著差异（通道差 >8） |
|---|---:|---:|---:|
| 公共区域 418×920 | 22,099 | 5.75% | 21,967（5.71%） |
| 整图 418×920 | 22,099 | 5.75% | — |

两侧尺寸相同，所以公共区域与整图口径重合（工具对不等尺寸的语义见
[report.md](./report.md) 与
[docs/P7-B-NOTES.md](../../../../../docs/P7-B-NOTES.md)）。可归因的主要来源：

1. ACE 顶部 136 设备像素状态栏在录制归一化时遮罩为黑（约 45 px 高），
   D1 帧没有该条带；
2. ACE 的 Column 默认水平居中、内容从状态栏下方开始；D1 左对齐、从 y=0
   开始（文本整体位置不同）；
3. 字体：ACE 系统字体 vs D1 8×8 位图字体；实测 D1 的字形行序与 ACE 上下
   相反（`native/framesink` 既有行为，本批未改）；
4. 无测量/换行/约束：同一 `fontSize` 的字形宽度与行高不同。

2026-12-24 复核批做了来源固定：给 Fidelity 页的 5 个 Text 加 `fid_*`
inspector id 后重跑，录制侧 canonical 由空变非空（`a1f7e81b…`）、
`ace/manifest.json` 与 HAP sha 都变，但**两侧帧、差异图和 `report.json`/
`report.md` 逐字节不变**（`defc2392…` / `d325efab…` / `4edb1bcf…` /
`0f8d2493…` / `d06ce377…`），且当步日志含 `HAPSIM_P6_FIDELITY_LOADED`。
所以 5.75% 确实来自已布局的 Fidelity 页，而不是启动窗。

这些差异是**测量结果**，不表示 facade 支持了未实现的组件，也不进入
`run-all` 或任何可安装性判据。
