# hapsim JSON schemas（设计参考）

> **owner 裁决（2026-12-22）**：本目录下的 `*.json` 是**设计参考 / 文档辅助**，
> **不是运行时契约，也不是验收门禁**。它们不接入任何测试或运行时校验。

## 契约来源

- 运行时字段契约以**代码**（各 crate 的 struct 与序列化实现、engine 输出）和
  [DESIGN.md](../DESIGN.md) / [README.md](../README.md) 的文字为准。
- 本目录 schema 与代码或文档冲突时，**以代码与文档为准**；schema 不具约束力。
- JSON 输出本身确实带顶层 `schemaVersion`（字段名 `schemaVersion`，当前整数值
  `1`，由 `hapsim-cli` / `hapsim-plan` 写出）。这是运行时真实契约的一部分；
  本目录的 schema 不是它的定义来源。

## 已知偏差（已裁决，不修）

`profile.schema.json` 与 `hapsim-profile` 的 `Profile::parse` 已经漂移。
2026-12-22 逐项核对：**21 个顶层字段中 19 个的接受/拒绝判定相反**（只有
`width` / `height` 一致），根级 `additionalProperties: false` 也与解析器
「忽略未知字段」相反。主要相反项：

- **必填**：schema 要求 `locale` / `colorMode`；解析器给默认值，接受缺失。
- **枚举**：schema 接受 `deviceType: "default"`，解析器拒绝；解析器接受任意
  `foldStatus` / `foldStatuses` / `camera` 值，schema 拒绝枚举外值。
- **范围**：schema `densityDpi` 为 72–1280，解析器为 80–640（双向相反）；
  `location.latitude` / `longitude` / `accuracy` 与 `statusBarHeight` /
  `navigationBarHeight` 的下限 schema 检查、解析器不检查。
- **类型/结构**：`name` 的模式，以及 `description` / `fontScale` /
  `refreshRate` / `model` / `systemBars` / `round` 的类型、`input` / `sensors` /
  `location` 的 `additionalProperties: false`，schema 拒绝而解析器忽略/默认后
  接受。
- **根级未知字段**：schema 拒绝，解析器忽略。

owner 2026-12-22 裁决：该偏差**不作为准入门禁**，也不接线校验（见
[DESIGN.md](../DESIGN.md) §18.1 第 12 项）。schema 仅用于设计讨论与人工阅读。

## 文件

| 文件 | `title` | 状态 |
|---|---|---|
| [profile.schema.json](profile.schema.json) | hapsim device profile | 解析器已存在，已知漂移（见上） |
| [profiles-list.schema.json](profiles-list.schema.json) | hapsim profile list document | 输出文档形状参考；无自动化校验 |
| [capabilities.schema.json](capabilities.schema.json) | hapsim capabilities report | 无 `capabilities` 实现（P8+），纯设计参考 |
| [ui-tree.schema.json](ui-tree.schema.json) | hapsim ArkUI tree | 无 `dump-views` 实现，纯设计参考 |
| [bundle.schema.json](bundle.schema.json) | hapsim instance bundle database entry | 无安装/包数据库实现（P4+），纯设计参考 |

修改这些文件不会改变运行时行为。若要让 schema 成为契约，需要单独立项，
并把校验接入测试与发布流程；本批按 owner 裁决不这样做。
