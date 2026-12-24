# P6-K：60 样本差分（hapsim 预检 vs 模拟器 `hdc install`）

日期：2026-12-24。语料/脚本 HEAD `6889bf3`（`a30d43a` 的分类修正 +
`a37864a` 的聚合日志/版本文件 + `6889bf3` 的致命路径报告）；证据在
同一天、同一 HEAD 上采集
（`evidence/p6k/report.md` 记录 `Generated: 2026-12-24T12:08:09Z`）。
P6-G 的 23 个样本与历史结论全部保留在本轮 60 样本语料中，并在表中标注
`P6-G` 轮次；`P6-K` 是新增的 37 个样本。这是一轮**证据研究**，不是门禁：
`tools/apps/differential/` 需要运行中的模拟器、SDK 签名材料与 Java，
未被任何 gate（包括 `run-all.sh`）调用。

## 结论摘要

> **判定更新（owner 裁决 2026-12-24）**：设备对**任何非空 EOCD 注释**一律
> 拒绝（`9568337 install parse unexpected`，良性/伪造两条同码）。裁决：
> 预检改为**拒绝**非空 EOCD 注释，新 reason `hap-zip-comment`（exit 2）。
> 本文的 `evidence/p6k/` 证据文件**仍是改动前采集**（采集时 HEAD
> `6889bf3`，当时预检接受合法注释），保持原样不改写；本文件在“当前预检”
> 口径下把 `p6d-comment-benign` / `p6d-comment-inject-valid` 两条由
> **leak 改判为 consistent-reject**。裁决记录在
> `P7-B: reject non-empty EOCD comments in preflight`（与本文同一提交）。
> 识别动机是注释从不回显、无注入面，但预检作为可安装性预测必须与设备
> 一致。

- 语料 **60 个样本**：P6-G 历史 23 个（4 fixture + 17 富 manifest + 2
  P6-D 变异）+ P6-K 新增 37 个（元数据/结构/名称边界、HSP 组合、资源/
  权限/API 变体、5 个新 P6-D 结构变异、JSON 形态）。
- 本轮实跑 **60/60**，总耗时 **85.8 s**，0 次重试、0 次模拟器重来，未触及
  30 分钟硬上限。
- 分类（**当前预检**口径；详见下表）：一致接受 **20**、一致拒绝 **13**、
  一致拒绝但设备侧被安装清单掩盖 **3**、过严（预检拒绝/设备接受）**14**、
  漏检候选（预检接受/设备拒绝）**3**、不可测 **4**、不可归因 **3**。
  **采集时**（HEAD `6889bf3`，改动前预检）口径为 20 / 11 / 3 / 14 / **5**
  / 4 / 3：唯一差异是两条 EOCD 注释样本，当前预检已拒绝，故从 leak 移入
  consistent-reject。
- **当前 3 条“预检接受/设备拒绝”**全部是**设备安装清单要求**
  （`9568259 missing prop`），不在裸预检的输入契约内；安装路径对缺
  `versionName` 已有 `install-version-missing`（`fx-good-deflate`、
  `fx-version-missing`、`rich-version-missing`）。
- **2 条 EOCD 注释已对齐**：`p6d-comment-benign`、`p6d-comment-inject-valid`
  在证据中记录为预检 `ok` / 设备拒绝（采集时判定 leak）；owner 裁决后
  预检对 `comment_len > 0` 返回 `hap-zip-comment`，**当前判定为
  consistent-reject**。注释文本仍从不回显（伪造行 `P6D-INJECTED-EVENT`
  在证据里也未出现在任何输出）。
- **14 条“过严”**全部归入既有口径：4 条安全向（符号链接/路径穿越/NUL
  名/`..`）、3 条单 HAP/HSP 口径（单独 HSP ×2 + entry+HSP 组合）、5 条
  ability 名防御性白名单、2 条 JSON 歧义防御（重复键、浮点 `versionCode`）。
  设备对这些都更宽松；保留理由逐条给出。
