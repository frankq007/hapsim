# P6-2B：多模块 HAP / HSP 支持现状评估

> 状态：**评估 + 最小 fail-closed 修复（2026-12-24）；P6-2C 起窄口径 HSP
> 已实现（仅 `run --via-emulator`）**。
> Demo：[tools/apps/multi-module/](../tools/apps/multi-module/)（entry HAP +
> shared HSP）。本文件记录工具链版本、实测矩阵、结论、修复内容与 HSP 支持
> 工程量。P6-2C 的 CLI/JSON/回滚契约见
> [DESIGN.md](../DESIGN.md) §19 与 [O4-EMULATOR.md](O4-EMULATOR.md) §7；
> **引擎路径与更宽的包管理 scope 仍不做**（§6）。

## 1. 结论

1. **单文件多模块不存在。** 一个 HAP 只带一个 `module.json`（`module.type` =
   `entry`/`feature`），一个 HSP 的 `module.type` = `shared`。所谓“多模块”是
   **同一个 bundleName 下的多个包**（entry HAP + 一个或多个 HSP），每个包各有
   自己的 `module.json`/`pack.info`。
2. **运行路径原本就是 fail-closed，没有假绿。** 只装 entry、不装 HSP 时，
   `hdc install` 实际失败（但 `hdc` 退出码是 0，只在消息里报
   `dependent module does not exist`）；`hapsim --via-emulator` 检查
   `install bundle successfully` 标记，映射为类型化 `install-failed`、
   exit 1、`appStarted=false`、无证据文件。若先装 entry 再删 HSP，`aa start`
   仍打印 `start ability successfully`，但进程立刻消失、UITree 是空壳；就绪
   轮询会把这种情况判为 `collect-failed`。两条都没有假成功。
3. **静态预检原本会误判。** `hapsim <entry.hap>` 在 `ea197d9` 上报告
   `HAPSIM-HAP-PREFLIGHT-OK`，JSON 里也没有依赖信息：
   - 不读 `module.dependencies`（entry 明确声明了 `library`）；
   - 不读 `pack.info`（删掉、或伪造成多 module，都仍 OK）；
   - 把 `.hsp` 当 HAP 预检，同样报告 OK（`moduleType=shared`、`ability=null`）。
   这属于“对一个无法单独安装的包声称 OK”，本批已修（§5）。
4. **HSP 支持工程量**：P6-2C 的窄口径（只 `--via-emulator`，重复
   `--hap`，不解析依赖、不做包数据模型）估时 ≤5 个工作日，已实现（§6）。
   含引擎路径/包数据模型/依赖与版本解析的宽口径仍约 2–4 周，本批不做。

## 2. Demo 与工具链

```text
tools/apps/multi-module/
  AppScope/app.json5          bundle com.hapsim.p6multi
  build-profile.json5         modules: entry(HAP) + library(HSP)
  build.sh                    ohpm install → hvigor assembleHap + assembleHsp → 分别签名
  entry/                      type=entry；Index.ets 从 'library' 导入
  library/                    type=shared；导出 MULTI_LABEL / buildLabel
  dist/                       entry-default-signed.hap、library-default-signed.hsp
  evidence/                   本文件引用的命令输出
```

构建/签名（debug profile + 模拟器 UDID）：

```sh
O4_DEVICE_ID=<udid> tools/apps/multi-module/build.sh
```

工具链（`evidence/environment/versions.txt`）：hvigorw 6.26.22、ohpm
26.0.1.220、node v24.14.1、JDK 21、SDK 26.0.1.130（HarmonyOS 26.0.1 / API
26）、hdc 3.2.0f、Emulator 26.0.1.200、guest 7.0.0.130。

产物（`evidence/environment/artifacts.txt`）：

| 文件 | 大小 | sha256 |
|---|---|---|
| entry-default-signed.hap | 57,202 | `8289a374…84d3581` |
| library-default-signed.hsp | 41,869 | `a79c82a5…d1f4da38` |
| entry-default-unsigned.hap | 20,487 | `5b055c14…6c4df66e` |
| library-default-unsigned.hsp | 6,247 | `8bfb7e37…2d4893` |

entry 的编译期 `module.json` 关键字段：

```json
"module":{"name":"entry","type":"entry",
  "dependencies":[{"moduleName":"library","versionCode":1000000}]}
```

library 的：`"module":{"name":"library","type":"shared"}`。

