# P6 成果汇总（P6-A…P6-I）

> 状态：事实汇总，按提交 `247c1b4`（2026-12-24）复核。本文只汇总仓库里能
> 核到的结论、数字与出处，**不改变任何契约、退出码、门禁阈值或测试断言**；
> 契约与权威措辞仍以 [DESIGN.md](../DESIGN.md) 与 [README.md](../README.md)
> 为准。P1–P5-D4 的事实汇总见 [P5-SUMMARY.md](P5-SUMMARY.md)，两份文档
> 互链：P5 讲两条执行路径与既有能力，本文讲 P6 每一批新增了什么、修掉了
> 哪些真问题、验证到哪一步，以及仍不覆盖什么。

P6 的编号有两套：协调侧的字母（A–H）与仓库里的原名。对应关系按
[README.md](../README.md)「P6 批次（A–H）」：A=P6-1B、B=P6-2B、C=P6-2C，
D–H 同名。`P6-2A`（`--hilog-tag`）落在 B 与 C 之间，不在 A–H 的字母映射
里，本文单独列一段，避免硬塞进某一批。P6-I 是文档/工具批，并带一处
`extract_sysroot` 行为修正。

## 1. 逐批记录

每段按“做了什么 / 抓到的真问题 / 交付 commit / 验证方式”写。commit 均已用
`git log` 核到；不是每批都只对应一个提交，复核修复单独列在同一批内。

### P6-A（P6-1B）：复杂 ArkTS App 与模拟器 e2e

**做了什么**：新增 `tools/apps/complex/`——一个真实 DevEco 工具链构建/签名
的多页面 ArkTS App（router 导航、`List`/`ForEach`、media 与中英文资源、
`setTimeout` 异步状态、长列表滚动），以及 `e2e.sh`：连跑两次
`hapsim run --via-emulator`，用真实 `hdc`/`uitest` 做导航、滑动与采证，
逐步骤提交截图与 UITree 证据。

**真问题**：
- 启动后的就绪探测原先要求 UITree 文本包含 App 自己的 bundleName（O4 demo
  恰好显示了它），普通 App 因此永远收集失败。改为“窗口树里存在
  `attributes.type` 非空的节点”即视为就绪（`0dfdc8d`）。
- 复核发现真实 `uitest dumpLayout` 的顶层是 `type == ""` 的空壳，真正的
  类型根在第一个子节点，所以递归是承重的；原 fixture 把类型放在顶层，
  删掉递归仍全绿，而产品路径会在真机上 100% collect-failed。补了真实嵌套
  形状的回归用例，fake-hdc 的 readiness 树也改成真实形状（`12bfa2e`）。
- 文档把“末尾 stderr 不影响判定”说得过宽；实际只容忍不含花括号的尾随
  文本，含花括号时 fail-closed（15 s 超时后 collect-failed，不会假成功）。
  改成精确表述（`e9e429c`，纯文档）。

**验证**：人工 e2e（需运行中的模拟器 + hdc + 签名 HAP），非默认门禁；
两次运行的 canonical UITree 相同。仓库里没有把它接成自动软门。

### P6-2A（字母映射之外）：`--hilog-tag`

**做了什么**：`--via-emulator` 新增 `--hilog-tag`（默认 `HAPSIM_O4`），在
任何 HAP 读取/hdc 调用前校验 `^[A-Za-z0-9_.-]+$`，并作为 additive
`hilogTag` JSON 字段暴露。

**真问题**：guest 的 `hilog` 会把 `-r`/`-x`/`--help` 当自己的选项，首字符
为 `-` 的 tag 可注入/改变采集行为；校验改为拒绝首字符 `-`，fake-hdc 增加
hostile case，并断言 hostile tag 不创建 `run/` 树（`1c4dfcf`）。
`ea197d9` 是功能本体，`3820e9d` 把规则写进 `--help`/DESIGN/README（文档）。

**验证**：`p5d3e.sh`（fake hdc 硬门禁）覆盖默认/显式/非法/空 tag 与
“无 `--via-emulator` 时拒绝”；complex e2e 断言 `hilogLines > 0`。

### P6-B（P6-2B）：多模块/HSP 现状评估与 fail-closed

