#!/usr/bin/env python3
"""P6-D deterministic HAP preflight mutation fuzzer (standard library only).

The fuzzer owns a *fixed* seed list and a *fixed* operator list.  For every
case it derives the mutated bytes from ``(base archive, operator, seed)`` and
runs the real ``hapsim`` CLI as a subprocess, so the oracle is the shipped
product, not a reimplementation.

Determinism contract:

* no ``random``, no clock, no filesystem enumeration order: the seed list and
  case order are literals below, and every mutation offset is a pure function
  of the parsed archive and the integer seed;
* mutated archives are written to a fresh ``tempfile.mkdtemp`` tree and never
  committed;
* each case prints ``P6D case=<name> seed=<n> op=<op> result=<...>`` and the
  final ``HAPSIM-P6D-CASES`` line carries only counts, so two runs of the same
  commit produce byte-identical stdout (the shell wrapper adds the timing line
  separately and that is the only field allowed to differ).

Oracle per case (asserted for text and ``--json`` forms):

* no panic/abort: subprocess rc is 0 or 2 (never 101, never a signal), and
  stderr never contains ``panicked at`` / ``RUST_BACKTRACE`` / ``stack backtrace``;
* a failure is exit 2, stderr is a single line (no attacker-controlled newline
  can add an event line), and ``--json`` carries an ``error.code`` that is one
  of the known ``hap-*`` reason tokens (and the expected one where the operator
  targets a limit we enforce ourselves);
* an unexpected success is refused: ``preflight=ok`` is only accepted for the
  cases in the explicit allowed-OK table (flipping bytes in an entry that
  preflight never reads is harmless by construction).  A non-empty EOCD
  comment is refused with ``hap-zip-comment`` (the device refuses any
  non-empty comment), and its text must never be echoed.

Not covered (documented in DESIGN): real decompression bombs (multi-tens-of-MB
zero blocks) -- they exhaust the test host; only the declared-size lie is
exercised, which never decompresses.  Signature verification and device-side
behaviour are out of scope (preflight does neither).
"""

import argparse
import json
import os
import struct
import subprocess
import sys
import tempfile

SIG_LOCAL = 0x04034B50
SIG_CENTRAL = 0x02014B50
SIG_EOCD = 0x06054B50
SIG_ZIP64_LOCATOR = 0x07064B50

# Every hap-* reason token from crates/hapsim-dscore/src/lib.rs.  A failure
# whose --json code is outside this set means the refusal was not typed.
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

INJECT_MARKER = "P6D-INJECTED-EVENT"

# Committed fixtures asserted to fail preflight, with the typed reason the
# existing tests already require.  This is the "known bad class must not be
# OK" net.
#
# Coverage split with p4.sh: of the 75 mutations below, 43 pin only a *typed*
# failure (any known hap-* code); the exact token and branch detail are pinned
# by p4.sh's per-fixture assertions.  Branch-level example: dropping the
# `name.is_empty()` arm inside validate_name (lib.rs:621) leaves this gate
# green (the empty-path-component arm at lib.rs:640 still refuses) while
# p4.sh's precise detail assertion goes red.  Removing the preflight-side
# validate_name call itself (lib.rs:223) makes this gate red at once.
#
# Mutation spot-checks: removing any *preflight-side* refusal -- the
# validate_name call (lib.rs:223) or the symlink refusal (lib.rs:231) -- makes
# this gate red.  The name/symlink re-checks inside `extract_to`
# (lib.rs:388/389) are guarded separately by the `hapsim-hap` unit tests
# `package_extraction_rechecks_unsafe_names_without_preflight` and
# `package_extraction_rechecks_symlink_entries`: deleting either call leaves
# p6d and p4 green but makes `cargo test` red.  The `copied != declared`
# guard (lib.rs:431) is the only check for a non-metadata size lie; it is
# guarded by `package_extraction_rejects_an_over_declared_size` and P4-B's
# `installable-v1-size-lie.hap` case.
KNOWN_BAD_FIXTURES = [
    ("not-zip", "hap-not-zip"),
    ("bad-metadata-newline", "hap-metadata-invalid"),
    ("bad-metadata-space", "hap-metadata-invalid"),
    ("bad-metadata-long", "hap-metadata-invalid"),
    ("missing-both", "hap-entry-missing"),
    ("metadata-mismatch", "hap-metadata-mismatch"),
    ("module-dependency", "hap-module-dependency"),
    ("shared-module", "hap-shared-module"),
    ("zip-slip", "hap-zip-unsafe"),
    ("absolute-path", "hap-zip-unsafe"),
    ("symlink", "hap-zip-unsafe"),
    ("empty-name", "hap-zip-unsafe"),
    ("nul-name", "hap-zip-unsafe"),
    ("backslash-name", "hap-zip-unsafe"),
    ("drive-name", "hap-zip-unsafe"),
    ("under-report-symlink", "hap-zip-invalid"),
    ("under-report-mismatch", "hap-zip-invalid"),
    ("under-cdsize", "hap-zip-invalid"),
    ("prefix-nonhap", "hap-entry-missing"),
    ("huge-entry", "hap-entry-too-large"),
    ("zip-bomb", "hap-entry-too-large"),
    ("total-too-large", "hap-entry-too-large"),
    ("too-many-entries", "hap-entry-too-large"),
    ("big-cd-lie", "hap-entry-too-large"),
    ("encrypted", "hap-zip-unsupported"),
]

