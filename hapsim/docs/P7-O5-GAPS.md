# P7 / O5 验收条款与缺口清单

> 状态：审计结论，baseline `0dd961d`（2026-12-25）。本文只对照
> [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md) 的验收条款逐条分类，不新增契约、
> 不改任何 reason/exit/事件字符串；条款的权威措辞仍以
> [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md)、[DESIGN.md](../DESIGN.md) §19 与
> [README.md](../README.md) 为准。P7-B ③ 的追加裁决只在影响验收表述时引用
> （[P7-B-NOTES.md](P7-B-NOTES.md) §3）。
>
> 总览与能力说明见 [P7-SUMMARY.md](P7-SUMMARY.md)。
>
> **本批实际跑过的主机检查**：`tests/integration/p7a-replay.sh` →
> `HAPSIM-P7A-REPLAY-OK cases=24 format-frames=4 elapsed=0.426s`（rc=0）；
> `tests/integration/p7b-unattended.sh` → `HAPSIM-P7B-UNATTENDED-OK
> skip-rc=2 allow-rc=0 reason=missing-display`；`tests/integration/p7b-stop-identity.sh`
> → `HAPSIM-P7B-STOP-IDENTITY-OK`；`tools/apps/complex/evidence-o5/repro.sh
> --replay-only` → `HAPSIM-O5-REPLAY-OK`；`python3 tools/docs-token-check.py`
> → `docs-token-check: OK`。本清单批未跑真机，也未跑完整 `run-all`；item 182
> 另在真机跑过第二个多步 app `tools/apps/components` 的两遍无人值守录制 +
> 两遍主机回放，见 §6 “app 覆盖”行。

## 状态定义

| 状态 | 含义 |
|---|---|
| **已满足** | 设计条款要求的行为已实现，且有代码/门禁/实测证据 |
| **部分** | 主行为已实现，但覆盖面或验证方式有明确缺口 |
| **未做** | 设计要求的行为或交付物缺失 |
| **设计明确不做** | 设计文字或 PM 裁决明确排除，写成缺口就是凑数 |
| **设计未做（已知限制）** | 设计登记为已知限制、本批未做崩溃级修复；不作为验收缺口 |

## 1. 确定性条款（§3.1–§3.4）

| 条款（短引/锚点） | 状态 | 证据 | 差距 | 建议 | 代价 |
|---|---|---|---|---|---|
| §3.1 允许变化：墙钟/`tMs`/device 原文/主机名/日志/状态栏/`record-info.json` 不得据此判失败 | 已满足 | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):209-215；[comparison.txt](../tools/apps/complex/evidence-o5/comparison.txt):65-80（豁免项两侧 sha 并列） | 无 | 不做 | ≤2 人日 |
| §3.2 必须逐字节一致：manifest/归一化帧/像素/UITree 稳定字段/输入事件/回放产物 | 已满足（按 2026-12-25 口径注记） | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):217-238；`p7a-replay.sh` 本批实跑通过；[comparison.txt](../tools/apps/complex/evidence-o5/comparison.txt):20-63 | “同环境两遍**录制**”是参考环境当次观测，不是跨趟保证——设计已注记，不算缺口 | 不做 | ≤2 人日 |
| §3.3 两遍录制 / 两遍回放：录制一致性人工比较；回放逐字节 | 已满足 | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):240-250；[repro.sh](../tools/apps/complex/evidence-o5/repro.sh):200-260；`p7a_replay.py` 两遍回放 | record 不做第二遍录制是**设计明确选择** | 不做 | ≤2 人日 |
| §3.4 不可复现风险与对策：遮罩/裁切/固定参考环境/稳定帧/固定启动姿势 | 已满足 | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):252-261；[o5record.rs](../crates/hapsim-run/src/o5record.rs):2282（状态栏遮罩）；[P7-B-NOTES.md](P7-B-NOTES.md):123-143 | 跨环境变化按设计“需重录”，不跨环境比较 | 不做 | ≤2 人日 |

