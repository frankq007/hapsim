#!/usr/bin/env python3
"""P5-D: compare the image's ISystemAbilityManager proxy vtable with the
committed declaration-order baselines.

The authoritative source is ``_ZTVN4OHOS25SystemAbilityManagerProxyE`` in the
image's ``libsamgr_proxy.z.so``.  The symbol is a vtable *group* of 108 qwords
that contains two interface tables distinguished by their offset-to-top word:

  group A  offset-to-top   0     complete-object view (DynamicCache primary
                                 base first: D1/D0, OnRemoteDied, Recompute,
                                 then the 40 ISystemAbilityManager slots)
  group B  offset-to-top -112    ISystemAbilityManager subobject view, whose
                                 slots are ``_ZThn112_`` non-virtual thunks
                                 (D1/D0, AsObject, then the same 40 slots)

The interface slots are compared against two independent, committed files:

  surface/vtable_group_a.txt   order of native/shims/local_sa.cpp's LocalSAM
                               virtual declarations (complete-object view)
  surface/vtable_group_b.txt   order of if_system_ability_manager.h's virtual
                               declarations (interface-subobject view)

Both baselines are hand-transcribed from those sources (see the header of each
file); this script never parses the OHOS source tree and never generates them.

Slot offsets in the report are printed relative to the "interface base", i.e.
the first interface slot is ``+0x18`` in both groups, matching the offsets used
by the P5-C probe and by the P5-C review.  The absolute address of each slot
(relative to the vtable symbol) is printed alongside, so the actual table
layout stays visible.

Exit status: 0 when every slot matches, 1 on any mismatch, 2 on a parse or
input error.  All P5-VTABLE-* lines go to stderr: run-all.sh pipes some child
stdout through ``tail -1``, and a gate marker must survive that.
"""

import argparse
import os
import re
import struct
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
DEFAULT_A = os.path.join(HERE, "surface", "vtable_group_a.txt")
DEFAULT_B = os.path.join(HERE, "surface", "vtable_group_b.txt")

VTABLE_SYMBOL = "_ZTVN4OHOS25SystemAbilityManagerProxyE"
SHT_DYNSYM = 11
SHT_RELA = 4
SHF_EXECINSTR = 0x4
STT_FUNC = 2
STT_OBJECT = 1
R_X86_64_64 = 1
R_X86_64_GLOB_DAT = 6
R_X86_64_RELATIVE = 8

INTERFACE_OFFSET = 0x18  # first interface slot, as used by the P5-C probe
GROUP_B_OFFSET = -112    # offset-to-top of the ISystemAbilityManager subobject
# Number of leading non-interface slots in each group.  They are deliberately
# not compared: their targets are local destructor/thunk functions without
# dynamic symbol names.  Group A has one extra (DynamicCache's own virtuals).
LEADING_A = 4
LEADING_B = 3


def err(message):
    print(message, file=sys.stderr)