**做了什么**：交付 `tools/apps/multi-module/`（entry HAP 依赖 shared HSP，
含构建/签名脚本、设备安装矩阵与证据），并把静态预检从“误判 OK”改成
fail-closed：`module.dependencies` 非空 → `hap-module-dependency`；
`module.type = shared` → `hap-shared-module`；两者都在 hdc 与任何 data-root
写入之前 exit 2。HAR 依赖编译进 HAP，不受影响；`pack.info` 不作权威
（`c556114`）。

**真问题**：
- 旧预检对“无法单独安装的 entry（声明外部 HSP）”和 HSP 本身都报
  `HAPSIM-HAP-PREFLIGHT-OK`，是假成功；这是本批的核心修复。
- 复核发现 `module.dependencies[].moduleName` 未走名称白名单，JSON 转义的
  换行可插进 `hap-module-dependency` 的 detail，伪造事件行；改用与
  `module.name` 相同的白名单，两种预检模式都生效（`aeaf8d7`）。
- `29acba1` 只修正失败文档中 `evidenceDir` 的措辞（纯文档）。

**验证**：`cargo test` + `p4.sh`（单 HAP 路径两类拒绝）；设备侧矩阵见
`tools/apps/multi-module/evidence/`。更宽的 HSP 支持当时未实现。

### P6-C（P6-2C）：窄口径 HSP

**做了什么**：只给 `--via-emulator` 增加重复 `--hap`：列表即安装顺序
（HSP 先、entry 后），角色由 `module.type` 决定而不是位置；恰好一个非
shared 的 entry、全部包同 bundle、n≥2 时 module 名必须是 token；错误在
hdc/data root 之前以 `hap-package-role`/`hap-bundle-mismatch` exit 2。逐包
安装并要求 `install bundle successfully` 标记（`hdc` rc=0 不算成功）；
失败时对“本次已装”的包反序 best-effort 卸载，返回 `install-failed`、
exit 1、`appStarted=false`。JSON 增加 additive `packages[]`，顶层
`hap`/`hapSha256` 仍是 entry（`6de02fc`）。

**真问题**：复核发现三个“单包失败不回滚”的断言写在单包**成功**用例里，
回滚路径根本到不了，属于真空断言；移到两个单包失败用例，并做突变证明
（强行让单包回滚 → `p5d3e.sh` 红）（`934ba82`）。`e531bb9` 修正被
P6-2C 改写的历史表述、补 `hap-package-role` token 行与初始守卫。

**验证**：`p5d3e.sh`（fake hdc 硬门禁：正序/缺包/反序 WARN/反序回滚/
角色与 bundle 拒绝）+ `p5d3e-real.sh`（真模拟器软门禁）。**engine 路径
仍只接受单个 HAP**，`hap-shared-module`/`hap-module-dependency` 拒绝不变。

### P6-D：HAP 预检的确定性变异模糊

**做了什么**：新增 `tests/integration/p6d-fuzz.sh` + `p6d_fuzz.py`（Python
3 标准库），固定种子与固定算子，按 `(base, operator, seed)` 生成 108 例
（7 baseline + 25 known-bad + 76 变异）到临时目录；oracle 是真实 CLI
（文本 + `--json`）。断言 rc 只能 0/2、无 panic/abort、失败 stderr 单行且
`error.code` 属于已知 `hap-*` 集合，成功只允许显式 allowed-OK 表；非空
EOCD 注释（良性/伪造）必须 exit 2 `hap-zip-comment` 且不回显注释文本
（原为 allowed-OK，owner 2026-12-24 裁决对齐设备后收紧）。接在
`run-all.sh` 的 P4 之后（`f5505e4`）。

**真问题**：
- `extract_to` 内部的名字/符号链接重检查在 CLI 路径上到不了（预检先拒），
  删掉它们 p6d/p4/p1/cargo test 全绿，等于没有看守；补 `HapPackage`
  直接构造的单测，并由 p4 的 `symlink.hap` 安装拒绝补黑盒（`17cb993`）。
- `extract_to` 的复制长度检查（`copied != declared`）同样需要独立看守；
  由 `installable-v1-size-lie.hap` 与单测锁住（`69bf4dc`，跨 P6-D/F）。
