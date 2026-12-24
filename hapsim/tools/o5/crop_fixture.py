#!/usr/bin/env python3
"""Build the committed P7-A fixture by cropping a real O5 recording.

The real recording (`hap record` on the phone7 emulator) keeps the full app
window: 418x920 normalized pixels, ~1.5 MiB per frame under the D1 stored-
deflate profile.  Two such frames alone exceed the design's <1 MiB fixture
budget, so DESIGN §P7-A §8.5 says to crop the recording to the evidence
region.  This tool crops both frames to a fixed rectangle that contains the
`P6-COUNT` line and the `TAP` button (the only pixels that change between the
two steps), rewrites the manifest's frame sha/size/crop, and regenerates
SHA256SUMS.  Canonical UITree, input/events.json and finalState canonical sha
come from the same real recording unchanged.

The committed fixture is real ACE output from `com.hapsim.p6complex`; it is
not synthetic.  Full-window frames stay out of git (evidence-o5/repro.sh can
regenerate and replay them).

Usage:
  python3 -I tools/o5/crop_fixture.py --recording /tmp/o5/run3 \
      --out tests/fixtures/o5 --crop 0,320,300,440 [--force]
"""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import struct
import sys
import zlib
from pathlib import Path

PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
FIXTURE_MAX_BYTES = 1024 * 1024
DEFAULT_CROP = (0, 320, 300, 440)


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def chunk(kind: bytes, data: bytes) -> bytes:
    return (
        struct.pack(">I", len(data))
        + kind
        + data
        + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    )


def encode_d1_png(width: int, height: int, rgba: bytes) -> bytes:
    """The D1 frame-sink profile: RGBA8, filter=None, stored deflate, 78 01."""
    row = width * 4
    raw = b"".join(
        b"\x00" + rgba[y * row : (y + 1) * row] for y in range(height)
    )
    idat = bytearray(b"\x78\x01")
    pos = 0
    while pos < len(raw):
        n = min(65535, len(raw) - pos)
        final = 1 if pos + n == len(raw) else 0
        idat.append(final)
        idat += struct.pack("<H", n)
        idat += struct.pack("<H", (~n) & 0xFFFF)
        idat += raw[pos : pos + n]
        pos += n
    idat += struct.pack(">I", zlib.adler32(raw) & 0xFFFFFFFF)
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return (
        PNG_SIGNATURE
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", bytes(idat))
        + chunk(b"IEND", b"")
    )


def decode_d1_png(data: bytes) -> tuple[int, int, bytes]:
    if not data.startswith(PNG_SIGNATURE):
        raise SystemExit("fixture source frame is not a PNG")
    at = 8
    width = height = 0
    idat = b""
    while at < len(data):
        (length,) = struct.unpack(">I", data[at : at + 4])
        kind = data[at + 4 : at + 8]
        payload = data[at + 8 : at + 8 + length]
        if kind == b"IHDR":
            width, height = struct.unpack(">II", payload[:8])
            if payload[8:] != bytes((8, 6, 0, 0, 0)):
                raise SystemExit("fixture source is not the D1 RGBA8 profile")
        elif kind == b"IDAT":
            idat += payload
        at += 12 + length
    raw = zlib.decompress(idat)
    row = width * 4
    if len(raw) != height * (row + 1):
        raise SystemExit("fixture source IDAT length does not match its header")
    rgba = bytearray()
    for y in range(height):
        start = y * (row + 1)
        if raw[start] != 0:
            raise SystemExit("fixture source row filter is not None")
        rgba += raw[start + 1 : start + row + 1]
    return width, height, bytes(rgba)


def diff_bbox(a: bytes, b: bytes, width: int, height: int) -> tuple[int, int, int, int] | None:
    min_x, min_y, max_x, max_y = width, height, -1, -1
    for y in range(height):
        for x in range(width):
            off = (y * width + x) * 4
            if a[off : off + 4] != b[off : off + 4]:
                min_x = min(min_x, x)
                max_x = max(max_x, x)
                min_y = min(min_y, y)
                max_y = max(max_y, y)
    if max_x < 0:
        return None
    return (min_x, min_y, max_x, max_y)


def device_crop(rect: tuple[int, int, int, int], frame_w: int, frame_h: int, device: list[int]) -> list[int]:
    x0, y0, x1, y1 = rect
    dev_w, dev_h = device
    return [
        round(x0 * dev_w / frame_w),
        round(y0 * dev_h / frame_h),
        round(x1 * dev_w / frame_w),
        round(y1 * dev_h / frame_h),
    ]


