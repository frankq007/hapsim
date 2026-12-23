#!/usr/bin/env python3
"""P5-D2 local Window vtable baseline and image-drift lock.

The authoritative local object is ``native/shims/out/<arch>/local_window.o``
(a relocatable ELF emitted by native/wm/build.sh).  Its
``_ZTVN4OHOS5Rosen17HapsimLocalWindowE`` symbol covers the whole vtable:

  * entries 0..2        vbase_offset / offset_to_top / RTTI header
  * entries 3..488      the Window virtual slots (primary table)
  * entries 489..505    the virtual-base RefBase sub-vtable

Clang's -fdump-vtable-layouts reports 506 entries for exactly this class.  The
published "local Window base 503 slots" number in spikes/p5d/README.md §10 is
``506 - 3`` (all function entries after the primary header).  This script
therefore checks the total entry count and the labels of the few slots that
matter; it does not pretend every entry is a distinct named method.

The image libwm is not in the main sysroot, so the image side is a committed
baseline measured during the P5-D2 evaluation (spikes/p5d/README.md §10.2).
The gate needs no P0.6 closure: the baseline file is the regression lock, and
--image-so is an optional extra check for a machine that already has a copy.

Exit status: 0 on success, 1 on any mismatch, 2 on a parse/input error.
All P5-WM-VTABLE-* lines go to stderr: run-all.sh pipes child stdout through
``tail -1``.
"""

import argparse
import os
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "shims"))

import vtable_check as vc  # noqa: E402  (shared ELF/demangle helpers)

VTABLE_SYMBOL = "_ZTVN4OHOS5Rosen17HapsimLocalWindowE"
R_X86_64_64 = 1
STT_OBJECT = 1
STT_FUNC = 2
STT_SECTION = 3
SHT_RELA = 4

# Function slot index = dump entry index - 3 (the primary header).
EXPECTED_SLOTS = {
    0: "GetSurfaceNode() const",
    54: "Destroy(unsigned int)",
    57: "Show(unsigned int, bool, bool)",
    88: "Window::SetPrivacyMode(bool)",  # source index; image index is 108
    162: "Window::SetUIContentByName(",
}
EXPECTED_ENTRIES = 506
EXPECTED_FUNCTION_ENTRIES = 503  # entries - 3

DEFAULT_BASELINE = os.path.join(HERE, "surface", "vtable_image_baseline.txt")


def err(message):
    print(message, file=sys.stderr)