class Elf:
    def __init__(self, path):
        self.path = path
        with open(path, "rb") as handle:
            self.data = handle.read()
        if self.data[:4] != b"\x7fELF" or self.data[4] != 2 or self.data[5] != 1:
            raise ValueError("not a little-endian ELF64 file: " + path)
        (self.e_shoff,) = struct.unpack_from("<Q", self.data, 0x28)
        (self.e_shentsize,) = struct.unpack_from("<H", self.data, 0x3A)
        (self.e_shnum,) = struct.unpack_from("<H", self.data, 0x3C)
        (self.e_shstrndx,) = struct.unpack_from("<H", self.data, 0x3E)
        self.sections = []
        for index in range(self.e_shnum):
            base = self.e_shoff + index * self.e_shentsize
            if base + 64 > len(self.data):
                raise ValueError("truncated section header table")
            fields = struct.unpack_from("<IIQQQQIIQQ", self.data, base)
            self.sections.append(
                {
                    "name_off": fields[0],
                    "type": fields[1],
                    "flags": fields[2],
                    "addr": fields[3],
                    "offset": fields[4],
                    "size": fields[5],
                    "link": fields[6],
                    "info": fields[7],
                    "entsize": fields[9],
                }
            )
        shstr = self.sections[self.e_shstrndx]
        self.shstr = self._slice(shstr["offset"], shstr["size"])
        for section in self.sections:
            section["name"] = self._cstr(self.shstr, section["name_off"])
        self.dynsyms = []
        dynsym = self._section_by_type(SHT_DYNSYM)
        if dynsym is None:
            raise ValueError("no dynamic symbol table")
        dynstr = self.sections[dynsym["link"]]
        strings = self._slice(dynstr["offset"], dynstr["size"])
        entsize = dynsym["entsize"] or 24
        for offset in range(0, dynsym["size"], entsize):
            fields = struct.unpack_from(
                "<IBBHQQ", self._slice_raw(dynsym["offset"] + offset, 24)
            )
            self.dynsyms.append(
                {
                    "name": self._cstr(strings, fields[0]),
                    "info": fields[1],
                    "value": fields[4],
                    "size": fields[5],
                }
            )

    def _slice_raw(self, offset, size):
        return self.data[offset : offset + size]

    def _slice(self, offset, size):
        return self.data[offset : offset + size]

    @staticmethod
    def _cstr(blob, offset):
        end = blob.find(b"\0", offset)
        if end < 0:
            end = len(blob)
        return blob[offset:end].decode("utf-8", "replace")

    def _section_by_type(self, section_type):
        for section in self.sections:
            if section["type"] == section_type:
                return section
        return None

    def section_for(self, addr):
        for section in self.sections:
            if section["addr"] <= addr < section["addr"] + section["size"]:
                return section
        return None

    def qword(self, addr):
        section = self.section_for(addr)
        if section is None:
            raise ValueError("address %#x is outside every section" % addr)
        offset = section["offset"] + (addr - section["addr"])
        if offset + 8 > len(self.data):
            raise ValueError("address %#x is truncated" % addr)
        return struct.unpack_from("<Q", self.data, offset)[0]

    def relocations(self):
        relocs = {}
        for section in self.sections:
            if section["type"] != SHT_RELA:
                continue
            entsize = section["entsize"] or 24
            for offset in range(0, section["size"], entsize):
                raw = self._slice_raw(section["offset"] + offset, 24)
                if len(raw) < 24:
                    break
                r_offset, r_info, r_addend = struct.unpack("<QQq", raw)
                relocs[r_offset] = (r_info & 0xFFFFFFFF, r_info >> 32, r_addend)
        return relocs

    def is_executable(self, addr):
        section = self.section_for(addr)
        return section is not None and bool(section["flags"] & SHF_EXECINSTR)

    def symbol_name_at(self, addr):
        exact = None
        covering = None
        for sym in self.dynsyms:
            if (sym["info"] & 0xF) != STT_FUNC or sym["value"] == 0:
                continue
            if sym["value"] == addr:
                if exact is None or (sym["size"] and sym["size"] < exact["size"]):
                    exact = sym
            elif sym["size"] and sym["value"] < addr < sym["value"] + sym["size"]:
                if covering is None or sym["size"] < covering["size"]:
                    covering = sym
        sym = exact or covering
        return sym["name"] if sym else None


def demangle(names):
    if not names:
        return []
    try:
        result = subprocess.run(
            ["c++filt"],
            input="\n".join(names) + "\n",
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            check=False,
        )
    except OSError as exc:
        raise SystemExit("vtable_check: c++filt is required: %s" % exc)
    if result.returncode != 0:
        raise SystemExit("vtable_check: c++filt failed: " + result.stderr.strip())
    lines = result.stdout.splitlines()
    if len(lines) != len(names):
        raise SystemExit("vtable_check: c++filt returned the wrong line count")
    return lines


def split_params(params):
    parts = []
    depth = 0
    current = []
    angle = 0
    for char in params:
        if char in "<([{":
            angle += 1
        elif char in ">)]}":
            angle -= 1
        if char == "," and angle == 0:
            parts.append("".join(current).strip())
            current = []
            continue
        current.append(char)
    tail = "".join(current).strip()
    if tail or parts:
        parts.append(tail)
    return [part for part in parts if part]


