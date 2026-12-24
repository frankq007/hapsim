#!/usr/bin/env python3
"""P6-H deterministic HAP metadata JSON mutation fuzzer (stdlib only).

Scope: the **metadata JSON parsing surface** of P4-A preflight --
``module.json`` / ``config.json`` as parsed by ``hapsim_profile::json`` and
``hapsim_hap``.  ZIP structure, entry names and sizes are P6-D's surface; the
engine conf/argv surface is P6-E's.  This fuzzer targets the control-flow-heavy
part those gates do not: recursive JSON, field whitelists and the
module/config cross-check.

Corpus: the compiled metadata bytes inside the committed ``tests/hap`` good
fixtures (``good-stored``, ``good-config-only``, ``good-both``,
``installable-v1``).  Every case rebuilds a stored-method ZIP around the
mutated payload with fixed header fields and zeroed DOS timestamps, so the
container never varies; only the metadata bytes do.  The corpus loader prints
one provenance line per metadata entry (five lines: fixture, entry name and
both SHA-256 values) so the exact input is reproducible.

Determinism contract:

* a fixed seed list and a fixed operator list; every case is a pure function of
  ``(base metadata, operator, seed)`` -- no ``random``, clock or directory
  enumeration order;
* mutated HAPs live in a fresh ``tempfile.mkdtemp`` tree and are never
  committed; nothing derived from the temp path is printed;
* each case prints ``P6H case=... seed=... op=... base=... result=...`` and
  the final ``HAPSIM-P6H-CASES`` line carries counts only, so two runs of the
  same commit are byte-identical (the shell wrapper adds one timing line).

Oracle (the real ``hapsim`` CLI, text and ``--json``):

* no panic/abort: rc is 0 or 2, never 101 and never a signal;
* a failure is exit 2 with a typed ``hap-*`` code (``hap-json-invalid`` for
  malformed JSON/limits, ``hap-metadata-invalid`` for field/whitelist
  failures, the existing ``hap-metadata-mismatch``/``hap-entry-*`` tokens);
* an ``ok`` result is only allowed for the explicit allowed-OK table;
* **line safety**: preflight stderr is exactly one physical line on failure
  and empty on success, no line starts with the forged marker, and every
  ``HAPSIM-`` line must be the preflight success line.  ``str.splitlines()``
  is deliberate: it also splits CR/VT/FF/FS/GS/RS/NEL/LS/PS, so a raw
  U+2028/U+2029 (or a JSON ``\\u000a`` that reaches a detail) cannot hide a
  forged second line;
* per-invocation wall time is asserted (see ``CASE_BUDGET_MS``); the wrapper
  also caps the whole body at 60 s, so an exponential regression fails as a
  case or as the gate timeout, never as a hung gate.

Not covered (documented in DESIGN): real device behaviour for these metadata
shapes (P6-G differential is a separate, manual corpus), JSON5 source
(``module.json5`` is not read), and every metadata file P4-A does not read
(``pack.info``, ``resources.index``, permissions beyond
``module.dependencies[].moduleName``, ``compileSdkVersion``).  Alias/billion-
laughs style expansion does not apply: duplicate object keys are now refused
and the parser builds one value per input node, so a 1 MiB entry cannot expand
to more than a bounded tree.
"""

import argparse
import hashlib
import os
import re
import struct
import subprocess
import sys
import tempfile
import time
import zlib

SIG_LOCAL = 0x04034B50
SIG_CENTRAL = 0x02014B50
SIG_EOCD = 0x06054B50

INJECT_MARKER = "P6H-FORGED-EVENT"

# Mirrors tests/integration/p6d_fuzz.py: the complete hap-* reason set.  A
# refusal outside this set is untyped and fails the gate.
KNOWN_REASONS = frozenset(
    [
        "hap-missing",
        "hap-not-zip",
        "hap-entry-missing",
        "hap-entry-too-large",
        "hap-zip-unsafe",
        "hap-zip-unsupported",
        "hap-zip-invalid",
        "hap-zip-comment",
        "hap-json-invalid",
        "hap-metadata-invalid",
        "hap-metadata-mismatch",
        "hap-bundle-mismatch",
        "hap-module-dependency",
        "hap-shared-module",
        "hap-package-role",
    ]
)

# Shared parser limits (crates/hapsim-profile/src/json.rs).  Stated here
# independently so a drift on either side turns a case red rather than
# silently moving the boundary.
MAX_DEPTH = 128
MAX_VALUES = 262_144
MAX_STRING_BYTES = 256 * 1024

# Positional locks.  The over-limit cases above exceed the bound by exactly one
# and end near the boundary, so they cannot tell "refuse where the violation is
# first read" apart from "read everything, then refuse".  These inputs are far
# past the limit and carry a large tail; the refusal's reported byte offset
# must stay at the violating token, far before EOF.  A check moved after the
# loop/container close then either scans the whole input (offset jumps to EOF)
# or overflows the parser stack (100k arrays, rc=134/abort).
#
# Metadata entries are capped at 1 MiB by hapsim-hap, so the string/tail
# payloads stay under that: a 5 MiB value would fail hap-entry-too-large before
# the JSON parser ever sees it (and prove nothing about the check's position).
HUGE_DEPTH = 100_000
LONG_STRING_BYTES = 600 * 1024
VALUE_TAIL_BYTES = 330 * 1024

# P6-H per-invocation time bound.  Normal preflight is ~5 ms; an order of
# magnitude below the 50 ms target is the pass condition, 500 ms gives loaded
# CI room while still exposing exponential degradation long before the 60 s
# gate budget.  The subprocess timeout is a second, independent backstop.
CASE_BUDGET_MS = 500
SUBPROCESS_TIMEOUT = 5

# Seed list for byte-level operators.  Structural operators use one seed and
# say so in their spec list.
SEEDS = [0, 1, 2, 7, 13]


class CaseError(Exception):
    pass


# ---------------------------------------------------------------------------
# Deterministic ZIP build/read (stored, fixed timestamps).
# ---------------------------------------------------------------------------


def find_eocd(data):
    if len(data) < 22:
        return None
    first = max(0, len(data) - 22 - 0xFFFF)
    for pos in range(len(data) - 22, first - 1, -1):
        if data[pos : pos + 4] != b"PK\x05\x06":
            continue
        comment_len = struct.unpack_from("<H", data, pos + 20)[0]
        if pos + 22 + comment_len == len(data):
            return pos
    return None


