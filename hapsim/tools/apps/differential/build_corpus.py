#!/usr/bin/env python3
"""Build the P6-G differential corpus (deterministic, standard library only).

Every sample is a HAP/HSP that is either

* an existing ``tests/hap/`` fixture (copied verbatim), or
* a "rich" HAP built from the same compiled ``module.json`` shape as the
  device-installable O4 demo (so the emulator's bundle manager can parse it),
  optionally with one defect, or
* a P6-D mutator output (``tests/integration/p6d_fuzz.py`` operators applied
  to the rich baseline -- the mutator itself is not modified).

The device requires a debug signature and a complete app manifest; a minimal
preflight fixture cannot reach the installer without being confounded by
"install parse profile missing prop".  Rich samples exist precisely so the
device side of the comparison is about the injected defect, not about missing
manifest fields.  See ``docs/P6-DIFFERENTIAL.md`` for the method and limits.

Outputs (written next to this script):

* ``corpus/<id>.hap|hsp`` -- the sample bytes
* ``corpus/manifest.tsv`` -- id, sha256, source, category (tab separated)

Re-run with ``python3 -I tools/apps/differential/build_corpus.py``; output is
deterministic (fixed zlib level, fixed entry order, no clock/random).
"""

import binascii
import hashlib
import importlib.util
import json
import os
import struct
import sys
import zlib

# Importing the P6-D mutator must not drop bytecode into tests/integration:
# p1.sh's "removed watchdog surface" grep scans tests/ and would false-positive
# on a .pyc that happens to contain the substring "anr".
sys.dont_write_bytecode = True

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
CORPUS = os.path.join(HERE, "corpus")

SIG_LOCAL = 0x04034B50
SIG_CENTRAL = 0x02014B50
SIG_EOCD = 0x06054B50
METHOD_STORED = 0
METHOD_DEFLATE = 8
VERSION_MADE_BY = 0x0314
VERSION_NEEDED = 20

# The compiled stage-model manifest of tools/emulator/app (the only HAP the
# emulator is known to accept here), retargeted per sample.  Keeping the full
# app section is what makes the device stop complaining about missing props.
RICH_MODULE = {
    "app": {
        "iconId": 16777217,
        "minPatchAPIVersion": 0,
        "debug": True,
        "targetPatchAPIVersion": 0,
        "minMinorAPIVersion": 0,
        "minAPIVersion": 260000026,
        "icon": "$media:app_icon",
        "buildMode": "debug",
        "label": "$string:app_name",
        "bundleType": "app",
        "versionName": "1.0.0",
        "versionCode": 1000000,
        "appEnvironments": [],
        "compileSdkType": "HarmonyOS",
        "labelId": 16777216,
        "compileSdkVersion": "26.0.1.130",
        "targetAPIVersion": 260000026,
        "vendor": "hapsim",
        "bundleName": "com.example.app",
        "apiReleaseType": "Release",
        "targetMinorAPIVersion": 0,
    },
    "module": {
        "virtualMachine": "ark24.0.0.0",
        "mainElement": "EntryAbility",
        "installationFree": False,
        "deliveryWithInstall": True,
        "description": "$string:module_desc",
        "compileMode": "esmodule",
        "type": "entry",
        "dependencies": [],
        "abilities": [
            {
                "exported": True,
                "iconId": 16777217,
                "icon": "$media:app_icon",
                "description": "$string:EntryAbility_desc",
                "label": "$string:EntryAbility_label",
                "skills": [
                    {
                        "entities": ["entity.system.home"],
                        "actions": ["ohos.want.action.home"],
                    }
                ],
                "srcEntry": "./ets/entryability/EntryAbility.ets",
                "name": "EntryAbility",
            }
        ],
        "deviceTypes": ["phone"],
        "pages": "$profile:main_pages",
        "name": "entry",
        "packageName": "entry",
    },
}


def deflate(data):
    compressor = zlib.compressobj(9, zlib.DEFLATED, -15)
    return compressor.compress(data) + compressor.flush()