## 2. 契约（§4.1–§4.4）

| 条款（短引/锚点） | 状态 | 证据 | 差距 | 建议 | 代价 |
|---|---|---|---|---|---|
| §4.1 CLI：`record --via-emulator`、`replay`、`--steps default\|short\|none`、`--steps-file`、`--unattended`、`--max-runtime`；record 的 `--out` 必须是新目录 | 已满足 | [main.rs](../crates/hapsim-cli/src/main.rs):307-324、932-1003；[o5record.rs](../crates/hapsim-run/src/o5record.rs):665-704、1938-1970 | 无 | 不做 | ≤2 人日 |
| §4.2 事件 token：`HAPSIM-RECORD-*`/`HAPSIM-REPLAY-*`/`HAPSIM-O5-*` 与 DESIGN 一致 | 已满足 | [DESIGN.md](../DESIGN.md):4480-4490；`docs-token-check.py` 本批 OK（0 mismatch） | 无 | 不做 | ≤2 人日 |
| §4.3 退出码：0 成功 / 1 校验或采集失败 / 2 用法与不可信输入；不用 124/3 | 已满足 | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):339-360；[hapsim-o5/lib.rs](../crates/hapsim-o5/src/lib.rs):75-103；`p7a` 负例逐条钉 reason/exit | 无 | 不做 | ≤2 人日 |
| §4.4 证据目录：manifest/record-info/SHA256SUMS/frames/uitree/input/logs/emulator，回放 replay.json/frames/uitree/SHA256SUMS | 已满足 | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):362-403；[o5record.rs](../crates/hapsim-run/src/o5record.rs):1971-1987、2284-2343；[tests/fixtures/o5](../tests/fixtures/o5/) | 无 | 不做 | ≤2 人日 |

## 3. 安全与已知限制（§5 / §5.1）

| 条款（短引/锚点） | 状态 | 证据 | 差距 | 建议 | 代价 |
|---|---|---|---|---|---|
| §5 信任模型：fixture 一律当不可信输入；路径相对 + `lstat`/realpath；sha 先校验；解析/解压上限；失败即停 | 已满足 | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):407-445；`p7a_replay.py` 22 例负例；[README.md](../README.md):1369-1376 | 无 | 不做 | ≤2 人日 |
| §5 外部锚：无录制侧签名、无 `--expect-manifest-sha256`，只证明 fixture 自洽 + 材料化确定性 | **设计明确不做（本批）** | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):407-414；[README.md](../README.md):1417-1421 | 来源真实性不由仓库内容独立证明；这是设计边界 | 不做（不扩大安全模型） | ≤2 人日 |
| §5.1 崩溃级原子性：record 的 all-or-nothing 是 Drop 级；SIGKILL/断电可能留半棵证据树；record 不覆盖已有目录 | **部分** | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):447-450；[o5record.rs](../crates/hapsim-run/src/o5record.rs):2559-2570、1938-1964 | 已满足：正常错误路径由 `OutCleanup` 删除本次新建的目录，`record-out-exists` 拒绝复用已有 `--out`；差距：崩溃/SIGKILL/断电无恢复、无三步式提交 | 不做（设计 §5.1 只登记为已知限制，验收不要求崩溃级恢复；补齐需三步式/崩溃注入，成本高） | 3–5 人日 |
| §5.1 `replay --force` 先删旧输出再 rename；rename 失败时旧输出已丢 | **设计未做（已知限制）** | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):457-460 | 无崩溃级 rename 恢复 | 不做 | ≤2 人日 |

## 4. Provenance 与门禁（§6 / §7.1–§7.3）

