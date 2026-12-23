#!/usr/bin/env python3
"""Minimal PNG sampler used by the O4 evidence checks.

Reads 8-bit, non-interlaced PNG files (colour types 0/2/4/6) with zlib only,
so no image library has to be installed. Prints sampled colours and can assert
an expected colour with a tolerance.

Examples:
  python3 -I png_sample.py shot.png --size 1256x2760 \
      --sample swatch:628,885 --sample bg:60,1500
  python3 -I png_sample.py shot.png --size 1256x2760 \
      --rect swatch:300,800,950,980 --expect swatch=FF3366 --tolerance 0
"""

from __future__ import annotations

import argparse
import struct
import sys
import zlib


def read_png(path: str) -> tuple[int, int, int, bytes]:
    data = open(path, "rb").read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise SystemExit(f"not a PNG: {path}")
    pos = 8
    idat = bytearray()
    width = height = bitdepth = colortype = interlace = None
    while pos < len(data):
        length = struct.unpack(">I", data[pos:pos + 4])[0]
        kind = data[pos + 4:pos + 8]
        payload = data[pos + 8:pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, bitdepth, colortype, _, _, interlace = struct.unpack(">IIBBBBB", payload)
        elif kind == b"IDAT":
            idat.extend(payload)
        elif kind == b"IEND":
            break
    if width is None or height is None:
        raise SystemExit("missing IHDR")
    if bitdepth != 8 or interlace != 0:
        raise SystemExit(f"unsupported PNG: bitdepth={bitdepth} interlace={interlace}")
    channels = {0: 1, 2: 3, 4: 2, 6: 4}.get(colortype)
    if channels is None:
        raise SystemExit(f"unsupported colour type {colortype}")

    raw = zlib.decompress(bytes(idat))
    stride = width * channels
    out = bytearray(height * stride)
    prev = bytearray(stride)
    pos = 0
    for y in range(height):
        filt = raw[pos]
        pos += 1
        line = bytearray(raw[pos:pos + stride])
        pos += stride
        if filt == 1:
            for x in range(channels, stride):
                line[x] = (line[x] + line[x - channels]) & 0xFF
        elif filt == 2:
            for x in range(stride):
                line[x] = (line[x] + prev[x]) & 0xFF
        elif filt == 3:
            for x in range(stride):
                left = line[x - channels] if x >= channels else 0
                line[x] = (line[x] + ((left + prev[x]) >> 1)) & 0xFF
        elif filt == 4:
            for x in range(stride):
                a = line[x - channels] if x >= channels else 0
                b = prev[x]
                c = prev[x - channels] if x >= channels else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pred = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                line[x] = (line[x] + pred) & 0xFF
        elif filt != 0:
            raise SystemExit(f"unsupported filter {filt}")
        out[y * stride:(y + 1) * stride] = line
        prev = line
    return width, height, channels, bytes(out)


def pixel(px: bytes, width: int, channels: int, x: int, y: int) -> tuple[int, int, int]:
    off = (y * width + x) * channels
    if channels == 1:
        v = px[off]
        return (v, v, v)
    if channels == 2:
        v = px[off]
        return (v, v, v)
    return (px[off], px[off + 1], px[off + 2])


def parse_rgb(text: str) -> tuple[int, int, int]:
    t = text.strip().lstrip("#")
    if len(t) != 6:
        raise SystemExit(f"expected RRGGBB, got {text!r}")
    return (int(t[0:2], 16), int(t[2:4], 16), int(t[4:6], 16))


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("image")
    ap.add_argument("--size", help="expected WxH")
    ap.add_argument("--sample", action="append", default=[], metavar="NAME:X,Y")
    ap.add_argument("--rect", action="append", default=[], metavar="NAME:X0,Y0,X1,Y1")
    ap.add_argument("--step", type=int, default=7, help="rect sampling stride (default 7)")
    ap.add_argument("--expect", action="append", default=[], metavar="NAME=RRGGBB")
    ap.add_argument("--tolerance", type=int, default=0)
    ap.add_argument("--diff", metavar="OTHER.png", help="compare against another PNG")
    ap.add_argument("--diff-region", metavar="X0,Y0,X1,Y1",
                    help="only compare inside this region (default whole image)")
    ap.add_argument("--max-diff-pixels", type=int,
                    help="fail if more than N pixels differ (diff mode)")
    args = ap.parse_args()

    width, height, channels, px = read_png(args.image)
    print(f"image: {width}x{height} channels={channels}")
    if args.size:
        want = args.size.lower()
        if want != f"{width}x{height}":
            print(f"ERROR: size mismatch, expected {want}", file=sys.stderr)
            return 2

    seen: dict[str, tuple[int, int, int]] = {}
    for spec in args.sample:
        name, _, coords = spec.partition(":")
        x_s, _, y_s = coords.partition(",")
        x, y = int(x_s), int(y_s)
        if not (0 <= x < width and 0 <= y < height):
            print(f"ERROR: sample {name} out of bounds ({x},{y})", file=sys.stderr)
            return 2
        rgb = pixel(px, width, channels, x, y)
        seen[name] = rgb
        print(f"sample {name} ({x},{y}) = #{rgb[0]:02X}{rgb[1]:02X}{rgb[2]:02X}")

    for spec in args.rect:
        name, _, coords = spec.partition(":")
        parts = [int(v) for v in coords.split(",")]
        if len(parts) != 4:
            print(f"ERROR: bad rect {spec}", file=sys.stderr)
            return 2
        x0, y0, x1, y1 = parts
        if not (0 <= x0 < x1 <= width and 0 <= y0 < y1 <= height):
            print(f"ERROR: rect {name} out of bounds", file=sys.stderr)
            return 2
        total = [0, 0, 0]
        n = 0
        for y in range(y0, y1, args.step):
            for x in range(x0, x1, args.step):
                rgb = pixel(px, width, channels, x, y)
                for k in range(3):
                    total[k] += rgb[k]
                n += 1
        mean = tuple(round(v / n) for v in total)
        seen[name] = mean
        print(f"rect {name} mean = #{mean[0]:02X}{mean[1]:02X}{mean[2]:02X} pixels={n}")

    rc = 0
    if args.diff:
        w2, h2, c2, px2 = read_png(args.diff)
        if (w2, h2) != (width, height):
            print(f"ERROR: size mismatch with {args.diff}: {w2}x{h2}", file=sys.stderr)
            return 2
        if args.diff_region:
            x0, y0, x1, y1 = (int(v) for v in args.diff_region.split(","))
        else:
            x0, y0, x1, y1 = 0, 0, width, height
        diff = 0
        max_delta = 0
        bx0 = by0 = None
        bx1 = by1 = None
        for y in range(y0, y1):
            for x in range(x0, x1):
                a = pixel(px, width, channels, x, y)
                b = pixel(px2, w2, c2, x, y)
                delta = max(abs(a[k] - b[k]) for k in range(3))
                if delta > args.tolerance:
                    diff += 1
                    max_delta = max(max_delta, delta)
                    if bx0 is None or x < bx0:
                        bx0 = x
                    if by0 is None or y < by0:
                        by0 = y
                    if bx1 is None or x > bx1:
                        bx1 = x
                    if by1 is None or y > by1:
                        by1 = y
        print(f"diff {args.diff} region=({x0},{y0})-({x1},{y1}) pixels={diff} "
              f"maxdelta={max_delta} bbox={bx0},{by0}-{bx1},{by1}")
        if args.max_diff_pixels is not None and diff > args.max_diff_pixels:
            print(f"FAIL diff pixels {diff} > {args.max_diff_pixels}", file=sys.stderr)
            rc = 1

    for spec in args.expect:
        name, _, want_s = spec.partition("=")
        if name not in seen:
            print(f"ERROR: no sample named {name}", file=sys.stderr)
            rc = 2
            continue
        want = parse_rgb(want_s)
        got = seen[name]
        delta = max(abs(got[k] - want[k]) for k in range(3))
        ok = delta <= args.tolerance
        print(f"{'OK' if ok else 'FAIL'} {name}: got #{got[0]:02X}{got[1]:02X}{got[2]:02X} "
              f"want #{want[0]:02X}{want[1]:02X}{want[2]:02X} maxdelta={delta} tol={args.tolerance}")
        if not ok:
            rc = 1
    return rc


if __name__ == "__main__":
    raise SystemExit(main())