def zip_bytes(entries):
    """Build a ZIP from ``(name, data, method, flags, attrs, declared)`` tuples."""
    body = bytearray()
    central = bytearray()
    for name, data, method, flags, attrs, declared in entries:
        name_bytes = name.encode("utf-8") if isinstance(name, str) else name
        payload = deflate(data) if method == METHOD_DEFLATE else data
        if declared is None:
            declared = len(data)
        crc = binascii.crc32(data) & 0xFFFFFFFF
        offset = len(body)
        body += struct.pack(
            "<IHHHHHIIIHH", SIG_LOCAL, VERSION_NEEDED, flags, method, 0, 0,
            crc, len(payload), declared, len(name_bytes), 0,
        )
        body += name_bytes + payload
        central += struct.pack(
            "<IHHHHHHIIIHHHHHII", SIG_CENTRAL, VERSION_MADE_BY, VERSION_NEEDED,
            flags, method, 0, 0, crc, len(payload), declared, len(name_bytes),
            0, 0, 0, 0, attrs, offset,
        )
        central += name_bytes
    out = body + central
    out += struct.pack(
        "<IHHHHIIH", SIG_EOCD, 0, 0, len(entries), len(entries),
        len(central), len(body), 0,
    )
    return bytes(out)


def rich_module(bundle="com.example.app"):
    module = json.loads(json.dumps(RICH_MODULE))
    module["app"]["bundleName"] = bundle
    return module


def encode(module):
    return json.dumps(module, separators=(",", ":")).encode("utf-8")


def rich_entries(module):
    return [
        ("module.json", encode(module), METHOD_DEFLATE, 0, 0, None),
        ("ets/modules.abc", b"not a real abc\n", METHOD_DEFLATE, 0, 0, None),
        ("resources.index", b"dummy-resources-index\n", METHOD_DEFLATE, 0, 0, None),
    ]