def normalize_kind(param):
    text = param.strip()
    suffix = ""
    while text and text[-1] in "&*":
        suffix = text[-1] + suffix
        text = text[:-1].rstrip()
    tokens = [token for token in text.split() if token not in ("const", "volatile")]
    text = " ".join(tokens)
    lowered = text
    if "basic_string" in lowered or re.search(r"\b(u16string|u8string|string)\b", lowered):
        base = "string"
    elif re.search(r"\bvector\b", lowered):
        base = "vector"
    elif re.search(r"\blist\b", lowered):
        base = "list"
    elif re.search(r"\bsptr\b", lowered):
        base = "sptr"
    elif re.search(r"\bwptr\b", lowered):
        base = "wptr"
    elif lowered in ("unsigned int", "unsigned"):
        base = "uint"
    elif lowered in ("int32_t", "int", "signed int"):
        base = "int32"
    elif lowered in ("int64_t", "long", "long long", "long int"):
        base = "int64"
    elif lowered == "bool":
        base = "bool"
    elif lowered == "void":
        base = "void"
    else:
        head = lowered.split("<", 1)[0].strip()
        base = head.split("::")[-1].strip()
        if base == "SamgrUserState":
            base = "UserState"
    return base + suffix


def signature(demangled):
    text = demangled.strip()
    text = re.sub(r"^non-virtual thunk to ", "", text)
    text = re.sub(r"^virtual thunk to ", "", text)
    match = re.match(r"^(.*?)\s*\((.*)\)$", text)
    if not match:
        return text, text
    qualified, params = match.group(1), match.group(2)
    qualified = qualified.replace(" const", "").strip()
    name = qualified.split("::")[-1].strip()
    kinds = [normalize_kind(part) for part in split_params(params)]
    return name, "%s(%s)" % (name, ", ".join(kinds))


def load_baseline(path):
    entries = []
    with open(path, "r", encoding="utf-8") as handle:
        for number, line in enumerate(handle, 1):
            stripped = line.strip()
            if not stripped or stripped.startswith("#"):
                continue
            if not re.match(r"^[A-Za-z_][A-Za-z0-9_]*\(", stripped):
                raise SystemExit(
                    "vtable_check: %s:%d is not a Name(kinds,...) entry: %r"
                    % (path, number, stripped)
                )
            entries.append(stripped)
    if not entries:
        raise SystemExit("vtable_check: baseline is empty: " + path)
    return entries


def find_groups(elf, relocs, base, size):
    """Return (address_point, offset_to_top) for every vtable header found in
    [base, base+size).  A header is ``[offset_to_top][0][first slot...]`` with
    the typeinfo word left null by -fno-rtti; the following word must be code."""
    groups = []
    count = size // 8
    for index in range(0, count - 2):
        addr = base + index * 8
        if addr in relocs:
            continue
        ott = elf.qword(addr)
        if ott >= 1 << 63:
            ott -= 1 << 64
        if ott > 0:
            continue
        typeinfo_addr = addr + 8
        if typeinfo_addr in relocs or elf.qword(typeinfo_addr) != 0:
            continue
        first = addr + 16
        reloc = relocs.get(first)
        if reloc is None:
            continue
        rtype, sym_index, addend = reloc
        if rtype == R_X86_64_RELATIVE:
            target = addend
        elif rtype in (R_X86_64_64, R_X86_64_GLOB_DAT):
            target = elf.dynsyms[sym_index]["value"] + addend
        else:
            continue
        if not elf.is_executable(target):
            continue
        groups.append((first, ott))
    return groups