两个包的 `pack.info` 各只列自己一个 module（`evidence/environment/*.pack.info`）。
hvigor 的 `process-profile.d.ts` 明确 `module.dependencies` 是“依赖 HSP 的
moduleName 和 versionCode”；HAR 依赖被编进 HAP，不在这里。因此判断“是否
HSP 依赖”应读 `module.dependencies`，不是 `pack.info`。

## 3. 实测矩阵

设备：phone7（UDID `454D5504…0000`，HarmonyOS 7.0.0.130）。所有命令都用
`--hdc /opt/command-line-tools/sdk/default/openharmony/toolchains/hdc`。

### 3.1 预检（修复前，`ea197d9`）

| 输入 | 命令 | 结果 |
|---|---|---|
| entry HAP | `hapsim <entry>.hap` | `HAPSIM-HAP-PREFLIGHT-OK bundle=com.hapsim.p6multi module=entry ability=EntryAbility`，exit 0；JSON 无依赖字段 |
| entry HAP | `hapsim <entry>.hap --json` | `preflight=ok`，`moduleType=entry` |
| HSP | `hapsim <library>.hsp --json` | `preflight=ok`，`moduleType=shared`，`ability=null`，exit 0 |
| 删除 pack.info 的 entry | 自建 fixture | 仍 `ok` |
| pack.info 伪造成 2 module | 自建 fixture | 仍 `ok` |
| entry+HSP 目录 | `hapsim <dir>` | `unknown command` exit 2（不会扫描目录） |

结论：**静态层误判**——对需要外部 HSP 的 entry HAP、以及 HSP 本身都声称 OK。
（复现：在 `ea197d9` 上运行上述命令。）

### 3.2 `--via-emulator`：只装 entry（HSP 未装）

```sh
hapsim run com.hapsim.p6multi \
  --hap tools/apps/multi-module/dist/entry-default-signed.hap \
  --via-emulator --hilog-tag HAPSIM_P6MULTI \
  --data-root /tmp/hapsim-multi --instance p6multi
```

结果（`evidence/hapsim/01-prefix-entry-only-via-emulator/`）：

```text
stdout: { "appStarted": false, "exitCode": 1,
          "failureReason": "install-failed", "failureDetail": "hdc install rc=0", ... }
stderr: HAPSIM-EMU-FAIL reason=install-failed detail=hdc_install_rc_0
rc=1，`evidence` 为空对象（无证据文件）；`evidenceDir` 只是计划路径（目录里没有采集产物）
```

底层 `hdc install`（`evidence/device/01-entry-only-install.txt`）：

```text
msg:error: failed to install bundle. code:9568305 error: Failed to install the
HAP or HSP because the dependent module does not exist.
entry's dependent module: library does not exist
hdc_rc=0        ← hdc 退出码是 0，只有消息表明失败
```

判定：**没有假绿**。hapsim 不看退出码，看 `install bundle successfully` 标记。

### 3.3 手动先装 HSP、再装 entry

`evidence/device/02-install-hsp.txt`、`03-install-entry.txt`：两个包都输出
`install bundle successfully`，rc 0。启动后（`04-with-hsp/`）：

- `ps` 有 `com.hapsim.p6multi` 进程；
- UITree `pagePath=pages/Index`，文本含 `FROM-HSP-LIBRARY`；
- hilog `HAPSIM_P6MULTI_HOME_APPEAR label=P6-LIBRARY: FROM-HSP-LIBRARY`。

安装顺序结论：**HSP 必须先装**。反向顺序 entry 安装直接失败（3.2）。

### 3.4 `--via-emulator`：entry + HSP 都已安装

`evidence/hapsim/02-with-hsp-via-emulator/`：一次 `collect-failed`（重装正在
运行的应用后 `aa start` 返回成功但请求被丢弃的既有竞态），紧接着一次
`appStarted=true`、exit 0，证据齐全（screenshot/uitree/hilog，权限 0600）。
这与多模块无关，是 P5-D3e 已有的 launch 重试窗口；两个方向都 fail-closed
（失败时不采集、不报成功）。

### 3.5 删除 HSP 后的运行行为

`evidence/device/05-hsp-removed/`：

```text
bm uninstall -n com.hapsim.p6multi -m library   → uninstall bundle successfully
aa start -a EntryAbility -b com.hapsim.p6multi → start ability successfully
ps                                             → 空（进程已退出）
uitest dumpLayout                              → bounds [0,0][0,0]，children 为空，无 type=root
```