def load_p6d():
    path = os.path.join(ROOT, "tests", "integration", "p6d_fuzz.py")
    spec = importlib.util.spec_from_file_location("p6d_fuzz", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def sha256(data):
    return hashlib.sha256(data).hexdigest()


# id, filename, source, category, builder
def samples():
    """Yield (id, filename, source, category, bytes)."""

    def fixture(name):
        with open(os.path.join(ROOT, "tests", "hap", name), "rb") as handle:
            return handle.read()

    # --- committed fixtures (preflight contract; device side is confounded by
    # the minimal manifest, which the installer rejects before the defect).
    yield ("fx-good-deflate", "fx-good-deflate.hap",
           "tests/hap/good-deflate.hap", "control-good", fixture("good-deflate.hap"))
    yield ("fx-version-missing", "fx-version-missing.hap",
           "tests/hap/version-missing.hap", "metadata-missing-field",
           fixture("version-missing.hap"))
    yield ("fx-symlink", "fx-symlink.hap",
           "tests/hap/symlink.hap", "symlink", fixture("symlink.hap"))
    yield ("fx-bad-metadata-space", "fx-bad-metadata-space.hap",
           "tests/hap/bad-metadata-space.hap", "bundle-name-invalid",
           fixture("bad-metadata-space.hap"))

    # --- rich, device-installable constructions.
    yield ("rich-good", "rich-good.hap", "rich baseline",
           "control-good", zip_bytes(rich_entries(rich_module())))

    # Accept-side samples for the bundleName rule: the two length endpoints and
    # an uppercase first letter.  Without these the "accepted by the device"
    # half of the rule would be an inference from the negative rows only.
    for sample_id, bundle, note in [
        ("rich-bundle-7", "abcdefg", "7-byte minimum"),
        ("rich-bundle-128", "a." + "b" * 126, "128-byte maximum"),
        ("rich-bundle-upper", "Com.Example.App", "uppercase first letter"),
    ]:
        yield (sample_id, sample_id + ".hap",
               "rich baseline bundleName=" + bundle + " (" + note + ")",
               "bundle-name-accepted", zip_bytes(rich_entries(rich_module(bundle))))

    module = rich_module()
    del module["app"]["versionName"]
    yield ("rich-version-missing", "rich-version-missing.hap",
           "rich baseline app.versionName removed", "metadata-missing-field",
           zip_bytes(rich_entries(module)))

    for sample_id, bundle, category in [
        ("rich-bundle-digit", "1com.example.app", "bundle-name-invalid"),
        ("rich-bundle-short", "abcdef", "bundle-name-invalid"),
        ("rich-bundle-long", "a." + "b" * 127, "bundle-name-invalid"),
        ("rich-bundle-hyphen", "com.ex-ample.app", "bundle-name-invalid"),
    ]:
        yield (sample_id, sample_id + ".hap", "rich baseline bundleName=" + bundle,
               category, zip_bytes(rich_entries(rich_module(bundle))))

    module = rich_module()
    module["module"]["dependencies"] = [
        {"moduleName": "library", "versionCode": 1000000}
    ]
    yield ("rich-dep", "rich-dep.hap",
           "rich baseline module.dependencies=[library]", "multi-module-dependency",
           zip_bytes(rich_entries(module)))

    module = rich_module()
    module["module"]["type"] = "shared"
    module["module"]["name"] = "library"
    module["module"]["mainElement"] = None
    module["module"]["abilities"] = []
    del module["module"]["mainElement"]
    yield ("rich-hsp", "rich-hsp.hsp",
           "rich baseline module.type=shared", "hsp-standalone",
           zip_bytes(rich_entries(module)))

    module = rich_module()
    entries = rich_entries(module)
    entries.append(("link", b"/etc/passwd", METHOD_STORED, 0, 0o120777 << 16, None))
    yield ("rich-symlink", "rich-symlink.hap",
           "rich baseline + symlink entry", "symlink", zip_bytes(entries))

    module = rich_module()
    entries = rich_entries(module)
    entries.append(("../evil", b"x", METHOD_STORED, 0, 0, None))
    yield ("rich-traversal", "rich-traversal.hap",
           "rich baseline + '../evil' entry", "path-traversal", zip_bytes(entries))

    module = rich_module()
    entries = rich_entries(module)
    entries.append((b"x\x00y", b"x", METHOD_STORED, 0, 0, None))
    yield ("rich-nul-name", "rich-nul-name.hap",
           "rich baseline + NUL in entry name", "name-invalid", zip_bytes(entries))

    # declared uncompressed size (1024) far below the real stored payload
    # (2 MiB of trailing whitespace after valid JSON): a size lie "down".
    module = rich_module()
    payload = encode(module) + b" " * (2 * 1024 * 1024)
    entries = rich_entries(module)
    entries[0] = ("module.json", payload, METHOD_STORED, 0, 0, 1024)
    yield ("rich-size-under", "rich-size-under.hap",
           "rich baseline module.json declared usize=1024, actual 2 MiB",
           "size-lie-declared-under", zip_bytes(entries))

    module = rich_module()
    module["module"]["type"] = "bogus"
    yield ("rich-type-bogus", "rich-type-bogus.hap",
           "rich baseline module.type=bogus", "module-type-invalid",
           zip_bytes(rich_entries(module)))

    module = rich_module()
    # resources.index and all resource payloads are absent; the manifest still
    # references $string/$media/$profile resources.
    entries = [
        ("module.json", encode(module), METHOD_DEFLATE, 0, 0, None),
        ("ets/modules.abc", b"not a real abc\n", METHOD_DEFLATE, 0, 0, None),
    ]
    yield ("rich-no-resources", "rich-no-resources.hap",
           "rich baseline without resources.index", "resource-missing",
           zip_bytes(entries))

    # --- P6-D mutator outputs on the rich baseline (operator unchanged).
    p6d = load_p6d()
    base = zip_bytes(rich_entries(rich_module()))
    model = p6d.parse_archive(base)
    for sample_id, op, seed, category, filename in [
        ("p6d-usize-over", "lie_usize_actual_plus_one", 1,
         "size-lie-declared-over", "p6d-usize-over.hap"),
        ("p6d-dotdot", "unsafe_dotdot_name", 1,
         "path-traversal", "p6d-dotdot.hap"),
    ]:
        buf = bytearray(base)
        p6d.OPS[op](buf, model, seed)
        yield (sample_id, filename,
               "rich baseline + p6d op=%s seed=%d" % (op, seed), category,
               bytes(buf))


def main():
    os.makedirs(CORPUS, exist_ok=True)
    # Deterministic clean rebuild: only remove files this script owns.
    for entry in os.listdir(CORPUS):
        if entry == "manifest.tsv" or entry.endswith((".hap", ".hsp")):
            os.unlink(os.path.join(CORPUS, entry))
    manifest = ["id\tsha256\tsource\tcategory"]
    seen = set()
    for sample_id, filename, source, category, data in samples():
        if sample_id in seen:
            raise SystemExit("duplicate sample id: " + sample_id)
        seen.add(sample_id)
        if not filename.endswith((".hap", ".hsp")):
            raise SystemExit("bad corpus filename: " + filename)
        with open(os.path.join(CORPUS, filename), "wb") as handle:
            handle.write(data)
        manifest.append("%s\t%s\t%s\t%s" % (sample_id, sha256(data), source, category))
    with open(os.path.join(CORPUS, "manifest.tsv"), "w", encoding="utf-8") as handle:
        handle.write("\n".join(manifest) + "\n")
    print("P6G-CORPUS samples=%d dir=%s" % (len(seen), CORPUS))
    return 0


if __name__ == "__main__":
    sys.exit(main())