| 条款（短引/锚点） | 状态 | 证据 | 差距 | 建议 | 代价 |
|---|---|---|---|---|---|
| §6 只录自家 app 与开源样本；`tools/apps/` realpath 白名单；环境字段可为 `unknown`；大文件不入库 | 已满足 | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):463-481；[o5record.rs](../crates/hapsim-run/src/o5record.rs):601-660；[tests/fixtures/o5](../tests/fixtures/o5/)（322,759 B） | 无 | 不做 | ≤2 人日 |
| §7.1 回放硬门禁：入库 fixture 正例 + 坏输入 fail-closed + 不留半成品 + ≤5 s | 已满足 | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):487-514；[p7a_replay.py](../tests/integration/p7a_replay.py):75（22 例）；本批实跑 `cases=24 elapsed=0.426s` | 无 | 不做 | ≤2 人日 |
| §7.2 record 无自动门禁；跨环境像素一致、日志逐字节一致都不做门禁 | 已满足 | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):516-526；[repro.sh](../tools/apps/complex/evidence-o5/repro.sh):1-24 | 无 | 不做 | ≤2 人日 |
| §7.3 不改变既有门禁；replay 不受 P3 sysroot skip 影响；新 token 同步 DESIGN | 已满足 | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):527-534；[run-all.sh](../tests/integration/run-all.sh):466-487；`docs-token-check` OK | 无 | 不做 | ≤2 人日 |

## 5. §8 交付物与验收命令

### 5.1 交付物逐项

| 交付物 | 是否存在 | 证据 |
|---|---|---|
| `tests/fixtures/o5/`（真实裁剪 fixture） | 存在 | 2 帧 + 2 树 + events + manifest + SHA256SUMS；`p7a` 正例通过 |
| `tests/fixtures/o5-synthetic/`（PAM/RGBA 与尺寸边界） | 存在 | `p7a` 合成附加正例通过（`format-frames=4`） |
| `tools/o5/crop_fixture.py` | 存在 | [tools/o5](../tools/o5/) |
| `tools/o5/make_fixture.py` | 存在 | [tools/o5](../tools/o5/) |
| `tests/integration/p7a-replay.sh` | 存在 | 已进 [run-all.sh](../tests/integration/run-all.sh):470-471 |
| `tools/apps/complex/evidence-o5/` | 存在 | [README.md](../tools/apps/complex/evidence-o5/README.md)、`comparison.txt`、`unattended.txt`、`fidelity/` |
| `docs/P7-A-O5-DESIGN.md` | 存在 | 本文所对照的设计 |
| `docs/P7-SUMMARY.md` | **本批新建** | [P7-SUMMARY.md](P7-SUMMARY.md)（此前不存在） |

**结论**：§8 的文件清单在**本批之后**全部存在；本批之前唯一缺的是
`docs/P7-SUMMARY.md`，已按交付 1 补齐。

### 5.2 验收命令可复现性

| 命令 | 前置 | 本批状态 | 说明 |
|---|---|---|---|
| `tests/integration/p7a-replay.sh` | cargo/python，无需模拟器 | **本批实跑通过** | `cases=24 elapsed=0.426s` |
| `tests/integration/run-all.sh` | 还需 sysroot/node/各 P 阶段前置 | 未跑（docs-only） | P7 三段已确认在列（[run-all.sh](../tests/integration/run-all.sh):466-487） |
| `repro.sh --replay-only` | 主机 + 已构建 CLI | **本批实跑通过** | `HAPSIM-O5-REPLAY-OK` |
| `hapsim record --via-emulator …` | 真模拟器 + hdc + uitest + 签名 HAP + 真机两遍录制 | 未复跑（无设备） | 设计明确要求人工/真机（[P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):516-526） |
| `repro.sh` / `repro.sh --fidelity` | 同上 | 未复跑（无设备） | 缺前置时 `HAPSIM-RECORD-SKIPPED` + exit 2，不伪装成功 |

## 6. 任务点名的候选缺口（逐项核实）