GOOD_MODULE = (
    b'{\n'
    b'  "app": {"bundleName": "com.example.app", "versionName": "1.0.0", "versionCode": 1},\n'
    b'  "module": {"name": "entry", "type": "entry", "mainElement": "EntryAbility",\n'
    b'             "abilities": [{"name": "EntryAbility"}]}\n'
    b'}\n'
)


class CaseError(Exception):
    pass


# ---------------------------------------------------------------------------
# Minimal ZIP helpers (parse only what the mutations need).
# ---------------------------------------------------------------------------


def find_eocd(data):
    """Return the EOCD offset, using the same end-exactly rule as the crate."""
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


def parse_archive(data):
    eocd = find_eocd(data)
    if eocd is None:
        raise CaseError("seed archive has no EOCD")
    (disk, cdisk, edisk, etotal, cdsize, cdoff, comment) = struct.unpack_from(
        "<HHHHIIH", data, eocd + 4
    )
    start = cdoff
    entries = []
    pos = start
    while pos < eocd:
        if data[pos : pos + 4] != b"PK\x01\x02":
            break
        (
            name_len,
            extra_len,
            comment_len,
        ) = struct.unpack_from("<HHH", data, pos + 28)
        (usize, csize) = struct.unpack_from("<II", data, pos + 24)
        local_off = struct.unpack_from("<I", data, pos + 42)[0]
        name = bytes(data[pos + 46 : pos + 46 + name_len])
        entries.append(
            {
                "central": pos,
                "name": name,
                "name_len": name_len,
                "extra_len": extra_len,
                "comment_len": comment_len,
                "usize": usize,
                "csize": csize,
                "local": local_off,
            }
        )
        pos += 46 + name_len + extra_len + comment_len
    return {
        "eocd": eocd,
        "cdoff": cdoff,
        "cdsize": cdsize,
        "entries": entries,
    }


def metadata_entry(model):
    for entry in model["entries"]:
        if entry["name"] in (b"module.json", b"config.json"):
            return entry
    raise CaseError("seed has no metadata entry")


def non_metadata_entry(model):
    for entry in model["entries"]:
        if entry["name"] not in (b"module.json", b"config.json"):
            return entry
    raise CaseError("seed has no non-metadata entry")


def local_data_offset(data, entry):
    """Absolute offset of the entry payload, validated against the local header."""
    lp = entry["local"]
    if data[lp : lp + 4] != b"PK\x03\x04":
        raise CaseError("bad local header in seed")
    name_len, extra_len = struct.unpack_from("<HH", data, lp + 26)
    return lp + 30 + name_len + extra_len


def build_minimal():
    """A smallest legal HAP: one stored module.json, no extras/comments."""
    payload = GOOD_MODULE
    import binascii

    crc = binascii.crc32(payload) & 0xFFFFFFFF
    name = b"module.json"
    body = bytearray()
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
        len(name),
        0,
    )
    body += name + payload
    central = bytearray()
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
        len(name),
        0,
        0,
        0,
        0,
        0,
        0,
    )
    central += name
    out = body + central
    out += struct.pack(
        "<IHHHHIIH", SIG_EOCD, 0, 0, 1, 1, len(central), len(body), 0
    )
    return bytes(out)


