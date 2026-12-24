# P6-G：静态预检 vs 模拟器 `hdc install` 差分验证（一轮证据）

日期：2026-12-24。差分基线 `b50c81c`（`bundleName` 修复前），修复后 CLI
为当前 HEAD `4f6845b`（P6-G 之后又合入 P6-F/P6-H 复核）。本批复核把
“接受侧”从推断变成实测，并把 hapsim 的 stdout/stderr 分开留存。
这是一轮**证据研究**，不是新门禁：`tools/apps/differential/` 需要运行中的
模拟器、SDK 签名材料与 Java，未被任何 gate（包括 `run-all.sh`）调用。

## 结论摘要

- 语料 **23 个样本**（4 个既有 fixture + 17 个设备可安装的“富 manifest”
  构造 + 2 个 P6-D 变异器输出；sha256 与来源见下）。新增的 3 个
  接受侧样本（7 字节名、128 字节名、首字节大写）都**在设备上安装成功**。
- 对照结果（修复后）：一致 **13**（双方接受 **6** + 双方拒绝 7；其中 2 个
  最小 fixture 的设备侧拒绝是被“缺 manifest 字段”掩盖的，单独标 `(*)`）；
  预检拒绝/设备接受（过严）**5**；预检接受/设备拒绝（**非预检输入契约 —
  安装清单要求**）**3**；设备不可测 **1**；设备拒绝不可归因 **1**
  （`p6d-usize-over`，签名/profile 类拒绝，见下）。
- 唯一可修的漏检类别：**`app.bundleName` 语法**。设备 bundle manager 的
  接受侧实测为 7–128 字节、首字节字母、仅字母/数字/`.`/`_`（不含 `-`）；
  旧预检放行了 4 个违反该规则的名字。本批已收紧并带 fixture/单测/突变证据
  （见“修复”）。注意：4 个负例在设备上得到**同一个**错误码 `9568344`
  `install parse profile prop check error`，设备不区分是哪条子规则失败；
  预检把这一次拒绝拆成 minimum/maximum/character 三种 detail，是预检自己的
  诊断契约，不是四条独立观测到的设备规则。
- 其余 3 个“预检接受/设备拒绝”**不是漏检**：它们都属于**设备安装清单
  要求**，不在预检已声明的输入契约内（预检只消费
  bundle/module/ability/versionName）：最小 `module.json` 缺
  `versionName`/`icon`/`label`/`minAPIVersion` 等，设备报
  `install parse profile missing prop`。缺失 `versionName` 在真正的
  `run --hap` 安装路径已有 `install-version-missing`；本轮不改口径，只记为
  后续可选的 `--for-install` 严格模式。
- 5 个“过严”里 1 个是**产品口径**（单 HAP 路径拒绝 HSP），4 个是**安全向
  防御**（符号链接、路径穿越、NUL 名、`..` 名）。设备接受这些条目，但
  hapsim 自己的安装器会把条目解压到私有树，必须零写入地拒绝路径逃逸；
  保留并在此文档化理由。

## 环境与版本

```
HarmonyOS Emulator : 26.0.1.200
device             : emulator 7.0.0.130(SP8DEVC00E999R4P11)
const.ohos.apiversion = 26
hdc target         : 127.0.0.1:5555   (hdc list targets exactly one)
guest udid         : 454D5504C4E5805838360776889C1EEB84CA9A122531F7061931D00000000000
hdc                : /opt/command-line-tools/sdk/default/openharmony/toolchains/hdc
signing            : SDK OpenHarmony.p12 + hap-sign-tool.jar, debug profile,
                     bundle-name = sample bundle, device-ids = guest udid
java               : OpenJDK 21.0.13.1
hapsim (post-fix)  : `target/debug/hapsim` built from current HEAD `4f6845b`
                     + 本批（offline, locked）
hapsim (pre-fix)   : worktree build of `b50c81c`（`bundleName` 修复前），
                     同一份 `run_diff.py`/语料重跑
```

