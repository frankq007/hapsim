#!/usr/bin/env python3
"""Compare real-ACE frames with D1 host-engine frames, pixel by pixel.

This is a *fidelity measurement*, not an installability gate: it is not called
by run-all and its verdict is informational.  It reads two directories of
frames (PNG or PAM), pairs them in sorted filename order, decodes each frame
itself (stdlib only) and writes:

  report.json   machine-readable numbers, one object per pair
  report.md     the same numbers as a table
  diff/NNNN-*.png   one RGBA diff image per pair

Every input is untrusted: the tool refuses symlinks, non-regular files,
oversized frames (the D1 caps: 2 MiB per file, 4096 px per side, 2,097,152
pixels total; the max(w) x max(h) diff canvas is held to the same side/pixel
caps) and any PNG/PAM variant outside the documented profile.  It never
executes input content.

Metrics (both defined on the decoded RGBA8 raster):
  common  -- the intersection of the two visible rectangles, anchored at
             (0,0): min(w), min(h).  diff / (min(w) * min(h)).
  whole   -- the union canvas max(w) x max(h).  A pixel present on only one
             side counts as a difference; diff / (max(w) * max(h)).
  exact      -- any channel differs.
  significant-- max |channel delta| > --pixel-threshold (default 8).
The D1 facade and real ACE use different fonts and layout rules, so a
non-zero difference is expected even for the same page; see the P7-B notes.

Diff image colours: red = significant difference (max channel delta above the
threshold, both sides present), yellow = exact but sub-threshold difference,
orange = present on one side only, grey = equal, dark grey = outside the
common area.  Sub-threshold differences are always drawn yellow.

Usage:
  compare_frames.py --ace DIR --d1 DIR --out DIR [--json]
                    [--pixel-threshold N] [--rate-threshold PERCENT]
                    [--note TEXT]

Exit codes: 0 report written, 2 usage/input/limit failure.  A non-zero
difference is not an error.
"""

from __future__ import annotations

import argparse
import binascii
import hashlib
import json
import os
import struct
import sys
import zlib

FRAME_MAX_BYTES = 2 * 1024 * 1024
FRAME_MAX_SIDE = 4096
FRAME_MAX_PIXELS = 2_097_152
PNG_SIG = b"\x89PNG\r\n\x1a\n"

EXACT_RED = (255, 0, 0, 255)
MISSING_ORANGE = (255, 128, 0, 255)
EQUAL_GREY = (128, 128, 128, 255)
OUTSIDE_DARK = (48, 48, 48, 255)
SUBTLE_YELLOW = (255, 224, 0, 255)


class InputError(Exception):
    """Untrusted input or a limit violation; always exit 2."""


def check_side(width: int, height: int) -> None:
    if not (1 <= width <= FRAME_MAX_SIDE and 1 <= height <= FRAME_MAX_SIDE):
        raise InputError(f"frame size {width}x{height} is outside 1..={FRAME_MAX_SIDE}")
    if width * height > FRAME_MAX_PIXELS:
        raise InputError(
            f"frame {width}x{height} exceeds the {FRAME_MAX_PIXELS}-pixel cap"
        )


def read_regular_file(path: str) -> bytes:
    if os.path.islink(path):
        raise InputError(f"refusing symlink: {path}")
    try:
        st = os.lstat(path)
    except OSError as exc:
        raise InputError(f"cannot stat {path}: {exc}") from exc
    if not os.path.isfile(path) or os.path.islink(path):
        raise InputError(f"not a regular file: {path}")
    if st.st_size > FRAME_MAX_BYTES:
        raise InputError(
            f"{path}: {st.st_size} bytes exceeds the {FRAME_MAX_BYTES}-byte cap"
        )
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | getattr(os, "O_CLOEXEC", 0))
    try:
        with os.fdopen(fd, "rb", closefd=False) as fh:
            data = fh.read(FRAME_MAX_BYTES + 1)
    finally:
        os.close(fd)
    if len(data) > FRAME_MAX_BYTES:
        raise InputError(f"{path}: grew past the {FRAME_MAX_BYTES}-byte cap")
    return data