- **本轮证据本身未改产品代码**；后续 owner 裁决（见上方判定更新）只把
  EOCD 非空注释从 accept 改为 `hap-zip-comment` 拒绝，其余口径、fixture
  字节与历史证据不变。P6-G 的 `bundleName` 修复与历史结论不变。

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
hapsim             : `target/debug/hapsim`, offline/locked build of HEAD 6889bf3
```

完整记录：[`evidence/p6k/device-versions.txt`](../tools/apps/differential/evidence/p6k/device-versions.txt)。

## 方法（P6-K 无人值守）

1. **语料**：`tools/apps/differential/build_corpus.py` 确定性生成 60 个
   样本（固定 zlib level、固定条目顺序、DOS 时间戳 0、固定种子），同时写
   `corpus/manifest.tsv`（id / sha256 / file / source / category / expect /
   notes / companion / bundle）与 `corpus/SHA256SUMS`。连续两次生成的所有
   `.hap/.hsp` sha256 相同；在 `corpus/` 内 `sha256sum -c SHA256SUMS`
   全 `OK`。`expect` 是运行前记录的预检先验，不是设备结论。
2. **逐样本**（`run_diff.py`）：
   - 跑真实 `hapsim <hap> --json`，**分开捕获** stdout（唯一 JSON）与
     stderr（人类诊断），逐样本落盘；
   - 读 `app.bundleName`（CRC/尺寸谎报样本用容错读法；元数据故意不可读
     但 bundle 已知时，用 manifest 的 `bundle` 覆盖）；
   - 对组合样本先安装 manifest `companion`（entry+HSP），再安装样本本身；
   - 用 `bundle-name` 相同、`device-ids` 含 guest UDID 的 **debug profile**
     签名副本；
   - **装前** `bm dump -n <bundle>` 确认 absent；安装后记录 hdc 的**消息
     文本**（rc 恒 0，不能作为判据）；成功才卸载，并在装后复查；组合样本
     的 entry 与 HSP 共享 bundleName，只在装前检查一次共享 bundle；
   - 任何失败/拒签/超时都记录原因，不中断整轮。
3. **无人值守保障**：
   - 单样本安装超时 120 s、hapsim 60 s；
   - 仅当一次尝试没有可归因的设备结论（超时/崩溃/未知 hdc 文本）时重试
     1 次，`attempts` 列记录；
   - 每个样本前做健康检查：`hdc list targets` 不再恰好一个（模拟器崩溃）
     时自动 `stop.sh` + `start.sh` 重来并记录；重启失败则把剩余样本标
     `untestable`/`skipped-time-cap`，不静默中止；
   - 整轮 30 分钟硬上限，超限停止并把未跑样本标 `skipped-time-cap`；
   - **每跑完一个样本就重写** `samples.tsv` / `report.csv` / `report.md` /
     `SHA256SUMS`；致命异常也会在 `finally` 中落报告。
4. **防呆**：`hdc list targets` 必须恰好一个，否则要求显式 `--device-id`；
   默认拒绝非 loopback 目标（物理设备）；样本 bundle 已存在则只记录、
   不安装；只卸载本轮自己安装的 bundle。

分类词表：

| classification | 含义 |
|---|---|
| `consistent-accept` | 预检 ok，设备安装成功 |
| `consistent-reject` | 预检拒绝，设备也拒绝，且设备拒绝可归因到注入缺陷 |
| `consistent-reject-masked` | 双方拒绝，但设备先以安装清单（`9568259 missing prop`）拒绝，不能证明它识别了注入缺陷 |
| `over-strict` | 预检拒绝、设备接受 |
| `leak` | 预检接受、设备拒绝 |
| `untestable` | 签名器/元数据不可读/超时等，设备侧无结论 |
| `unattributable` | 设备拒绝是 profile/签名管线（`9568340 install parse no profile`）等，与缺陷无关 |
| `skipped-time-cap` | 未在 30 分钟硬上限内跑到 |

## 语料（60 个）

`round` 列：`P6-G` = P6-G 已有的 23 个样本（原样保留，sha256 未变）；
`P6-K` = 本轮新增。`companion` 是 entry+HSP 组合样本在设备侧先安装的
HSP。`expect` 列是**当前预检**先验（两条 EOCD 注释已按 owner 裁决为
`reject`；语料字节未动，sha256 不变）。完整字节复核：
`(cd corpus && sha256sum -c SHA256SUMS)`。

| id | round | sha256 | file | source | category | expect | companion | notes |
|---|---|---|---|---|---|---|---|---|
| fx-good-deflate | P6-G | `56d75a70e699a43c293015f7f884c7f720af0e0f2a605cb55a8ed4b8a704e29e` | fx-good-deflate.hap | tests/hap/good-deflate.hap | control-good | accept |  | - |
| fx-version-missing | P6-G | `020a06dfeb3b47f8f33b0476b3f387023cf9cbc4be51a016805539f3bc95a09c` | fx-version-missing.hap | tests/hap/version-missing.hap | metadata-missing-field | accept |  | - |
| fx-symlink | P6-G | `c669d51c17b3dae832b8f07c89b1a95a47d2b2e9d722ae0e6487f725ba3483f8` | fx-symlink.hap | tests/hap/symlink.hap | symlink | reject |  | - |
| fx-bad-metadata-space | P6-G | `71800b8440de3f979d089bb078d5a7fdf6e17b161f9f7f3c9590c2f04ecc8ff6` | fx-bad-metadata-space.hap | tests/hap/bad-metadata-space.hap | bundle-name-invalid | reject |  | - |
| rich-good | P6-G | `07b0b0400a070cdede6f925d8b07e74b7ed9b16da4785e3d643401b3086857de` | rich-good.hap | rich baseline | control-good | accept |  | - |
| rich-bundle-7 | P6-G | `233829a652c4bd83020c677456f051bfc8b521e49d0a7f1ec093ba42fd4b20eb` | rich-bundle-7.hap | rich baseline bundleName=abcdefg (7-byte minimum) | bundle-name-accepted | accept |  | - |
| rich-bundle-128 | P6-G | `ef30220ac64305d0f837edbad8bf0d398bb6ed149c3d963b941d721afaac1635` | rich-bundle-128.hap | rich baseline bundleName=a.bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb (128-byte maximum) | bundle-name-accepted | accept |  | - |
| rich-bundle-upper | P6-G | `148ddfe7e776af428448d18eca9b26eb46e8f9e41b48d09ee0c3d761462e38a8` | rich-bundle-upper.hap | rich baseline bundleName=Com.Example.App (uppercase first letter) | bundle-name-accepted | accept |  | - |
| rich-version-missing | P6-G | `5620818114728362b77cb8e1c217496d30e53c609881a479273d258c6332af4b` | rich-version-missing.hap | rich baseline app.versionName removed | metadata-missing-field | accept |  | - |
| rich-bundle-digit | P6-G | `872cc967bb889c706812cec92aa8631fde63c6f1d1ff36eacc4b205f2f99ebac` | rich-bundle-digit.hap | rich baseline bundleName=1com.example.app | bundle-name-invalid | reject |  | - |
| rich-bundle-short | P6-G | `a964c3047a14b6f78c3ff99dd8f4241ca0147fb9d41760bcf3bdfff6782c914c` | rich-bundle-short.hap | rich baseline bundleName=abcdef | bundle-name-invalid | reject |  | - |
| rich-bundle-long | P6-G | `524d6659455a504eff87ad95fa8ba58f5d3df5dfad95a0d40ac17b85d5891fab` | rich-bundle-long.hap | rich baseline bundleName=a.bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb | bundle-name-invalid | reject |  | - |
| rich-bundle-hyphen | P6-G | `635bf639a29ea2814d7a0bc33f283ef10cdd321418a11a7cb4b3ef53bd6c5ba0` | rich-bundle-hyphen.hap | rich baseline bundleName=com.ex-ample.app | bundle-name-invalid | reject |  | - |
| rich-dep | P6-G | `0bb17be57894e0fdb08b9c6a7776de62ac3a5725755b17d3ebd07563193a2419` | rich-dep.hap | rich baseline module.dependencies=[library] | multi-module-dependency | reject |  | - |
| rich-hsp | P6-G | `385139b5ccf5d2384a75acab185fe7864ca405654a6acef09f0d44ed6f0ea9cc` | rich-hsp.hsp | rich baseline module.type=shared | hsp-standalone | reject |  | - |
| rich-symlink | P6-G | `3dbd4de36ad3d675b9d6092d1aef44ca8f31fb0e8a47ab05dae0ba56fecdf6ae` | rich-symlink.hap | rich baseline + symlink entry | symlink | reject |  | - |
| rich-traversal | P6-G | `f91a22111b6da627d42de4ef641ef71fdee0c65ced086db71da958e7d4d33b33` | rich-traversal.hap | rich baseline + '../evil' entry | path-traversal | reject |  | - |
| rich-nul-name | P6-G | `b2767790d20e258be0602c320b78f3f5cf895649c0353003fc3e6fb645e29bff` | rich-nul-name.hap | rich baseline + NUL in entry name | name-invalid | reject |  | - |
| rich-size-under | P6-G | `e6930f67e6335fad2c15f0468acbb57157994b11932b78f100119efbf369bd17` | rich-size-under.hap | rich baseline module.json declared usize=1024, actual 2 MiB | size-lie-declared-under | reject |  | - |
| rich-type-bogus | P6-G | `9aa4cf90458383fbd28a7f8b2467b5073a4a8db88e2e594236695b1ab88ef231` | rich-type-bogus.hap | rich baseline module.type=bogus | module-type-invalid | accept |  | - |
| rich-no-resources | P6-G | `8909f2584bab6af4f4b3e4fa72287eea63a97fe153fba8040858a1fca7f7627a` | rich-no-resources.hap | rich baseline without resources.index | resource-missing | accept |  | - |
| rich-bundle-127 | P6-K | `3b3f558f724d1f01299ef4d2d2929671220dea97a4e36091c8089ddf83391bd4` | rich-bundle-127.hap | rich baseline bundleName=a.bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb (127 bytes) | bundle-name-accepted | accept |  | below the measured 128-byte upper bound |
| rich-bundle-underscore | P6-K | `9c72624e667172bfbab4e9340b7af1db97056231c2633ed323d6b1dde0eeb980` | rich-bundle-underscore.hap | rich baseline bundleName=com.exa_mple.app | bundle-name-accepted | accept |  | _ is in the measured device character rule |
| rich-bundle-leading-underscore | P6-K | `eaf53448891a8eae2c86f67500ff68f68a510a0cce93cf62ae3609fe96b33f2c` | rich-bundle-leading-underscore.hap | rich baseline bundleName=_com.example | bundle-name-invalid | reject |  | first byte must be a letter |
| rich-bundle-trailing-dot | P6-K | `cabb28efc05eedc200a36a2f00cdf3981a54aec68bddb224dafdb99fe246a778` | rich-bundle-trailing-dot.hap | rich baseline bundleName=com.example.app. | bundle-name-syntax-unverified | accept |  | preflight accepts a trailing dot; device rule unmeasured |
| rich-bundle-double-dot | P6-K | `585d672b37e74ed4babfa325e2912ae14446f5557a0d33f62886bf49aa4249b4` | rich-bundle-double-dot.hap | rich baseline bundleName=com..example | bundle-name-syntax-unverified | accept |  | preflight accepts an empty component; device rule unmeasured |
| rich-bundle-nonascii | P6-K | `85fe519348de66ff0685c69c2bf23a9be67b5c30a5cf4f081eb7c5ad402c29c8` | rich-bundle-nonascii.hap | rich baseline bundleName=com.example.应用 | bundle-name-invalid | reject |  | non-ASCII bytes |
| rich-module-long | P6-K | `832b8fb137d02037c67fde154dc12d8ae7643a218a4a9a08bf8f0527f6e95de0` | rich-module-long.hap | rich baseline module.name=256*'a' | module-name-invalid | reject |  | module.name is 255-byte bounded |
| rich-module-empty | P6-K | `4b86d4808719cb2d15a936b3f6237bda5cd98b12c7dcfb695006400190a5ba33` | rich-module-empty.hap | rich baseline module.name='' | module-name-invalid | reject |  | empty module.name |
| rich-module-slash | P6-K | `918f427fa2db77d9a7c83058674a05705f23b478ef1e80d941c837a1102ed3c8` | rich-module-slash.hap | rich baseline module.name=ent/ry | module-name-invalid | reject |  | slash is not in the module-name whitelist |
| rich-module-dotdot | P6-K | `546406d56d7982c6a1889c34c953e732107fcb105a8bb714e6f439480a43d3e4` | rich-module-dotdot.hap | rich baseline module.name=.. | module-name-invalid | reject |  | '.'/'..' are refused for module.name |
| rich-ability-empty | P6-K | `61ed2abcead2b6678675f95218c073e54628270aa6baf5b2b21036629b4359d2` | rich-ability-empty.hap | rich baseline abilities[0].name='' | ability-name-invalid | reject |  | empty ability name |
| rich-ability-long | P6-K | `979e7acf068046375bb9a6d7c7f408eaafcdbb92c4b872fe52c3794bc55a114f` | rich-ability-long.hap | rich baseline abilities[0].name=256*'a' | ability-name-invalid | reject |  | ability.name is 255-byte bounded |
| rich-ability-slash | P6-K | `8d10bb8fc1b31f70bc65d2ef18e0c904c6758bb530a638eb0b734adbc0e4fa06` | rich-ability-slash.hap | rich baseline abilities[0].name=Entry/Ability | ability-name-invalid | reject |  | slash is not in the ability-name whitelist |
| rich-ability-nul | P6-K | `b3d25b6291ea1d74846aee2433693cd6f7aa05d2f35d5f2040b00ad09ea00bda` | rich-ability-nul.hap | rich baseline abilities[0].name=Entry\u0000Ability | ability-name-invalid | reject |  | NUL in ability name (JSON escape) |
| rich-ability-newline | P6-K | `35a4221231e18a5ea86eb880ae030e2a73b6752851821d98a7c9c5e40bceb291` | rich-ability-newline.hap | rich baseline abilities[0].name=Entry\nAbility | ability-name-invalid | reject |  | raw newline in ability name (JSON escape) |
| rich-ability-missing-name | P6-K | `0fc7a5a1b592ea0b3ef337733bbc60d164c673a038bbc1f970c06108afa2dff0` | rich-ability-missing-name.hap | rich baseline abilities[0] without name | metadata-missing-field | reject |  | abilities[0] object without a name field |
| rich-version-long | P6-K | `386a516a6f74a448c606a1fd2f1da7155d3d3dd370bef643b9c056090edd9423` | rich-version-long.hap | rich baseline app.versionName=65*'a' | metadata-version-unverified | accept |  | versionName >64 bytes; bare preflight does not validate it |
| rich-version-slash | P6-K | `3dc37dd188a7ba4cf110457d2d1b0140e9e1c59383f5a8cecc9a2b9365cd04dd` | rich-version-slash.hap | rich baseline app.versionName=1.0/2 | metadata-version-unverified | accept |  | versionName with a separator; install path refuses it |
| rich-version-empty | P6-K | `66d5366d871af9ff09f301b561a4307cc7d2aeb1cf8b15db7e5669e9425f54f1` | rich-version-empty.hap | rich baseline app.versionName='' | metadata-version-unverified | accept |  | empty versionName; install path refuses it |
| rich-empty-resources | P6-K | `d316c0bc80268c93f19127a7481683958282dc65d3d288c84e06c5a696a2eb5b` | rich-empty-resources.hap | rich baseline with a zero-byte resources.index | resource-empty | accept |  | zero-byte resources.index |
| rich-permission-unknown | P6-K | `f024ec8cd76a70ca57a6b84e5052e4b85e223cefc12b82065ea3f515e42fd7e6` | rich-permission-unknown.hap | rich baseline requestPermissions=[ohos.permission.NOT_A_REAL_PERMISSION] | permission-undeclared | accept |  | requestPermissions names a permission nothing declares |
| rich-permission-request-missing-decl | P6-K | `27fece4780a4709f040488324881ed3fb6b97f1babaeebdd6ccf62ad651512e8` | rich-permission-request-missing-decl.hap | rich baseline requestPermissions=[ohos.permission.INTERNET] with no definePermissions | permission-undeclared | accept |  | requestPermissions without definePermissions |
| rich-permission-empty-name | P6-K | `1c7f1a613fad09adfe723d8619ebdb38fc5a3b001a5f8a737279a780d347ea58` | rich-permission-empty-name.hap | rich baseline requestPermissions=[{name:''}] | permission-undeclared | accept |  | requestPermissions with an empty name |
| rich-api-min-newer | P6-K | `7b69f3721f4c2b1ac68b8b33175a4efdab4df8397067b4f61621a234fb96e59d` | rich-api-min-newer.hap | rich baseline minAPIVersion=260000100 (newer than the emulator API 26) | api-version-newer | accept |  | device API 26; min/target API is newer |
| rich-api-target-12 | P6-K | `e03a830130f253d5cad08265cf4d5b19f6f57481793b480e391ea173c0a6c8dd` | rich-api-target-12.hap | rich baseline minAPIVersion=targetAPIVersion=12, compileSdkVersion=12 | api-version-mismatch | accept |  | API-12 metadata signed with the API-26 SDK |
| rich-hsp-lib | P6-K | `385139b5ccf5d2384a75acab185fe7864ca405654a6acef09f0d44ed6f0ea9cc` | rich-hsp-lib.hsp | rich baseline module.type=shared module.name=library (same bundle as the entry) | hsp-standalone | reject |  | HSP providing module 'library'; installs standalone or as a companion |
| rich-entry-dep-lib | P6-K | `0bb17be57894e0fdb08b9c6a7776de62ac3a5725755b17d3ebd07563193a2419` | rich-entry-dep-lib.hap | rich baseline + module.dependencies=[library], companion rich-hsp-lib | multi-module-dependency-combo | reject | rich-hsp-lib | entry HAP that needs the rich-hsp-lib companion |
| rich-json-trailing-garbage | P6-K | `d5c4531dcf416f8819b6aef1ce2f612aa005f39022b280c8cf81b63d193c42e3` | rich-json-trailing-garbage.hap | rich module.json + trailing garbage byte | json-invalid | reject |  | trailing bytes after the JSON document |
| rich-json-dup-bundle | P6-K | `e499d69765547a94f5ee0776c5daf1644d2d458f5db61f6b474e7a6225bc66c6` | rich-json-dup-bundle.hap | rich module.json with a duplicate bundleName key (same value) | json-duplicate-key | reject |  | duplicate bundleName key is ambiguous |
| rich-json-unknown-in-app | P6-K | `2b18484c405e2e7ee82335329e480e79a698b49850dc5d6b2dcbb9a5f5a4a1f4` | rich-json-unknown-in-app.hap | rich baseline + unknown app/top-level fields | metadata-unknown-field | accept |  | unknown fields must be ignored, not read |
| rich-json-versioncode-float | P6-K | `cfeaf1d0066a5150076454a1a6737f87d2b7bae01e8a8b785536adbcd52bbec6` | rich-json-versioncode-float.hap | rich baseline app.versionCode=1.5 | metadata-version-code-invalid | reject |  | versionCode is not a non-negative integer |
| p6d-comment-benign | P6-K | `7204456e064186d958b2f8e3bda395c15d6b07307cba8029b64c8673eee4d389` | p6d-comment-benign.hap | rich baseline + benign EOCD comment | zip-eocd-comment | reject |  | legal EOCD comment with no forged line (control); owner 2026-12-24: any non-empty comment is refused |
| p6d-usize-over | P6-G | `84e4ce7c2d8fceca9626d30fef9e17adf1c23e4360fbf426e55ed55bbd893f58` | p6d-usize-over.hap | rich baseline + p6d op=lie_usize_actual_plus_one seed=1 | size-lie-declared-over | reject |  | - |
| p6d-dotdot | P6-G | `bc541f7cfe10786aaf8fdedf87b5310f8ededc5eb949c93a294ef80ed5c7c7ef` | p6d-dotdot.hap | rich baseline + p6d op=unsafe_dotdot_name seed=1 | path-traversal | reject |  | - |
| p6d-flip-central-crc | P6-K | `918273a044884a8cc21cba48af4fa79e7f7c4f85409c912e9c3c9c3b7db890ff` | p6d-flip-central-crc.hap | rich baseline + p6d op=flip_central_crc seed=1 | zip-crc-mismatch | reject |  | central-directory CRC byte flipped |
| p6d-trailing-append | P6-K | `4943ca06ab2dc761a45a42d180a8f32f9826d0eb789aa8c65ab0a23b03432940` | p6d-trailing-append.hap | rich baseline + p6d op=trailing_append seed=1 | zip-trailing-data | reject |  | NUL bytes appended after the EOCD |
| p6d-comment-inject-valid | P6-K | `cfae0c9b58f5651486423b0253ecef47e3923650aa063e26c7d053b8bc542995` | p6d-comment-inject-valid.hap | rich baseline + p6d op=comment_inject_valid seed=1 | zip-eocd-comment | reject |  | legal EOCD comment carrying a forged event line; owner 2026-12-24: any non-empty comment is refused |
| p6d-lie-usize-zero | P6-K | `0c9d63293f338ac50d2f0ad60f9f59b2f2c767d766add53d3c5b2ca713e94aac` | p6d-lie-usize-zero.hap | rich baseline + p6d op=lie_usize_zero seed=1 | size-lie-declared-zero | reject |  | declared uncompressed size zero |
| p6d-encrypted-flag | P6-K | `f4b9e7c395af62a51688bc63edba5940fd8f2ecb554401b553a50e2efca0c6bd` | p6d-encrypted-flag.hap | rich baseline + p6d op=encrypted_flag seed=1 | zip-encrypted | reject |  | encrypted flag set on the metadata entry |

新增形态与覆盖：

- **bundleName 接受侧边界**：7 / 127 / 128 字节、首字母大写、下划线、
  尾点、双点；负例：6/129 字节（历史）、首字符下划线/数字、`-`、非 ASCII。
- **module/ability 名**：空、超 255、`/`、`..`、NUL、裸换行、缺 `name`。
- **versionName**：超 64、带分隔符、空（裸预检不校验，安装路径校验）。
- **资源**：缺 `resources.index`（历史）、零字节 `resources.index`。
- **权限**：未知权限、只 request 不 declare、空权限名。
- **API/SDK 版本**：`minAPIVersion/targetAPIVersion=260000100`（新于设备
  API 26）、API-12 元数据用 API-26 SDK 签名。
- **另一 SDK 版本的签名 profile**：**untestable（不伪造）**——本机只有
  API 26 一套 `OpenHarmony.p12` 与 debug profile 模板，没有第二套 SDK
  签名材料；上面的 API 变体只覆盖 `module.json` 的版本字段，不能代表
  “签名 profile 由另一 SDK 生成”这一类。
- **HSP**：单独 `module.type=shared`（历史 + 同 bundle 的 library）、
  entry+HSP 组合安装。
- **结构**（P6-D 算子）：中央目录 CRC 翻位、EOCD 后追加 NUL、非空 EOCD
  注释（良性 + 伪造事件行；当前预检一律 `hap-zip-comment` 拒绝）、声明
  usize=0、加密标志。
- **JSON**：尾随垃圾、重复 `bundleName` 键、未知 app/top 字段、浮点
  `versionCode`。

## 对照总表（60 个）

`hapsim` 列 = `hapsim <hap> --json` 的 exit 与 token；`device` 列 = 同一
bundle 的 debug 签名副本在模拟器上的 `hdc install` 文本结论。`P6-G` 行是
历史样本在本轮同一设备/同一脚本下的复跑结果，已属于 P6-K 语料。
**两条 EOCD 注释行**的 `hapsim` 值在证据中是采集时的 `ok`；本表按表格
上方 owner 裁决标注**当前预检**为 `exit-2 hap-zip-comment`，`classification`
列同时给出采集时→当前。

| id | round | hapsim | device | classification | disposition |
|---|---|---|---|---|---|
| fx-good-deflate | P6-G | ok `ok` | install-error `code=9568259 install parse profile missing prop.` | leak | device install-manifest requirement, outside the bare-preflight input contract |
| fx-version-missing | P6-G | ok `ok` | install-error `code=9568259 install parse profile missing prop.` | leak | device install-manifest requirement, outside the bare-preflight input contract |
| fx-symlink | P6-G | exit-2 `hap-zip-unsafe` | install-error `code=9568259 install parse profile missing prop.` | consistent-reject-masked | no action; device refusal is the install manifest, not the injected defect |
| fx-bad-metadata-space | P6-G | exit-2 `hap-metadata-invalid` | install-error `code=9568259 install parse profile missing prop.` | consistent-reject-masked | no action; device refusal is the install manifest, not the injected defect |
| rich-good | P6-G | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-7 | P6-G | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-128 | P6-G | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-upper | P6-G | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-version-missing | P6-G | ok `ok` | install-error `code=9568259 install parse profile missing prop.` | leak | device install-manifest requirement, outside the bare-preflight input contract |
| rich-bundle-digit | P6-G | exit-2 `hap-metadata-invalid` | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-bundle-short | P6-G | exit-2 `hap-metadata-invalid` | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-bundle-long | P6-G | exit-2 `hap-metadata-invalid` | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-bundle-hyphen | P6-G | exit-2 `hap-metadata-invalid` | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-dep | P6-G | exit-2 `hap-module-dependency` | install-error `code=9568305 Failed to install the HAP or HSP because the dependent module does not exist. entry's dependent module: lib` | consistent-reject | no action (both refuse) |
| rich-hsp | P6-G | exit-2 `hap-shared-module` | install-ok `code=` | over-strict | retain: single-HAP entry; the multi-HAP path takes the HSP list |
| rich-symlink | P6-G | exit-2 `hap-zip-unsafe` | install-ok `code=` | over-strict | retain: safety-oriented refusal of path escape |
| rich-traversal | P6-G | exit-2 `hap-zip-unsafe` | install-ok `code=` | over-strict | retain: safety-oriented refusal of path escape |
| rich-nul-name | P6-G | exit-2 `hap-zip-unsafe` | install-ok `code=` | over-strict | retain: safety-oriented refusal of path escape |
| rich-size-under | P6-G | exit-2 `hap-entry-too-large` | n/a `sample signer refused: ign-app failed 12-24 20:03:09.212 ERROR - ERROR: 11112002 module.json content error Error Message` | untestable | record limit |
| rich-type-bogus | P6-G | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-no-resources | P6-G | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-127 | P6-K | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-underscore | P6-K | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-leading-underscore | P6-K | exit-2 `hap-metadata-invalid` | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-bundle-trailing-dot | P6-K | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-double-dot | P6-K | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-nonascii | P6-K | exit-2 `hap-metadata-invalid` | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-module-long | P6-K | exit-2 `hap-metadata-invalid` | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-module-empty | P6-K | exit-2 `hap-metadata-invalid` | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-module-slash | P6-K | exit-2 `hap-metadata-invalid` | install-error `code=9568269 install file path invalid.` | consistent-reject | no action (both refuse) |
| rich-module-dotdot | P6-K | exit-2 `hap-metadata-invalid` | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-ability-empty | P6-K | exit-2 `hap-metadata-invalid` | install-ok `code=` | over-strict | retain: defensive (line-oriented conf / ambiguous parse); device is measurably more lenient |
| rich-ability-long | P6-K | exit-2 `hap-metadata-invalid` | install-ok `code=` | over-strict | retain: defensive (line-oriented conf / ambiguous parse); device is measurably more lenient |
| rich-ability-slash | P6-K | exit-2 `hap-metadata-invalid` | install-ok `code=` | over-strict | retain: defensive (line-oriented conf / ambiguous parse); device is measurably more lenient |
| rich-ability-nul | P6-K | exit-2 `hap-metadata-invalid` | install-ok `code=` | over-strict | retain: defensive (line-oriented conf / ambiguous parse); device is measurably more lenient |
| rich-ability-newline | P6-K | exit-2 `hap-metadata-invalid` | install-ok `code=` | over-strict | retain: defensive (line-oriented conf / ambiguous parse); device is measurably more lenient |
| rich-ability-missing-name | P6-K | exit-2 `hap-metadata-invalid` | install-error `code=9568259 install parse profile missing prop.` | consistent-reject-masked | no action; device refusal is the install manifest, not the injected defect |
| rich-version-long | P6-K | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-version-slash | P6-K | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-version-empty | P6-K | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-empty-resources | P6-K | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-permission-unknown | P6-K | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-permission-request-missing-decl | P6-K | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-permission-empty-name | P6-K | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-api-min-newer | P6-K | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-api-target-12 | P6-K | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-hsp-lib | P6-K | exit-2 `hap-shared-module` | install-ok `code=` | over-strict | retain: single-HAP entry; the multi-HAP path takes the HSP list |
| rich-entry-dep-lib | P6-K | exit-2 `hap-module-dependency` | install-ok `code=` | over-strict | retain: single-HAP entry; the multi-HAP path takes the HSP list |
| rich-json-trailing-garbage | P6-K | exit-2 `hap-json-invalid` | n/a `sample signer refused: ign-app failed 12-24 20:03:55.326 ERROR - ERROR: 11112002 module.json content error Error Message` | untestable | record limit |
| rich-json-dup-bundle | P6-K | exit-2 `hap-json-invalid` | install-ok `code=` | over-strict | retain: defensive (line-oriented conf / ambiguous parse); device is measurably more lenient |
| rich-json-unknown-in-app | P6-K | ok `ok` | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-json-versioncode-float | P6-K | exit-2 `hap-metadata-invalid` | install-ok `code=` | over-strict | retain: defensive (line-oriented conf / ambiguous parse); device is measurably more lenient |
| p6d-comment-benign | P6-K | exit-2 `hap-zip-comment`（采集时：ok `ok`） | install-error `code=9568337 install parse unexpected.` | leak → consistent-reject | device-aligned: owner 2026-12-24 ruled that any non-empty EOCD comment is refused; comment text is never echoed |
| p6d-usize-over | P6-G | exit-2 `hap-zip-invalid` | install-error `code=9568340 install parse no profile.` | unattributable | record limit: profile/signature-pipeline refusal, not evidence about the defect |
| p6d-dotdot | P6-G | exit-2 `hap-zip-unsafe` | install-ok `code=` | over-strict | retain: safety-oriented refusal of path escape |
| p6d-flip-central-crc | P6-K | exit-2 `hap-zip-invalid` | install-error `code=9568340 install parse no profile.` | unattributable | record limit: profile/signature-pipeline refusal, not evidence about the defect |
| p6d-trailing-append | P6-K | exit-2 `hap-not-zip` | n/a `sample signer refused: file can support a maximum size of 4G and 65535 sub files. > If this value is exceeded, it will b` | untestable | record limit |
| p6d-comment-inject-valid | P6-K | exit-2 `hap-zip-comment`（采集时：ok `ok`） | install-error `code=9568337 install parse unexpected.` | leak → consistent-reject | device-aligned: same ruling; forged `P6D-INJECTED-EVENT` text was never echoed |
| p6d-lie-usize-zero | P6-K | exit-2 `hap-entry-too-large` | install-error `code=9568340 install parse no profile.` | unattributable | record limit: profile/signature-pipeline refusal, not evidence about the defect |
| p6d-encrypted-flag | P6-K | exit-2 `hap-zip-unsupported` | n/a `sample signer refused: cate in profile: OpenHarmony Application Release 12-24 20:04:08.173 INFO - sign-app failed 12-24 ` | untestable | record limit |