- 文档的变异覆盖示例方向写反、p6d 与 p4 的分工说得过粗；分别修正为
  “分支级 p6d 仍绿、p4 红”和“76 个变异里 43 个只钉类型化失败，具体 token
  由 p4 看守”（`66c3701`、`482d174`，纯文档）。

**验证**：`p6d-fuzz.sh` 硬门禁，≤60 s，无网络/模拟器；同一提交两次输出
逐字节一致（仅 `elapsed=`）。本次实测 108 例、`HAPSIM-P6D-OK`。

### P6-E：engine conf/argv 的确定性变异模糊

**做了什么**：新增 `p6e-fuzz.sh` + `p6e_fuzz.py`，固定种子
`[0,1,2,7,13]` 与固定算子，对 `launcher.conf`、param 合并顺序、engine/CLI
argv 生成 140 例基线；oracle 是宿主 engine（`native/engine/build.sh`，
`cc -DHAPSIM_NO_RUNTIME`，与镜像 engine 共用 conf.c/launcher.c）加真实
CLI。接在 P6-D 之后（`7e63071`）。

**真问题**：
- Rust CLI 用 `std::env::args()`，非 UTF-8 argv 直接 panic（rc 101）；改为
  `args_os` + `collect_utf8_args`，类型化 `usage`/exit 2，且在任何文件系统
  副作用之前返回。
- engine 的 stderr 诊断与 param 回显原样打印未消毒的 conf/argv/param 值，
  内嵌 LF/CR 可伪造第二条 `HAPSIM-*` 事件行；新增
  `hapsim_line_safe_copy`（只去掉 Unicode 行终止符，保留合法 param 值里的
  空格/`=`）。

**验证**：`p6e-fuzz.sh` 硬门禁，两遍 `cmp`；断言物理行不可注入、
`appStarted=true` 不出现、`persist.para` 只读。本次实测 165 例（含 P6-F
的 25 个上限用例）。

### P6-F：解析上限（fail-closed）

**做了什么**：给 conf/param/CLI argv 加确定上限：`launcher.conf` 单行
64 KiB / 文件 1 MiB / 条目 1024；`param_file` 与 `persist.para` 单行
64 KiB / 文件 1 MiB / 行数 4096；CLI argv 单元素（含 `--key=value`）64 KiB。
超限是类型化 exit 2，不截断；阈值恰好等于时通过。文件大小先 `fstat`，
有行终止符的非规则流再靠字节计数兜底（`b50c81c`）。

**真问题**：
- 这些输入原本无界，`getline` 会为超大文件持续分配；P6-E 复核时确认为
  空项，本批补上。
- 复核补强：加“恰好等于阈值通过”的接受侧断言（失败支路不能靠“没有
  expected_reason”混过）、把 fstat 层与字节计数层拆成不同 detail 与 FIFO
  用例、加一条 CLI→engine 端到端用例，钉住“CLI 单 argv 64 KiB 与 engine
  单 conf 行 64 KiB 是两道不同量纲的防线”（`41b9dd1`）。

**验证**：同一个 `p6e-fuzz.sh` 内的 25 个上限用例（22 个两侧 + 2 个 FIFO
+ 1 个端到端）+ `cargo test` 单测；`conf-*`/`param-*` 均先于
profile/HAP/data-root/hdc 读取。**不覆盖资源耗尽压测**（GB 级文件、百万
行）与无终止符流（如 `/dev/zero`）。

### P6-G：静态预检 vs 模拟器 `hdc install` 差分

**做了什么**：新增 `tools/apps/differential/`：`build_corpus.py` 确定性
生成 23 个样本，`run_diff.py` 对每个样本跑真实 hapsim、用调试 profile
签名、装前 `bm dump`、记录 `hdc install` 完整消息（hdc 失败也可能 rc=0）、
成功才卸载，证据分 pre-fix/post-fix 落盘。结论写在
[P6-DIFFERENTIAL.md](P6-DIFFERENTIAL.md)，**不接门禁**（`a4d5db2`）。