def _unfilter(raw: bytes, width: int, height: int, bpp: int) -> bytes:
    stride = width * bpp
    need = height * (stride + 1)
    if len(raw) < need:
        raise InputError(f"PNG image data is {len(raw)} bytes, need {need}")
    out = bytearray(height * stride)
    prev = bytearray(stride)
    src = 0
    dst = 0
    for _ in range(height):
        kind = raw[src]
        src += 1
        line = bytearray(raw[src : src + stride])
        src += stride
        if kind == 0:
            pass
        elif kind == 1:
            for i in range(bpp, stride):
                line[i] = (line[i] + line[i - bpp]) & 0xFF
        elif kind == 2:
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 0xFF
        elif kind == 3:
            for i in range(stride):
                left = line[i - bpp] if i >= bpp else 0
                line[i] = (line[i] + ((left + prev[i]) >> 1)) & 0xFF
        elif kind == 4:
            for i in range(stride):
                left = line[i - bpp] if i >= bpp else 0
                up = prev[i]
                upleft = prev[i - bpp] if i >= bpp else 0
                p = left + up - upleft
                pa = abs(p - left)
                pb = abs(p - up)
                pc = abs(p - upleft)
                pred = left if pa <= pb and pa <= pc else (up if pb <= pc else upleft)
                line[i] = (line[i] + pred) & 0xFF
        else:
            raise InputError(f"PNG filter type {kind} is not supported")
        out[dst : dst + stride] = line
        dst += stride
        prev = line
    return bytes(out)


def decode_png(data: bytes) -> tuple[int, int, bytes]:
    if not data.startswith(PNG_SIG):
        raise InputError("not a PNG (bad signature)")
    pos = len(PNG_SIG)
    width = height = None
    color_type = None
    idat = bytearray()
    saw_end = False
    while pos < len(data):
        if pos + 8 > len(data):
            raise InputError("truncated PNG chunk header")
        length = struct.unpack(">I", data[pos : pos + 4])[0]
        ctype = data[pos + 4 : pos + 8]
        pos += 8
        if length > FRAME_MAX_BYTES or pos + length + 4 > len(data):
            raise InputError("PNG chunk length is out of bounds")
        chunk = data[pos : pos + length]
        crc = struct.unpack(">I", data[pos + length : pos + length + 4])[0]
        if (binascii.crc32(ctype + chunk) & 0xFFFFFFFF) != crc:
            raise InputError(f"PNG chunk {ctype!r} has a bad CRC")
        pos += length + 4
        if ctype == b"IHDR":
            if length != 13:
                raise InputError("PNG IHDR is not 13 bytes")
            (width, height, depth, color_type, comp, filt, interlace) = struct.unpack(
                ">IIBBBBB", chunk
            )
            if depth != 8:
                raise InputError(f"PNG bit depth {depth} is not supported (need 8)")
            if color_type not in (2, 6):
                raise InputError(
                    f"PNG colour type {color_type} is not supported (need 2 or 6)"
                )
            if comp != 0 or filt != 0:
                raise InputError("PNG compression/filter method is not supported")
            if interlace != 0:
                raise InputError("interlaced PNG is not supported")
            check_side(width, height)
        elif ctype == b"IDAT":
            idat.extend(chunk)
        elif ctype == b"IEND":
            saw_end = True
            break
        elif ctype in (b"IHDR",):
            raise InputError("duplicate PNG IHDR")
        elif ctype and ctype[0] & 0x20 == 0 and ctype not in (
            b"PLTE",
            b"tRNS",
        ):
            raise InputError(f"unsupported critical PNG chunk {ctype!r}")
    if width is None or height is None or color_type is None:
        raise InputError("PNG has no IHDR")
    if not saw_end:
        raise InputError("PNG has no IEND")
    if not idat:
        raise InputError("PNG has no IDAT")
    bpp = 4 if color_type == 6 else 3
    stride = width * bpp
    expected = height * (stride + 1)
    # Bounded inflate: never let a compressed bomb allocate more than the
    # declared image needs (plus one byte to detect overshoot).
    try:
        inflater = zlib.decompressobj()
        raw = inflater.decompress(bytes(idat), expected + 1)
        if len(raw) > expected or inflater.unconsumed_tail:
            raise InputError("PNG IDAT expands past the declared image size")
        raw += inflater.flush()
    except zlib.error as exc:
        raise InputError(f"PNG IDAT: {exc}") from exc
    if len(raw) > expected:
        raise InputError("PNG IDAT expands past the declared image size")
    pixels = _unfilter(raw, width, height, bpp)
    if bpp == 3:
        rgba = bytearray(width * height * 4)
        rgba[0::4] = pixels[0::3]
        rgba[1::4] = pixels[1::3]
        rgba[2::4] = pixels[2::3]
        rgba[3::4] = b"\xff" * (width * height)
        return width, height, bytes(rgba)
    return width, height, pixels