完整记录：[`evidence/*/device-versions.txt`](../tools/apps/differential/evidence/post-fix/device-versions.txt)。

## 方法

1. `tools/apps/differential/build_corpus.py` 确定性生成 23 个样本到
   `corpus/` 与 `corpus/manifest.tsv`（sha256 + 来源 + 类别）。
   “富 manifest”样本复用 `tools/emulator/app` 的已编译 `module.json`
   结构；最小 fixture 的设备侧会被缺字段掩盖，因此设备对照只用富样本，
   最小 fixture 作为预检契约的对照并在表中标注。
2. `tools/apps/differential/run_diff.py` 对每个样本：
   - 跑真实 `hapsim <hap> --json`，**分开捕获 stdout/stderr**：stdout 是
     唯一的 JSON 文档，stderr 是人类诊断。逐样本保存为
     `hapsim-stdout/<id>.json` 与 `hapsim-stderr/<id>.stderr`；
     `samples.tsv` 的 `hapsim_token` 列取 `error.code`（无 JSON 时退回
     stderr 的 `reason=`），因此 token 可由证据单独复核；
   - 读 `app.bundleName`（CRC/尺寸谎报样本用容错读法）；
   - 用 `bundle-name` 相同、`device-ids` 含 guest UDID 的 **debug profile**
     签名副本（模拟器只接受 debug 签名；未签名 HAP 报
     `install parse profile missing prop`，release 签名报
     `Release bundle cannot be installed`）；
   - **装前** `bm dump -n <bundle>` 确认目标不存在；不存在才安装；
   - 记录 `hdc install` 的完整消息（**rc 不可信：失败也是 rc=0**），
     以文本判定成功/错误码；
   - 成功才 `hdc uninstall <bundle>` 并在装后复查；失败/被拒不卸载任何
     东西。全程只碰本样本自己的 bundle。
3. 证据写入 `evidence/pre-fix/`（在 `b50c81c` 的 git worktree 中重建的
   修复前 CLI）与 `evidence/post-fix/`（当前 HEAD 的 CLI）；每份含
   `samples.tsv`、`hapsim.log`、`device.log`、`device-versions.txt`、
   `hapsim-stdout/`、`hapsim-stderr/`、`SHA256SUMS`。突变证据在
   `evidence/mutation/`。两份证据都用同一份 `run_diff.py` 与同一份 23 样本
   语料生成，所以**结论**差异只来自 CLI 版本（签名副本每次重签，
   `signed_sha256` 与签名日志时间戳本来就会变）。

## 语料与 sha256