**P6-K 追加（2026-12-24，`6889bf3`）**：语料扩到 **60 个样本**（P6-G 的
23 个原样保留 + 37 个新形态：名称/JSON/资源/权限/API 边界、HSP 组合、
P6-D 结构变异），运行器加上单样本超时/重试/模拟器重启/30 分钟硬上限和
逐样本证据，并在同一台 phone7 上无人值守实跑 60/60（85.8 s，0 重试、
0 重启）。最新总表、分类与逐条判定以
[P6-DIFFERENTIAL.md](P6-DIFFERENTIAL.md) 为准。

**真问题**：`app.bundleName` 语法漏检——旧白名单接受 `-`、6 字节、
129 字节和数字开头的名字，设备 bundle manager 全部拒绝。按设备实测收紧为
**7–128 字节、首字节 ASCII 字母、仅字母/数字/`.`/`_`、无 `-`**，并补
fixture/单测/突变证据（`a4d5db2`）。

复核把“接受侧”从推断变成实测：7 字节、128 字节、首字节大写三个样本在
设备上安装成功；四个负例在设备上得到同一个错误码 `9568344`
`install parse profile prop check error`，设备不区分是哪条子规则失败——
预检拆成 minimum/maximum/character 三种 detail 是预检自己的诊断契约，
不是四条独立观测。另把 hapsim 的 stdout/stderr 分开留存，避免 token 靠
混合流推断（`a0ff1c5`）。

**不夸大的边界**：这是一次性证据，只对 bundleName 这个可测子集给出
“可修的漏检”结论；其余“预检接受/设备拒绝”属于设备安装清单要求，
“预检拒绝/设备接受”是产品口径或安全向防御，均未改口径。23 个样本里
设备不可测 1 个、设备拒绝不可归因 1 个。

**验证**：人工运行（需模拟器、SDK 签名材料与 Java），不是门禁；本次
复核未重跑设备。

### P6-H：HAP metadata JSON 解析面的变异模糊与加固

**做了什么**：新增 `p6h-fuzz.sh` + `p6h_fuzz.py`，语料取自 committed
good fixture 的 `module.json`/`config.json`（启动打印 5 行 SHA-256 来源），
用固定字段、零 DOS 时间戳的 stored ZIP 重建容器，只变异 JSON；生成
109 例（4 baseline + 4 known-bad + 101 变异，24 个显式 allowed-OK 两侧）。
接在 P6-E 之后（`4f6845b`）。

**真问题**：
- 共享 JSON 解析器原先无深度/值数/单字符串上限；1 MiB metadata 的深嵌套
  可耗尽 8 MiB 栈（abort/rc≠2），大值/大串可放大内存。现在
  `json.rs` 在读满前 fail-closed：深度 128、值 262144、单字符串 256 KiB，
  恰好等于通过、+1 拒绝。
- 重复对象键原先由 `BTreeMap` 静默 last-wins，不同读取方可能取不同值；
  现在一律拒绝（`duplicate object key`）。
- `module.json` 存在时，`config.json` 的 bundleName 只比较、不校验，原样
  插进 `hap-metadata-mismatch` detail；一个 JSON `\u000a` 就能在 stderr
  伪造第二行。现在先过 `validate_bundle_name`，mismatch detail 用 `{:?}`；
  `run <bundle>` 的位置参数同理改用 `{:?}`。名称字段
  （`module.name`/`mainElement`/`abilities[].name`）的 detail 也由
  “先校验 + `{:?}`”看守。
- 复核发现“只比上限多 1、输入在边界附近结束”的用例无法区分“读到越界处
  就拒”与“读满再拒”。补三档位置锁定：300/600 KiB 单串（拒绝位都报
  ~262 KiB，跟踪上限而非串长）、300000 个值后接 ~330 KiB 尾巴（在越界值
  处拒绝，不读到 EOF）、100000 层数组（在递归前拒绝；若检查移到容器关闭
  处会栈溢出 abort）。另有 `p4.sh` 的含 `\n` bundle 用例钉住单物理行
  （`bcf2239`）。`d8c0d26` 只修正测试范围措辞（纯文档）。

**验证**：`p6h-fuzz.sh` 硬门禁，两遍各 ≤60 s 且事后合计检查，单次
≤500 ms；本次实测 109 例、整器 ~0.9 s。**不覆盖设备侧行为**，也不覆盖
P4-A 不读的字段（`pack.info`/`resources.index`/权限/
`compileSdkVersion` 等，未知字段只断言被忽略）。