def decode_pam(data: bytes) -> tuple[int, int, bytes]:
    end = data.find(b"ENDHDR")
    if not data.startswith(b"P7") or end < 0:
        raise InputError("not a PAM (missing P7/ENDHDR)")
    header = data[: end + len(b"ENDHDR")]
    body_start = end + len(b"ENDHDR")
    if data[body_start : body_start + 1] == b"\n":
        body_start += 1
    fields: dict[str, str] = {}
    for line in header.splitlines():
        line = line.strip()
        if not line or line.startswith(b"#") or line in (b"P7", b"ENDHDR"):
            continue
        parts = line.split(None, 1)
        if len(parts) != 2:
            raise InputError(f"bad PAM header line {line!r}")
        fields[parts[0].decode("ascii", "replace")] = parts[1].decode(
            "ascii", "replace"
        )
    try:
        width = int(fields["WIDTH"])
        height = int(fields["HEIGHT"])
        depth = int(fields["DEPTH"])
        maxval = int(fields["MAXVAL"])
    except (KeyError, ValueError) as exc:
        raise InputError(f"PAM header: {exc}") from exc
    if depth not in (3, 4):
        raise InputError(f"PAM depth {depth} is not supported (need 3 or 4)")
    if maxval != 255:
        raise InputError(f"PAM MAXVAL {maxval} is not supported (need 255)")
    check_side(width, height)
    need = width * height * depth
    body = data[body_start:]
    if len(body) < need:
        raise InputError(f"PAM body is {len(body)} bytes, need {need}")
    body = body[:need]
    if depth == 4:
        return width, height, body
    rgba = bytearray(width * height * 4)
    rgba[0::4] = body[0::3]
    rgba[1::4] = body[1::3]
    rgba[2::4] = body[2::3]
    rgba[3::4] = b"\xff" * (width * height)
    return width, height, bytes(rgba)


def decode_frame(path: str) -> tuple[int, int, bytes]:
    data = read_regular_file(path)
    if data.startswith(PNG_SIG):
        return decode_png(data)
    if data.startswith(b"P7"):
        return decode_pam(data)
    raise InputError(f"{path}: neither PNG nor PAM")


FRAME_EXTS = (".png", ".pam")


def list_frames(directory: str) -> list[str]:
    if os.path.islink(directory):
        raise InputError(f"refusing symlinked frame directory: {directory}")
    if not os.path.isdir(directory):
        raise InputError(f"not a directory: {directory}")
    names = []
    with os.scandir(directory) as entries:
        for entry in entries:
            if entry.is_symlink():
                raise InputError(f"refusing symlink in input: {entry.path}")
            if not entry.is_file(follow_symlinks=False):
                continue
            if entry.name.lower().endswith(FRAME_EXTS):
                names.append(entry.name)
    names.sort()
    if not names:
        raise InputError(f"no .png/.pam frames in {directory}")
    return names


def dir_label(path: str) -> str:
    """Session-local identity for a frame directory.

    The report may be committed as evidence, so it must not embed a host
    absolute path (the input directories live under a per-run work dir).  The
    leaf name (`ace`, `d1`, ...) keeps the two sides distinguishable; the
    provenance labels carry the meaning.
    """
    leaf = os.path.basename(os.path.normpath(path))
    return leaf or path