# ---------------------------------------------------------------------------
# Mutation operators.  Each takes (bytearray, model, seed) and mutates in
# place.  The seed only ever selects a deterministic offset/mask/value.
# ---------------------------------------------------------------------------

FLIP_MASKS = [0x01, 0x80, 0xFF, 0x7F, 0x10]


def flip_at(buf, offset, seed):
    buf[offset] ^= FLIP_MASKS[seed % len(FLIP_MASKS)]


def op_flip_local_signature(buf, model, seed):
    flip_at(buf, 0 + (seed % 4), seed)


def op_flip_central_signature(buf, model, seed):
    pos = metadata_entry(model)["central"]
    flip_at(buf, pos + (seed % 4), seed)


def op_flip_eocd_signature(buf, model, seed):
    flip_at(buf, model["eocd"] + (seed % 4), seed)


def op_flip_central_crc(buf, model, seed):
    pos = metadata_entry(model)["central"]
    flip_at(buf, pos + 16 + (seed % 4), seed)


def op_flip_metadata_data(buf, model, seed):
    entry = metadata_entry(model)
    start = local_data_offset(buf, entry)
    span = max(1, entry["csize"])
    flip_at(buf, start + (seed % span), seed)


def op_multi_flip_metadata_data(buf, model, seed):
    entry = metadata_entry(model)
    start = local_data_offset(buf, entry)
    span = max(1, entry["csize"])
    for step in range(3):
        flip_at(buf, start + ((seed + step * 7) % span), seed + step)


def op_flip_other_data(buf, model, seed):
    # Benign by construction: preflight never reads a non-metadata payload.
    entry = non_metadata_entry(model)
    start = local_data_offset(buf, entry)
    span = max(1, entry["csize"])
    flip_at(buf, start + (seed % span), seed)


def op_lie_central_name_len(buf, model, seed):
    pos = metadata_entry(model)["central"]
    struct.pack_into("<H", buf, pos + 28, 900 + seed)


def op_lie_local_name_len(buf, model, seed):
    pos = metadata_entry(model)["local"]
    struct.pack_into("<H", buf, pos + 26, 900 + seed)


def op_lie_central_extra_len(buf, model, seed):
    pos = metadata_entry(model)["central"]
    struct.pack_into("<H", buf, pos + 30, 900 + seed)


def op_lie_central_comment_len(buf, model, seed):
    pos = metadata_entry(model)["central"]
    struct.pack_into("<H", buf, pos + 32, 900 + seed)


def op_lie_usize_over_cap(buf, model, seed):
    pos = metadata_entry(model)["central"]
    struct.pack_into("<I", buf, pos + 24, 2 * 1024 * 1024 + seed)


def op_lie_usize_zero(buf, model, seed):
    pos = metadata_entry(model)["central"]
    struct.pack_into("<I", buf, pos + 24, 0)


def op_lie_usize_actual_plus_one(buf, model, seed):
    entry = metadata_entry(model)
    struct.pack_into("<I", buf, entry["central"] + 24, entry["usize"] + 1 + seed)


def op_lie_csize_small(buf, model, seed):
    entry = metadata_entry(model)
    struct.pack_into("<I", buf, entry["central"] + 20, max(0, entry["csize"] - 1 - seed))


def op_lie_csize_large(buf, model, seed):
    entry = metadata_entry(model)
    struct.pack_into("<I", buf, entry["central"] + 20, entry["csize"] + 0x1000 + seed)


def op_lie_cd_offset(buf, model, seed):
    # Point the directory start at a wrong, in-file position.
    struct.pack_into("<I", buf, model["eocd"] + 16, seed % 16)


def op_lie_cd_size_over_limit(buf, model, seed):
    struct.pack_into("<I", buf, model["eocd"] + 12, 4 * 1024 * 1024 + seed)


def op_lie_entries_under(buf, model, seed):
    if len(model["entries"]) < 2:
        raise CaseError("needs two entries")
    struct.pack_into("<HH", buf, model["eocd"] + 8, 1, 1)


def op_lie_entries_over(buf, model, seed):
    if len(model["entries"]) < 2:
        raise CaseError("needs two entries")
    n = len(model["entries"]) + 1 + seed
    struct.pack_into("<HH", buf, model["eocd"] + 8, n, n)


def op_eocd_comment_len_bad(buf, model, seed):
    struct.pack_into("<H", buf, model["eocd"] + 20, 3 + seed)