def extract_group(elf, relocs, base, size, address_point):
    slots = []
    addr = address_point
    end = base + size
    while addr + 8 <= end:
        reloc = relocs.get(addr)
        if reloc is None:
            break
        rtype, sym_index, addend = reloc
        if rtype == R_X86_64_64:
            name = elf.dynsyms[sym_index]["name"]
            target = elf.dynsyms[sym_index]["value"] + addend
        elif rtype == R_X86_64_RELATIVE:
            target = addend
            name = elf.symbol_name_at(target)
        elif rtype == R_X86_64_GLOB_DAT:
            target = elf.dynsyms[sym_index]["value"] + addend
            name = elf.dynsyms[sym_index]["name"]
        else:
            break
        if target == 0 or not elf.is_executable(target):
            break
        slots.append({"addr": addr, "mangled": name, "target": target})
        addr += 8
    return slots


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--so", required=True, help="path to libsamgr_proxy.z.so")
    parser.add_argument("--baseline-a", default=DEFAULT_A)
    parser.add_argument("--baseline-b", default=DEFAULT_B)
    parser.add_argument(
        "--dump",
        action="store_true",
        help="print every resolved slot and exit without comparing",
    )
    args = parser.parse_args()

    try:
        elf = Elf(args.so)
        relocs = elf.relocations()
        symbol = None
        for entry in elf.dynsyms:
            if entry["name"] == VTABLE_SYMBOL and (entry["info"] & 0xF) == STT_OBJECT:
                symbol = entry
                break
        if symbol is None:
            raise SystemExit("vtable_check: %s not found in %s" % (VTABLE_SYMBOL, args.so))
        base, size = symbol["value"], symbol["size"]
        groups = find_groups(elf, relocs, base, size)
    except (ValueError, OSError) as exc:
        err("vtable_check: " + str(exc))
        return 2

    err("P5-VTABLE-SO symbol=%s value=+0x%x size=%d" % (VTABLE_SYMBOL, base, size))
    for address, ott in groups:
        err("P5-VTABLE-GROUP candidate address_point=+0x%x offset_to_top=%d"
            % (address - base, ott))

    group_a = next(((address, ott) for address, ott in groups if ott == 0), None)
    group_b = next(
        ((address, ott) for address, ott in groups if ott == GROUP_B_OFFSET), None
    )
    if group_a is None or group_b is None:
        err("vtable_check: could not find both group headers (A ott=0, B ott=%d)"
            % GROUP_B_OFFSET)
        return 2
    if group_a[0] >= group_b[0]:
        err("vtable_check: group A does not precede group B")
        return 2

    baseline_a = load_baseline(args.baseline_a)
    baseline_b = load_baseline(args.baseline_b)

    report = {}
    for label, (address, ott), leading, baseline in (
        ("A", group_a, LEADING_A, baseline_a),
        ("B", group_b, LEADING_B, baseline_b),
    ):
        slots = extract_group(elf, relocs, base, size, address)
        if args.dump:
            err("P5-VTABLE-DUMP group=%s address_point=+0x%x offset_to_top=%d slots=%d"
                % (label, address - base, ott, len(slots)))
        if len(slots) < leading + len(baseline):
            err("vtable_check: group %s has %d function slots, need at least %d"
                % (label, len(slots), leading + len(baseline)))
            return 2
        window = slots[leading : leading + len(baseline)]
        interface_base = window[0]["addr"] - INTERFACE_OFFSET
        names = []
        for entry in window:
            mangled = entry["mangled"]
            if mangled is None:
                err("vtable_check: group %s slot +0x%x has no dynamic symbol"
                    % (label, entry["addr"] - base))
                return 2
            # _ZThn112_<encoded name>: the thunk prefix replaces the leading
            # "_Z" of the member's own mangling, so restore it before demangle.
            stripped = re.sub(r"^_ZThn\d+_", "_Z", mangled)
            names.append(stripped)
        demangled = demangle(names)
        entries = []
        for slot, raw, pretty in zip(window, names, demangled):
            name, normalized = signature(pretty)
            entries.append(
                {
                    "mangled": raw,
                    "demangled": pretty,
                    "name": name,
                    "normalized": normalized,
                    "addr": slot["addr"],
                    "rel": slot["addr"] - interface_base,
                }
            )
        if args.dump:
            for entry in entries:
                err("P5-VTABLE-DUMP group=%s rel=+0x%x sym=+0x%x normalized=%s"
                    % (label, entry["rel"], entry["addr"] - base, entry["normalized"]))
        report[label] = entries

    if args.dump:
        return 0

    failures = 0
    for label, baseline in (("A", baseline_a), ("B", baseline_b)):
        entries = report[label]
        if len(entries) != len(baseline):
            err("P5-VTABLE-LENGTH group=%s image=%d baseline=%d"
                % (label, len(entries), len(baseline)))
            failures += 1
            continue
        for index, (entry, expected) in enumerate(zip(entries, baseline)):
            mark = "OK" if entry["normalized"] == expected else "MISMATCH"
            err("P5-VTABLE-SLOT group=%s slot=%d rel=+0x%x sym=+0x%x %s expected=%s actual=%s"
                % (label, index, entry["rel"], entry["addr"] - base,
                   mark, expected, entry["normalized"]))
            if mark == "MISMATCH":
                failures += 1

    if failures:
        err("P5-VTABLE-MISMATCH failures=%d" % failures)
        return 1
    err("P5-VTABLE-MATCH-OK group=A slots=%d group=B slots=%d"
        % (len(report["A"]), len(report["B"])))
    return 0


if __name__ == "__main__":
    sys.exit(main())