def build(recording: Path, out: Path, rect: tuple[int, int, int, int], force: bool) -> None:
    manifest_path = recording / "manifest.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    steps = manifest["steps"]
    if not steps:
        raise SystemExit("recording has no steps")
    if out.exists():
        if not force:
            raise SystemExit(f"{out} exists (use --force to rebuild it)")
        shutil.rmtree(out)
    for directory in ("frames", "uitree", "input"):
        (out / directory).mkdir(parents=True, exist_ok=True)

    x0, y0, x1, y1 = rect
    width = height = 0
    cropped: list[bytes] = []
    source_pixels: list[bytes] = []
    for step in steps:
        source = (recording / step["frame"]["path"]).read_bytes()
        sw, sh, rgba = decode_d1_png(source)
        if width and (sw, sh) != (width, height):
            raise SystemExit("recording frames changed size between steps")
        width, height = sw, sh
        if not (0 <= x0 < x1 <= width and 0 <= y0 < y1 <= height):
            raise SystemExit(f"crop {list(rect)} is outside {width}x{height}")
        source_pixels.append(rgba)
        row = width * 4
        crop_w, crop_h = x1 - x0, y1 - y0
        pixels = bytearray()
        for y in range(y0, y1):
            start = y * row + x0 * 4
            pixels += rgba[start : start + crop_w * 4]
        png = encode_d1_png(crop_w, crop_h, bytes(pixels))
        (out / step["frame"]["path"]).write_bytes(png)
        cropped.append(png)
        step["frame"]["sha256"] = sha256(png)
        step["frame"]["w"] = crop_w
        step["frame"]["h"] = crop_h
        step["frame"]["crop"] = device_crop(rect, width, height, manifest["deviceSize"])
        step["frame"]["maskRects"] = []  # the status bar is above the crop
        step.pop("log", None)  # logs stay evidence-only and are not copied

    bbox = diff_bbox(source_pixels[0], source_pixels[-1], width, height)
    if bbox is None:
        raise SystemExit("the two recorded frames do not differ")
    if not (x0 <= bbox[0] and bbox[2] < x1 and y0 <= bbox[1] and bbox[3] < y1):
        raise SystemExit(
            f"changed pixels {list(bbox)} are not fully inside the crop {list(rect)}"
        )

    for step in steps:
        for key in ("raw", "canon"):
            rel = step["uitree"][key]
            shutil.copyfile(recording / rel, out / rel)
        if "rawSha256" in step["uitree"]:
            raise SystemExit("real recording unexpectedly carries rawSha256")
    inputs = manifest["inputs"]["path"]
    shutil.copyfile(recording / inputs, out / inputs)
    if sha256((out / inputs).read_bytes()) != manifest["inputs"]["sha256"]:
        raise SystemExit("input/events.json changed while copying")

    manifest["maskRects"] = []
    manifest["finalState"]["frameSha256"] = steps[-1]["frame"]["sha256"]
    manifest_bytes = (
        json.dumps(manifest, sort_keys=True, indent=2, ensure_ascii=False) + "\n"
    ).encode()
    (out / "manifest.json").write_bytes(manifest_bytes)

    sums = []
    for path in sorted(out.rglob("*")):
        if path.is_file() and path.name != "SHA256SUMS":
            rel = path.relative_to(out).as_posix()
            sums.append((rel, sha256(path.read_bytes())))
    (out / "SHA256SUMS").write_text(
        "".join(f"{digest}  {rel}\n" for rel, digest in sums), encoding="utf-8"
    )

    total = sum(p.stat().st_size for p in out.rglob("*") if p.is_file())
    if total > FIXTURE_MAX_BYTES:
        raise SystemExit(f"fixture is {total} bytes (budget {FIXTURE_MAX_BYTES})")

    print(f"recording={recording}")
    print(f"source frame={width}x{height} crop={list(rect)} -> {x1 - x0}x{y1 - y0}")
    print(f"device crop={steps[0]['frame']['crop']} changed-pixels={list(bbox)}")
    print(f"manifest_sha256={sha256(manifest_bytes)}")
    for step in steps:
        print(
            f"frame seq={step['seq']} sha256={step['frame']['sha256']} "
            f"bytes={len((out / step['frame']['path']).read_bytes())}"
        )
    print(f"fixture_bytes={total} (budget {FIXTURE_MAX_BYTES})")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--recording", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument(
        "--crop", default=",".join(str(v) for v in DEFAULT_CROP)
    )
    parser.add_argument("--force", action="store_true")
    args = parser.parse_args()
    try:
        rect = tuple(int(part) for part in args.crop.split(","))
    except ValueError:
        raise SystemExit("--crop must be x0,y0,x1,y1")
    if len(rect) != 4:
        raise SystemExit("--crop must be x0,y0,x1,y1")
    build(Path(args.recording), Path(args.out), rect, args.force)
    return 0


if __name__ == "__main__":
    sys.exit(main())