def op_comment_one_byte(buf, model, seed):
    # The smallest non-empty EOCD comment: the guard is ``!= 0``, not ``> 1``.
    comment = b"X"
    struct.pack_into("<H", buf, model["eocd"] + 20, len(comment))
    buf.extend(comment)


def op_comment_benign(buf, model, seed):
    # A legal EOCD comment with no forged line.  The device refuses any
    # non-empty EOCD comment, so preflight must refuse it as hap-zip-comment.
    comment = b"benign-comment"
    struct.pack_into("<H", buf, model["eocd"] + 20, len(comment))
    buf.extend(comment)


def op_comment_inject_valid(buf, model, seed):
    # A legal EOCD comment that carries a fake event line.  The archive stays
    # structurally valid, but a non-empty comment is refused (device-aligned);
    # nothing may echo the injected text.
    comment = ("\n%s bundle=evil ability=Evil" % INJECT_MARKER).encode()
    struct.pack_into("<H", buf, model["eocd"] + 20, len(comment))
    buf.extend(comment)


def op_trailing_append(buf, model, seed):
    buf.extend(b"\x00" * (1 + seed))


def op_truncate_tail(buf, model, seed):
    del buf[len(buf) - (1 + seed) :]


def op_truncate_head(buf, model, seed):
    del buf[: 1 + seed]


def op_truncate_inside_central(buf, model, seed):
    # Cut in the middle of the central directory, keeping the EOCD intact is
    # impossible; cut the whole archive so the EOCD region is gone too.
    cut = model["cdoff"] + 2
    del buf[cut:]


def op_truncate_eocd_mid(buf, model, seed):
    del buf[len(buf) - (1 + seed % 10) :]


def op_unsafe_absolute_name(buf, model, seed):
    entry = metadata_entry(model)
    buf[entry["central"] + 46] = ord("/")
    buf[entry["local"] + 30] = ord("/")


def op_unsafe_backslash_name(buf, model, seed):
    entry = metadata_entry(model)
    buf[entry["central"] + 46] = ord("\\")
    buf[entry["local"] + 30] = ord("\\")


def op_unsafe_nul_name(buf, model, seed):
    entry = metadata_entry(model)
    buf[entry["central"] + 46] = 0
    buf[entry["local"] + 30] = 0


def op_unsafe_drive_name(buf, model, seed):
    entry = metadata_entry(model)
    name = entry["name"]
    if len(name) < 2:
        raise CaseError("name too short")
    for base in (entry["central"] + 46, entry["local"] + 30):
        buf[base] = ord("C")
        buf[base + 1] = ord(":")


def op_unsafe_dotdot_name(buf, model, seed):
    # Rewrite a non-metadata entry's name (same length) to start with a ".."
    # component: "../" plus filler.  Both the central and local copies change so
    # the crate sees a consistent name and our policy is what refuses it.
    entry = non_metadata_entry(model)
    length = entry["name_len"]
    if length < 3:
        raise CaseError("non-metadata entry name too short")
    forged = b"../" + b"a" * (length - 3)
    for base in (entry["central"] + 46, entry["local"] + 30):
        buf[base : base + length] = forged


def op_non_utf8_name_metadata(buf, model, seed):
    # The crate decodes a non-UTF-8 name lossily, so it no longer matches
    # "module.json": the metadata entry disappears and preflight fails closed
    # with hap-entry-missing.  (No panic on the invalid bytes.)
    entry = metadata_entry(model)
    buf[entry["central"] + 46] = 0xFF
    buf[entry["local"] + 30] = 0xFF


def op_control_name_metadata(buf, model, seed):
    # A raw control byte in the metadata name: same fail-closed outcome as the
    # non-UTF-8 case (the name no longer equals module.json/config.json).
    entry = metadata_entry(model)
    buf[entry["central"] + 46] = 0x01
    buf[entry["local"] + 30] = 0x01


def op_control_name_other(buf, model, seed):
    # A control byte in a non-metadata name is deliberately not a refusal:
    # entry names are only policed for path-escape classes (NUL, absolute,
    # '..', backslash, drive letter) plus the metadata names themselves.
    # Preflight never reads this entry, so the archive stays OK -- recorded as
    # an explicit allowed-OK case rather than silently ignored.
    entry = non_metadata_entry(model)
    buf[entry["central"] + 46] = 0x01
    buf[entry["local"] + 30] = 0x01