| id | sha256 | 来源 | 类别 |
|---|---|---|---|
| fx-good-deflate | 56d75a70e699a43c293015f7f884c7f720af0e0f2a605cb55a8ed4b8a704e29e | `tests/hap/good-deflate.hap` | control-good |
| fx-version-missing | 020a06dfeb3b47f8f33b0476b3f387023cf9cbc4be51a016805539f3bc95a09c | `tests/hap/version-missing.hap` | metadata-missing-field |
| fx-symlink | c669d51c17b3dae832b8f07c89b1a95a47d2b2e9d722ae0e6487f725ba3483f8 | `tests/hap/symlink.hap` | symlink |
| fx-bad-metadata-space | 71800b8440de3f979d089bb078d5a7fdf6e17b161f9f7f3c9590c2f04ecc8ff6 | `tests/hap/bad-metadata-space.hap` | bundle-name-invalid |
| rich-good | 07b0b0400a070cdede6f925d8b07e74b7ed9b16da4785e3d643401b3086857de | rich baseline | control-good |
| rich-bundle-7 | 233829a652c4bd83020c677456f051bfc8b521e49d0a7f1ec093ba42fd4b20eb | `bundleName=abcdefg`（7 字节下界） | bundle-name-accepted |
| rich-bundle-128 | ef30220ac64305d0f837edbad8bf0d398bb6ed149c3d963b941d721afaac1635 | `bundleName=` 128 字节（`a.`+126b，上界） | bundle-name-accepted |
| rich-bundle-upper | 148ddfe7e776af428448d18eca9b26eb46e8f9e41b48d09ee0c3d761462e38a8 | `bundleName=Com.Example.App`（首字节大写） | bundle-name-accepted |
| rich-version-missing | 5620818114728362b77cb8e1c217496d30e53c609881a479273d258c6332af4b | rich baseline `app.versionName` removed | metadata-missing-field |
| rich-bundle-digit | 872cc967bb889c706812cec92aa8631fde63c6f1d1ff36eacc4b205f2f99ebac | `bundleName=1com.example.app` | bundle-name-invalid |
| rich-bundle-short | a964c3047a14b6f78c3ff99dd8f4241ca0147fb9d41760bcf3bdfff6782c914c | `bundleName=abcdef` | bundle-name-invalid |
| rich-bundle-long | 524d6659455a504eff87ad95fa8ba58f5d3df5dfad95a0d40ac17b85d5891fab | `bundleName=` 129 bytes (`a.`+127b) | bundle-name-invalid |
| rich-bundle-hyphen | 635bf639a29ea2814d7a0bc33f283ef10cdd321418a11a7cb4b3ef53bd6c5ba0 | `bundleName=com.ex-ample.app` | bundle-name-invalid |
| rich-dep | 0bb17be57894e0fdb08b9c6a7776de62ac3a5725755b17d3ebd07563193a2419 | `module.dependencies=[library]` | multi-module-dependency |
| rich-hsp | 385139b5ccf5d2384a75acab185fe7864ca405654a6acef09f0d44ed6f0ea9cc | `module.type=shared` | hsp-standalone |
| rich-symlink | 3dbd4de36ad3d675b9d6092d1aef44ca8f31fb0e8a47ab05dae0ba56fecdf6ae | rich + symlink entry | symlink |
| rich-traversal | f91a22111b6da627d42de4ef641ef71fdee0c65ced086db71da958e7d4d33b33 | rich + `../evil` entry | path-traversal |
| rich-nul-name | b2767790d20e258be0602c320b78f3f5cf895649c0353003fc3e6fb645e29bff | rich + NUL in entry name | name-invalid |
| rich-size-under | e6930f67e6335fad2c15f0468acbb57157994b11932b78f100119efbf369bd17 | `module.json` declared usize=1024, actual 2 MiB | size-lie-declared-under |
| rich-type-bogus | 9aa4cf90458383fbd28a7f8b2467b5073a4a8db88e2e594236695b1ab88ef231 | `module.type=bogus` | module-type-invalid |
| rich-no-resources | 8909f2584bab6af4f4b3e4fa72287eea63a97fe153fba8040858a1fca7f7627a | rich without `resources.index` | resource-missing |
| p6d-usize-over | 84e4ce7c2d8fceca9626d30fef9e17adf1c23e4360fbf426e55ed55bbd893f58 | rich + p6d `lie_usize_actual_plus_one` seed=1 | size-lie-declared-over |
| p6d-dotdot | bc541f7cfe10786aaf8fdedf87b5310f8ededc5eb949c93a294ef80ed5c7c7ef | rich + p6d `unsafe_dotdot_name` seed=1 | path-traversal |

P6-D 变异器本身未修改；两个 P6-D 样本用它的算子作用在富基线上（其自带
基线是最小 fixture，无法通过设备安装清单）。

## 对照表（修复后）

`hapsim` 列 = `hapsim <hap> --json`；`device` 列 = 同一 bundle 的 debug
签名副本在模拟器上的 `hdc install` 文本结论。`(*)` 表示设备拒绝的原因是
最小 fixture 缺 manifest 字段，而不是注入的缺陷（结论仍是“双方拒绝”，但
不能拿它证明该缺陷被设备识别）。