def diff_pair(
    ace_path: str, d1_path: str, pixel_threshold: int
) -> tuple[dict, bytes, int, int]:
    aw, ah, apx = decode_frame(ace_path)
    bw, bh, bpx = decode_frame(d1_path)
    cw, ch = min(aw, bw), min(ah, bh)
    ww, wh = max(aw, bw), max(ah, bh)
    # Each side passed check_side, but max(w) x max(h) can still exceed the
    # pixel cap (e.g. 4096x512 and 1x4096 -> 4096x4096).  The diff canvas is
    # bounded by the same rule before it is allocated or encoded.
    check_side(ww, wh)

    common_diff = 0
    common_sig = 0
    for y in range(ch):
        arow = y * aw * 4
        brow = y * bw * 4
        for x in range(cw):
            ao = arow + x * 4
            bo = brow + x * 4
            delta = max(
                abs(apx[ao] - bpx[bo]),
                abs(apx[ao + 1] - bpx[bo + 1]),
                abs(apx[ao + 2] - bpx[bo + 2]),
                abs(apx[ao + 3] - bpx[bo + 3]),
            )
            if delta:
                common_diff += 1
                if delta > pixel_threshold:
                    common_sig += 1

    only_a = aw * ah - cw * ch
    only_b = bw * bh - cw * ch
    whole_diff = common_diff + only_a + only_b

    canvas = bytearray(bytes(OUTSIDE_DARK) * (ww * wh))
    for y in range(wh):
        for x in range(ww):
            at = (y * ww + x) * 4
            in_a = x < aw and y < ah
            in_b = x < bw and y < bh
            if not (in_a and in_b):
                canvas[at : at + 4] = MISSING_ORANGE if (in_a or in_b) else OUTSIDE_DARK
                continue
            ao = (y * aw + x) * 4
            bo = (y * bw + x) * 4
            delta = max(
                abs(apx[ao] - bpx[bo]),
                abs(apx[ao + 1] - bpx[bo + 1]),
                abs(apx[ao + 2] - bpx[bo + 2]),
                abs(apx[ao + 3] - bpx[bo + 3]),
            )
            if delta == 0:
                canvas[at : at + 4] = EQUAL_GREY
            elif delta > pixel_threshold:
                canvas[at : at + 4] = EXACT_RED
            else:
                canvas[at : at + 4] = SUBTLE_YELLOW

    entry = {
        "ace": {
            "name": os.path.basename(ace_path),
            "w": aw,
            "h": ah,
            "sha256": hashlib.sha256(read_regular_file(ace_path)).hexdigest(),
        },
        "d1": {
            "name": os.path.basename(d1_path),
            "w": bw,
            "h": bh,
            "sha256": hashlib.sha256(read_regular_file(d1_path)).hexdigest(),
        },
        "common": {
            "w": cw,
            "h": ch,
            "diffPixels": common_diff,
            "rate": common_diff / (cw * ch),
            "significantPixels": common_sig,
            "significantRate": common_sig / (cw * ch),
        },
        "whole": {
            "w": ww,
            "h": wh,
            "diffPixels": whole_diff,
            "rate": whole_diff / (ww * wh),
            "onlyAcePixels": only_a,
            "onlyD1Pixels": only_b,
        },
    }
    return entry, bytes(canvas), ww, wh


def encode_diff_png(width: int, height: int, rgba: bytes) -> bytes:
    """Deterministic PNG: 8-bit RGBA, filter 0, stored deflate."""
    stride = width * 4
    raw = bytearray()
    for y in range(height):
        raw.append(0)
        raw.extend(rgba[y * stride : (y + 1) * stride])

    def chunk(ctype: bytes, body: bytes) -> bytes:
        return (
            struct.pack(">I", len(body))
            + ctype
            + body
            + struct.pack(">I", binascii.crc32(ctype + body) & 0xFFFFFFFF)
        )

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    # Stored deflate blocks (max 65535 bytes each).
    deflate = bytearray(b"\x78\x01")
    pos = 0
    while pos < len(raw):
        block = raw[pos : pos + 65535]
        pos += len(block)
        final = 1 if pos >= len(raw) else 0
        deflate.append(final)
        deflate.extend(struct.pack("<HH", len(block), 0xFFFF ^ len(block)))
        deflate.extend(block)
    deflate.extend(struct.pack(">I", zlib.adler32(raw) & 0xFFFFFFFF))
    return (
        PNG_SIG
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", bytes(deflate))
        + chunk(b"IEND", b"")
    )


def write_file(path: str, data: bytes) -> None:
    flags = os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW
    fd = os.open(path, flags, 0o600)
    try:
        with os.fdopen(fd, "wb", closefd=False) as fh:
            fh.write(data)
    finally:
        os.close(fd)