| 候选 | 状态 | 证据 | 差距 | 建议 | 代价 |
|---|---|---|---|---|---|
| 回放进 CI 的形态 / 是否有独立 CI 配置 | 已满足 | `run-all.sh` 已含 `p7a-replay.sh`（[run-all.sh](../tests/integration/run-all.sh):466-471）；仓库内**未发现** `.github/`、GitLab/Jenkins/Azure 等独立 CI 配置 | 无独立 CI 配置；但设计 §7.1 的验收载体就是 `run-all.sh`，不构成缺口 | 不做 | ≤2 人日 |
| app 覆盖：complex 之外第二个 app / `o5-steps.txt` 实测 | **已满足** | [unattended.txt](../tools/apps/complex/evidence-o5/unattended.txt):61-82（`com.hapsim.p6multi`，1 步，HSP + entry，自动发现脚本）；[o5-steps.txt](../tools/apps/multi-module/dist/o5-steps.txt) 存在；**第二个多步 app** `com.hapsim.p6components`（Grid + Swiper + Image，4 个 capture，click/key/swipe + id/type/text/page 断言）两遍无人值守录制 rc=0、两遍回放逐字节一致：[README.md](../tools/apps/components/evidence-o5/README.md)、[comparison.txt](../tools/apps/components/evidence-o5/comparison.txt)、[unattended.txt](../tools/apps/components/evidence-o5/unattended.txt) | 无（第二个多步 app 已由 item 182 补齐） | 不做 | ≤2 人日 |
| manifest 外部锚（§1.5 稳定身份 vs 易变记录） | **设计明确不做（本批）** | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):407-414、463-474；[README.md](../README.md):1417-1421 | 无签名、无外部 expect sha；只证明自洽，不证明来源 | 不做（不扩大安全模型） | ≤2 人日 |
| 崩溃级原子性：`OutCleanup` 覆盖错误路径，kill -9/断电后半成品目录如何拒绝 | **部分** | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):447-450；[o5record.rs](../crates/hapsim-run/src/o5record.rs):2559-2570、1938-1964 | 已满足：正常错误路径 `OutCleanup` 删除本次新建目录、`record-out-exists` 拒绝复用；差距：崩溃/SIGKILL/断电无恢复、无三步式 | 不做（设计仅登记为已知限制；补齐需三步式/崩溃注入，成本高） | 3–5 人日 |
| 两遍录制/两遍回放一致性：人工 vs 自动化 | 已满足（人工是设计）；自动两遍录制未做 | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):240-250；[repro.sh](../tools/apps/complex/evidence-o5/repro.sh):200-260；`p7a` 两遍回放 | 自动两遍**录制**不是设计目标；若要做成 CI 门禁，必须先有真模拟器 CI | 不做（设计明确人工）；可选增强成本 >5 人日 | >5 人日 |
| 跨环境像素 / 日志逐字节 | **设计明确不做** | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):209-215、516-526 | 不同 GPU/驱动/镜像会变像素；`hilog -x` 是环快照 | 不做 | ≤2 人日 |
| 保真度 5.75% / facade 3-of-21 | **设计明确不做**（非 O5 验收；D4 边界） | [fidelity/report.md](../tools/apps/complex/evidence-o5/fidelity/report.md):10；[capability-gap.md](../tools/apps/complex/evidence-o5/fidelity/capability-gap.md):3-7、43-70 | D1 facade 只实现 3 个全局，complex 加载 21 个；这是能力差距，不是 O5 门禁项 | 不做（若要扩 facade，另立 D4 项，成本 >5 人日） | >5 人日 |
| 多设备并发 / `--device-id` 选择 / 缺环境 skip | **部分**（实现已 fail-closed；真机多设备与五支黑盒覆盖不足） | [o5record.rs](../crates/hapsim-run/src/o5record.rs):910-928、1592-1679；[emulator.rs](../crates/hapsim-run/src/emulator.rs):729-765；`p7b-unattended.sh` 只黑盒 `missing-display`，其余四支是单测 | 真实多设备 hdc 未实测；skip 五支只有 1 支黑盒 | **可选增强**：补真实多设备验证；把另外四支 skip 做成可注入的黑盒/参数化门禁 | ≤2 人日 |
| 失败路径证据 | 已满足 | [P7-B-NOTES.md](P7-B-NOTES.md):252-261；[o5record.rs](../crates/hapsim-run/src/o5record.rs):1794-1840；成功+清理失败先落盘 `uninstall.json` 再报错 | 录制本身失败时输出树被 `OutCleanup` 删除，STOP 事件行是唯一停止证据——设计明确接受 | 不做 | ≤2 人日 |
| 停止语义 | 已满足 | [o5record.rs](../crates/hapsim-run/src/o5record.rs):1000-1174；`p7b-stop-identity.sh` 本批实跑通过 | `stop_detail` 文本子类截断的残余边界已登记（两个成功子类之间） | 不做 | ≤2 人日 |
| manifest / SHA256SUMS 完整性 | 已满足 | [P7-A-O5-DESIGN.md](P7-A-O5-DESIGN.md):407-445；`p7a` 负例覆盖缺行/超限/聚合/根文件/悬空输入 | `SHA256SUMS` 可选是设计；无外部锚是 §5 边界 | 不做 | ≤2 人日 |
| `docs/README.md` 的 P7-B 行“record ③ 未做”过时 | **已满足（本批修正）** | 修正前 `docs/README.md` 的 P7-B 行（baseline `0dd961d`）；[P7-B-NOTES.md](P7-B-NOTES.md) 状态为“①②③ 已实现” | 无 | 做（已完成，最小改字） | ≤2 人日 |