| id | hapsim | 设备 | 一致？ | 处置 |
|---|---|---|---|---|
| fx-good-deflate | ok | 拒绝 `9568259 parse profile missing prop` | 否（清单差异） | 非预检输入契约（安装清单要求） |
| fx-version-missing | ok | 拒绝 `9568259 missing prop` | 否（清单差异） | 非预检输入契约（安装清单要求） |
| fx-symlink | 拒绝 `hap-zip-unsafe` | 拒绝 `9568259 missing prop` `(*)` | 是（设备侧被掩盖） | 富样本复验 |
| fx-bad-metadata-space | 拒绝 `hap-metadata-invalid` | 拒绝 `9568259 missing prop` `(*)` | 是（设备侧被掩盖） | 富样本复验 |
| rich-good | ok | 成功 | 是 | — |
| rich-bundle-7 | ok | 成功 | 是（**接受侧实测**） | 7 字节下界 |
| rich-bundle-128 | ok | 成功 | 是（**接受侧实测**） | 128 字节上界 |
| rich-bundle-upper | ok | 成功 | 是（**接受侧实测**） | 首字节大写 |
| rich-version-missing | ok | 拒绝 `9568259 missing prop` | 否（清单差异） | 非预检输入契约（安装清单要求） |
| rich-bundle-digit | 拒绝 `hap-metadata-invalid` | 拒绝 `9568344 prop check error` | 是（**同一设备码**） | 收紧 bundleName；4 个负例共享 9568344，子规则不可区分 |
| rich-bundle-short | 拒绝 `hap-metadata-invalid` | 拒绝 `9568344 prop check error` | 是（**同一设备码**） | 同上 |
| rich-bundle-long | 拒绝 `hap-metadata-invalid` | 拒绝 `9568344 prop check error` | 是（**同一设备码**） | 同上 |
| rich-bundle-hyphen | 拒绝 `hap-metadata-invalid` | 拒绝 `9568344 prop check error` | 是（**同一设备码**） | 同上 |
| rich-dep | 拒绝 `hap-module-dependency` | 拒绝 `9568305 dependent module ... library does not exist` | 是 | 保留，设备佐证 |
| rich-hsp | 拒绝 `hap-shared-module` | 成功 | 否（过严） | 保留：单 HAP 口径 |
| rich-symlink | 拒绝 `hap-zip-unsafe` | 成功 | 否（过严） | 保留：安全向 |
| rich-traversal | 拒绝 `hap-zip-unsafe` | 成功 | 否（过严） | 保留：安全向 |
| rich-nul-name | 拒绝 `hap-zip-unsafe` | 成功 | 否（过严） | 保留：安全向 |
| rich-size-under | 拒绝 `hap-entry-too-large` | n/a（签名器拒绝 `module.json content error`） | 不可测 | 记录限制 |
| rich-type-bogus | ok | 成功 | 是 | 设备同样不校验 type |
| rich-no-resources | ok | 成功 | 是 | 设备同样不校验资源 |
| p6d-usize-over | 拒绝 `hap-zip-invalid` | 拒绝 `9568340 install parse no profile` `(*)` | 否（设备侧不可归因） | 记录限制 |
| p6d-dotdot | 拒绝 `hap-zip-unsafe` | 成功 | 否（过严） | 保留：安全向 |

修复前（`evidence/pre-fix/samples.tsv`，`b50c81c` worktree）4 个
`rich-bundle-{digit,short,long,hyphen}` 行是 `hapsim=ok /
device=install-error`；修复后变为双方拒绝。新增的 3 个接受侧样本
（`rich-bundle-7/128/upper`）修复前后都是 `hapsim=ok / device=install-ok`，
装前/装后设备状态均为 `absent`。其余行前后不变；`p6d-usize-over` 在修复
前后都是 `9568340 install parse no profile`，同样标 `(*)`（设备侧不可
归因）。

### `hapsim_token` 列与样本对应（修复后）

`samples.tsv` 的 `hapsim_token` 取自 stdout JSON 的 `error.code`（成功为
`ok`）；每个 token 的原始证据在 `hapsim-stdout/<id>.json` 与
`hapsim-stderr/<id>.stderr`，可脱离本文复核。6 个非 `ok` token：

