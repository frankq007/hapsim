#!/usr/bin/env python3
"""Generate the committed HAP preflight fixtures (P4-A).

Offline, standard library only: the .hap files are committed next to this
script, and the integration test never runs Python.  Regenerate with

    python3 tests/hap/make_fixtures.py

from the repository root.  Output is deterministic for a given zlib version;
the test only depends on the bytes that are committed.
"""

import os
import struct
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))

SIG_LOCAL = 0x04034B50
SIG_CENTRAL = 0x02014B50
SIG_EOCD = 0x06054B50

METHOD_STORED = 0
METHOD_DEFLATE = 8

# "Version made by": high byte is the creator OS (3 = Unix), low byte the
# spec version.  Unix matters: the zip crate only reports `unix_mode()` (and
# therefore `is_symlink()`) for entries whose creator OS is Unix.
VERSION_MADE_BY = 0x0314
VERSION_NEEDED = 20


def deflate(data):
    """Raw DEFLATE (no zlib wrapper), as a ZIP entry stores it."""
    compressor = zlib.compressobj(9, zlib.DEFLATED, -15)
    return compressor.compress(data) + compressor.flush()


def zip_bytes(entries):
    """Build an archive from (name, data, method, flags, attrs, declared)."""
    body = bytearray()
    central = bytearray()
    for name, data, method, flags, attrs, declared in entries:
        name_bytes = name.encode("utf-8")
        payload = deflate(data) if method == METHOD_DEFLATE else data
        if declared is None:
            declared = len(data)
        crc = zlib.crc32(data) & 0xFFFFFFFF
        offset = len(body)

        body += struct.pack(
            "<IHHHHHIIIHH",
            SIG_LOCAL,
            20,
            flags,
            method,
            0,
            0,
            crc,
            len(payload),
            declared,
            len(name_bytes),
            0,
        )
        body += name_bytes + payload

        central += struct.pack(
            "<IHHHHHHIIIHHHHHII",
            SIG_CENTRAL,
            VERSION_MADE_BY,
            VERSION_NEEDED,
            flags,
            method,
            0,
            0,
            crc,
            len(payload),
            declared,
            len(name_bytes),
            0,
            0,
            0,
            0,
            attrs,
            offset,
        )
        central += name_bytes

    cd_offset = len(body)
    out = body + central
    out += struct.pack(
        "<IHHHHIIH",
        SIG_EOCD,
        0,
        0,
        len(entries),
        len(entries),
        len(central),
        cd_offset,
        0,
    )
    return bytes(out)


def version_fields(version, version_code):
    """JSON fragment for `app.versionName`/`app.versionCode`.

    `version=None` omits both keys (the P4-B install-version-missing case).
    """
    if version is None:
        return ""
    fields = ', "versionName": "%s"' % version
    if version_code is not None:
        fields += ', "versionCode": %d' % version_code
    return fields


def module_json(bundle="com.example.app", module="entry", main="EntryAbility", abilities=None,
                module_type="entry", version="1.0.0", version_code=1, dependencies=None):
    if abilities is None:
        abilities = [main, "Other$Ability"]
    names = ",".join('{"name":"%s"}' % name for name in abilities)
    main_field = "" if main is None else ', "mainElement": "%s"' % main
    dep_field = ""
    if dependencies:
        dep_field = ',\n             "dependencies": [%s]' % ",".join(
            '{"moduleName":"%s","versionCode":%d}' % (name, code)
            for name, code in dependencies
        )
    return (
        '{\n'
        '  "app": {"bundleName": "%s"%s},\n'
        '  "module": {"name": "%s", "type": "%s"%s,\n'
        '             "abilities": [%s]%s}\n'
        '}\n' % (bundle, version_fields(version, version_code), module, module_type,
                 main_field, names, dep_field)
    ).encode()