判定：`aa start` 的“成功”不可信；hapsim 的就绪判定要求树里至少有一个非空
`attributes.type` 节点，因此会 `collect-failed`，不会把 launcher/空壳当成功。

### 3.6 卸载

- `hdc uninstall com.hapsim.p6multi` 一次移除 entry + HSP。
- `bm uninstall -n <bundle> -m library` 只移除 HSP，entry 保留但无法启动（3.5）。
  未来支持路径必须把“卸载 HSP 前先移除/停用依赖它的 HAP”纳入设计。

## 4. 当前判定（P6-2B 修复前；P6-2C 变更见末行）

| 层 | 行为 | 判定 |
|---|---|---|
| `hapsim <hap>` 静态预检 | 对 HSP 依赖/HSP 本体报 OK | **误判**（P6-2B 已修） |
| `run --via-emulator` 只装 entry | `install-failed` exit 1，无证据 | fail-closed，但 reason 不点明缺 HSP |
| `run --via-emulator` 安装成功但运行失败 | 就绪轮询 `collect-failed` exit 1 | fail-closed |
| 引擎路径（`run --hap`，无 `--via-emulator`） | 预检后安装到本地 data root，不涉及真机 | 见 §5：与预检同步拒绝多模块 |
| `run --via-emulator` 重复 `--hap`（P6-2C） | 按给定顺序装；HSP 先、entry 后成功；失败反序回滚 | 已实现，见 §6 |

## 5. 修复：多模块/HSP fail-closed

### 5.1 行为

`hapsim-hap` 的 `parse_module_json` 现在：

- 若 `module.type == "shared"` → `hap-shared-module`（exit 2）；
- 若 `module.dependencies` 非空 → `hap-module-dependency`，detail 列出模块名
  （exit 2）；`dependencies` 存在但不是数组/项不是对象/缺 `moduleName` →
  `hap-metadata-invalid`。

两条 reason 都走既有 `Error::Hap`，exit 2；`--json` 输出
`code`/`reason`/`path`。**P6-2B 当时**，CLI 在 `--via-emulator` 接触 hdc
之前、以及 `run --hap` 写 data root 之前都会先预检，所以三条入口同时变成
“明确报错、零副作用”。**P6-2C 起**，`--via-emulator` 的同一输入（声明依赖
的单个 entry）走安装阶段失败：`install-failed`、exit 1、data-root 已建、
hdc 已调用（真机见 `evidence/hapsim/05-p6-2c-entry-only/`）；只有
`hapsim <hap>` 与 engine 路径仍保持预检 exit 2。

> P6-2C 起，`--via-emulator` 的每个 `--hap` 改用
> `preflight_with(EmulatorPackage)`：只放宽“shared 类型”和“非空
> `module.dependencies`”这两条单 HAP 拒绝，ZIP/metadata/名字校验不变；
> 角色（恰好一个非 shared entry）、同 bundle、module token（n≥2 时每个
> 包）由 CLI 另行校验。`hapsim <hap>` 与 engine 路径仍走 `preflight`，上面的两条
> 拒绝逐字不变。

```text
$ hapsim tools/apps/multi-module/dist/entry-default-signed.hap --json
{ "error": { "code": "hap-module-dependency",
             "message": "… module.dependencies requires external module(s)
                         library; HSP dependencies are not supported …" } }
rc=2

$ hapsim run com.hapsim.p6multi --hap <entry>.hap --via-emulator …
# P6-2B 当时：
hapsim: hap <entry>.hap: module.dependencies requires external module(s)
        library; HSP dependencies are not supported (reason=hap-module-dependency)
rc=2，data-root 未创建
# P6-2C 起同一输入不再于预检拒绝：进入安装，由设备以 install-failed 失败，
# rc=1、data-root 已建、证据为空（真机见 05-p6-2c-entry-only/）
```

`pack.info` 不参与判定：单个 HAP 的 `module.json` 已经是权威来源，额外解析
`pack.info` 会引入第二真相源；伪造/删除 `pack.info` 不影响结论（§3.1 的两个
fixture 修复后同样被 `module.dependencies` 拒绝）。这是 metadata 级检查，不是
签名/防篡改：把 `dependencies` 改成 `[]` 的 fixture 能过预检，但设备上的
`hdc install` 仍会因缺 HSP 失败，运行路径依旧 fail-closed
（`evidence/fixtures/`）。

### 5.2 不改的东西