| token | 样本 |
|---|---|
| `hap-zip-unsafe` | fx-symlink、rich-symlink、rich-traversal、rich-nul-name、p6d-dotdot |
| `hap-metadata-invalid` | fx-bad-metadata-space、rich-bundle-digit、rich-bundle-short、rich-bundle-long、rich-bundle-hyphen |
| `hap-module-dependency` | rich-dep |
| `hap-shared-module` | rich-hsp |
| `hap-entry-too-large` | rich-size-under |
| `hap-zip-invalid` | p6d-usize-over |

`ok` 的样本：fx-good-deflate、fx-version-missing、rich-good、
rich-bundle-7、rich-bundle-128、rich-bundle-upper、rich-version-missing、
rich-type-bogus、rich-no-resources。

## 分类处置

### 双方拒绝（一致）

- `rich-dep`：设备以 `9568305 ... entry's dependent module: library does not
  exist` 拒绝，和 `hap-module-dependency` 完全对齐。这是“entry 声明 HSP
  依赖但未提供 HSP”这一类不可安装的直接证据（`--via-emulator` 的多 HAP
  列表是另一条路径，见 P6-2C）。
- `p6d-usize-over` 不计入本组：设备拒绝是签名/profile 类，见“设备拒绝
  不可归因”。
- 4 个 `rich-bundle-{digit,short,long,hyphen}`（修复后）：设备对四者返回
  **同一个** `9568344 prop check error`，无法区分是长度还是字符规则先
  触发；见“修复”。
- 3 个 `rich-bundle-{7,128,upper}`：双方接受，是接受侧的实测证据（不是从
  负例反推的规则）。
- `fx-symlink`、`fx-bad-metadata-space`：双方都拒绝，但设备先因为最小
  manifest 缺字段而拒绝，不能把设备结论归因到 symlink/bundle 名；对应的
  富样本已经分别给出结论。仍计入“一致”但标 `(*)`。

### 过严（预检拒绝、设备接受）

设备 bundle manager 接受这些条目；但 hapsim 的安装路径会**自己**把条目
提取到 `<data-root>/data/bundles/...` 私有树，因此必须在任何写入前拒绝
路径逃逸。保留，理由：

| 样本 | 理由 |
|---|---|
| rich-symlink | 符号链接条目可把后续写入引到树外；安装器零写入拒绝（`hap-zip-unsafe`），不依赖设备是否 sanitize |
| rich-traversal / p6d-dotdot | `../` 组件是经典 zip-slip；即使设备只做流式安装，hapsim 的提取树也必须拒绝 |
| rich-nul-name | NUL 会截断路径组件（C 字符串边界），拒绝避免下游歧义 |
| rich-hsp | **口径**：`hapsim <hap>` 是“单 HAP 预检”，HSP（`module.type=shared`）不是可安装 HAP；`run --via-emulator` 用重复 `--hap` 显式接受 HSP。设备能单独安装 HSP，但这不改变单 HAP 入口的定义（P6-2B 已裁） |

结论：这 5 条不是“真过严”，是防御性/口径性拒绝；保留并文档化。

### 非预检输入契约（预检接受、设备拒绝）

3 条都属于**设备安装清单要求**，不是内容/安全检查的缺口：

- `fx-good-deflate`：`good-deflate.hap` 是预检 fixture，只有一个最小的
  `module.json`（无 `icon`/`label`/`minAPIVersion`/`deviceTypes` 等）。设备
  报 `9568259 install parse profile missing prop`。预检的契约是只消费
  bundle/module/ability/versionName，不承诺“可安装到设备”。
- `fx-version-missing`、`rich-version-missing`：缺 `app.versionName`。设备
  拒绝；`hapsim run <bundle> --hap ...` 的安装路径已经以
  `install-version-missing` 拒绝（P4-B，见 DESIGN §Step 2），但裸
  `hapsim <hap>` 预检按设计不检查安装字段。
- 处置：**本批不改口径**。若将来需要“预检即安装门”，应新增显式的
  `--for-install` 模式，一次性要求完整安装清单（versionName/versionCode/
  icon/label/minAPIVersion/deviceTypes），而不是把安装字段塞进裸预检。