def config_json(bundle="com.example.fa", module="entry", main="MainAbility",
                version="1.0.0", version_code=1):
    return (
        '{\n'
        '  "app": {"bundleName": "%s"%s},\n'
        '  "module": {"name": "%s", "mainAbility": "%s",\n'
        '             "abilities": [{"name": "%s"}]}\n'
        '}\n' % (bundle, version_fields(version, version_code), module, main, main)
    ).encode()


def entry(name, data, method=METHOD_DEFLATE, flags=0, attrs=0, declared=None):
    return (name, data, method, flags, attrs, declared)


def patch_eocd_entries(data, entries):
    """Rewrite the EOCD per-disk/total entry counts, leaving cd_size alone.

    Used to build archives whose EOCD under-reports entries that are really
    present in the central directory.
    """
    out = bytearray(data)
    pos = out.rfind(struct.pack("<I", SIG_EOCD))
    if pos < 0 or pos + 22 != len(out):
        raise ValueError("EOCD is not the last record in the archive")
    struct.pack_into("<HH", out, pos + 8, entries, entries)
    return bytes(out)


def patch_eocd_cd_size(data, entries, cd_size):
    """Rewrite the EOCD entry counts and central-directory size.

    `cd_offset` is left untouched, matching an archive whose EOCD was edited
    to claim a shorter directory than the one really present.
    """
    out = bytearray(data)
    pos = out.rfind(struct.pack("<I", SIG_EOCD))
    if pos < 0 or pos + 22 != len(out):
        raise ValueError("EOCD is not the last record in the archive")
    struct.pack_into("<HH", out, pos + 8, entries, entries)
    struct.pack_into("<I", out, pos + 12, cd_size)
    return bytes(out)


def patch_central_declared(data, name, declared):
    """Rewrite one entry's central-directory uncompressed size.

    The local header is left untouched, matching a fixture whose central
    record claims a size the payload does not produce.  Preflight reads only
    module.json/config.json for size, so a lie in any other entry survives
    until `extract_to`'s copied != declared check.
    """
    out = bytearray(data)
    eocd = out.rfind(struct.pack("<I", SIG_EOCD))
    if eocd < 0:
        raise ValueError("no EOCD")
    cd_offset, = struct.unpack_from("<I", out, eocd + 16)
    name_bytes = name.encode("utf-8")
    pos = cd_offset
    while pos < eocd:
        if struct.unpack_from("<I", out, pos)[0] != SIG_CENTRAL:
            raise ValueError("bad central signature at %d" % pos)
        name_len, extra_len, comment_len = struct.unpack_from("<HHH", out, pos + 28)
        record_name = bytes(out[pos + 46:pos + 46 + name_len])
        if record_name == name_bytes:
            struct.pack_into("<I", out, pos + 24, declared)
            return bytes(out)
        pos += 46 + name_len + extra_len + comment_len
    raise ValueError("no central record for %r" % name)


def big_central_directory(entries, name_len, cd_size_claim):
    """Central directory just over the 4 MiB limit, with one shared local header.

    Every central record points at local offset 0 and declares no data, so the
    long names appear only once (in the central directory).  `cd_size_claim`
    is written into the EOCD verbatim so the fixture can under-report the
    directory size.
    """
    local_name = b"a"
    local = struct.pack(
        "<IHHHHHIIIHH",
        SIG_LOCAL,
        VERSION_NEEDED,
        0,
        METHOD_STORED,
        0,
        0,
        0,
        0,
        0,
        len(local_name),
        0,
    ) + local_name
    central = bytearray()
    for index in range(entries):
        prefix = b"d%04d" % index
        name = prefix + b"x" * (name_len - len(prefix))
        central += struct.pack(
            "<IHHHHHHIIIHHHHHII",
            SIG_CENTRAL,
            VERSION_MADE_BY,
            VERSION_NEEDED,
            0,
            METHOD_STORED,
            0,
            0,
            0,
            0,
            0,
            len(name),
            0,
            0,
            0,
            0,
            0,
            0,
        )
        central += name
    out = local + central
    out += struct.pack(
        "<IHHHHIIH", SIG_EOCD, 0, 0, entries, entries, cd_size_claim, len(local), 0
    )
    return bytes(out)