- **P6-2B 当时**单模块 HAP（`dependencies` 缺失或 `[]`）行为逐字节不变：
  `tools/apps/complex` 的 HAP 仍 `preflight=ok`；`p5d3e.sh` golden 全绿。
  P6-2C 起，`--via-emulator` 新增多包安装与反序回滚、JSON `packages` 和
  `HAPSIM-EMU-INSTALL/ROLLBACK pkg=` 事件；单包输出的语义不变，但文档因
  多了 `packages` 键不再逐字节相同（off 路径 golden 仍逐字节一致）。
- `pack.info`、签名、ZIP 安全面、已有限制与 exit 口径不变。
- **P6-2B 当时**不新增安装能力、不改变 `--via-emulator` 的事件/JSON 契约；
  P6-2C 的增量见上一条与 §6.1。

### 5.3 测试与突变自证

- 单测（`crates/hapsim-hap`）：shared 类型、非空依赖、空依赖、三种畸形依赖。
- `tests/hap/` 新增 `module-dependency.hap`、`shared-module.hap`（由
  `make_fixtures.py` 生成，脚本已支持 `dependencies` 参数）；`p4.sh` 断言
  `run --hap --dry-run` 与裸 `hapsim <hap>` 两条路径都 exit 2、code 正确、
  detail 含 `library`。
- 突变自证：把 `if module_type == "shared"` 与 `if !dependencies.is_empty()`
  同时改成 `if false && …` 后，两条新单测 FAILED（其余绿）；还原后 7/7 通过。

### 5.4 门禁

`tests/integration/run-all.sh`（本机，含真模拟器软门）：

```text
== test counts: 227 = 205 unit + 22 CLI contract (matches README)
P1-INTEGRATION-OK / P3-INTEGRATION-OK / P4-PREWORK-OK
P5D0/P5D1/P5D2-INTEGRATION-OK
P5D3E-INTEGRATION-OK
P5D3E-REAL-OK runs=2 …
HAPSIM-P1-P3-OK
rc=0
```

native shim 宿主语义仍为 198 checks（`native/shims/tests/run.sh`，未被本批
改动）。计数已同步 README 与 `docs/P5-SUMMARY.md`（终态
**227 = 205 单元 + 22 CLI**；P6-2B 时为 220，P6-2C 时为 226）。

## 6. HSP 支持：窄口径已实现，更宽 scope 不做

### 6.1 P6-2C 已实现的范围（只 `--via-emulator`）

- **CLI 形态**：`--hap FILE` 可重复；只有 `--via-emulator` 允许多个，engine
  路径多给一个是 usage error（exit 2，点名 `--hap`/`--via-emulator`）。
  列表就是**安装顺序**，角色由 `module.type` 决定：恰好一个非 shared 包
  （entry），其余必须 shared（HSP）；所有包 bundleName 相同；n≥2 时每个
  包的 `module.name` 必须是 token（entry 与 HSP 都会进入回滚命令；单
  `--hap` 无回滚，不额外要求）。错误在 hdc/data root 之前以
  `hap-package-role` / `hap-bundle-mismatch` exit 2。
- **不做依赖解析/重排**：不读 `module.dependencies` 来决定顺序，不扫描
  同目录找 HSP。entry 在前只打 `HAPSIM-WARN emulator-entry-not-last`，
  由设备安装失败。
- **安装/回滚**：按给定顺序逐包 `hdc install -r`，每包必须见
  `install bundle successfully`；任一失败 → 本次已装包反序 best-effort
  卸载（每个包都用模块级 `bm uninstall -n <bundle> -m <module>`，镜像
  实测 entry 也只移除该 module），`install-failed`、exit 1、
  `appStarted=false`、无证据文件。
- **JSON/事件**：`packages` 数组（role/hap/hapSha256/module/install，
  回滚包另有 uninstall），顶层 `hap`/`hapSha256` 保持 entry；新增
  `HAPSIM-EMU-INSTALL pkg=…` 与 `HAPSIM-EMU-ROLLBACK pkg=…` additive
  事件。既有字段、事件顺序与不声明 HSP 依赖的单 `--hap` 行为不变；
  单 `--hap` 的 entry 若声明 `module.dependencies`，现在会进入安装并由
  设备以 `install-failed` 失败（exit 1），不再在预检 exit 2（真机矩阵
  第 1 项；`hapsim <hap>` 与 engine 路径仍拒绝）。
- **测试/证据**：`p5d3e.sh` 多包正序/缺包/反序 WARN/反序回滚/角色与
  bundle 拒绝；真机矩阵与产物见
  `tools/apps/multi-module/evidence/hapsim/05-*` … `09-*`（§7）。