### 设备不可测

- `rich-size-under`：声明 1024 字节、实际 2 MiB 的 `module.json`；签名器
  自己以 `11112002 module.json content error` 拒绝，无法生成可安装产物。
  预检 `hap-entry-too-large` 仍是有效的 fail-closed 结论。记录为“设备侧
  不可测（签名器先拒绝结构性坏档案）”。

### 设备拒绝不可归因

- `p6d-usize-over`：`lie_usize_actual_plus_one` 让声明的 uncompressed size
  比实际数据大 1。预检以 `hap-zip-invalid` 拒绝；设备报
  `9568340 install parse no profile`。同一设备/签名流程对普通样本可正常
  安装，因此这是**签名或 profile 缺失类**拒绝，与尺寸谎言无关，不能作为
  “设备识别了声明尺寸过大”的证据。表中标 `(*)`，不计入“一致”；修复前
  证据相同（`evidence/pre-fix/samples.tsv`）。

## 修复：`app.bundleName` 语法对齐设备

- 代码：`crates/hapsim-plan/src/hap_meta.rs::validate_bundle_name`。
  新规则：非空、7–128 字节、首字节 ASCII 字母、其余为 ASCII 字母/数字/
  `.`/`_`（不再接受 `-`）。失败仍是 `usage` → HAP 预检映射为
  `hap-metadata-invalid`、exit 2（沿用既有 token，未新增 token）。
  `module.name`/`ability.name` 保持 255 字节通用白名单（设备对它们更宽松，
  没有收紧证据）。
- 依据（本轮实测）：接受侧 3 个富样本 `rich-bundle-7`（7 字节）、
  `rich-bundle-128`（128 字节）、`rich-bundle-upper`（首字节大写）都
  安装成功；负例 4 个富样本各被设备拒绝，但返回**同一个** `9568344
  install parse profile prop check error`，设备不暴露是哪条子规则失败。
  因此“7–128 + 首字节字母 + 字符集”是接受侧实测 + 负例边界，而
  minimum/maximum/character 的逐条拆分是预检自己的诊断，不是四条独立的
  设备观测。
- 单测：
  - `bundle_name_matches_the_device_bundle_manager`（accept/reject 两侧；
    注释明确 7/128/大写是设备实测样本，其余接受名只按同一字符规则推导）；
  - `rejects_overlong_names` 改为 bundle 128/129 与 module 255/256；
  - `rejects_empty_and_dot_names` 增加 6 字节短名。
- fixture：`tests/hap/bad-bundle-{digit,short,long,hyphen}.hap`，由
  `make_fixtures.py` 生成并提交。
- 黑盒：`p4.sh` 新增 4 条 `p4a_fail ... hap-metadata-invalid`（含文本、
  `--json` code/reason/path 与“未创建 data root”断言），并对每条补 detail
  子串断言，钉住 4 种分支确实可区分：`character '1' at byte 0`、
  `6 bytes is shorter than the 7-byte minimum`、
  `129 bytes exceeds the 128-byte limit`、`character '-' at byte 6`。
- 突变红-还原（`evidence/mutation/`）：把首字节检查从
  `is_ascii_alphabetic` 改回 `is_ascii_alphanumeric` →
  单测 `bundle_name_matches_the_device_bundle_manager` 红、
  `hapsim bad-bundle-digit.hap` 退回 `rc=0 preflight=ok`；还原后单测绿、
  fixture `rc=2 hap-metadata-invalid`。

## 复现