def first_central_record_length(data):
    """Length of the first central-directory record (header + fields)."""
    pos = data.find(struct.pack("<I", SIG_CENTRAL))
    if pos < 0:
        raise ValueError("no central directory record")
    name_len, extra_len, comment_len = struct.unpack_from("<HHH", data, pos + 28)
    return 46 + name_len + extra_len + comment_len


def write(name, data):
    path = os.path.join(HERE, name)
    with open(path, "wb") as handle:
        handle.write(data)
    print("%-28s %6d bytes" % (name, len(data)))


def main():
    good = module_json()

    # 1/2: valid HAPs, one per compression method.
    write("good-deflate.hap", zip_bytes([entry("module.json", good)]))
    write("good-stored.hap", zip_bytes([entry("module.json", good, METHOD_STORED)]))

    # FA model: config.json only.  The entry field must say config.json.
    write("good-config-only.hap",
          zip_bytes([entry("config.json", config_json())]))

    # Both files, same bundleName: module.json wins (entry=module.json).
    write("good-both.hap",
          zip_bytes([entry("module.json", good),
                     entry("config.json", config_json(bundle="com.example.app"))]))

    # P6-2B: multi-module refusals.  A HAP that declares an external shared
    # module (HSP) dependency and an HSP itself (module.type=shared) must both
    # fail closed instead of reporting preflight ok.
    write("module-dependency.hap",
          zip_bytes([entry("module.json", module_json(
              dependencies=[("library", 1000000)]))]))
    write("shared-module.hap",
          zip_bytes([entry("module.json", module_json(module_type="shared"))]))

    # P6-2C: narrow HSP support behind `run --via-emulator`'s repeated
    # --hap.  The list is the install order (HSPs first, entry last); roles are
    # read from module.type, never from position.  The entry keeps the real
    # multi-module app's dependency declaration.
    write("multi-entry.hap",
          zip_bytes([entry("module.json", module_json(
              dependencies=[("library", 1000000)]))]))
    write("multi-entry-2.hap",
          zip_bytes([entry("module.json", module_json(
              module="feature1", module_type="feature", main="FeatureAbility",
              abilities=["FeatureAbility"]))]))
    write("multi-hsp.hsp",
          zip_bytes([entry("module.json", module_json(
              module="library", module_type="shared", main=None, abilities=[]))]))
    write("multi-hsp-2.hsp",
          zip_bytes([entry("module.json", module_json(
              module="util", module_type="shared", main=None, abilities=[]))]))
    write("multi-hsp-other-bundle.hsp",
          zip_bytes([entry("module.json", module_json(
              bundle="com.example.other", module="library", module_type="shared",
              main=None, abilities=[]))]))
    # hap_meta allows '-' in module.name, but it may not reach the rollback's
    # remote-shell argument; the emulator path must refuse it as a typed
    # package-role error before any hdc call.
    write("multi-hsp-bad-token.hsp",
          zip_bytes([entry("module.json", module_json(
              module="library-x", module_type="shared", main=None, abilities=[]))]))

    # 3: hostile metadata that the hap_meta whitelist must refuse.
    # The newline is a JSON escape (\n) so the JSON itself is valid and the
    # rejection must come from hap_meta, not from the JSON parser.
    write("bad-metadata-newline.hap",
          zip_bytes([entry("module.json", module_json(bundle="com.example.app\\nparam x=1"))]))
    write("bad-metadata-space.hap",
          zip_bytes([entry("module.json", module_json(bundle="com.example app"))]))
    write("bad-metadata-long.hap",
          zip_bytes([entry("module.json", module_json(bundle="com." + "a" * 252))]))

    # P6-G: bundleName grammar the device bundle manager enforces (7-128
    # bytes, first byte an ASCII letter, then letters/digits/'.'/'_', and no
    # '-').  Preflight must refuse each so a real install cannot fail later
    # with "install parse profile prop check error".  See
    # docs/P6-DIFFERENTIAL.md.
    write("bad-bundle-digit.hap",
          zip_bytes([entry("module.json", module_json(bundle="1com.example.app"))]))
    write("bad-bundle-short.hap",
          zip_bytes([entry("module.json", module_json(bundle="abcdef"))]))
    write("bad-bundle-long.hap",
          zip_bytes([entry("module.json", module_json(bundle="com." + "a" * 125))]))
    write("bad-bundle-hyphen.hap",
          zip_bytes([entry("module.json", module_json(bundle="com.ex-ample.app"))]))

    # 4: no metadata at all.
    write("missing-both.hap",
          zip_bytes([entry("ets/modules.abc", b"not an abc")]))

    # 5/6/7: path escapes, absolute names and symbolic links.
    write("zip-slip.hap",
          zip_bytes([entry("module.json", good), entry("../evil", b"x", METHOD_STORED)]))
    write("absolute-path.hap",
          zip_bytes([entry("module.json", good),
                     entry("/etc/passwd", b"x", METHOD_STORED)]))
    symlink_attrs = 0o120777 << 16
    write("symlink.hap",
          zip_bytes([entry("module.json", good),
                     entry("link", b"/etc/passwd", METHOD_STORED, attrs=symlink_attrs)]))

    # 5b: the EOCD under-reports the entry count (declares 1, two are really
    # present; cd_size still spans both records).  Preflight must reject the
    # mismatch rather than silently dropping the second entry.
    write("under-report-symlink.hap",
          patch_eocd_entries(
              zip_bytes([entry("module.json", good),
                         entry("link", b"/etc/passwd", METHOD_STORED,
                               attrs=symlink_attrs)]),
              1))
    write("under-report-mismatch.hap",
          patch_eocd_entries(
              zip_bytes([entry("module.json", good),
                         entry("config.json",
                               config_json(bundle="com.example.other"))]),
              1))

    # 5b-bis: EOCD declares one entry *and* shrinks cd_size to the first
    # record, while a second record still sits between cd_offset + cd_size and
    # the real EOCD.  Both fields come from the same unverified EOCD, so only
    # a walk that ends at the real EOCD can see the hidden entry.
    two = zip_bytes([entry("module.json", good),
                     entry("assets/data.bin", b"x", METHOD_STORED)])
    write("under-cdsize.hap",
          patch_eocd_cd_size(two, 1, first_central_record_length(two)))

    # 5b-ter: prepended bytes (as produced when an archive is embedded in a
    # larger file) with a relative cd_offset, which is what python zipfile
    # records.  The crate rebases the directory start; the walk must start
    # there.  The non-HAP variant proves the rebase does not bypass the
    # metadata check.
    prefix = b"HAPSIM-PREFIX" + b"\0" * 115  # 128 bytes
    write("prefixed-good.hap", prefix + zip_bytes([entry("module.json", good)]))
    write("prefix-nonhap.hap",
          prefix + zip_bytes([entry("a.txt", b"a", METHOD_STORED),
                              entry("b.txt", b"b", METHOD_STORED)]))

    # 5c: names that only the strict per-component policy catches.  The zip
    # crate accepts all four as ordinary names; preflight must refuse each
    # with hap-zip-unsafe and its own detail.
    write("empty-name.hap",
          zip_bytes([entry("module.json", good),
                     entry("", b"x", METHOD_STORED)]))
    write("nul-name.hap",
          zip_bytes([entry("module.json", good),
                     entry("x\0y", b"x", METHOD_STORED)]))
    write("backslash-name.hap",
          zip_bytes([entry("module.json", good),
                     entry("a\\b", b"x", METHOD_STORED)]))
    write("drive-name.hap",
          zip_bytes([entry("module.json", good),
                     entry("C:evil", b"x", METHOD_STORED)]))

    # 5d: more entries than the 4096 cap.  The scan rejects the declared
    # count before walking the directory or constructing the zip crate.
    write("too-many-entries.hap",
          zip_bytes([entry("module.json", good)]
                    + [entry("d%04d" % index, b"", METHOD_STORED)
                       for index in range(4096)]))

    # 5e: 4096 central records of 46 + 984 bytes = 4,218,880 bytes, just over
    # the 4 MiB central-directory limit, while the EOCD claims cd_size=46.
    # Only the span actually walked can enforce the limit; the declared size
    # cannot.  The local headers are shared (one tiny header at offset 0), so
    # the fixture is ~4.0 MiB rather than twice that.
    write("big-cd-lie.hap", big_central_directory(4096, 984, 46))

    # 8: size limits.  huge-entry declares 2 MiB (> 1 MiB metadata cap);
    # zip-bomb lies (declares 1 KiB) but inflates to 2 MiB, so the inflater
    # must stop at the declared/limit size.
    write("huge-entry.hap",
          zip_bytes([entry("module.json", b"a" * (2 * 1024 * 1024))]))
    write("zip-bomb.hap",
          zip_bytes([entry("module.json", b"a" * (2 * 1024 * 1024), declared=1024)]))

    # 8b: declared uncompressed total > 64 MiB.  The metadata entry above is
    # small and valid; a separate, honest non-metadata entry declares 65 MiB
    # of zeroes.  The compressed fixture stays small and preflight never
    # reads the non-metadata entry.
    write("total-too-large.hap",
          zip_bytes([entry("module.json", good),
                     entry("assets/big.bin", b"\0" * (65 * 1024 * 1024))]))

    # 9: not a ZIP.
    write("not-zip.hap", b"this is not a zip archive\n")

    # Unsupported ZIP features (hap-zip-unsupported): encryption and ZIP64.
    write("encrypted.hap",
          zip_bytes([entry("module.json", good, flags=0x0001)]))

    # Both metadata files, different bundleName (module.json wins, but the
    # contradiction is fail-closed).
    write("metadata-mismatch.hap",
          zip_bytes([entry("module.json", good),
                     entry("config.json", config_json(bundle="com.example.other"))]))

    # 10: P4-B install fixtures.  Both versions of com.example.app carry a
    # small, deterministic payload tree so the installed files can be compared.
    def installable(version, version_code, marker):
        return zip_bytes([
            entry("module.json", module_json(version=version, version_code=version_code)),
            entry("ets/pages/index.js", marker + b"\n"),
            entry("resources/base/element/string.json",
                  b'{"string": [{"name": "app_name", "value": "hapsim"}]}\n'),
            entry("resources/rawfile/marker.txt", marker + b"\n", METHOD_STORED),
        ])

    write("installable-v1.hap", installable("1.0.0", 1, b"console.log('hapsim v1');"))
    write("installable-v2.hap", installable("2.0.0", 2, b"console.log('hapsim v2');"))

    # 10b: one non-metadata entry's central record declares 27 bytes while the
    # payload produces 26.  Preflight size-checks only module.json/config.json
    # (lib.rs:258-264), so this reaches install's `extract_to`, where
    # `copied != declared` (lib.rs:431) is the only guard.  Reproduced from
    # installable-v1.hap by bumping ets/pages/index.js (26 B) in the central
    # directory only; the local header still says 26.
    write("installable-v1-size-lie.hap",
          patch_central_declared(
              installable("1.0.0", 1, b"console.log('hapsim v1');"),
              "ets/pages/index.js", 27))

    # Installation refusals decided before any write: no versionName at all,
    # and one that is not a single safe path component.
    write("version-missing.hap",
          zip_bytes([entry("module.json", module_json(version=None))]))
    write("version-invalid.hap",
          zip_bytes([entry("module.json", module_json(version="1.0/beta"))]))


if __name__ == "__main__":
    main()