### P6-I：文档/工具批与 `extract_sysroot` 空提取修正

**做了什么**：
- 新增 `tools/docs-token-check.py`：从代码抽取 reason 常量、`HAPSIM-*`
  事件 token 与 `hap-*`/`install-*` 错误码，与 DESIGN 表逐项比对；
  **不进 `run-all.sh`**（P6-I 约定）。同时建 `docs/README.md` 索引、把
  P6 各批写进 README、修正 DESIGN token 表（`f100f28`）。
- 首屏 CLI 文案不再写死“P1-P3/P4-A/P4-B”，改为反映当前能力，并明确
  `appStarted` 仍为 false（`9050394`）。
- token 审计支持 `FOO-BAR/BAZ/QUX` 这类多段斜杠简写（`5b81ac3`）。
- 复核补强：ETSSTDLIB 的 `FAIL` 分支（missing/not-panda/incompatible-
  version/execute-failed）原先没有断言消毒后的 `path=`，把 `path_display`
  改回原始 `path` 仍可能绿；现在每条 FAIL 行都钉住固定字段的消毒形态，
  并证明带空格/`=`/`appStarted=true` 的路径不能伪造字段或第二行
  （`cd0ca27`、`481401e`）。后者还重锚了 DESIGN 的行号引用。
- **行为修正**：`extract_sysroot.py extract` 解出 0 项时原先打印
  `extracted 0 entries` 并以 0 退出，是假成功；现在 exit 2，stderr 打印
  `reason=extract-empty`。指向只有 qcow2 overlay 的 deploy 目录就是这种
  形状（`247c1b4`）。

**真问题**：0 项假成功；ETSSTDLIB FAIL 分支消毒无看守；token 审计对
多段简写会漏报（都会让“文档与代码一致”的检查失真）。

**验证**：`tests/integration/p6i-extract.sh` 工具硬门禁（4 组断言：
空 deploy → rc 2 + `reason=extract-empty` 且不写文件；非空镜像但闭包解析
为空 → 同样 rc 2；`--include` 缺失仍 rc 1；非空提取仍 rc 0 且内容一致；
需 e2fsprogs）。`native/engine/selftest.sh` 覆盖 ETSSTDLIB 四个 FAIL 分支；
`native/shims/tests/run.sh` 的消毒 9 checks；`docs-token-check.py` 为人工
工具，不进 `run-all.sh`。

### 跨批的复核修复

除上面各批内的复核提交，另有两个跨批提交：`a0ff1c5`（P6-G 接受侧实测
+ 分离 hapsim 流 + DESIGN 64 KiB 依据修正）与 `69bf4dc`（`extract_to`
复制长度看守 + P6-D/E 文档修正）。它们不改变任何门禁阈值。

## 2. 现在的产品能力到哪

**装配**：`hapsim run` 生成 `launcher.conf`（含实例目录、flock、
`control.sock` bind、param 灌入），engine 按 conf 执行；CLI/engine 的
conf/param/argv 都有确定上限与类型化拒绝。

**静态校验**：`hapsim <hap>` 做 P4-A 预检（ZIP central directory +
DEFLATE、路径/符号链接/尺寸/总量限制、`module.json`/`config.json` 元数据
与 bundleName 语法）；P6 把 JSON 解析本身也限深/限值/限串并拒绝重复键。
`run --hap` 才做原子安装；预检本身不安装、不写 data root、不 exec、
不校验签名。

**自渲染栈**：`--with-arkui` 在 1.1 运行时上执行合成 hello 页并输出节点
树；`--frame-out` 写真实 CPU 像素帧（RGBA8/PAM/PNG）；`--with-wm` 经
同 SONAME 的本地 `libwm.z.so` facade 走 `Window::Create`→`Show`→
`Destroy`，`Show` 复用帧 sink。

**模拟器真跑**：`--via-emulator` 走真实 `hdc`：预检 → 设备选择 → 安装
（可重复 `--hap`，单包或窄口径 entry+HSP）→ 启动 → 截图/UITree/hilog →
单个 JSON 文档。安装失败按本次已装包反序回滚；只有安装、启动、三项证据
全部成功才 `appStarted=true`。关闭开关时既有 engine 输出逐字节不变。