## 分类汇总

证据在 HEAD `6889bf3` 采集，采集时的预检接受合法 EOCD 注释；两条注释
样本在 owner 裁决后由预检拒绝。因此给两套口径（除这两条外全部相同）：

| classification | 当前预检 | 采集时 | 样本 |
|---|---|---|---|
| consistent-accept | 20 | 20 | 见总表 |
| consistent-reject | 13 | 11 | 4 个 bundleName 负例、leading-underscore、nonascii、module long/empty/slash/dotdot、rich-dep；p6d-comment-benign、p6d-comment-inject-valid（当前） |
| consistent-reject-masked | 3 | 3 | fx-symlink、fx-bad-metadata-space、rich-ability-missing-name |
| over-strict | 14 | 14 | 见“过严” |
| leak | 3 | 5 | 采集时含两条注释；当前只剩 3 条安装清单要求（见“漏检候选”） |
| untestable | 4 | 4 | rich-size-under、rich-json-trailing-garbage、p6d-trailing-append、p6d-encrypted-flag |
| unattributable | 3 | 3 | p6d-usize-over、p6d-flip-central-crc、p6d-lie-usize-zero |
| skipped-time-cap | 0 | 0 | — |

## 每条不一致的处置

### 漏检候选：预检接受、设备拒绝（采集时 5 条；当前 3 条）