def op_symlink_flag(buf, model, seed):
    entry = metadata_entry(model)
    # Unix creator (0x03xx) + S_IFLNK in the high 16 bits of external attrs.
    struct.pack_into("<H", buf, entry["central"] + 4, 0x0314)
    struct.pack_into("<I", buf, entry["central"] + 38, 0o120777 << 16)


def op_zip64_sentinel(buf, model, seed):
    struct.pack_into("<H", buf, model["eocd"] + 10, 0xFFFF)


def op_multi_disk(buf, model, seed):
    struct.pack_into("<H", buf, model["eocd"] + 4, 1)


def op_encrypted_flag(buf, model, seed):
    entry = metadata_entry(model)
    struct.pack_into("<H", buf, entry["local"] + 6, 0x0001)
    struct.pack_into("<H", buf, entry["central"] + 8, 0x0001)


def op_unknown_method(buf, model, seed):
    entry = metadata_entry(model)
    struct.pack_into("<H", buf, entry["local"] + 8, 12)
    struct.pack_into("<H", buf, entry["central"] + 10, 12)


def op_total_sum_lie(buf, model, seed):
    entry = non_metadata_entry(model)
    struct.pack_into("<I", buf, entry["central"] + 24, 65 * 1024 * 1024)


OPS = {name[3:]: fn for name, fn in sorted(globals().items()) if name.startswith("op_")}

# (op, base seed, expectation, expected reason or None, [seeds])
# expectation: "fail" -> must be exit 2 typed; "ok" -> explicit allowed-OK.
SPECS = [
    # local header / central directory / EOCD signature flips
    ("flip_local_signature", "good-stored", "fail", None, [1, 2, 3]),
    ("flip_central_signature", "good-deflate", "fail", None, [1, 2, 3]),
    ("flip_eocd_signature", "good-deflate", "fail", "hap-not-zip", [1, 2, 3]),
    ("flip_central_crc", "good-deflate", "fail", None, [1, 2, 3, 5]),
    # data-region flips: metadata data corrupts CRC/deflate; other data is
    # never read (explicit allowed-OK)
    ("flip_metadata_data", "good-stored", "fail", None, [1, 2, 3]),
    ("flip_metadata_data", "good-deflate", "fail", None, [1, 2, 3]),
    ("multi_flip_metadata_data", "minimal", "fail", None, [1, 2]),
    ("flip_other_data", "installable-v1", "ok", None, [1, 2, 3]),
    # length-field tampering
    ("lie_central_name_len", "good-deflate", "fail", None, [1, 2]),
    ("lie_local_name_len", "good-deflate", "fail", None, [1, 2]),
    ("lie_central_extra_len", "good-deflate", "fail", None, [1, 2]),
    ("lie_central_comment_len", "good-deflate", "fail", None, [1, 2]),
    # size lies: over cap, over actual, under actual, compressed-size lies
    ("lie_usize_over_cap", "good-deflate", "fail", "hap-entry-too-large", [1, 2]),
    ("lie_usize_over_cap", "minimal", "fail", "hap-entry-too-large", [3]),
    ("lie_usize_zero", "good-deflate", "fail", None, [1]),
    ("lie_usize_actual_plus_one", "good-deflate", "fail", None, [1, 2]),
    ("lie_csize_small", "good-deflate", "fail", None, [1]),
    # A larger compressed size is only observable for a stored entry: the
    # reader consumes csize bytes and the CRC then fails.  (For deflate the
    # stream end bounds the read, so that lie is undetectable by design and
    # is not asserted.)  Base this on the stored seed.
    ("lie_csize_large", "good-stored", "fail", None, [1]),
    ("total_sum_lie", "installable-v1", "fail", "hap-entry-too-large", [1]),
    # EOCD offset/size/entries and comment
    ("lie_cd_offset", "good-deflate", "fail", None, [1, 2]),
    ("lie_cd_size_over_limit", "good-deflate", "fail", "hap-entry-too-large", [1, 2]),
    ("lie_entries_under", "good-both", "fail", "hap-zip-invalid", [1]),
    ("lie_entries_over", "good-both", "fail", "hap-zip-invalid", [1]),
    ("eocd_comment_len_bad", "good-deflate", "fail", "hap-not-zip", [1, 2]),
    ("comment_one_byte", "good-deflate", "fail", "hap-zip-comment", [1]),
    ("comment_benign", "good-deflate", "fail", "hap-zip-comment", [1]),
    ("comment_inject_valid", "good-deflate", "fail", "hap-zip-comment", [1, 2]),
    ("trailing_append", "good-deflate", "fail", "hap-not-zip", [1, 2]),
    # truncation: tail, head, mid-central, mid-EOCD
    ("truncate_tail", "good-deflate", "fail", None, [1, 2, 3]),
    ("truncate_head", "good-deflate", "fail", None, [1, 2]),
    ("truncate_inside_central", "good-both", "fail", None, [1]),
    ("truncate_eocd_mid", "good-deflate", "fail", None, [1, 2]),
    # entry names
    ("unsafe_absolute_name", "good-deflate", "fail", "hap-zip-unsafe", [1]),
    ("unsafe_backslash_name", "good-deflate", "fail", "hap-zip-unsafe", [1]),
    ("unsafe_nul_name", "good-deflate", "fail", "hap-zip-unsafe", [1]),
    ("unsafe_drive_name", "good-deflate", "fail", "hap-zip-unsafe", [1]),
    ("unsafe_dotdot_name", "installable-v1", "fail", "hap-zip-unsafe", [1]),
    # non-UTF-8 and raw control bytes in the *metadata* name remove the entry
    # and fail closed; the same byte in a non-metadata name is allowed-OK
    ("non_utf8_name_metadata", "good-deflate", "fail", None, [1]),
    ("control_name_metadata", "good-deflate", "fail", None, [1]),
    ("control_name_other", "installable-v1", "ok", None, [1]),
    # symlink flag, ZIP64/multi-disk/encryption/unknown method
    ("symlink_flag", "good-deflate", "fail", "hap-zip-unsafe", [1]),
    ("zip64_sentinel", "good-deflate", "fail", "hap-zip-unsupported", [1]),
    ("multi_disk", "good-deflate", "fail", "hap-zip-unsupported", [1]),
    ("encrypted_flag", "good-deflate", "fail", "hap-zip-unsupported", [1]),
    ("unknown_method", "good-deflate", "fail", "hap-zip-unsupported", [1]),
]