**失败面**：预检/安装/emulator/解析上限都有类型化 reason/token 与确定
退出码；事件行经过单行消毒，conf/argv/名称字段的换行不能伪造
`HAPSIM-*` 事件。

**仍然没有**：进程内没有真实 Ability 生命周期、没有 AppRunner、没有
真实 ACE/ArkUI/RenderService。进程内所有成功事件仍是 `appStarted=false`；
`--with-wm` 只是本仓 native facade，不是镜像 ACE 的窗口实现。真实执行、
渲染/像素与 UITree 由模拟器提供（O4 裁决），hapsim 负责装配、静态校验、
日志与退出码契约。

## 3. 已知限制与不覆盖项

不美化地列在这里，详见链接：

- **P6-G/P6-K 是一次性差分证据，不接门禁**；P6-G 只对 bundleName 这个
  可测子集给出“可修漏检”的结论。P6-K 的 60 样本轮仍有不可测 4 个
  （签名器先拒绝）与不可归因 3 个（`9568340 install parse no profile`），
  见 [P6-DIFFERENTIAL.md](P6-DIFFERENTIAL.md)。
- **P6-H 不覆盖设备侧**，也不覆盖 P4-A 不读的字段（`pack.info`、
  `resources.index`、权限、`compileSdkVersion`、JSON5 源码形态）；对设备
  UI 树只是共享上限，正常树远低于阈值，未测超大真实树。
- **P6-D/E 不覆盖资源耗尽压测**（GB 级文件、百万行；上限不等于压测）、
  无终止符的非规则流（如 `/dev/zero`；P6-F 的 FIFO 用例只覆盖有终止符的
  非规则流）、签名语义与设备行为。
- **HSP 仅窄口径**：只 `--via-emulator`，顺序由调用方负责（entry 不在
  最后只 WARN，由设备失败），不做依赖/版本解析、不做 HSP→HSP 传递闭包、
  不区分“本次新装”与设备原有安装。**engine 路径仍只接受单个 HAP**
  （[P6-MULTI-MODULE.md](P6-MULTI-MODULE.md) §6）。
- **模拟器路径是软门**：需要 GUI、`hdc`、`/dev/kvm`、签名 HAP 与
  DISPLAY；缺前置时 `HAPSIM-EMU-SKIPPED` + exit 2，只有
  `HAPSIM_ALLOW_EMU_SKIP=1` 才 exit 0，**skip 不是 pass**。
- **`extract_sysroot.py` 需要原始 ext2 镜像**（`system.img` 等）与
  e2fsprogs；只有 qcow2 overlay 的 deploy 目录会 0 项 exit 2，需要先转换。
- **进程内仍无真实 Ability/ACE/AppRunner**，`appStarted=false` 的语义
  不变（见 §2 与 [P5-SUMMARY.md](P5-SUMMARY.md) §3/§5）。

## 4. 数字与复现

README 是数字的单一事实源。P6 各项按 `247c1b4` 在 2026-12-24 实跑复核；
`cargo test` 一行在 P7-A 后按当前 HEAD 复跑（见括号注），其余栏仍是
P6 的实跑结果：