def prepare_out(out: str) -> None:
    if os.path.islink(out):
        raise InputError(f"refusing symlinked output directory: {out}")
    if os.path.exists(out) and not os.path.isdir(out):
        raise InputError(f"output exists and is not a directory: {out}")
    os.makedirs(out, mode=0o700, exist_ok=True)
    diff_dir = os.path.join(out, "diff")
    if os.path.islink(diff_dir):
        raise InputError(f"refusing symlinked diff directory: {diff_dir}")
    os.makedirs(diff_dir, mode=0o700, exist_ok=True)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(
        description="Compare real-ACE and D1 frames (fidelity measurement, not a gate)."
    )
    parser.add_argument("--ace", required=True, help="directory of real-ACE frames")
    parser.add_argument("--d1", required=True, help="directory of D1 engine frames")
    parser.add_argument("--out", required=True, help="report/diff output directory")
    parser.add_argument("--json", action="store_true", help="also print report.json")
    parser.add_argument(
        "--pixel-threshold",
        type=int,
        default=8,
        metavar="N",
        help="max channel delta counted as significant (default 8)",
    )
    parser.add_argument(
        "--rate-threshold",
        type=float,
        default=1.0,
        metavar="PERCENT",
        help="whole-image significant-rate label threshold (default 1.0)",
    )
    parser.add_argument("--note", default="", help="free-form provenance note")
    parser.add_argument(
        "--ace-label",
        default="",
        help="provenance label recorded instead of the ACE directory path",
    )
    parser.add_argument(
        "--d1-label",
        default="",
        help="provenance label recorded instead of the D1 directory path",
    )
    args = parser.parse_args(argv)

    if args.pixel_threshold < 0 or args.pixel_threshold > 255:
        print("compare_frames: --pixel-threshold must be 0..255", file=sys.stderr)
        return 2
    if args.rate_threshold < 0 or args.rate_threshold > 100:
        print("compare_frames: --rate-threshold must be 0..100", file=sys.stderr)
        return 2

    try:
        ace_names = list_frames(args.ace)
        d1_names = list_frames(args.d1)
        if len(ace_names) != len(d1_names):
            raise InputError(
                f"frame counts differ: ace {len(ace_names)}, d1 {len(d1_names)}"
            )
        prepare_out(args.out)
        pairs = []
        for index, (ace_name, d1_name) in enumerate(zip(ace_names, d1_names), 1):
            entry, canvas, ww, wh = diff_pair(
                os.path.join(args.ace, ace_name),
                os.path.join(args.d1, d1_name),
                args.pixel_threshold,
            )
            stem = os.path.splitext(ace_name)[0]
            diff_name = f"{index:04}-{stem}.png"
            write_file(
                os.path.join(args.out, "diff", diff_name),
                encode_diff_png(ww, wh, canvas),
            )
            entry["diffImage"] = f"diff/{diff_name}"
            entry["significant"] = (
                entry["whole"]["rate"] * 100.0 >= args.rate_threshold
            )
            pairs.append(entry)
        report = {
            "schemaVersion": 1,
            "kind": "hapsim-o5-frame-compare",
            "note": args.note,
            "aceDir": dir_label(args.ace),
            "d1Dir": dir_label(args.d1),
            "aceLabel": args.ace_label or dir_label(args.ace),
            "d1Label": args.d1_label or dir_label(args.d1),
            "pixelThreshold": args.pixel_threshold,
            "rateThresholdPercent": args.rate_threshold,
            "frames": pairs,
        }
        report_json = json.dumps(report, indent=2, sort_keys=True) + "\n"
        write_file(os.path.join(args.out, "report.json"), report_json.encode())

        lines = [
            "# ACE vs D1 frame comparison",
            "",
            f"- ACE: `{args.ace_label or dir_label(args.ace)}`",
            f"- D1: `{args.d1_label or dir_label(args.d1)}`",
            f"- pixel threshold: {args.pixel_threshold}; "
            f"whole-rate label threshold: {args.rate_threshold}%",
        ]
        if args.note:
            lines.append(f"- note: {args.note}")
        lines += [
            "",
            "| # | ACE | D1 | size | common diff | common sig | whole diff | whole sig |",
            "|---|---|---|---|---|---|---|---|",
        ]
        for index, entry in enumerate(pairs, 1):
            lines.append(
                "| {i} | {an} {aw}x{ah} | {dn} {dw}x{dh} | common {cw}x{ch} | "
                "{cd} ({cr:.2%}) | {cs} ({csr:.2%}) | {wd} ({wr:.2%}) | "
                "{ws} |".format(
                    i=index,
                    an=entry["ace"]["name"],
                    aw=entry["ace"]["w"],
                    ah=entry["ace"]["h"],
                    dn=entry["d1"]["name"],
                    dw=entry["d1"]["w"],
                    dh=entry["d1"]["h"],
                    cw=entry["common"]["w"],
                    ch=entry["common"]["h"],
                    cd=entry["common"]["diffPixels"],
                    cr=entry["common"]["rate"],
                    cs=entry["common"]["significantPixels"],
                    csr=entry["common"]["significantRate"],
                    wd=entry["whole"]["diffPixels"],
                    wr=entry["whole"]["rate"],
                    ws="yes" if entry["significant"] else "no",
                )
            )
        lines += [
            "",
            "Rates are pixel shares: common = diff / (min(w)*min(h)); "
            "whole = (diff in the common area + pixels present on one side only) "
            "/ (max(w)*max(h)).  Sig counts pixels whose max channel delta "
            f"exceeds {args.pixel_threshold}.  This is not a gate.",
            "",
        ]
        write_file(os.path.join(args.out, "report.md"), "\n".join(lines).encode())
    except InputError as exc:
        print(f"compare_frames: {exc}", file=sys.stderr)
        return 2
    except OSError as exc:
        print(f"compare_frames: {exc}", file=sys.stderr)
        return 2

    if args.json:
        sys.stdout.write(report_json)
    print(
        f"compare_frames: {len(pairs)} pair(s) -> {args.out}",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