### 订正备注

- README 的 `p7a-replay.sh` 负例数正文原写 **21 例**，本批已订正为 **22 例**
  （[README.md](../README.md):1432），与表格行 **22 例**
  （[README.md](../README.md):109）及代码常量 `EXPECTED_NEGATIVE_CASES = 22`
  （[p7a_replay.py](../tests/integration/p7a_replay.py):75）一致；正文同时注明
  “下面只列类别，逐例清单以 `p7a_replay.py` 为准”。本批实跑输出 `cases=24`
  （2 个正例 + 22 个负例）。

## 7. 建议下一批优先级

只列上表中的缺口/可选增强项，不给新方向。

### 必须做

- **无**。本批已补齐 `docs/P7-SUMMARY.md`、本清单，并把 `docs/README.md` 的
  P7-B 过时状态与索引同步到“①②③ 已实现”。

### 可选

1. ~~**补一个多步非 complex app 的录制/回放证据**~~ **已完成（item 182，
   2026-12-25）**：`tools/apps/components`（Grid + Swiper + Image，4 个
   capture）两遍真机无人值守录制 + 两遍主机回放逐字节一致，证据见
   [tools/apps/components/evidence-o5/](../tools/apps/components/evidence-o5/)。
   该项不再是可选增强。
2. **把另外四支 skip reason 做成黑盒/参数化门禁**（当前 `p7b-unattended.sh`
   只黑盒 `missing-display`，其余四支靠 `o5record` 单测）。目的：让 2/0 的
   五支都有机器看守。代价 ≤2 人日。
3. **真实多设备验证**（当前多设备只由 fake hdc 单测覆盖，真 hdc 时序未测）。
   目的：确认“两次复查 + 每条命令 `-t <id>`”在真机多 target 下成立。代价 ≤2 人日。

### 不做

- **外部锚/录制侧签名**（§5 明确本批不做）。
- **跨环境像素/日志逐字节门禁**（§7.2 明确不做）。
- **崩溃级（kill -9/断电）原子性**（状态为“部分”：正常错误路径已有
  `OutCleanup`、`record-out-exists` 拒绝复用；崩溃级无恢复，但 §5.1 只登记为
  已知限制，建议不做）。
- **record 自动门禁**（§7.2 明确只做人工/软验证）。
- **把 5.75% 保真度或 facade 3-of-21 做成 O5 验收门禁**（D4 边界，不是 O5
  条款）。
- **两遍录制自动化**（§3.3 明确由 `repro.sh` 人工比较；除非未来有真模拟器
  CI，否则 >5 人日且不改变产品契约）。