采集时 5 条全部有判定；owner 裁决后两条 EOCD 注释样本改判为
consistent-reject（预检拒绝＝一致），当前剩余 3 条：

| 样本 | 设备结论 | 判定 |
|---|---|---|
| fx-good-deflate | `9568259 install parse profile missing prop` | **非预检输入契约**：最小 fixture 缺 icon/label/minAPIVersion 等安装清单字段；裸预检只消费 bundle/module/ability/versionName。不修改。 |
| fx-version-missing | 同上 | **非预检输入契约**：缺 `app.versionName`；`hapsim run <bundle> --hap` 安装路径已有 `install-version-missing`（P4-B）。不修改。 |
| rich-version-missing | 同上 | 同上；富样本证明拒绝原因是 `versionName` 缺失，不是其它清单字段。 |
| p6d-comment-benign（采集时） | `9568337 install parse unexpected` | **已改判**：设备拒绝**任何**非空注释（良性/伪造两条同码），不是对注释内容的解析。owner 2026-12-24 裁决预检拒绝非空 EOCD 注释（`hap-zip-comment`，exit 2），当前为 consistent-reject。注释从不回显，无注入面；对齐动机是可安装性预测。 |
| p6d-comment-inject-valid（采集时） | 同上 | 同上；伪造行 `P6D-INJECTED-EVENT ...` 未出现在任何 hapsim 输出或设备消息中。 |

