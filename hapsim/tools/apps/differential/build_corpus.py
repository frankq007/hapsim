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
* ``corpus/manifest.tsv`` -- id, sha256, file, source, category, expect, notes,
  companion, bundle (tab separated).  ``companion`` names a sample the
  differential runner installs before this one (entry+HSP combination
  install); ``bundle`` overrides the bundle name read from module.json when
  the metadata is deliberately unreadable but the bundle is known.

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


def rich_raw_entries(module_bytes):
    """Rich entry set whose module.json payload is supplied verbatim."""
    entries = rich_entries(rich_module())
    entries[0] = ("module.json", module_bytes, METHOD_DEFLATE, 0, 0, None)
    return entries


def patched(fn):
    """Apply ``fn`` to a fresh rich module and return the built ZIP bytes."""
    module = rich_module()
    fn(module)
    return zip_bytes(rich_entries(module))


def empty_resources():
    module = rich_module()
    entries = rich_entries(module)
    entries[2] = ("resources.index", b"", METHOD_DEFLATE, 0, 0, None)
    return zip_bytes(entries)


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

    # --- P6-K acceptance/negative boundaries around the metadata whitelist.
    # The preflight contract covers bundle/module/ability names (all validated),
    # but does NOT validate versionName on the bare-preflight path (installing
    # does, P4-B).  The expect column records that prior, not what the device
    # turns out to do.
    yield ("rich-bundle-127", "rich-bundle-127.hap",
           "rich baseline bundleName=a." + "b" * 125 + " (127 bytes)",
           "bundle-name-accepted", zip_bytes(rich_entries(rich_module("a." + "b" * 125))))
    yield ("rich-bundle-underscore", "rich-bundle-underscore.hap",
           "rich baseline bundleName=com.exa_mple.app",
           "bundle-name-accepted",
           zip_bytes(rich_entries(rich_module("com.exa_mple.app"))))
    yield ("rich-bundle-leading-underscore", "rich-bundle-leading-underscore.hap",
           "rich baseline bundleName=_com.example",
           "bundle-name-invalid",
           zip_bytes(rich_entries(rich_module("_com.example"))))
    yield ("rich-bundle-trailing-dot", "rich-bundle-trailing-dot.hap",
           "rich baseline bundleName=com.example.app.",
           "bundle-name-syntax-unverified",
           zip_bytes(rich_entries(rich_module("com.example.app."))))
    yield ("rich-bundle-double-dot", "rich-bundle-double-dot.hap",
           "rich baseline bundleName=com..example",
           "bundle-name-syntax-unverified",
           zip_bytes(rich_entries(rich_module("com..example"))))
    yield ("rich-bundle-nonascii", "rich-bundle-nonascii.hap",
           "rich baseline bundleName=com.example.应用",
           "bundle-name-invalid",
           zip_bytes(rich_entries(rich_module("com.example.应用"))))

    yield ("rich-module-long", "rich-module-long.hap",
           "rich baseline module.name=256*'a'", "module-name-invalid",
           patched(lambda m: m["module"].__setitem__("name", "a" * 256)))
    yield ("rich-module-empty", "rich-module-empty.hap",
           "rich baseline module.name=''", "module-name-invalid",
           patched(lambda m: m["module"].__setitem__("name", "")))
    yield ("rich-module-slash", "rich-module-slash.hap",
           "rich baseline module.name=ent/ry", "module-name-invalid",
           patched(lambda m: m["module"].__setitem__("name", "ent/ry")))
    yield ("rich-module-dotdot", "rich-module-dotdot.hap",
           "rich baseline module.name=..", "module-name-invalid",
           patched(lambda m: m["module"].__setitem__("name", "..")))

    yield ("rich-ability-empty", "rich-ability-empty.hap",
           "rich baseline abilities[0].name=''", "ability-name-invalid",
           patched(lambda m: m["module"]["abilities"][0].__setitem__("name", "")))
    yield ("rich-ability-long", "rich-ability-long.hap",
           "rich baseline abilities[0].name=256*'a'", "ability-name-invalid",
           patched(lambda m: m["module"]["abilities"][0].__setitem__("name", "a" * 256)))
    yield ("rich-ability-slash", "rich-ability-slash.hap",
           "rich baseline abilities[0].name=Entry/Ability", "ability-name-invalid",
           patched(lambda m: m["module"]["abilities"][0].__setitem__("name", "Entry/Ability")))
    yield ("rich-ability-nul", "rich-ability-nul.hap",
           "rich baseline abilities[0].name=Entry\\u0000Ability", "ability-name-invalid",
           patched(lambda m: m["module"]["abilities"][0].__setitem__("name", "Entry\x00Ability")))
    yield ("rich-ability-newline", "rich-ability-newline.hap",
           "rich baseline abilities[0].name=Entry\\nAbility", "ability-name-invalid",
           patched(lambda m: m["module"]["abilities"][0].__setitem__("name", "Entry\nAbility")))
    yield ("rich-ability-missing-name", "rich-ability-missing-name.hap",
           "rich baseline abilities[0] without name", "metadata-missing-field",
           patched(lambda m: m["module"]["abilities"][0].pop("name")))

    yield ("rich-version-long", "rich-version-long.hap",
           "rich baseline app.versionName=65*'a'", "metadata-version-unverified",
           patched(lambda m: m["app"].__setitem__("versionName", "a" * 65)))
    yield ("rich-version-slash", "rich-version-slash.hap",
           "rich baseline app.versionName=1.0/2", "metadata-version-unverified",
           patched(lambda m: m["app"].__setitem__("versionName", "1.0/2")))
    yield ("rich-version-empty", "rich-version-empty.hap",
           "rich baseline app.versionName=''", "metadata-version-unverified",
           patched(lambda m: m["app"].__setitem__("versionName", "")))

    yield ("rich-empty-resources", "rich-empty-resources.hap",
           "rich baseline with a zero-byte resources.index", "resource-empty",
           empty_resources())

    yield ("rich-permission-unknown", "rich-permission-unknown.hap",
           "rich baseline requestPermissions=[ohos.permission.NOT_A_REAL_PERMISSION]",
           "permission-undeclared",
           patched(lambda m: m["module"].__setitem__(
               "requestPermissions", [{"name": "ohos.permission.NOT_A_REAL_PERMISSION"}])))
    yield ("rich-permission-request-missing-decl", "rich-permission-request-missing-decl.hap",
           "rich baseline requestPermissions=[ohos.permission.INTERNET] with no definePermissions",
           "permission-undeclared",
           patched(lambda m: m["module"].__setitem__(
               "requestPermissions", [{"name": "ohos.permission.INTERNET"}])))
    yield ("rich-permission-empty-name", "rich-permission-empty-name.hap",
           "rich baseline requestPermissions=[{name:''}]", "permission-undeclared",
           patched(lambda m: m["module"].__setitem__(
               "requestPermissions", [{"name": ""}])))

    yield ("rich-api-min-newer", "rich-api-min-newer.hap",
           "rich baseline minAPIVersion=260000100 (newer than the emulator API 26)",
           "api-version-newer",
           patched(lambda m: (m["app"].__setitem__("minAPIVersion", 260000100),
                              m["app"].__setitem__("targetAPIVersion", 260000100))))
    yield ("rich-api-target-12", "rich-api-target-12.hap",
           "rich baseline minAPIVersion=targetAPIVersion=12, compileSdkVersion=12",
           "api-version-mismatch",
           patched(lambda m: (m["app"].__setitem__("minAPIVersion", 12),
                              m["app"].__setitem__("targetAPIVersion", 12),
                              m["app"].__setitem__("compileSdkVersion", "12"),
                              m["app"].__setitem__("compileSdkType", "OpenHarmony"))))

    # --- HSP combination: an entry HAP that declares the library dependency,
    # plus the HSP that provides it.  Installed together (companion first) by
    # the runner; the single-HAP preflight refuses the entry by design.
    # Same bundleName as the entry: the device resolves a module dependency
    # inside the shared bundle, not across bundles (verified on the emulator;
    # a distinct bundle name still reports "dependent module does not exist").
    module = rich_module()
    module["module"]["type"] = "shared"
    module["module"]["name"] = "library"
    module["module"]["abilities"] = []
    del module["module"]["mainElement"]
    yield ("rich-hsp-lib", "rich-hsp-lib.hsp",
           "rich baseline module.type=shared module.name=library (same bundle as the entry)",
           "hsp-standalone", zip_bytes(rich_entries(module)))
    module = rich_module()
    module["module"]["dependencies"] = [
        {"moduleName": "library", "versionCode": 1000000}
    ]
    yield ("rich-entry-dep-lib", "rich-entry-dep-lib.hap",
           "rich baseline + module.dependencies=[library], companion rich-hsp-lib",
           "multi-module-dependency-combo", zip_bytes(rich_entries(module)))

    # --- Metadata JSON shapes that the parser refuses (or deliberately
    # ignores).  Unknown fields are permitted by the JSON parser and neither
    # the preflight nor (as measured below) the device requires them to be
    # rejected; they exist to show the preflight does not over-read.
    module = rich_module()
    yield ("rich-json-trailing-garbage", "rich-json-trailing-garbage.hap",
           "rich module.json + trailing garbage byte", "json-invalid",
           zip_bytes(rich_raw_entries(encode(module) + b"garbage")))
    needle = b'"bundleName":"com.example.app"'
    raw = encode(module)
    yield ("rich-json-dup-bundle", "rich-json-dup-bundle.hap",
           "rich module.json with a duplicate bundleName key (same value)",
           "json-duplicate-key",
           zip_bytes(rich_raw_entries(raw.replace(needle, needle + b"," + needle, 1))))
    module = rich_module()
    module["app"]["xHapsimProbe"] = {"nested": [1, 2, 3]}
    module["xHapsimTop"] = "unknown-top-level"
    yield ("rich-json-unknown-in-app", "rich-json-unknown-in-app.hap",
           "rich baseline + unknown app/top-level fields", "metadata-unknown-field",
           zip_bytes(rich_entries(module)))
    module = rich_module()
    module["app"]["versionCode"] = 1.5
    yield ("rich-json-versioncode-float", "rich-json-versioncode-float.hap",
           "rich baseline app.versionCode=1.5", "metadata-version-code-invalid",
           zip_bytes(rich_entries(module)))

    # Control for the EOCD-comment case: a legal archive comment with no
    # forged line.  Separates "the device refuses any comment" from "the
    # device reacts to this comment's content".
    base = zip_bytes(rich_entries(rich_module()))
    eocd = base.rfind(b"PK\x05\x06")
    comment = b"benign-comment"
    benign = bytearray(base)
    struct.pack_into("<H", benign, eocd + 20, len(comment))
    benign.extend(comment)
    yield ("p6d-comment-benign", "p6d-comment-benign.hap",
           "rich baseline + benign EOCD comment", "zip-eocd-comment", bytes(benign))

    # --- P6-D mutator outputs on the rich baseline (operator unchanged).
    p6d = load_p6d()
    base = zip_bytes(rich_entries(rich_module()))
    model = p6d.parse_archive(base)
    for sample_id, op, seed, category, filename in [
        ("p6d-usize-over", "lie_usize_actual_plus_one", 1,
         "size-lie-declared-over", "p6d-usize-over.hap"),
        ("p6d-dotdot", "unsafe_dotdot_name", 1,
         "path-traversal", "p6d-dotdot.hap"),
        ("p6d-flip-central-crc", "flip_central_crc", 1,
         "zip-crc-mismatch", "p6d-flip-central-crc.hap"),
        ("p6d-trailing-append", "trailing_append", 1,
         "zip-trailing-data", "p6d-trailing-append.hap"),
        ("p6d-comment-inject-valid", "comment_inject_valid", 1,
         "zip-eocd-comment", "p6d-comment-inject-valid.hap"),
        ("p6d-lie-usize-zero", "lie_usize_zero", 1,
         "size-lie-declared-zero", "p6d-lie-usize-zero.hap"),
        ("p6d-encrypted-flag", "encrypted_flag", 1,
         "zip-encrypted", "p6d-encrypted-flag.hap"),
    ]:
        buf = bytearray(base)
        p6d.OPS[op](buf, model, seed)
        yield (sample_id, filename,
               "rich baseline + p6d op=%s seed=%d" % (op, seed), category,
               bytes(buf))