# Baselines: every seed archive (committed good fixtures + generated minimal)
# must preflight OK in both forms.
BASELINES = [
    "minimal",
    "good-deflate",
    "good-stored",
    "good-config-only",
    "good-both",
    "prefixed-good",
    "installable-v1",
]


# ---------------------------------------------------------------------------
# Oracle.
# ---------------------------------------------------------------------------


def run_cli(cli, path, extra):
    proc = subprocess.run(
        [cli, path] + extra,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        timeout=30,
    )
    return proc.returncode, proc.stdout, proc.stderr


def panic_marker(text):
    lowered = text.lower()
    for needle in ("panicked at", "rust_backtrace", "stack backtrace"):
        if needle in lowered:
            return needle
    return None


def check_single_line_stderr(name, stderr):
    body = stderr.rstrip("\n")
    if "\r" in body:
        raise CaseError("%s: stderr contains a carriage return" % name)
    if len(body.split("\n")) > 1:
        raise CaseError("%s: stderr is not a single line: %r" % (name, stderr))


def check_case(cli, name, seed, op, expect, expected_reason, hap_path):
    rc, out, err = run_cli(cli, hap_path, [])
    jrc, jout, jerr = run_cli(cli, hap_path, ["--json"])

    for label, text in (("text", err), ("json", jerr)):
        if rc not in (0, 2) or jrc not in (0, 2):
            raise CaseError(
                "%s(%s): exit rc=%s json_rc=%s is not 0/2 (panic/abort)" % (name, label, rc, jrc)
            )
        marker = panic_marker(text)
        if marker:
            raise CaseError("%s(%s): stderr contains panic marker %r" % (name, label, marker))
        marker = panic_marker(out)
        if marker:
            raise CaseError("%s(%s): stdout contains panic marker %r" % (name, label, marker))

    if rc != jrc:
        raise CaseError("%s: text rc=%s differs from json rc=%s" % (name, rc, jrc))

    combined = out + err + jout + jerr
    if INJECT_MARKER in combined:
        raise CaseError("%s: injected event text was echoed into the output" % name)

    if rc == 0:
        if expect != "ok":
            raise CaseError(
                "%s: preflight OK but this case is not in the allowed-OK table (op=%s seed=%s)"
                % (name, op, seed)
            )
        if not out.startswith("HAPSIM-HAP-PREFLIGHT-OK "):
            raise CaseError("%s: missing preflight-ok text line" % name)
        if err != "":
            raise CaseError("%s: OK case wrote to stderr: %r" % (name, err))
        try:
            doc = json.loads(jout)
        except ValueError:
            raise CaseError("%s: --json OK output is not JSON: %r" % (name, jout))
        if doc.get("preflight") != "ok":
            raise CaseError("%s: --json OK document lacks preflight=ok" % name)
        return "ok-allowed"

    # rc == 2: a typed refusal.
    if expect == "ok":
        raise CaseError("%s: refusal but the case is in the allowed-OK table" % name)
    check_single_line_stderr(name, err)
    check_single_line_stderr("%s --json" % name, jerr)
    try:
        doc = json.loads(jout)
    except ValueError:
        raise CaseError("%s: --json failure output is not JSON: %r" % (name, jout))
    error = doc.get("error")
    if not isinstance(error, dict) or "code" not in error:
        raise CaseError("%s: --json failure has no error.code" % name)
    code = error["code"]
    if code not in KNOWN_REASONS:
        raise CaseError("%s: --json code %r is not a known hap-* token" % (name, code))
    if expected_reason is not None and code != expected_reason:
        raise CaseError(
            "%s: expected reason %r, got %r" % (name, expected_reason, code)
        )
    return "fail"


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", required=True, help="path to the hapsim binary")
    parser.add_argument("--fixtures", required=True, help="tests/hap directory")
    args = parser.parse_args(argv)

    cli = os.path.abspath(args.cli)
    fixtures = os.path.abspath(args.fixtures)
    if not os.access(cli, os.X_OK):
        raise SystemExit("p6d: CLI is not executable: %s" % cli)

    work = tempfile.mkdtemp(prefix="hapsim-p6d-")
    counts = {"fail": 0, "ok-allowed": 0, "baseline-ok": 0, "known-bad": 0}
    cases = 0
    try:

        def write(name, data):
            path = os.path.join(work, name + ".hap")
            with open(path, "wb") as handle:
                handle.write(data)
            return path

        # Baselines: committed good fixtures plus the generated minimal HAP.
        for base in BASELINES:
            if base == "minimal":
                data = build_minimal()
            else:
                with open(os.path.join(fixtures, base + ".hap"), "rb") as handle:
                    data = handle.read()
            path = write("baseline-" + base, data)
            result = check_case(cli, "baseline:" + base, 0, "baseline", "ok", None, path)
            cases += 1
            counts["baseline-ok" if result == "ok-allowed" else result] += 1
            print("P6D case=baseline:%s seed=0 op=baseline base=%s result=%s" % (base, base, result))

        # Known-bad committed fixtures: the existing protections must still
        # refuse each with its documented typed reason.
        for base, reason in KNOWN_BAD_FIXTURES:
            with open(os.path.join(fixtures, base + ".hap"), "rb") as handle:
                data = handle.read()
            path = write("known-" + base, data)
            check_case(cli, "known:" + base, 0, "known-bad", "fail", reason, path)
            cases += 1
            counts["known-bad"] += 1
            print("P6D case=known:%s seed=0 op=known-bad base=%s result=fail" % (base, base))

        # Deterministic mutations: (base archive, operator, seed).
        for op, base, expect, reason, seeds in SPECS:
            if base == "minimal":
                base_data = build_minimal()
            else:
                with open(os.path.join(fixtures, base + ".hap"), "rb") as handle:
                    base_data = handle.read()
            model = parse_archive(base_data)
            for seed in seeds:
                buf = bytearray(base_data)
                OPS[op](buf, model, seed)
                name = "%s/%s/s%d" % (op, base, seed)
                path = write("mut-" + op + "-" + base + "-" + str(seed), bytes(buf))
                result = check_case(cli, name, seed, op, expect, reason, path)
                cases += 1
                counts[result] += 1
                print(
                    "P6D case=%s seed=%d op=%s base=%s result=%s"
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
        "HAPSIM-P6D-CASES total=%d fail=%d allowed-ok=%d baseline-ok=%d known-bad=%d"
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
        print("P6D FAIL: %s" % err, file=sys.stderr)
        sys.exit(1)