### 过严：预检拒绝、设备接受（14 条，全部判定）

| 组 | 样本 | 判定与理由 |
|---|---|---|
| 安全向 | rich-symlink、rich-traversal、rich-nul-name、p6d-dotdot | **保留**：hapsim 安装路径自己把条目解包到私有树 `<data-root>/data/bundles/...`，必须在任何写入前拒绝路径逃逸/符号链接/NUL 截断；设备是否 sanitize 不改变这条要求（零写入 fail-closed）。 |
| 单 HAP/HSP 口径 | rich-hsp、rich-hsp-lib | **保留**：`hapsim <hap>` 是“单 HAP 预检”，`module.type=shared` 的 HSP 不是可安装 HAP；`run --via-emulator` 的多 `--hap` 列表显式接受 HSP。设备能单独安装 HSP，不改变入口定义（P6-2B 已裁）。 |
| entry+HSP 组合 | rich-entry-dep-lib（companion `rich-hsp-lib`） | **保留**：单 HAP 预检看不到 companion；组合安装（HSP 先、entry 后，同 bundleName）在设备上成功，说明多 HAP 路径是正确出口。预检的 `hap-module-dependency` 仍是单 HAP 的 fail-closed 正确结论。 |
| ability 名白名单 | rich-ability-empty、-long、-slash、-nul、-newline | **保留（防御）**：ability 名进入行式 `launcher.conf`，空/超长/`/`/NUL/裸换行在预检被拒；设备实测更宽松（5 条都安装成功），但设备宽松不构成放宽预检的理由。 |
| JSON 歧义 | rich-json-dup-bundle、rich-json-versioncode-float | **保留（防御）**：重复对象键在不同 reader 间 first-wins/last-wins 不确定；浮点 `versionCode` 会被截断/四舍五入。设备接受这两种形态，但预检拒绝是为了消除歧义，不是安装兼容性判断。 |

