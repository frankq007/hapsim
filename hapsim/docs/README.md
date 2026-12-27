# docs/ 索引

本目录放**事实汇总、评估与验证证据**；规范契约以
[DESIGN.md](../DESIGN.md) 为准，使用与能力边界以
[README.md](../README.md) 为准。本页只索引现有文件，不新增结论。

“最后更新”按 `git log -1 --format='%ad %h' --date=short -- <file>` 记录
（P6-I 文档批之前的状态）；P6-I 文档批只改文案/索引，不改变各文档的结论。
P6-J 文档批新增 [P6-SUMMARY.md](P6-SUMMARY.md)，并按 P6 的实际交付校正
[P5-SUMMARY.md](P5-SUMMARY.md) 中受影响的计数、门禁位置与路径 B 表述；
仍不改变任何契约。P7 总结批新增 [P7-SUMMARY.md](P7-SUMMARY.md) 与
[P7-O5-GAPS.md](P7-O5-GAPS.md)，并按 P7 的实际交付校正 P7-B 行的过时状态；
数字仍以 README 为单一来源。
`extract` 空提取 exit 2 的行为修正单独改变 RUNTIME-FROM-IMAGE 的提取工具
结论，已在该行注明。

| 文件 | 用途 | 当前状态 | 最后更新依据 |
|---|---|---|---|
| [README.md](README.md) | 本索引：各文档用途、状态与更新依据 | 2026-12-24 新建（P6-I） | 本批提交（P6-I） |
| [RUNTIME-FROM-IMAGE.md](RUNTIME-FROM-IMAGE.md) | 用 HarmonyOS 模拟器镜像的 so 作运行时：镜像事实、库搜索顺序、提取工具、P0/P0.5/P0.6/P4 的 ABI 与验证 | 参考/证据文档，P0–P0.6 与 P4 入口已验证；不是门禁，契约以 DESIGN 为准；`extract` 解出 0 项 → exit 2 + `reason=extract-empty`（P6-I 行为修正，门禁 `p6i-extract.sh`） | 2026-12-24（P6-I 空提取修正）；此前 2026-12-23 `87d81c9` |
| [P5-SUMMARY.md](P5-SUMMARY.md) | P1–P5-D4 事实汇总：两条执行路径、组件能力、关键裁决与不做项、数字/复现、已知限制 | 当前有效；计数与 README 对齐（`cargo test` 241 = 216 + 25；shim 198 checks + 消毒 9 checks）；路径 B 已补 P6-C 窄口径多包/HSP | 2026-12-24 `f100f28`；P6-J 校正计数口径、P6 门禁位置、extract 空提取与已知限制 |
| [P6-SUMMARY.md](P6-SUMMARY.md) | P6-A…P6-I 逐批事实汇总：做了什么、修掉的真问题与交付 commit、当前产品能力、已知限制、数字/复现 | 当前有效（基于 `247c1b4` 实跑复核）；数字以 README 为单一来源；与 [P5-SUMMARY.md](P5-SUMMARY.md) 互链 | 2026-12-24 P6-J 本批新建 |
| [O4-EMULATOR.md](O4-EMULATOR.md) | P5-D4-O4：在真实模拟器上跑真实 HAP 的验证结果、脚本、证据、角色分工与接口草案 | 已验证证据（依赖真模拟器/hdc/签名 HAP）；软门禁 `p5d3e-real.sh` 的契约见 DESIGN §19 | 2026-12-24 `e531bb9` |
| [P6-MULTI-MODULE.md](P6-MULTI-MODULE.md) | P6-2B 多模块/HSP 现状评估与 fail-closed 修复；P6-2C 窄口径 HSP 的 CLI/JSON/回滚契约与限制 | 当前有效：单 HAP 路径拒绝 HSP 依赖/shared 模块；`--via-emulator` 多包已实现；更宽 HSP 支持未实现 | 2026-12-24 `e531bb9` |
| [P6-DIFFERENTIAL.md](P6-DIFFERENTIAL.md) | P6-K：静态预检 vs 模拟器 `hdc install` 的 60 样本差分（P6-G 的 23 个保留 + 37 个新形态；sha256/来源、逐条结论与处置、bundleName 语法修复、复现命令、未覆盖项） | 一次性证据（HEAD `6889bf3` 时采集），**不接门禁**；60/60 实跑，0 重试/0 重启 | 2026-12-24 `6889bf3` |
| [P7-B-NOTES.md](P7-B-NOTES.md) | P7-B（O5 第二段）：六步交互链、Back/Swipe 事件字段、ACE vs D1 保真度对照工具与能力差距表、`--unattended` 一条命令 | **①②③ 已实现**（`evidence-o5/comparison.txt` + `evidence-o5/fidelity/` + `evidence-o5/unattended.txt`）；对比工具不进门禁 | 2026-12-25（P7 总结批校正状态） |
| [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md) | P7-A（O5 第一段）：真 ACE 录制 + 主机确定性回放——录制内容、回放语义、确定性定义、CLI/事件/退出码、证据目录、安全与信任模型、provenance、门禁与竖切结果 | **竖切已实现**（`hapsim record --via-emulator`/`replay`，`p7a-replay.sh` 已进 `run-all.sh`）；record 本身需真模拟器、无自动门禁 | 2026-12-24 P7-A 复核收口 |
| [P7-SUMMARY.md](P7-SUMMARY.md) | P7-A/P7-B 事实汇总：两条链路、能力表、确定性口径、无人值守、已知边界、保真度、计数与门禁、证据索引 | 当前有效（baseline `0dd961d`；item 182 补第二个多步 app 证据）；计数以 [README.md](../README.md) 的 `cargo test` 计数行（或实测 `cargo test --workspace`）为单一来源，本文不重复具体数字 | 2026-12-25 本批新建 |
| [P7-O5-GAPS.md](P7-O5-GAPS.md) | 对照 [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md) 的验收条款逐条分类：状态、证据、差距、建议与代价；含候选缺口核实与下一批优先级 | 当前有效（baseline `0dd961d`）；item 182 后“app 覆盖”已满足；不改契约/计数 | 2026-12-25 本批新建 |
| [P8-FACADE-GAP.md](P8-FACADE-GAP.md) | P8-A：真实 HAP per-record 的 ArkUI 全局使用面、与 facade 的差集、宿主引擎真执行门禁（strict/baseline、逐 app sentinel、present 归属断言、断言突变）；只清单+门禁，无新语义。§9：P8-B 首批 entry——complex `pages/Index` 真实 record 执行 + 首帧 facade。§10：**P8-C 产品化**——真实 entry 移入 CLI/engine/runtime-shim（`hapsim run --entry-ohm/--entry-preload-abc`，默认关闭），facade 语义只剩 shared `arkts/facade/facade.js` 一份，`entry_host` 已删除。§11：**P8-D 自有 ViewPU 语义**——稳定 elmtId、依赖记录与 `set()` 单次 partial re-render、`observeComponentCreation2` 更新复用节点、`ForEach` 重建、`if/else` 分支替换、`@Prop`/`@Link`；生命周期 `aboutToAppear`/`aboutToDisappear` **已实现并在 committed fixture `tools/apps/viewpu` + driver 上证明**；committed complex Index 的 `aboutToAppear` **仍未调用**（需 hilog/setTimeout） | 当前有效；P8-A：3 app / 9 entries / 437 点 / app 并集 27 / merged 71 / present 5 / 缺失 22 / per-record 基线 59，strict 红、baseline 绿（P8-D 未改，仍 59/22）；P8-C：产品入口 strict/baseline 绿、树 `n=22`；P8-D：VIEWPU 门禁 10 帧全绿，complex `n=22/22/24/20`、fixture `n=17/17/17/17/19/15`；item 190 增加 update-id 断言（over-render 必红）、双向突变钻与 trace-on/off 逐帧等价 | 2026-12-27 item 190 后修订 |

## 维护工具

- [tools/docs-token-check.py](../tools/docs-token-check.py)：从代码抽取
  reason 常量、`HAPSIM-*` 事件 token 与 `hap-*`/`install-*` 错误码，和
  DESIGN 表逐项比对。**不进 `run-all.sh`**（P6-I 约定）。用法：

  ```bash
  python3 tools/docs-token-check.py
  ```

  退出码 0 表示没有“文档有码无”、没有代码存在但 DESIGN 未提及的 reason
  token，也没有 reason→exit 映射不一致；`CODE-ONLY event tokens` 只作
  信息列出（可能是有意省略的内部/自检前缀）。
