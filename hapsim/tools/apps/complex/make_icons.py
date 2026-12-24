#!/usr/bin/env python3
"""Generate the deterministic placeholder icons used by the P6 complex app.

Plain RGBA PNGs written with zlib only, so the files can be regenerated
byte-for-byte without any image library. `p6_badge.png` is a solid colour so
the home page's media-image check can sample its centre pixel. Run with
`python3 -I`.
"""

from __future__ import annotations

import os
import struct
import zlib

SIZE = 216
BADGE = (30, 136, 229, 255)  # #1E88E5


def chunk(kind: bytes, payload: bytes) -> bytes:
    return (struct.pack(">I", len(payload)) + kind + payload +
            struct.pack(">I", zlib.crc32(kind + payload) & 0xFFFFFFFF))


def icon_pixel(x: int, y: int) -> tuple[int, int, int, int]:
    # Green field, darker inner square, light diagonal band: easy to spot in a
    # screenshot and trivial to reproduce.
    if 28 <= x < SIZE - 28 and 28 <= y < SIZE - 28:
        bg = (10, 107, 45, 255)
    else:
        bg = (7, 74, 31, 255)
    if abs((x - y)) < 14:
        return (242, 244, 248, 255)
    return bg


def badge_pixel(x: int, y: int) -> tuple[int, int, int, int]:
    return BADGE


def write_png(path: str, fn) -> None:
    raw = bytearray()
    for y in range(SIZE):
        raw.append(0)  # filter: none
        for x in range(SIZE):
            raw.extend(fn(x, y))
    ihdr = struct.pack(">IIBBBBB", SIZE, SIZE, 8, 6, 0, 0, 0)
    data = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) +
            chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b""))
    with open(path, "wb") as fh:
        fh.write(data)


def main() -> None:
    here = os.path.dirname(os.path.abspath(__file__))
    targets = [
        (os.path.join(here, "AppScope/resources/base/media/app_icon.png"), icon_pixel),
        (os.path.join(here, "entry/src/main/resources/base/media/app_icon.png"), icon_pixel),
        (os.path.join(here, "entry/src/main/resources/base/media/start_icon.png"), icon_pixel),
        (os.path.join(here, "entry/src/main/resources/base/media/p6_badge.png"), badge_pixel),
    ]
    for path, fn in targets:
        write_png(path, fn)
        print(path)


if __name__ == "__main__":
    main()