### 不可测（4 条）

| 样本 | 原因 |
|---|---|
| rich-size-under | 签名器先拒绝：`11112002 module.json content error`；结构坏档案到不了安装器。预检 `hap-entry-too-large` 仍是有效 fail-closed 结论。 |
| rich-json-trailing-garbage | 签名器先拒绝同一 `11112002 module.json content error`（尾随垃圾使 JSON 无效）。 |
| p6d-trailing-append | EOCD 之后追加 NUL；签名器拒绝（提示 zip64/格式不正确），无法生成可安装产物。 |
| p6d-encrypted-flag | 签名器拒绝 `invalid CEN header (encrypted entry)`。 |

### 不可归因（3 条）

`p6d-usize-over`、`p6d-flip-central-crc`、`p6d-lie-usize-zero` 的签名产物都被
设备报 `9568340 install parse no profile`。同一签名流程对普通样本可正常安装，
因此这是**签名/profile 管线**拒绝，不能作为“设备识别了尺寸谎言/CRC 翻位”
的证据；延续 P6-G 对 `p6d-usize-over` 的既有判定，不计入一致拒绝。
`p6d-usize-over` 与 `p6d-lie-usize-zero` 的预检 token 分别为
`hap-zip-invalid`、`hap-entry-too-large`；`p6d-flip-central-crc` 为
`hap-zip-invalid`。