def load_baseline(path):
    values = {}
    with open(path, "r", encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            key, _, value = line.partition("=")
            values[key.strip()] = value.strip()
    return values


def require(baseline, key, want):
    got = baseline.get(key)
    if got != want:
        raise ValueError("baseline %s=%r, want %r" % (key, got, want))


def vtable_entries(path):
    """Return the entry names of the local Window vtable, header included."""
    elf = vc.Elf(path)
    if not elf.symtab:
        raise ValueError("no static symbol table in " + path)
    symbol = next(
        (
            item
            for item in elf.symtab
            if item["name"] == VTABLE_SYMBOL and (item["info"] & 0xF) == STT_OBJECT
        ),
        None,
    )
    if symbol is None:
        raise ValueError("%s not found in %s" % (VTABLE_SYMBOL, path))
    if symbol["shndx"] >= len(elf.sections):
        raise ValueError("%s has no defining section" % VTABLE_SYMBOL)
    rela = next(
        (
            section
            for section in elf.sections
            if section["type"] == SHT_RELA and section["info"] == symbol["shndx"]
        ),
        None,
    )
    if rela is None:
        raise ValueError("no relocation section for " + VTABLE_SYMBOL)
    reloc_symbols = elf._parse_symbols(elf.sections[rela["link"]])
    relocs = {}
    entsize = rela["entsize"] or 24
    for offset in range(0, rela["size"], entsize):
        r_offset, r_info, addend = struct.unpack(
            "<QQq", elf._slice_raw(rela["offset"] + offset, 24)
        )
        relocs[r_offset] = (r_info & 0xFFFFFFFF, r_info >> 32, addend)

    entries = []
    for index in range(symbol["size"] // 8):
        # The symbol can share a COMDAT section with another vtable, so its
        # section-relative offset is not necessarily zero.
        reloc = relocs.get(symbol["value"] + index * 8)
        if reloc is None:
            entries.append(None)
            continue
        rtype, sym_index, addend = reloc
        if rtype != R_X86_64_64:
            raise ValueError("entry %d uses relocation type %d" % (index, rtype))
        target = reloc_symbols[sym_index]
        if (target["info"] & 0xF) == STT_SECTION:
            mangled = None
            for candidate in elf.symtab:
                if (candidate["info"] & 0xF) != STT_FUNC:
                    continue
                if candidate["shndx"] != target["shndx"]:
                    continue
                if candidate["value"] != addend:
                    continue
                mangled = candidate["name"]
                break
            if mangled is None:
                raise ValueError(
                    "entry %d has no function symbol at +0x%x" % (index, addend)
                )
        else:
            mangled = target["name"]
        if not mangled:
            raise ValueError("entry %d resolves to an unnamed symbol" % index)
        entries.append(mangled)
    return entries


def check_local(obj):
    entries = vtable_entries(obj)
    demangled = vc.demangle([entry or "" for entry in entries])
    if len(entries) != EXPECTED_ENTRIES:
        raise ValueError(
            "%s has %d entries, want %d" % (VTABLE_SYMBOL, len(entries), EXPECTED_ENTRIES)
        )
    function_entries = len(entries) - 3
    if function_entries != EXPECTED_FUNCTION_ENTRIES:
        raise ValueError(
            "function entries %d, want %d" % (function_entries, EXPECTED_FUNCTION_ENTRIES)
        )
    for index, needle in sorted(EXPECTED_SLOTS.items()):
        entry = index + 3
        text = demangled[entry] if entry < len(demangled) else ""
        if needle not in text:
            raise ValueError(
                "slot %d is %r, want a name containing %r" % (index, text, needle)
            )
        err("P5-WM-VTABLE-SLOT slot=%d name=%s" % (index, text.split("(")[0].strip()))
    err(
        "P5-WM-VTABLE-LOCAL-OK entries=%d function_entries=%d slot=54:Destroy"
        " slot=57:Show slot=88:SetPrivacyMode slot=162:SetUIContentByName"
        % (len(entries), function_entries)
    )
    return entries


def check_image_baseline(baseline, image_so):
    require(baseline, "image_version", "7.0.0.130")
    require(baseline, "image_api", "26")
    require(baseline, "source_version", "7.0.0.21")
    require(baseline, "image_window_scene_session_impl_main_group_slots", "692")
    require(baseline, "image_set_privary_mode_slot", "108")
    require(baseline, "source_set_privary_mode_slot", "88")
    require(baseline, "local_vtable_entries", "506")
    require(baseline, "local_function_entries", "503")

    image_slots = int(baseline["image_window_scene_session_impl_main_group_slots"])
    source_slot = int(baseline["source_set_privary_mode_slot"])
    image_slot = int(baseline["image_set_privary_mode_slot"])
    if image_slots <= int(baseline["local_function_entries"]):
        raise ValueError(
            "image main group %d must exceed the local base %s"
            % (image_slots, baseline["local_function_entries"])
        )
    if image_slot == source_slot:
        raise ValueError(
            "the image and source SetPrivacyMode slots are both %d; the"
            " recorded ABI drift disappeared, re-evaluate before trusting it" % image_slot
        )
    err(
        "P5-WM-VTABLE-IMAGE-BASELINE-OK image=%s image_slots=%d"
        " source_slots=%s image_SetPrivacyMode=%d source_SetPrivacyMode=%d"
        % (
            baseline["image_version"],
            image_slots,
            baseline["local_function_entries"],
            image_slot,
            source_slot,
        )
    )
    err(
        "P5-WM-VTABLE-ABI-DRIFT image_SetPrivacyMode_slot=%d"
        " source_SetPrivacyMode_slot=%d delta=%d"
        " consequence=no-image-prebuilt-ACE-compatibility"
        % (image_slot, source_slot, image_slot - source_slot)
    )

    if not image_so:
        err("P5-WM-VTABLE-IMAGE-SKIP reason=no-image-so (main-sysroot gate)")
        return
    if not os.path.isfile(image_so):
        raise ValueError("image libwm not found: " + image_so)
    # Optional live check: count the main group of WindowSceneSessionImpl.
    elf = vc.Elf(image_so)
    relocs = elf.relocations()
    symbol = None
    for item in elf.dynsyms:
        if (
            item["name"] == "_ZTVN4OHOS5Rosen22WindowSceneSessionImplE"
            and (item["info"] & 0xF) == STT_OBJECT
        ):
            symbol = item
            break
    if symbol is None:
        raise ValueError("WindowSceneSessionImpl vtable not found in " + image_so)
    base, size = symbol["value"], symbol["size"]
    groups = vc.find_groups(elf, relocs, base, size)
    if not groups:
        raise ValueError("no vtable group found in WindowSceneSessionImpl")
    address, ott = groups[0]
    slots = vc.extract_group(elf, relocs, base, size, address)
    if len(slots) != image_slots:
        raise ValueError(
            "image main group has %d slots, baseline says %d" % (len(slots), image_slots)
        )
    names = vc.demangle([slot["mangled"] or "" for slot in slots])
    live_slot = next(
        (index for index, text in enumerate(names) if "SetPrivacyMode" in text), None
    )
    if live_slot != image_slot:
        raise ValueError(
            "image SetPrivacyMode slot is %s, baseline says %d"
            % ("missing" if live_slot is None else live_slot, image_slot)
        )
    err("P5-WM-VTABLE-IMAGE-OK slots=%d ott=%d SetPrivacyMode=%d"
        % (len(slots), ott, live_slot))


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--obj", default=None, help="local_window.o from build.sh")
    parser.add_argument("--so", default=None, help="alias for --obj (relocatable ELF)")
    parser.add_argument("--baseline", default=DEFAULT_BASELINE)
    parser.add_argument(
        "--image-so",
        default=os.environ.get("HAPSIM_WM_IMAGE_LIBWM", ""),
        help="optional real libwm.z.so; the main-sysroot gate never needs it",
    )
    args = parser.parse_args()
    obj = args.obj or args.so
    if not obj:
        err("vtable_check: --obj is required")
        return 2
    try:
        baseline = load_baseline(args.baseline)
        check_local(obj)
        check_image_baseline(baseline, args.image_so)
    except (OSError, ValueError) as exc:
        err("P5-WM-VTABLE-FAIL %s" % exc)
        return 1
    print("HAPSIM-WM-VTABLE-OK local_function_entries=503 image_slots=692"
          " SetPrivacyMode image=108 source=88")
    return 0


if __name__ == "__main__":
    sys.exit(main())