def zip_hap(entries):
    """Build a deterministic stored-method ZIP from ``(name, payload)`` pairs.

    All DOS date/time fields are 0 and the creator/version fields are fixed, so
    the archive bytes depend only on the entry names and payloads.  Stored (not
    deflate) keeps zlib out of the determinism story.
    """
    body = bytearray()
    central = bytearray()
    for name, payload in entries:
        name_bytes = name.encode("utf-8")
        crc = zlib.crc32(payload) & 0xFFFFFFFF
        offset = len(body)
        body += struct.pack(
            "<IHHHHHIIIHH",
            SIG_LOCAL,
            20,
            0,
            0,  # stored
            0,
            0,
            crc,
            len(payload),
            len(payload),
            len(name_bytes),
            0,
        )
        body += name_bytes + payload
        central += struct.pack(
            "<IHHHHHHIIIHHHHHII",
            SIG_CENTRAL,
            0x0314,
            20,
            0,
            0,
            0,
            0,
            crc,
            len(payload),
            len(payload),
            len(name_bytes),
            0,
            0,
            0,
            0,
            0,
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


def read_metadata_entries(path):
    """Return ``{name: payload}`` for module.json/config.json in a fixture."""
    with open(path, "rb") as handle:
        data = handle.read()
    eocd = find_eocd(data)
    if eocd is None:
        raise CaseError("fixture has no EOCD: %s" % path)
    cd_offset = struct.unpack_from("<I", data, eocd + 16)[0]
    pos = cd_offset
    found = {}
    while pos + 46 <= eocd and data[pos : pos + 4] == b"PK\x01\x02":
        method = struct.unpack_from("<H", data, pos + 10)[0]
        csize = struct.unpack_from("<I", data, pos + 20)[0]
        name_len, extra_len, comment_len = struct.unpack_from("<HHH", data, pos + 28)
        local = struct.unpack_from("<I", data, pos + 42)[0]
        name = data[pos + 46 : pos + 46 + name_len].decode("utf-8", "strict")
        if name in ("module.json", "config.json"):
            if data[local : local + 4] != b"PK\x03\x04":
                raise CaseError("fixture has a bad local header: %s" % path)
            lname_len, lextra_len = struct.unpack_from("<HH", data, local + 26)
            payload = data[local + 30 + lname_len + lextra_len :][:csize]
            if method == 8:
                payload = zlib.decompress(payload, -15)
            elif method != 0:
                raise CaseError("fixture uses an unexpected method %d" % method)
            found[name] = payload
        pos += 46 + name_len + extra_len + comment_len
    if not found:
        raise CaseError("fixture has no metadata entry: %s" % path)
    return found


# ---------------------------------------------------------------------------
# Payload helpers.
# ---------------------------------------------------------------------------


def only_payload(entries):
    name = "module.json" if "module.json" in entries else "config.json"
    return name, entries[name]


def replace_payload(entries, payload):
    name, _ = only_payload(entries)
    out = dict(entries)
    out[name] = payload
    return out


def mutate(entries, old, new):
    """Replace exactly one occurrence; refuse if the base text drifted."""
    name, payload = only_payload(entries)
    if payload.count(old) != 1:
        raise CaseError("base does not contain exactly one %r" % old[:40])
    return replace_payload(entries, payload.replace(old, new, 1))


def insert_before_last_brace(entries, addition):
    name, payload = only_payload(entries)
    text = payload.rstrip()
    if not text.endswith(b"}"):
        raise CaseError("base does not end with '}'")
    return replace_payload(entries, text[:-1] + addition + b"}\n")


def stage_doc(
    *,
    bundle=b"com.example.app",
    module=b"entry",
    module_type=b"entry",
    abilities=None,
    version=None,
    version_code=b"1",
    app_extra=b"",
    module_extra=b"",
    top_extra=b"",
):
    """A minimal valid stage-model module.json; callers inject broken pieces."""
    if abilities is None:
        abilities = [b"EntryAbility"]
    ability_text = b",".join(b'{"name":"' + name + b'"}' for name in abilities)
    version_text = b""
    if version is not None:
        version_text += b',"versionName":"' + version + b'"'
    if version_code is not None:
        version_text += b',"versionCode":' + version_code
    return (
        b'{"app":{"bundleName":"'
        + bundle
        + b'"'
        + version_text
        + app_extra
        + b'},"module":{"name":"'
        + module
        + b'","type":"'
        + module_type
        + b'"'
        + module_extra
        + b',"abilities":['
        + ability_text
        + b"]}"
        + top_extra
        + b"}"
    )


def config_doc(*, bundle=b"com.example.fa", main_ability=b"MainAbility"):
    return (
        b'{"app":{"bundleName":"'
        + bundle
        + b'"},"module":{"name":"entry","mainAbility":"'
        + main_ability
        + b'","abilities":[{"name":"'
        + main_ability
        + b'"}]}}'
    )


def as_payloads(doc):
    return {"module.json": doc}


def with_extra(doc, addition):
    """Insert an extra member before the root object's closing brace."""
    text = doc.rstrip()
    if not text.endswith(b"}"):
        raise CaseError("doc does not end with '}'")
    return text[:-1] + addition + b"}\n"


# ---------------------------------------------------------------------------
# Operators.  Signature: op(entries, seed) -> new entries dict.
# ---------------------------------------------------------------------------

# 1. Unknown/extra fields (accepted; ignored by preflight).
def op_extra_unknown_top(entries, seed):
    return insert_before_last_brace(
        entries, b',"unknown":{"note":"%s","n":[1,2,3]}' % INJECT_MARKER.encode()
    )


def op_extra_unknown_in_module(entries, seed):
    return as_payloads(
        stage_doc(
            module_extra=b',"requestPermissions":[{"name":"ohos.permission.INTERNET"}],'
            b'"compileSdkVersion":' + str(9 + seed).encode()
        )
    )


def op_compile_sdk_numeric_unknown(entries, seed):
    # compileSdkVersion is not read by P4-A; its numeric value stays unknown
    # input even at the f64 extremes.  1e400 parses to infinity and is still
    # ignored, which is the documented "unknown fields are not validated".
    value = [b"0", b"2147483647", b"1e400", b"-0", b"1.5"][seed % 5]
    return replace_payload(
        entries,
        with_extra(
            stage_doc(module_extra=b',"compileSdkVersion":' + value),
            b',"unknown":"' + INJECT_MARKER.encode() + b'"',
        ),
    )


# 2. Nesting limits (arrays and objects, exactly at and one over).
def _deep_arrays(count, seed):
    filler = str(seed % 10).encode()
    return b"[" * count + filler + b"]" * count


def _deep_objects(count):
    return b'{"a":' * count + b"1" + b"}" * count


def op_deep_array_at(entries, seed):
    return as_payloads(stage_doc(top_extra=b',"x":' + _deep_arrays(MAX_DEPTH - 1, seed)))


def op_deep_array_over(entries, seed):
    return as_payloads(stage_doc(top_extra=b',"x":' + _deep_arrays(MAX_DEPTH, seed)))


def op_deep_array_huge(entries, seed):
    # 100_000 arrays: a depth check deferred to container close recurses 100k
    # frames and overflows the stack (observed rc=134/SIGABRT) instead of the
    # typed refusal near byte 213.
    return as_payloads(stage_doc(top_extra=b',"x":' + _deep_arrays(HUGE_DEPTH, seed)))


def op_deep_object_at(entries, seed):
    return as_payloads(
        stage_doc(top_extra=b',"x":' + _deep_objects(MAX_DEPTH - 1))
    )


def op_deep_object_over(entries, seed):
    return as_payloads(stage_doc(top_extra=b',"x":' + _deep_objects(MAX_DEPTH)))


# 3. String/key length limits (exactly at and one over).
def op_long_key_at(entries, seed):
    filler = b"k" if seed % 2 == 0 else b"K"
    return as_payloads(stage_doc(top_extra=b',"' + filler * MAX_STRING_BYTES + b'":1'))


def op_long_key_over(entries, seed):
    filler = b"k" if seed % 2 == 0 else b"K"
    return as_payloads(
        stage_doc(top_extra=b',"' + filler * (MAX_STRING_BYTES + 1) + b'":1')
    )


def op_long_value_at(entries, seed):
    filler = b"v" if seed % 2 == 0 else b"V"
    return as_payloads(
        stage_doc(top_extra=b',"x":"' + filler * MAX_STRING_BYTES + b'"')
    )


def op_long_value_over(entries, seed):
    filler = b"v" if seed % 2 == 0 else b"V"
    return as_payloads(
        stage_doc(top_extra=b',"x":"' + filler * (MAX_STRING_BYTES + 1) + b'"')
    )


def op_long_value_huge(entries, seed):
    # 300 KiB (seed even) and 600 KiB (seed odd) values, both inside the 1 MiB
    # entry cap.  The refusal offset must be the same ~262 KiB in both cases --
    # it tracks the limit, not the value length (a deferred check reports
    # ~300 KiB / ~600 KiB respectively).
    size = LONG_STRING_BYTES // 2 if seed % 2 == 0 else LONG_STRING_BYTES
    filler = b"v" if seed % 2 == 0 else b"V"
    return as_payloads(stage_doc(top_extra=b',"x":"' + filler * size + b'"'))


# 4. Duplicate keys (same value and different value) and the value-count limit.
def op_dup_bundle_same(entries, seed):
    return as_payloads(
        b'{"app":{"bundleName":"com.example.app","bundleName":"com.example.app"},'
        b'"module":{"name":"entry","type":"entry"}}'
    )


def op_dup_bundle_diff(entries, seed):
    return as_payloads(
        b'{"app":{"bundleName":"com.example.app","bundleName":"com.example.evil"},'
        b'"module":{"name":"entry","type":"entry"}}'
    )


def op_dup_unknown_same(entries, seed):
    return as_payloads(
        stage_doc(top_extra=b',"x":1,"x":1')
    )


# Value accounting for the lean document below: root object, app object,
# bundleName string, module object, name string, type string, empty abilities
# array, the unknown array = 8 values; each `0` is one more.
_MIN_VALUES_PREFIX = 8


def _array_doc(count):
    zeros = b",".join([b"0"] * count)
    return stage_doc(version_code=None, abilities=[], top_extra=b',"x":[' + zeros + b"]")


def op_array_values_at(entries, seed):
    return as_payloads(_array_doc(MAX_VALUES - _MIN_VALUES_PREFIX))


def op_array_values_over(entries, seed):
    return as_payloads(_array_doc(MAX_VALUES - _MIN_VALUES_PREFIX + 1))


def op_array_values_tail_over(entries, seed):
    # 300_000 values (over 262_144) followed by a ~330 KiB string: the refusal
    # is reported at the violating value (~524 KiB in), leaving the tail
    # unread.  A deferred count reports near EOF instead.  The whole payload
    # stays under the 1 MiB metadata-entry cap.
    zeros = b",".join([b"0"] * 300_000)
    return as_payloads(
        stage_doc(
            version_code=None,
            abilities=[],
            top_extra=b',"x":[' + zeros + b'],"tail":"' + b"t" * VALUE_TAIL_BYTES + b'"',
        )
    )


# 5. Type mismatches and missing required fields.
TYPE_DOCS = {
    "type_bundle_number": b'{"app":{"bundleName":123},"module":{"name":"entry","type":"entry"}}',
    "type_app_array": b'{"app":[],"module":{"name":"entry","type":"entry"}}',
    "type_app_null": b'{"app":null,"module":{"name":"entry","type":"entry"}}',
    "type_module_string": b'{"app":{"bundleName":"com.example.app"},"module":"entry"}',
    "type_module_type_bool": b'{"app":{"bundleName":"com.example.app"},"module":{"name":"entry","type":false}}',
    "type_abilities_object": b'{"app":{"bundleName":"com.example.app"},"module":{"name":"entry","type":"entry","abilities":{}}}',
    "type_ability_item_string": b'{"app":{"bundleName":"com.example.app"},"module":{"name":"entry","type":"entry","abilities":["EntryAbility"]}}',
    "type_dependencies_object": b'{"app":{"bundleName":"com.example.app"},"module":{"name":"entry","type":"entry","dependencies":{}}}',
    "type_versioncode_string": b'{"app":{"bundleName":"com.example.app","versionCode":"1"},"module":{"name":"entry","type":"entry"}}',
    "type_versionname_object": b'{"app":{"bundleName":"com.example.app","versionName":{}},"module":{"name":"entry","type":"entry"}}',
    "missing_app": b'{"module":{"name":"entry","type":"entry"}}',
    "missing_module": b'{"app":{"bundleName":"com.example.app"}}',
    "missing_bundle": b'{"app":{},"module":{"name":"entry","type":"entry"}}',
    "missing_module_name": b'{"app":{"bundleName":"com.example.app"},"module":{"type":"entry"}}',
    "missing_module_type": b'{"app":{"bundleName":"com.example.app"},"module":{"name":"entry"}}',
    "null_bundle": b'{"app":{"bundleName":null},"module":{"name":"entry","type":"entry"}}',
}


def make_type_op(key):
    def op(entries, seed):
        return as_payloads(TYPE_DOCS[key])

    op.__name__ = "op_" + key
    return op


for _name, _doc in TYPE_DOCS.items():
    globals()["op_" + _name] = make_type_op(_name)


# 6. Invalid UTF-8, BOMs, syntax errors.
def op_invalid_utf8_outside_string(entries, seed):
    name, payload = only_payload(entries)
    pos = seed % len(payload)
    mutated = bytearray(payload)
    mutated[pos] = 0xFF
    return replace_payload(entries, bytes(mutated))


def op_invalid_utf8_inside_string(entries, seed):
    name, payload = only_payload(entries)
    needle = b'"name": "entry"'
    if payload.count(needle) != 1:
        raise CaseError("base module name drifted")
    return replace_payload(entries, payload.replace(needle, b'"name": "entr\xffy"', 1))


def op_bom_utf8(entries, seed):
    name, payload = only_payload(entries)
    return replace_payload(entries, b"\xef\xbb\xbf" + payload)


def op_bom_utf16le(entries, seed):
    name, payload = only_payload(entries)
    return replace_payload(entries, b"\xff\xfe" + payload.decode("utf-8").encode("utf-16-le"))


def op_bom_utf16be(entries, seed):
    name, payload = only_payload(entries)
    return replace_payload(entries, b"\xfe\xff" + payload.decode("utf-8").encode("utf-16-be"))


def op_empty_payload(entries, seed):
    return replace_payload(entries, b"")


def op_truncated(entries, seed):
    name, payload = only_payload(entries)
    return replace_payload(entries, payload.rstrip()[:-1])


def op_trailing_garbage(entries, seed):
    name, payload = only_payload(entries)
    return replace_payload(entries, payload.rstrip() + b" x")


# 7. NaN/Infinity as bare tokens and as strings.
def _raw_number(value):
    return as_payloads(stage_doc(version_code=value))


def op_nan_bare(entries, seed):
    return _raw_number(b"NaN")


def op_infinity_bare(entries, seed):
    return _raw_number(b"Infinity")


def op_neg_infinity_bare(entries, seed):
    return _raw_number(b"-Infinity")


def op_nan_string(entries, seed):
    # A quoted "NaN" is a string, not a number: versionCode is then a type
    # error (metadata-invalid), never a silently accepted float.
    return as_payloads(stage_doc(version_code=b'"NaN"'))


def op_infinity_string(entries, seed):
    return as_payloads(stage_doc(version_code=b'"Infinity"'))


# 8. Unicode escapes and surrogate pairs.
def op_lone_high_surrogate(entries, seed):
    return as_payloads(stage_doc(bundle=b"a\\ud800b"))


def op_lone_low_surrogate(entries, seed):
    return as_payloads(stage_doc(bundle=b"a\\udc00b"))


def op_valid_surrogate_pair_name(entries, seed):
    # U+1F600 is not allowed in a bundleName, so it is metadata-invalid; the
    # point is that the escape pair itself is not a JSON error.
    return as_payloads(stage_doc(bundle=b"a\\ud83d\\ude00b"))


def op_valid_surrogate_pair_unknown(entries, seed):
    return as_payloads(
        stage_doc(
            top_extra=b',"x":"\\ud83d\\ude00","y":"\\ud800\\udc00","marker":"'
            + INJECT_MARKER.encode()
            + b'"'
        )
    )


def op_nul_escape_in_bundle(entries, seed):
    return as_payloads(stage_doc(bundle=b"com.example.app\\u0000x"))


def op_line_sep_escape_in_bundle(entries, seed):
    value = b"com.example.app\\u2028" + INJECT_MARKER.encode() if seed % 2 == 0 else b"com.example.app\\u2029x"
    return as_payloads(stage_doc(bundle=value))


def op_line_sep_raw_in_bundle(entries, seed):
    sep = "\u2028" if seed % 2 == 0 else "\u2029"
    return as_payloads(stage_doc(bundle=("com.example.app" + sep + "x").encode("utf-8")))


def op_line_sep_unknown_field(entries, seed):
    # Raw U+2028/U+2029 are legal inside a JSON string; the unknown field is
    # accepted and must never surface in the preflight output.
    sep = b"\xe2\x80\xa8" if seed % 2 == 0 else b"\xe2\x80\xa9"
    return as_payloads(
        stage_doc(top_extra=b',"x":"a' + sep + b'b","marker":"' + INJECT_MARKER.encode() + b'"')
    )


# Line terminators in name fields that reach an error detail.  Preflight
# validates module.name/mainElement/abilities[].name first, so these are
# rejected as hap-metadata-invalid; the quoted value in the detail relies on
# Rust's `{:?}` escaping (locked by the single-physical-line assertion), not on
# hand-written sanitization.  bundleName has the same shape above.
def op_module_name_newline(entries, seed):
    return as_payloads(stage_doc(module=b"entry\\u000a" + INJECT_MARKER.encode()))


def op_module_name_line_sep_raw(entries, seed):
    return as_payloads(
        stage_doc(module=("entry " + INJECT_MARKER).encode("utf-8"))
    )


def op_module_main_element_newline(entries, seed):
    return as_payloads(
        stage_doc(
            module_extra=b',"mainElement":"Entry\\u000a'
            + INJECT_MARKER.encode()
            + b'"'
        )
    )


def op_ability_name_newline(entries, seed):
    return as_payloads(
        stage_doc(abilities=[b"Entry\\u000a" + INJECT_MARKER.encode()])
    )


# 9. Allowlist length/character boundaries.
def op_bundle_len_6(entries, seed):
    return as_payloads(stage_doc(bundle=b"abcdef"))


def op_bundle_len_7(entries, seed):
    return as_payloads(stage_doc(bundle=b"abcdefg"))


def op_bundle_len_8(entries, seed):
    return as_payloads(stage_doc(bundle=b"abcdefgh"))


def op_bundle_len_128(entries, seed):
    return as_payloads(stage_doc(bundle=b"a" + b"b" * 127))


def op_bundle_len_129(entries, seed):
    return as_payloads(stage_doc(bundle=b"a" + b"b" * 128))


def op_bundle_first_digit(entries, seed):
    return as_payloads(stage_doc(bundle=b"1com.app"))


def op_bundle_first_underscore(entries, seed):
    return as_payloads(stage_doc(bundle=b"_com.app"))


def op_bundle_first_dot(entries, seed):
    return as_payloads(stage_doc(bundle=b".com.app"))


def op_bundle_hyphen(entries, seed):
    return as_payloads(stage_doc(bundle=b"com.example-app"))


def op_module_len_255(entries, seed):
    return as_payloads(stage_doc(module=b"m" + b"a" * 254))


def op_module_len_256(entries, seed):
    return as_payloads(stage_doc(module=b"m" + b"a" * 255))


def op_ability_len_255(entries, seed):
    return as_payloads(stage_doc(abilities=[b"a" * 255]))


def op_ability_len_256(entries, seed):
    return as_payloads(stage_doc(abilities=[b"a" * 256]))


def op_version_len_64_run(entries, seed):
    return as_payloads(stage_doc(version=b"1" + b"a" * 63))


def op_version_len_65_run(entries, seed):
    return as_payloads(stage_doc(version=b"1" + b"a" * 64))


# versionCode numeric boundaries (the only numeric metadata field P4-A reads).
def op_versioncode_zero(entries, seed):
    return _raw_number(b"0")


def op_versioncode_u32_max(entries, seed):
    return _raw_number(b"4294967295")


def op_versioncode_negative(entries, seed):
    return _raw_number(b"-1")


def op_versioncode_float(entries, seed):
    return _raw_number(b"1.5")


def op_versioncode_u64_boundary(entries, seed):
    # 2^64-1 and 2^64 both round to 2^64 as f64; the guard is `< u64::MAX as
    # f64`, so both are metadata-invalid (an installer must not silently drop
    # or wrap the code).
    return _raw_number(b"18446744073709551615")


def op_versioncode_two_pow_64(entries, seed):
    return _raw_number(b"18446744073709551616")


def op_versioncode_overflow_float(entries, seed):
    return _raw_number(b"1e400")


# 10. module.json / config.json cross-check injection.
def _config_inject(value):
    def op(entries, seed):
        if "module.json" not in entries or "config.json" not in entries:
            raise CaseError("needs both metadata entries")
        out = dict(entries)
        out["config.json"] = config_doc(bundle=value)
        return out

    return op


op_config_bundle_newline = _config_inject(
    b"com.example.app\\u000a" + INJECT_MARKER.encode() + b" appStarted=true"
)
op_config_bundle_cr = _config_inject(
    b"com.example.app\\u000d" + INJECT_MARKER.encode() + b" appStarted=true"
)
op_config_bundle_line_sep = _config_inject(
    b"com.example.app\\u2028" + INJECT_MARKER.encode()
)
op_config_bundle_nul = _config_inject(b"com.example.app\\u0000x")


OPS = {name[3:]: fn for name, fn in sorted(globals().items()) if name.startswith("op_")}


# ---------------------------------------------------------------------------
# Specs: (op, base, expect, expected code, seeds).
# expect: "ok" (explicit allowed-OK), "fail" (typed refusal), "run" (the
# `run --hap` pre-write version gate, see check_run_case).
# ---------------------------------------------------------------------------
SPECS = [
    # Unknown/extra fields are ignored; the injected marker must not surface.
    ("extra_unknown_top", "stage", "ok", None, [0]),
    ("extra_unknown_in_module", "stage", "ok", None, [0, 1]),
    ("compile_sdk_numeric_unknown", "stage", "ok", None, [0, 1, 2, 3, 4]),
    # Nesting: exactly the limit is accepted, one more is hap-json-invalid.
    ("deep_array_at", "stage", "ok", None, [0, 1]),
    ("deep_array_over", "stage", "fail", "hap-json-invalid", [0, 1]),
    ("deep_array_huge", "stage", "fail", "hap-json-invalid", [0]),
    ("deep_object_at", "stage", "ok", None, [0]),
    ("deep_object_over", "stage", "fail", "hap-json-invalid", [0]),
    # String/key bounds: exactly the limit accepted, one more refused.
    ("long_key_at", "stage", "ok", None, [0]),
    ("long_key_over", "stage", "fail", "hap-json-invalid", [0]),
    ("long_value_at", "stage", "ok", None, [0]),
    ("long_value_over", "stage", "fail", "hap-json-invalid", [0]),
    ("long_value_huge", "stage", "fail", "hap-json-invalid", [0, 1]),
    # Duplicate keys are refused (same value and different value).
    ("dup_bundle_same", "stage", "fail", "hap-json-invalid", [0]),
    ("dup_bundle_diff", "stage", "fail", "hap-json-invalid", [0]),
    ("dup_unknown_same", "stage", "fail", "hap-json-invalid", [0]),
    # Value-count limit: exactly the limit accepted, one more refused.
    ("array_values_at", "stage", "ok", None, [0]),
    ("array_values_over", "stage", "fail", "hap-json-invalid", [0]),
    ("array_values_tail_over", "stage", "fail", "hap-json-invalid", [0]),
    # Type mismatches and missing required fields.
    ("type_bundle_number", "stage", "fail", "hap-metadata-invalid", [0]),
    ("type_app_array", "stage", "fail", "hap-metadata-invalid", [0]),
    ("type_app_null", "stage", "fail", "hap-metadata-invalid", [0]),
    ("type_module_string", "stage", "fail", "hap-metadata-invalid", [0]),
    ("type_module_type_bool", "stage", "fail", "hap-metadata-invalid", [0]),
    ("type_abilities_object", "stage", "fail", "hap-metadata-invalid", [0]),
    ("type_ability_item_string", "stage", "fail", "hap-metadata-invalid", [0]),
    ("type_dependencies_object", "stage", "fail", "hap-metadata-invalid", [0]),
    ("type_versioncode_string", "stage", "fail", "hap-metadata-invalid", [0]),
    ("type_versionname_object", "stage", "fail", "hap-metadata-invalid", [0]),
    ("missing_app", "stage", "fail", "hap-metadata-invalid", [0]),
    ("missing_module", "stage", "fail", "hap-metadata-invalid", [0]),
    ("missing_bundle", "stage", "fail", "hap-metadata-invalid", [0]),
    ("missing_module_name", "stage", "fail", "hap-metadata-invalid", [0]),
    ("missing_module_type", "stage", "fail", "hap-metadata-invalid", [0]),
    ("null_bundle", "stage", "fail", "hap-metadata-invalid", [0]),
    # Invalid UTF-8, BOMs and syntax errors.
    ("invalid_utf8_outside_string", "stage", "fail", "hap-json-invalid", [0, 1, 2, 7, 13]),
    ("invalid_utf8_inside_string", "stage", "fail", "hap-json-invalid", [0]),
    ("bom_utf8", "stage", "fail", "hap-json-invalid", [0]),
    ("bom_utf16le", "stage", "fail", "hap-json-invalid", [0]),
    ("bom_utf16be", "stage", "fail", "hap-json-invalid", [0]),
    ("empty_payload", "stage", "fail", "hap-json-invalid", [0]),
    ("truncated", "stage", "fail", "hap-json-invalid", [0]),
    ("trailing_garbage", "stage", "fail", "hap-json-invalid", [0]),
    # NaN/Infinity: bare tokens are not JSON numbers; strings are values and
    # then fail the bundleName whitelist.
    ("nan_bare", "stage", "fail", "hap-json-invalid", [0]),
    ("infinity_bare", "stage", "fail", "hap-json-invalid", [0]),
    ("neg_infinity_bare", "stage", "fail", "hap-json-invalid", [0]),
    ("nan_string", "stage", "fail", "hap-metadata-invalid", [0]),
    ("infinity_string", "stage", "fail", "hap-metadata-invalid", [0]),
    # Surrogates and Unicode escapes.
    ("lone_high_surrogate", "stage", "fail", "hap-json-invalid", [0]),
    ("lone_low_surrogate", "stage", "fail", "hap-json-invalid", [0]),
    ("valid_surrogate_pair_name", "stage", "fail", "hap-metadata-invalid", [0]),
    ("valid_surrogate_pair_unknown", "stage", "ok", None, [0]),
    ("nul_escape_in_bundle", "stage", "fail", "hap-metadata-invalid", [0]),
    ("line_sep_escape_in_bundle", "stage", "fail", "hap-metadata-invalid", [0, 1]),
    ("line_sep_raw_in_bundle", "stage", "fail", "hap-metadata-invalid", [0, 1]),
    ("line_sep_unknown_field", "stage", "ok", None, [0, 1]),
    # Line terminators in other name fields that reach an error detail.
    ("module_name_newline", "stage", "fail", "hap-metadata-invalid", [0]),
    ("module_name_line_sep_raw", "stage", "fail", "hap-metadata-invalid", [0]),
    ("module_main_element_newline", "stage", "fail", "hap-metadata-invalid", [0]),
    ("ability_name_newline", "stage", "fail", "hap-metadata-invalid", [0]),
    # Allowlist boundaries (P6-G device grammar: 7-128 bytes, letter first,
    # no '-'; module/ability 255; versionName 64).
    ("bundle_len_6", "stage", "fail", "hap-metadata-invalid", [0]),
    ("bundle_len_7", "stage", "ok", None, [0]),
    ("bundle_len_8", "stage", "ok", None, [0]),
    ("bundle_len_128", "stage", "ok", None, [0]),
    ("bundle_len_129", "stage", "fail", "hap-metadata-invalid", [0]),
    ("bundle_first_digit", "stage", "fail", "hap-metadata-invalid", [0]),
    ("bundle_first_underscore", "stage", "fail", "hap-metadata-invalid", [0]),
    ("bundle_first_dot", "stage", "fail", "hap-metadata-invalid", [0]),
    ("bundle_hyphen", "stage", "fail", "hap-metadata-invalid", [0]),
    ("module_len_255", "stage", "ok", None, [0]),
    ("module_len_256", "stage", "fail", "hap-metadata-invalid", [0]),
    ("ability_len_255", "stage", "ok", None, [0]),
    ("ability_len_256", "stage", "fail", "hap-metadata-invalid", [0]),
    # versionName 64/65 is enforced by the pre-write install gate, not by
    # preflight (P4-A deliberately extracts it without judging it).  The run
    # cases prove both sides through the real CLI without any write.
    ("version_len_64_run", "stage", "run", "profile", [0]),
    ("version_len_65_run", "stage", "run", "install-version-invalid", [0]),
    # versionCode numeric boundaries.
    ("versioncode_zero", "stage", "ok", None, [0]),
    ("versioncode_u32_max", "stage", "ok", None, [0]),
    ("versioncode_negative", "stage", "fail", "hap-metadata-invalid", [0]),
    ("versioncode_float", "stage", "fail", "hap-metadata-invalid", [0]),
    ("versioncode_u64_boundary", "stage", "fail", "hap-metadata-invalid", [0]),
    ("versioncode_two_pow_64", "stage", "fail", "hap-metadata-invalid", [0]),
    ("versioncode_overflow_float", "stage", "fail", "hap-metadata-invalid", [0]),
    # Cross-check detail injection (the P6-H regression).
    ("config_bundle_newline", "both", "fail", "hap-metadata-invalid", [0]),
    ("config_bundle_cr", "both", "fail", "hap-metadata-invalid", [0]),
    ("config_bundle_line_sep", "both", "fail", "hap-metadata-invalid", [0]),
    ("config_bundle_nul", "both", "fail", "hap-metadata-invalid", [0]),
]

# Commit as a second, independent table so a missing op is a startup error.
for _op, _base, _expect, _reason, _seeds in SPECS:
    if _op not in OPS:
        raise SystemExit("p6h: spec references unknown operator %r" % _op)

# Every over-limit/duplicate case pins the parser's own message substring, so a
# refusal for a different reason cannot satisfy the case.
MESSAGE_SUBSTR = {
    "deep_array_over": "nesting too deep",
    "deep_array_huge": "nesting too deep",
    "deep_object_over": "nesting too deep",
    "long_key_over": "string too long",
    "long_value_over": "string too long",
    "long_value_huge": "string too long",
    "array_values_over": "too many values",
    "array_values_tail_over": "too many values",
    "dup_bundle_same": "duplicate object key",
    "dup_bundle_diff": "duplicate object key",
    "dup_unknown_same": "duplicate object key",
    "module_name_newline": "module.name",
    "module_name_line_sep_raw": "module.name",
    "module_main_element_newline": "entry ability",
    "ability_name_newline": "module.abilities[0].name",
}

# Positional locks: op -> maximum reported "at byte N".  The offset is anchored
# to the limit itself (plus a prefix tolerance), not to the input length:
# pristine reports nearly the same offset for a 300 KiB and a 600 KiB value,
# while a check deferred until the value/input has been read reports at or near
# EOF (~600 KiB / ~916 KiB payloads here).  The real prefix (versionCode and
# separators included) puts the violation at MAX+137..MAX+141 in this shape;
# the same parser reports MAX+200 on the profile path (a 5,000,201-byte
# HAPSIM_PROFILES value), so 4096 covers every observed prefix without
# weakening the discrimination.
# Only these over-far cases carry a position assertion: the +1 cases move by
# exactly one byte when the check is deferred, so they keep guarding the
# threshold itself and cannot witness position.
POSITION_MAX_OFFSET = {
    # Over-far string value: ~262_2xx (limit + prefix).
    "long_value_huge": MAX_STRING_BYTES + 4096,
    # Over-far value count: ~524_3xx (two bytes per value up to 262_145).
    "array_values_tail_over": 2 * MAX_VALUES + 4096,
}

# Committed bad fixtures that must stay refused with their existing tokens
# (the "known bad is never OK" net; P6-D has the same shape).
KNOWN_BAD_FIXTURES = [
    ("bad-metadata-newline", "hap-metadata-invalid"),
    ("bad-metadata-space", "hap-metadata-invalid"),
    ("bad-metadata-long", "hap-metadata-invalid"),
    ("metadata-mismatch", "hap-metadata-mismatch"),
]

# Corpus: (name, fixture file, allowed metadata entries).
CORPUS = [
    ("stage", "good-stored.hap"),
    ("fa", "good-config-only.hap"),
    ("both", "good-both.hap"),
    ("versioned", "installable-v1.hap"),
]


# ---------------------------------------------------------------------------
# Oracle.
# ---------------------------------------------------------------------------


def run_cli(cli, argv):
    started = time.monotonic()
    proc = subprocess.run(
        [cli] + argv,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        timeout=SUBPROCESS_TIMEOUT,
    )
    elapsed_ms = (time.monotonic() - started) * 1000.0
    if elapsed_ms > CASE_BUDGET_MS:
        raise CaseError(
            "invocation exceeded the %d ms per-case budget (%.1f ms): %r"
            % (CASE_BUDGET_MS, elapsed_ms, argv)
        )
    return proc.returncode, proc.stdout, proc.stderr


def panic_marker(text):
    lowered = text.lower()
    for needle in ("panicked at", "rust_backtrace", "stack backtrace"):
        if needle in lowered:
            return needle
    return None


def physical_lines(text):
    # str.splitlines() splits CR, LF, VT, FF, FS, GS, RS, NEL, U+2028 and
    # U+2029.  Using it (instead of "\n") is what makes a raw line separator
    # in a detail visible as a forged line.
    return text.rstrip("\n").splitlines() if text.strip("\n") else []


def check_no_panic(name, label, rc, out, err):
    if rc not in (0, 2):
        raise CaseError("%s(%s): rc=%s is not 0/2 (panic/abort/signal)" % (name, label, rc))
    for stream, text in (("stdout", out), ("stderr", err)):
        marker = panic_marker(text)
        if marker:
            raise CaseError("%s(%s): %s contains panic marker %r" % (name, label, stream, marker))


def check_line_safety(name, label, expect_ok, out, err):
    """Refuse forged physical lines and split details.

    Preflight emits at most one HAPSIM- line (the success line) and, on
    failure, exactly one ``hapsim: ...`` stderr line.  Anything else means a
    hostile metadata value reached an output surface unsanitised.
    """
    for stream, text in (("stdout", out), ("stderr", err)):
        for line in physical_lines(text):
            if line.startswith("HAPSIM-") and not line.startswith(
                "HAPSIM-HAP-PREFLIGHT-OK "
            ):
                raise CaseError("%s(%s): %s has a forged line %r" % (name, label, stream, line))
            if line.startswith(INJECT_MARKER):
                raise CaseError("%s(%s): %s echoed the injected marker" % (name, label, stream))
    if expect_ok:
        lines = physical_lines(err)
        if lines:
            raise CaseError("%s(%s): OK case wrote to stderr: %r" % (name, label, err))
    else:
        lines = physical_lines(err)
        if len(lines) != 1:
            raise CaseError(
                "%s(%s): failure stderr is not one physical line: %r"
                % (name, label, err)
            )
        if not lines[0].startswith("hapsim: "):
            raise CaseError("%s(%s): unexpected stderr line %r" % (name, label, lines[0]))


def check_json_document(name, label, stdout):
    try:
        import json as _json

        return _json.loads(stdout)
    except ValueError:
        raise CaseError("%s(%s): --json output is not a JSON document: %r" % (name, label, stdout))


def check_hap_case(cli, name, seed, op, base, expect, expected_reason, hap_path):
    import json as _json

    rc, out, err = run_cli(cli, [hap_path])
    jrc, jout, jerr = run_cli(cli, [hap_path, "--json"])
    check_no_panic(name, "text", rc, out, err)
    check_no_panic(name, "json", jrc, jout, jerr)
    if rc != jrc:
        raise CaseError("%s: text rc=%s differs from json rc=%s" % (name, rc, jrc))

    ok = rc == 0
    check_line_safety(name, "text", ok, out, err)
    check_line_safety(name, "json", ok, jout, jerr)

    if ok:
        if expect != "ok":
            raise CaseError(
                "%s: preflight OK but the case is not allowed-OK (op=%s seed=%s)"
                % (name, op, seed)
            )
        success = [
            line for line in physical_lines(out) if line.startswith("HAPSIM-HAP-PREFLIGHT-OK ")
        ]
        if len(success) != 1 or not out.startswith("HAPSIM-HAP-PREFLIGHT-OK "):
            raise CaseError("%s: missing/duplicated preflight success line" % name)
        doc = check_json_document(name, "ok", jout)
        if doc.get("preflight") != "ok":
            raise CaseError("%s: --json OK document lacks preflight=ok" % name)
        return "ok-allowed"

    if expect == "ok":
        raise CaseError("%s: refusal but the case is allowed-OK (op=%s)" % (name, op))
    doc = check_json_document(name, "fail", jout)
    error = doc.get("error")
    if not isinstance(error, dict) or "code" not in error:
        raise CaseError("%s: --json failure has no error.code" % name)
    code = error["code"]
    if code not in KNOWN_REASONS:
        raise CaseError("%s: code %r is not a known hap-* token" % (name, code))
    if expected_reason is not None and code != expected_reason:
        raise CaseError("%s: expected %r, got %r" % (name, expected_reason, code))

    message = error.get("message")
    substr = MESSAGE_SUBSTR.get(op)
    if substr is not None:
        if not isinstance(message, str) or substr not in message:
            raise CaseError(
                "%s: expected message containing %r, got %r" % (name, substr, message)
            )
    lock = POSITION_MAX_OFFSET.get(op)
    if lock is not None:
        match = re.search(r"at byte (\d+)", message if isinstance(message, str) else "")
        if match is None:
            raise CaseError("%s: refusal message has no 'at byte N': %r" % (name, message))
        offset = int(match.group(1))
        if offset > lock:
            raise CaseError(
                "%s: reported offset %d is past the %d-byte ceiling (the bound "
                "was checked after reading more than it needs): %r"
                % (name, offset, lock, message)
            )
    return "fail"


def check_run_case(cli, name, seed, op, base, expected_code, hap_path):
    """Exercise the pre-write install gate for app.versionName.

    ``run <bundle> --hap`` preflights, then validates versionName *before* any
    profile/data-root lookup.  A 64-byte name passes that gate and stops at
    the deliberately missing profile path; a 65-byte name is refused with
    install-version-invalid.  Neither path writes anything.
    """
    import json as _json

    argv = [
        "run",
        "com.example.app",
        "--hap",
        hap_path,
        "--profile",
        "/nonexistent/p6h/profile.json",
        "--json",
    ]
    rc, out, err = run_cli(cli, argv)
    check_no_panic(name, "run-json", rc, out, err)
    lines = physical_lines(err)
    if len(lines) != 1 or not lines[0].startswith("hapsim: "):
        raise CaseError("%s: run stderr is not one typed line: %r" % (name, err))
    for line in lines:
        if line.startswith("HAPSIM-") or line.startswith(INJECT_MARKER):
            raise CaseError("%s: run stderr forged a line: %r" % (name, line))
    if rc != 2:
        raise CaseError("%s: expected exit 2 from the version gate, got %s" % (name, rc))
    doc = check_json_document(name, "run", out)
    error = doc.get("error")
    if not isinstance(error, dict):
        raise CaseError("%s: run --json failure has no error object" % name)
    code = error.get("code")
    if code != expected_code:
        raise CaseError("%s: expected code %r, got %r" % (name, expected_code, code))
    return "fail"


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", required=True, help="path to the hapsim binary")
    parser.add_argument("--fixtures", required=True, help="tests/hap directory")
    args = parser.parse_args(argv)

    cli = os.path.abspath(args.cli)
    fixtures = os.path.abspath(args.fixtures)
    if not os.access(cli, os.X_OK):
        raise SystemExit("p6h: CLI is not executable: %s" % cli)

    # Load the committed corpus and print provenance (fixture sha + metadata
    # sha).  These lines are part of the deterministic output.
    corpus = {}
    for name, fixture in CORPUS:
        path = os.path.join(fixtures, fixture)
        with open(path, "rb") as handle:
            fixture_sha = hashlib.sha256(handle.read()).hexdigest()
        entries = read_metadata_entries(path)
        corpus[name] = entries
        for entry_name in sorted(entries):
            meta_sha = hashlib.sha256(entries[entry_name]).hexdigest()
            print(
                "P6H corpus name=%s source=%s fixture_sha256=%s entry=%s entry_sha256=%s"
                % (name, fixture, fixture_sha, entry_name, meta_sha)
            )

    work = tempfile.mkdtemp(prefix="hapsim-p6h-")
    counts = {"fail": 0, "ok-allowed": 0, "baseline-ok": 0, "known-bad": 0}
    cases = 0
    try:

        def write(name, entries):
            path = os.path.join(work, name + ".hap")
            ordered = sorted(entries.items())
            # A non-metadata payload keeps the archive shaped like a real HAP.
            data = zip_hap(ordered + [("ets/modules.abc", b"P6H payload\n")])
            with open(path, "wb") as handle:
                handle.write(data)
            return path

        # Baselines: the committed good fixtures must still preflight OK.
        for name, _fixture in CORPUS:
            path = write("baseline-" + name, corpus[name])
            result = check_hap_case(
                cli, "baseline:" + name, 0, "baseline", name, "ok", None, path
            )
            cases += 1
            counts["baseline-ok" if result == "ok-allowed" else result] += 1
            print("P6H case=baseline:%s seed=0 op=baseline base=%s result=%s" % (name, name, result))

        # Known-bad committed fixtures keep their typed reason.
        for fixture, reason in KNOWN_BAD_FIXTURES:
            path = os.path.join(fixtures, fixture + ".hap")
            entries = read_metadata_entries(path)
            out_path = write("known-" + fixture, entries)
            check_hap_case(
                cli, "known:" + fixture, 0, "known-bad", fixture, "fail", reason, out_path
            )
            cases += 1
            counts["known-bad"] += 1
            print(
                "P6H case=known:%s seed=0 op=known-bad base=%s result=fail"
                % (fixture, fixture)
            )

        # Deterministic metadata mutations.
        for op, base, expect, reason, seeds in SPECS:
            for seed in seeds:
                entries = OPS[op](corpus[base], seed)
                name = "%s/%s/s%d" % (op, base, seed)
                path = write("mut-" + op + "-" + base + "-" + str(seed), entries)
                if expect == "run":
                    result = check_run_case(cli, name, seed, op, base, reason, path)
                else:
                    result = check_hap_case(
                        cli, name, seed, op, base, expect, reason, path
                    )
                cases += 1
                counts[result] += 1
                print(
                    "P6H case=%s seed=%d op=%s base=%s result=%s"
                    % (name, seed, op, base, result)
                )
    finally:
        for entry in os.listdir(work):
            try:
                os.unlink(os.path.join(work, entry))
            except OSError:
                pass
        try:
            os.rmdir(work)
        except OSError:
            pass

    print(
        "HAPSIM-P6H-CASES total=%d fail=%d allowed-ok=%d baseline-ok=%d known-bad=%d"
        % (
            cases,
            counts["fail"],
            counts["ok-allowed"],
            counts["baseline-ok"],
            counts["known-bad"],
        )
    )
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except CaseError as err:
        print("P6H FAIL: %s" % err, file=sys.stderr)
        sys.exit(1)