### 一致拒绝中的关键证据

- 4 个 bundleName 负例（digit/short/long/hyphen）+ 本轮 leading-underscore
  / nonascii 全部得到**同一个** `9568344 install parse profile prop check
  error`；设备不区分具体子规则，预检的 minimum/maximum/character detail
  是自己的诊断契约。
- `rich-module-slash` 得到 `9568269 install file path invalid`（不同于
  `9568344`），说明设备把 module 名当路径组件校验；`rich-module-empty` /
  `-long` / `-dotdot` 为 `9568344`。
- `rich-dep`：`9568305 ... entry's dependent module: library does not exist`，
  与 `hap-module-dependency` 对齐；组合样本证明提供同 bundle 的 HSP 后可安装。
- `rich-ability-missing-name`：预检 `hap-metadata-invalid`，设备
  `9568259 missing prop` → 标 `consistent-reject-masked`，不能证明设备识别
  “缺 name”这一缺陷（它报的是清单缺字段）。

### 一致接受中的接受侧实测

- bundleName 接受实测扩展到 **7 / 127 / 128 字节、首字母大写、下划线、
  尾点、双点**：设备全部安装成功，与预检当前规则一致。
- `rich-version-long`（65 字节）、`rich-version-slash`（`1.0/2`）、
  `rich-version-empty`：裸预检不校验 versionName，设备 `hdc install` 也接受；
  hapsim 的**安装路径**仍以 `install-version-invalid` 拒绝（P4-B 口径），
  本轮不改。
- `rich-empty-resources`：零字节 `resources.index` 与缺失一样被设备接受；
  预检不校验资源语义。
- `rich-permission-*`：未知/未声明/空权限名设备都接受；预检不消费权限。
- `rich-api-min-newer`（API 260000100 > 设备 26）与 `rich-api-target-12`
  都安装成功：该 `hdc install` 路径不做 API 兼容性检查（不等于运行时兼容）。
- `rich-json-unknown-in-app`：未知字段被预检与设备同时忽略。
- `rich-type-bogus`：设备同样不校验 `module.type` 的枚举值。

## P6-G 历史结论（保留，属于 P6-K 语料的一部分）

P6-G 的 23 个样本原样保留（sha256 未变），本轮的 23 个 `P6-G` 行是它们在
同一设备/同一脚本下的复跑结果，与历史一致：

- **bundleName 修复**：基线 `b50c81c`（修复前）→ 修复后 `4f6845b`；
  预检收紧为 7–128 字节、首字节 ASCII 字母、其余字母/数字/`.`/`_`（不含
  `-`）。历史证据 `evidence/pre-fix/` 与 `evidence/post-fix/` 仍在原处；
  突变红-还原在 `evidence/mutation/{red,green}.txt`。