```sh
# 1) 语料（确定性；不碰设备）
python3 -I tools/apps/differential/build_corpus.py

# 2) 差分（需要运行中的 phone7 模拟器 + SDK 签名材料 + Java）
tools/emulator/start.sh            # 若尚未运行；结束用 stop.sh
python3 -I tools/apps/differential/run_diff.py --out /tmp/p6g-evidence
# 固定证据：--out tools/apps/differential/evidence/post-fix

# 3) 修复前 CLI：在 b50c81c 的 git worktree 中按 p1.sh 相同的
#    offline/locked 设置构建 hapsim-cli，再用同一份语料跑一遍
git worktree add --detach /tmp/hapsim-prefix b50c81c
( cd /tmp/hapsim-prefix/hapsim && \
  RUSTUP_HOME=/path/to/hapsim/.work/toolchain/rustup \
  CARGO_HOME=/path/to/hapsim/.work/toolchain/cargo \
  /path/to/hapsim/.work/toolchain/cargo/bin/cargo build -q --offline --locked -p hapsim-cli )
python3 -I tools/apps/differential/run_diff.py \
  --cli /tmp/hapsim-prefix/hapsim/target/debug/hapsim \
  --out tools/apps/differential/evidence/pre-fix
git worktree remove --force /tmp/hapsim-prefix

# 4) 证据自校验（在每个证据目录内）
cd tools/apps/differential/evidence/post-fix && sha256sum -c SHA256SUMS
cd ../pre-fix && sha256sum -c SHA256SUMS
```

`run_diff.py` 的前置：`hdc list targets` 恰好一个目标、`bm get -u` 可读
UDID、`hap-sign-tool.jar`/`OpenHarmony.p12` 存在。任何一条不满足即退出，
不会猜设备。

`run_diff.py` 每次运行都会把样本重新签名到新的 `/tmp/hapsim-p6g-*/`
路径，因此证据里记录的签名绝对路径不可复现；可复核的是各
`evidence/*/samples.tsv` 的逐行结论（含 `hapsim_token`）、
`hapsim-stdout/`/`hapsim-stderr/` 的原始流，以及 `SHA256SUMS`（对
`samples.tsv`、日志、版本文件、逐样本 stdout/stderr 的哈希，不含签名
副本）。`sha256sum -c SHA256SUMS` 在证据目录内必须全部 `OK`。

## 未覆盖 / 限制

- **签名不建模**：预检不校验签名（DESIGN 已裁）。设备侧的 debug/release
  差异是环境事实，不是预检结论；release 签名在本模拟器上直接
  `Release bundle cannot be installed`。
- **结构性坏档案的设备侧不可达**：签名器会先解析 ZIP/`module.json`，
  损坏/尺寸谎报的档案可能被它拒绝（如 `rich-size-under`），因此不是所有
  `hap-*` 拒绝都能找到设备对照。
- **声明尺寸谎报的设备侧不可归因**：`p6d-usize-over` 的签名产物被设备报
  `9568340 install parse no profile`（签名/profile 类），不是对尺寸谎报的
  识别；同一签名流程对普通样本可安装，所以该行只能标 `(*)`，不能证明
  设备会拒绝“声明尺寸大于实际”的包。
- **单一设备/版本**：只有 emulator 7.0.0.130 / API 26。真实设备、其它 API
  或厂商定制可能更严/更松（例如 bundle 长度上限）。
- **安装清单字段**：未系统枚举 icon/label/minAPIVersion/deviceTypes 等
  设备必填项；只在富基线上逐项移除验证了 `versionName` 这一条。
- **资源语义**：设备接受缺 `resources.index` 的包，未验证运行时资源解析。
- **设备行为不透明**：`9568391 bundle manager service is died`（空条目名）
  与 rc 恒 0 说明设备错误模型不能当稳定 API；本表只记录文本。
- 不覆盖并发/超时/断电等；不做模拟器 reset 以外的破坏性操作。

## 证据路径

```
tools/apps/differential/
├── build_corpus.py                     # 确定性语料生成
├── run_diff.py                         # hapsim + 签名 + 安装/卸载 + 落表
├── corpus/manifest.tsv                 # id / sha256 / source / category
├── corpus/*.hap|hsp                    # 23 个样本（含 2 MiB size-lie 样本）
└── evidence/
    ├── pre-fix/{samples.tsv,hapsim.log,device.log,device-versions.txt,
    │            hapsim-stdout/,hapsim-stderr/,SHA256SUMS}
    ├── post-fix/{同上}
    └── mutation/{red.txt,green.txt}
```