| 项 | 实跑结果 | 命令 |
|---|---|---|
| workspace `cargo test` | 计数以 [README.md](../README.md) 的 `cargo test` 声明为单一来源（workspace 总数 = 单元 + 25 CLI 黑盒；离线、`--locked`；P6 结束时为 241 = 216 + 25，P7-A 新增 `hapsim-o5` 22 + `o5record` 3 个单测，复核批新增 1 个 sha256 增量单测，P7-B 新增 1 个 swipe 事件单测（268 = 243 + 25），复核残余批新增 5 个：replay 缺 manifest 行 1 + `o5record` profile 归一化 3 + eocd 1 字节注释 1；P7-B ③ 新增 10 个：步骤脚本解析/拒绝 5、realpath 收敛/文件上限 2、app realpath 白名单 1、坐标越界 1、非 complex 自动发现 1；P7-B ①② 里程碑复核批新增 5 个：`o5record` 断言看守 4 + `short` 组合钉住 1；P7-B ③ 里程碑复核批新增 11 个：`bm dump` absent 三形状 3 + 登记文案/信号 rc=null 2 + 失败卸载落盘 1 + `start.sh` exit 7 自停与 exit 4/3 不接管 3（exit 5/6 当时无看守）+ 五支 skip reason/顺序 1 + start 脚本路径 None 1；P7-B ③ 二次复核批新增 14 个：命令读线程有界 join 2、`start.sh` spawn 后兜底 stop 7（exit 5/6/7、2/3、超时、信号、spawn 失败；替换原有 3 例，净 +5）、stop 事件 stopped/not-running 1、hdc 选择映射 4、失败清理先落盘再报错 1、`bm dump` 原文 vs 240 摘要 1；P7-B ③ 三次复核批新增 12 个：success 分支自停/armed 2、stop 预算独立 1、STOP failed 事件行 2、`finish_recording` 落盘/顺序 3、uninstall 两种失败文案 2、迟到完整行 1、ETXTBSY 重试返回原错误 1；P7-B ③ 收口追加批新增 5 个：两次 target 复查 4 + uninstall 事件行 probeRc 两形状 1；P7-B ③ 收口二批新增 3 个：多台 + `--device-id` 正格 1、重复 id 反例 1、选定后 `-t <id>` argv 看守 1；P7-B ③ 收口三批新增 2 个：直接驱动 `unattended_inner` 的单一设备选择 argv 看守 1 + 两次探测不一致即 `device-ambiguous`/exit 2 且零 install 的看守 1；P7 收口 item 183 新增 1 个：生产入口 `record` → `record_inner` 的 `expect` 失败接线看守（`?` 改为 `let _ =` 即红）；当前总数以 README.md 的 `cargo test` 声明为准） | `CARGO_NET_OFFLINE=true cargo test --workspace --locked` |
| P6-D | **108 例**，`HAPSIM-P6D-OK cases=108`（实测 0.2 s） | `tests/integration/p6d-fuzz.sh` |
| P6-E/P6-F | **165 例**（P6-E 140 + P6-F 25），`HAPSIM-P6E-OK cases=165`（实测 0.3 s） | `tests/integration/p6e-fuzz.sh` |
| P6-H | **109 例**（4 baseline + 4 known-bad + 101 变异，24 allowed-OK 两侧），`HAPSIM-P6H-OK cases=109`（实测 0.9 s） | `tests/integration/p6h-fuzz.sh` |
| native shim 宿主测试 | **198 checks** + 事件消毒 **9 checks** | `native/shims/tests/run.sh` |
| P6-I 提取工具 | **4 组断言**，`HAPSIM-EXTRACT-GATE-OK empty-rc=2 reason=extract-empty nonempty-index-rc=2 include-missing-rc=1 positive-rc=0` | `tests/integration/p6i-extract.sh` |

P6-D/E/F/H 都是硬门禁，接在 `run-all.sh` 里；P6-I 的提取门禁也接在
cargo 计数之后（需 e2fsprogs）；`docs-token-check.py` 按 P6-I 约定**不进**
`run-all.sh`，单独运行：

```bash
tests/integration/p6d-fuzz.sh
tests/integration/p6e-fuzz.sh
tests/integration/p6h-fuzz.sh
native/shims/tests/run.sh
tests/integration/p6i-extract.sh
python3 tools/docs-token-check.py
```

## 5. 边界声明

本文是 P6 的**事实汇总**：所有结论都能在链接的 README / DESIGN / P6 专项
文档与提交里核到；本文不新增契约、不改退出码、不改门禁阈值、不改测试
断言，也不把“未接门禁的一次性证据”写成门禁、把“窄口径”写成完整支持。
P6-G/P6-K 的证据结论以 [P6-DIFFERENTIAL.md](P6-DIFFERENTIAL.md) 为准，本文
只转述、不重判；P5 的历史裁决记录以 [P5-SUMMARY.md](P5-SUMMARY.md) 为准。
任何冲突以 [DESIGN.md](../DESIGN.md) 与 [README.md](../README.md) 为准。