- 历史复跑结论（修复后 23 样本）：一致 13（双方接受 6 + 双方拒绝 7，其中
  2 个最小 fixture 被设备清单掩盖）、过严 5、预检接受/设备拒绝 3（均为安装
  清单要求）、不可测 1、不可归因 1。本轮 60 样本表是它的超集，并保持这些
  判定不变。

## 漏检处置（本轮）

1. **已声明输入契约内的漏检（采集时）**：0 条。新增的 37 个样本没有产生
   “预检接受、设备拒绝，且预检可判”的新类别；证据轮本身无预检代码/
   fixture/黑盒回归改动。
2. **EOCD 注释（采集时 2 条 leak，已裁决）**：设备拒绝任何非空 EOCD
   注释；采集时预检接受合法 ZIP。owner 2026-12-24 裁决**对齐设备**：
   `comment_len > 0` 即 `hap-zip-comment`（exit 2），在任何安装/写盘/exec
   之前拒绝；空注释不受影响。理由：识别动机是注释从不回显、无注入面，
   但预检作为可安装性预测必须与设备一致。
   - p6d 的用例随之更新：合法注释注入不再是 allowed-OK，而是必须
     `hap-zip-comment` 且不回显注释文本；另加良性注释用例。篡改
     `eocd_comment_len_bad`（声明长度但没有字节）仍因 EOCD 不再以文件尾
     结束而报 `hap-not-zip`。
3. **安装清单/API/资源/权限类**（3 条 leak）：属设备安装清单要求，非裸预检
   输入契约；保持 P6-G 口径，不把安装字段塞进裸预检。

## 门禁与环境

- `CARGO_NET_OFFLINE=true cargo test --workspace --locked`：**241 通过**
  （216 单元 + 25 CLI 黑盒）；裁决后未新增 cargo 测试目标，计数不变
  （`eocd.rs` 的单测按新行为改写，仍是 1 条）。
- `tests/integration/p6d-fuzz.sh`：**108 例**（7 baseline + 25 known-bad +
  76 变异），`HAPSIM-P6D-OK cases=108`；三条非空注释用例（1 字节/良性/
  伪造事件行）固定 `hap-zip-comment`。
- 全量 `tests/integration/run-all.sh`：**PASS**（`HAPSIM-P1-P3-OK`，rc=0）。
  跑门禁前先停掉了差分用的模拟器，让 P5-D3e real 门禁自己启动并实跑：
  `P5D3E-REAL-OK runs=2`，非 skip。差分脚本不在 run-all 中，模拟器依赖
  只在手动运行时使用。
- 本轮差分运行：60/60 样本，85.8 s，0 重试、0 重启、0 超限跳过；单样本
  最大 2.2 s。所有到达设备侧的样本，装前目标 bundle 与装后复查状态都是
  `absent`（逐样本 `before/after` 见 `samples/<id>/state.json`；组合样本的
  entry/HSP 共享同一个 bundle，只检查一次）。

## 未覆盖 / 限制

- **签名不建模**：预检不校验签名；设备侧 debug/release 差异是环境事实。
  4 个不可测样本（2 个坏 `module.json`、1 个 EOCD 后追加、1 个加密条目）
  因签名器先拒绝而无法到达安装器。
- **单一设备/版本**：仅 emulator 7.0.0.130 / API 26；真实设备或其它 API
  可能更严/更松。
- **设备错误模型不透明**：rc 恒 0、`9568344` 不区分子规则、
  `9568340 install parse no profile` 不能归因到注入缺陷。
- **安装清单未系统枚举**：只逐项验证了 `versionName` 缺失/非法、
  module/ability 名、bundleName 边界；icon/label/deviceTypes 等未穷举。
- **ability/versionName 的设备宽松性**：设备接受空/超长/含 `/` 的 ability
  名与非法 versionName；预检/安装路径的拒绝是防御性/路径安全口径，不是
  设备实测规则。
- **不覆盖**并发、断电、真实解压炸弹；不包含签名材料轮换或另一 SDK 版本
  的 profile（本机无第二套材料，该类形态整体标 untestable）。
- 逐样本 `untestable` 的 4 条都是签名器先拒绝结构坏档案；“另一 SDK 版本的
  签名 profile”是**形态级** untestable，不计入 60 样本的分类计数。

## 证据路径

```
tools/apps/differential/
├── build_corpus.py                     # 确定性语料生成（60 样本 + SHA256SUMS）
├── run_diff.py                         # 无人值守差分（签名/安装/卸载/报告）
├── corpus/manifest.tsv                 # id/sha256/file/source/category/expect/notes/companion/bundle
├── corpus/SHA256SUMS                   # sha256sum -c 复核
├── corpus/*.hap|hsp                    # 60 个样本（含 2 MiB size-lie）
└── evidence/
    ├── p6k/                            # 本轮 60 样本证据（HEAD 6889bf3）
    │   ├── samples.tsv, report.csv, report.md
    │   ├── hapsim.log, device.log, device-versions.txt
    │   ├── hapsim-stdout/<id>.json, hapsim-stderr/<id>.stderr
    │   ├── samples/<id>/{hapsim.stdout,hapsim.stderr,device.log,state.json}
    │   └── SHA256SUMS
    ├── pre-fix/  post-fix/             # P6-G 历史（23 样本）
    └── mutation/{red.txt,green.txt}    # bundleName 突变证据
```

## 复现

```sh
# 1) 语料（确定性；两次生成 sha 相同；不碰设备）
python3 -I tools/apps/differential/build_corpus.py
(cd tools/apps/differential/corpus && sha256sum -c SHA256SUMS)

# 2) 差分（需要运行中的 phone7 + SDK 签名材料 + Java）
tools/emulator/start.sh
python3 -I tools/apps/differential/run_diff.py \
  --out tools/apps/differential/evidence/p6k
tools/emulator/stop.sh

# 3) 证据自校验
(cd tools/apps/differential/evidence/p6k && sha256sum -c SHA256SUMS)
```

`run_diff.py` 前置：`hdc list targets` 恰好一个目标、`bm get -u` 可读
UDID、`hap-sign-tool.jar`/`OpenHarmony.p12` 存在；任何一条不满足即退出，
不会猜设备。签名副本每次重签到新的 `/tmp/hapsim-p6k-*/` 路径，因此证据中
不记录签名副本的绝对路径；可复核的是逐行结论、逐样本 stdout/stderr、
`state.json` 与 `SHA256SUMS`。