### 6.2 已知限制（已文档化，不在本批扩大）

- 顺序完全由调用方负责；设备上必须 HSP 先、entry 后。CLI 只 warn，
  不自动修正。
- 回滚无法区分“本次新装”与设备上原有安装（`install -r` 覆盖），按
  “本次已装”处理；不做 `bm dump` 预探测。
- 不做版本匹配、重复 module、HSP 依赖 HSP 的传递闭包/环检测——由设备
  安装结果决定（fail-closed）。
- 不做 bundle 级安装目录/清单/版本管理。
- **引擎路径不支持 HSP**：`run --hap`（无 `--via-emulator`）仍只接受单个
  HAP，`hapsim <hap>` 的 `hap-shared-module` / `hap-module-dependency`
  拒绝不变。P4-B 的 data-root 安装是“一个 HAP 一个版本目录”，bundle 级
  多包、bootstrap 选哪个 abc 都是新的语义决策；1.1 VM 一进程一个 abc。

### 6.3 若将来扩大 scope 的工程量（本批不做）

| 项 | 内容 | 估时 |
|---|---|---|
| 依赖/版本解析 | 读 `module.dependencies`，校验 moduleName 唯一、versionCode、HSP→HSP 传递闭包与环，自动决定顺序 | 3d |
| 包数据模型 | bundle 级安装目录/清单/版本/原子事务；与 P4-B 单 HAP 模型合并 | 3–5d |
| 引擎路径 | data-root 多包安装与 bootstrap 选择 abc 的语义 | 5d+ |
| 回滚精确性 | `bm dump` 预探测区分原有安装，或安装前快照 | 1–2d |

**风险**：签名/版本匹配在真机上的行为、`bm uninstall` 的幂等性、重装
竞态（§3.4）。上述总计约 2–4 周，超出 P6-2C 窄口径。

## 7. 证据索引

| 路径 | 内容 |
|---|---|
| `evidence/device/01-entry-only-install.txt` | 只装 entry：hdc rc=0 但依赖缺失 |
| `evidence/device/02-install-hsp.txt` / `03-install-entry.txt` | HSP→entry 顺序成功 |
| `evidence/device/04-with-hsp/` | 进程、UITree（`FROM-HSP-LIBRARY`）、hilog |
| `evidence/device/05-hsp-removed/` | 删 HSP 后 `aa start` 成功但空壳树 |
| `evidence/hapsim/01-prefix-entry-only-via-emulator/` | 修复前 `install-failed` stdout/stderr |
| `evidence/hapsim/02-with-hsp-via-emulator/` | 两包已装时成功运行 + 截图/UITree/hilog |
| `evidence/hapsim/03-postfix-entry-preflight/` | 修复后 entry 预检 exit 2 |
| `evidence/hapsim/04-postfix-via-emulator/` | P6-2B 当时：修复后 `--via-emulator` 在 hdc 前 exit 2；P6-2C 起同输入见 `05-p6-2c-entry-only/`（exit 1 install-failed） |
| `evidence/hapsim/05-p6-2c-entry-only/` | P6-2C 真机：只给 entry，安装失败 exit 1，设备无残留（`command.txt`、JSON/stderr、argv、`bm dump`） |
| `evidence/hapsim/06-p6-2c-entry-first/` | P6-2C 真机：entry 在前 → `HAPSIM-WARN emulator-entry-not-last`，安装失败 exit 1，第二个包 skipped |
| `evidence/hapsim/07-p6-2c-success/` | P6-2C 真机：HSP→entry 正序成功，`packages` 两包 ok、`appStarted=true`；UITree `FROM-HSP-LIBRARY`、hilog 标记、截图（sha 见 `evidence-sha256.txt`） |
| `evidence/hapsim/08-p6-2c-rollback/` | P6-2C 真机：第三个包（/tmp 的坏 HSP）失败 → entry/library 反序模块级回滚，`bm dump` 由有到无、进程消失；`argv-extract.txt` 证明卸载顺序与 argv |
| `evidence/hapsim/09-p6-2c-module-uninstall/` | 镜像实测：`bm uninstall -n <bundle> -m <module>` 对 entry 也只移除该 module（作为 entry 回滚命令依据） |
| `evidence/fixtures/` | pack.info 删除/伪造、dependencies 清空三种变体与构造脚本说明 |
| `evidence/environment/` | 版本、产物 sha/大小、build.log、两个 pack.info |
