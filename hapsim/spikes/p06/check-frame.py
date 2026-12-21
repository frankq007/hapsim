#!/usr/bin/env python3
"""Validate the P0.6 first-frame PNG without third-party libraries.

Checks the signature and IHDR, decodes the IDAT stream, un-filters the scan
lines, and samples the regions the probe paints:

  - app bar     (0..360 x 0..56)  accent blue
  - page        (16..344 x 380..560) background
  - action bar  (16..344 x 584..624) accent blue
  - title glyph pixels in the app bar must include near-white pixels

Usage: check-frame.py FRAME.png
Exit: 0 pass, 1 fail.
"""
import struct
import sys
import zlib

WIDTH = 360
HEIGHT = 640


def paeth(a, b, c):
    p = a + b - c
    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def load_rgba(path):
    data = open(path, "rb").read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise SystemExit("not a PNG")
    pos = 8
    width = height = depth = ctype = interlace = None
    idat = bytearray()
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos:pos + 4])
        kind = data[pos + 4:pos + 8]
        payload = data[pos + 8:pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, depth, ctype, _, _, interlace = struct.unpack(
                ">IIBBBBB", payload)
        elif kind == b"IDAT":
            idat += payload
        elif kind == b"IEND":
            break
    if (width, height, depth, ctype, interlace) != (WIDTH, HEIGHT, 8, 6, 0):
        raise SystemExit(
            "unexpected IHDR %r" % ((width, height, depth, ctype, interlace),))
    raw = zlib.decompress(bytes(idat))
    stride = WIDTH * 4
    rows = []
    prev = bytearray(stride)
    off = 0
    for _ in range(HEIGHT):
        filt = raw[off]
        line = bytearray(raw[off + 1:off + 1 + stride])
        off += 1 + stride
        if filt == 1:
            for i in range(4, stride):
                line[i] = (line[i] + line[i - 4]) & 0xFF
        elif filt == 2:
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 0xFF
        elif filt == 3:
            for i in range(stride):
                left = line[i - 4] if i >= 4 else 0
                line[i] = (line[i] + ((left + prev[i]) >> 1)) & 0xFF
        elif filt == 4:
            for i in range(stride):
                a = line[i - 4] if i >= 4 else 0
                b = prev[i]
                c = prev[i - 4] if i >= 4 else 0
                line[i] = (line[i] + paeth(a, b, c)) & 0xFF
        elif filt != 0:
            raise SystemExit("bad filter %d" % filt)
        rows.append(line)
        prev = line
    return rows


def near(pixel, rgb, tol=12):
    return all(abs(pixel[i] - rgb[i]) <= tol for i in range(3))


def overlay_blue(rows, x0, y0, x1, y1):
    hit = total = 0
    for y in range(y0, y1):
        row = rows[y]
        for x in range(x0, x1):
            p = row[x * 4:x * 4 + 3]
            total += 1
            if near(p, (10, 89, 247), 30):
                hit += 1
    return hit / total


def background(rows, x0, y0, x1, y1):
    hit = total = 0
    for y in range(y0, y1):
        row = rows[y]
        for x in range(x0, x1):
            p = row[x * 4:x * 4 + 3]
            total += 1
            if near(p, (16, 16, 20), 6):
                hit += 1
    return hit / total


def near_white(rows, x0, y0, x1, y1):
    for y in range(y0, y1):
        row = rows[y]
        for x in range(x0, x1):
            p = row[x * 4:x * 4 + 3]
            if min(p) > 220:
                return True
    return False


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: check-frame.py FRAME.png")
    rows = load_rgba(sys.argv[1])
    checks = [
        ("app bar accent", overlay_blue(rows, 0, 0, WIDTH, 56) > 0.9),
        ("page background", background(rows, 16, 400, 344, 560) > 0.95),
        ("action bar accent", overlay_blue(rows, 16, 584, 344, 624) > 0.9),
        ("title text pixels", near_white(rows, 20, 20, 120, 48)),
        ("card title text pixels", near_white(rows, 100, 130, 300, 150)),
    ]
    failed = False
    for name, ok in checks:
        print(("PASS " if ok else "FAIL ") + name)
        failed = failed or not ok
    if failed:
        return 1
    print("FIRST-FRAME-CHECK-OK %s" % sys.argv[1])
    return 0


if __name__ == "__main__":
    sys.exit(main())