# Expected hapsim verdict per category (the prior, recorded before the device
# run).  "accept" means hapsim <hap> is expected to exit 0; "reject" means the
# typed preflight refusal.  Categories whose device side is unknown still get
# a prior, because the preflight side is fully determined by the contract.
ACCEPT_CATEGORIES = frozenset([
    "control-good", "bundle-name-accepted", "bundle-name-syntax-unverified",
    "resource-missing", "resource-empty", "module-type-invalid",
    "metadata-version-unverified", "permission-undeclared", "api-version-newer",
    "api-version-mismatch", "metadata-unknown-field", "zip-trailing-data",
])
REJECT_CATEGORIES = frozenset([
    "bundle-name-invalid", "symlink", "path-traversal", "name-invalid",
    "size-lie-declared-under", "size-lie-declared-over", "size-lie-declared-zero",
    "module-name-invalid", "ability-name-invalid", "multi-module-dependency",
    "multi-module-dependency-combo", "hsp-standalone", "json-invalid",
    "json-duplicate-key", "metadata-version-code-invalid", "zip-crc-mismatch",
    "zip-encrypted",
    # Owner ruling 2026-12-24: the device refuses any non-empty EOCD comment,
    # and preflight is an installability prediction, so a non-empty comment is
    # now refused as hap-zip-comment.  The corpus bytes are unchanged.
    "zip-eocd-comment",
])
# Per-id exceptions to the category prior: the bare preflight deliberately does
# not validate app.versionName (installing does), so a missing versionName is
# an accept; a missing ability name is not.
EXPECT_OVERRIDES = {
    "fx-version-missing": "accept",
    "rich-version-missing": "accept",
    "rich-ability-missing-name": "reject",
    # Measured with the current build: bytes after the EOCD are refused as
    # hap-not-zip (the crate requires the archive to end at the EOCD), so the
    # prior is a refusal, not the accept a lenient reader might allow.
    "p6d-trailing-append": "reject",
}
# Free-form notes surfaced in the evidence table and the Markdown report.
NOTES = {
    "rich-bundle-127": "below the measured 128-byte upper bound",
    "rich-bundle-underscore": "_ is in the measured device character rule",
    "rich-bundle-leading-underscore": "first byte must be a letter",
    "rich-bundle-trailing-dot": "preflight accepts a trailing dot; device rule unmeasured",
    "rich-bundle-double-dot": "preflight accepts an empty component; device rule unmeasured",
    "rich-bundle-nonascii": "non-ASCII bytes",
    "rich-module-long": "module.name is 255-byte bounded",
    "rich-module-empty": "empty module.name",
    "rich-module-slash": "slash is not in the module-name whitelist",
    "rich-module-dotdot": "'.'/'..' are refused for module.name",
    "rich-ability-empty": "empty ability name",
    "rich-ability-long": "ability.name is 255-byte bounded",
    "rich-ability-slash": "slash is not in the ability-name whitelist",
    "rich-ability-nul": "NUL in ability name (JSON escape)",
    "rich-ability-newline": "raw newline in ability name (JSON escape)",
    "rich-ability-missing-name": "abilities[0] object without a name field",
    "rich-version-long": "versionName >64 bytes; bare preflight does not validate it",
    "rich-version-slash": "versionName with a separator; install path refuses it",
    "rich-version-empty": "empty versionName; install path refuses it",
    "rich-empty-resources": "zero-byte resources.index",
    "rich-permission-unknown": "requestPermissions names a permission nothing declares",
    "rich-permission-request-missing-decl": "requestPermissions without definePermissions",
    "rich-permission-empty-name": "requestPermissions with an empty name",
    "rich-api-min-newer": "device API 26; min/target API is newer",
    "rich-api-target-12": "API-12 metadata signed with the API-26 SDK",
    "rich-hsp-lib": "HSP providing module 'library'; installs standalone or as a companion",
    "rich-entry-dep-lib": "entry HAP that needs the rich-hsp-lib companion",
    "rich-json-trailing-garbage": "trailing bytes after the JSON document",
    "rich-json-dup-bundle": "duplicate bundleName key is ambiguous",
    "rich-json-unknown-in-app": "unknown fields must be ignored, not read",
    "rich-json-versioncode-float": "versionCode is not a non-negative integer",
    "p6d-flip-central-crc": "central-directory CRC byte flipped",
    "p6d-trailing-append": "NUL bytes appended after the EOCD",
    "p6d-comment-inject-valid": "legal EOCD comment carrying a forged event line",
    "p6d-comment-benign": "legal EOCD comment with no forged line (control)",
    "p6d-lie-usize-zero": "declared uncompressed size zero",
    "p6d-encrypted-flag": "encrypted flag set on the metadata entry",
}
COMPANIONS = {"rich-entry-dep-lib": "rich-hsp-lib"}
# Bundle name to use on the device side when module.json cannot be read but
# the builder knows the intended name (the preflight refusal is the point).
BUNDLES = {"rich-json-trailing-garbage": "com.example.app"}


