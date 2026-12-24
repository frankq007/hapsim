# pack.info / dependency variants

这些 fixture 由 `dist/entry-default-signed.hap` 重新打包得到（Python
`zipfile`，只改/删一个 JSON 条目）。它们不是签名有效的 HAP，**只用于静态预检**；
不要拿去 `hdc install`。

| 文件 | 构造 | 预检（P6-2B 修复前） | 预检（修复后） |
|---|---|---|---|
| `nopack.hap` | 删除 `pack.info` | ok | `hap-module-dependency`（`module.dependencies` 仍在） |
| `multipack.hap` | `pack.info` 追加一个 `shared` library module | ok | `hap-module-dependency` |
| `nodeps.hap` | 把 `module.json` 的 `dependencies` 改为 `[]` | ok | ok |

结论：`pack.info` 的有无/内容不影响判定；`module.dependencies` 是唯一静态信号。
`nodeps.hap` 说明预检是 metadata 级检查，不是签名/防篡改：删掉依赖声明可以让
预检通过，但设备上的 `hdc install` 仍会因缺 HSP 失败（见
`../device/01-entry-only-install.txt`），运行路径依旧 fail-closed。

重建方式（从仓库根目录）：

```sh
python3 -I - <<'PY'
import zipfile, json
src = "tools/apps/multi-module/dist/entry-default-signed.hap"
with zipfile.ZipFile(src) as z:
    items = [(i, z.read(i.filename)) for i in z.infolist()]
def write(path, edit):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        for info, data in items:
            data = edit(info.filename, data)
            if data is not None:
                z.writestr(info.filename, data)
out = "tools/apps/multi-module/evidence/fixtures/"
write(out + "nopack.hap", lambda n, d: None if n == "pack.info" else d)
def multipack(n, d):
    if n == "pack.info":
        j = json.loads(d)
        j["summary"]["modules"].append({"deviceType": ["phone"], "distro": {
            "moduleType": "shared", "installationFree": False,
            "deliveryWithInstall": True, "moduleName": "library"}})
        j["packages"].append({"deviceType": ["phone"], "moduleType": "shared",
                              "deliveryWithInstall": True, "name": "library-default"})
        return json.dumps(j).encode()
    return d
write(out + "multipack.hap", multipack)
def nodeps(n, d):
    if n == "module.json":
        j = json.loads(d); j["module"]["dependencies"] = []
        return json.dumps(j).encode()
    return d
write(out + "nodeps.hap", nodeps)
PY
```