def expectation(sample_id, category):
    if sample_id in EXPECT_OVERRIDES:
        return EXPECT_OVERRIDES[sample_id]
    if category in ACCEPT_CATEGORIES:
        return "accept"
    if category in REJECT_CATEGORIES:
        return "reject"
    return "unknown"


def main():
    os.makedirs(CORPUS, exist_ok=True)
    # Deterministic clean rebuild: only remove files this script owns.
    for entry in os.listdir(CORPUS):
        if entry == "manifest.tsv" or entry.endswith((".hap", ".hsp")):
            os.unlink(os.path.join(CORPUS, entry))
    manifest = ["id\tsha256\tfile\tsource\tcategory\texpect\tnotes\tcompanion\tbundle"]
    seen = set()
    for sample_id, filename, source, category, data in samples():
        if sample_id in seen:
            raise SystemExit("duplicate sample id: " + sample_id)
        seen.add(sample_id)
        if not filename.endswith((".hap", ".hsp")):
            raise SystemExit("bad corpus filename: " + filename)
        with open(os.path.join(CORPUS, filename), "wb") as handle:
            handle.write(data)
        manifest.append("\t".join([
            sample_id, sha256(data), filename, source, category,
            expectation(sample_id, category), NOTES.get(sample_id, "-"),
            COMPANIONS.get(sample_id, "-"), BUNDLES.get(sample_id, "-"),
        ]))
    with open(os.path.join(CORPUS, "manifest.tsv"), "w", encoding="utf-8") as handle:
        handle.write("\n".join(manifest) + "\n")
    # `sha256sum -c SHA256SUMS` inside corpus/ re-verifies the bytes; running
    # this script twice must leave every hash unchanged.
    sums = []
    for line in manifest[1:]:
        sample_id, sha, filename = line.split("\t")[:3]
        sums.append("%s  %s" % (sha, filename))
    with open(os.path.join(CORPUS, "SHA256SUMS"), "w", encoding="utf-8") as handle:
        handle.write("\n".join(sorted(sums)) + "\n")
    print("P6K-CORPUS samples=%d dir=%s" % (len(seen), CORPUS))
    return 0


if __name__ == "__main__":
    sys.exit(main())
