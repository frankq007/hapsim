#!/usr/bin/env python3
"""Generate the tiny synthetic O5 replay fixture under tests/fixtures/o5-synthetic/.

IMPORTANT: this is **not** a recording.  No emulator was used and nothing here
is evidence of real ACE rendering.  It is a deterministic, hand-built fixture
that exercises the replay contract (D1 PNG profile, canonical UITree, input
events, manifest, SHA256SUMS) in the hard gate.  The real two-run capture is
produced by `hapsim record` on a real emulator; the committed real (cropped)
fixture under tests/fixtures/o5 is described in tools/o5/crop_fixture.py, and
full-window evidence lives outside git
because the frames are large (DESIGN §P7-A §6/§8).

The output is byte-identical on every run: sorted JSON keys, fixed pixels,
fixed timestamps omitted entirely.  Standard library only.

Usage: python3 -I tools/o5/make_fixture.py [--out DIR]

In the hard gate this fixture is the *secondary* case (D1 format/size boundary);
the primary positive case is the real cropped fixture.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import struct
import zlib
from pathlib import Path

BUNDLE = "com.hapsim.o5.synthetic"
WIDTH, HEIGHT = 48, 32
STATUS_BAR_H = 4


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def chunk(kind: bytes, data: bytes) -> bytes:
    return (
        struct.pack(">I", len(data))
        + kind
        + data
        + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    )


def d1_png(width: int, height: int, rgba: bytes) -> bytes:
    """The D1 frame-sink profile: RGBA8, filter=None, stored deflate, 78 01."""
    row = width * 4
    raw = b"".join(b"\x00" + rgba[y * row : (y + 1) * row] for y in range(height))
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
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", bytes(idat))
        + chunk(b"IEND", b"")
    )


def pixels(count: int) -> bytes:
    out = bytearray()
    for y in range(HEIGHT):
        for x in range(WIDTH):
            # A stable gradient; the counter band encodes the step's number.
            in_band = 8 <= y < 16
            r = (x * 5 + y * 3) & 0xFF
            g = (x * 2 + y * 7) & 0xFF
            b = (x ^ y) & 0xFF
            if in_band:
                r = g = b = count * 60
            out += bytes((r, g, b, 255))
    return bytes(out)


def node(node_id: str, kind: str, text: str, bounds: str) -> dict:
    return {
        "attributes": {
            "id": node_id,
            "type": kind,
            "text": text,
            "bounds": bounds,
        },
        "children": [],
    }


def tree(count: int) -> dict:
    return {
        "attributes": {
            "id": "",
            "type": "",
            "text": "",
            "bounds": f"[0,0][{WIDTH},{HEIGHT}]",
        },
        "children": [
            {
                "attributes": {
                    "id": "",
                    "type": "root",
                    "text": "",
                    "bounds": f"[0,0][{WIDTH},{HEIGHT}]",
                },
                "children": [
                    node(
                        "p6_home_count",
                        "Text",
                        f"P6-COUNT: {count}",
                        "[8,8][40,16]",
                    ),
                    node(
                        "p6_home_tap",
                        "Button",
                        f"TAP ({count})",
                        "[10,20][30,30]",
                    ),
                ],
            }
        ],
    }


def canonical(document: dict) -> str:
    out: list[str] = []

    def walk(value: dict) -> None:
        attrs = value.get("attributes") or {}
        node_id = attrs.get("id", "")
        if node_id:
            out.append(f"{node_id}|{attrs.get('type', '')}|{attrs.get('text', '')}")
        for child in value.get("children") or []:
            walk(child)

    walk(document)
    return "\n".join(out) + "\n"


def dump_json(value: dict) -> bytes:
    return (json.dumps(value, sort_keys=True, indent=2, ensure_ascii=False) + "\n").encode()


def build(out: Path) -> None:
    frames = out / "frames"
    uitree = out / "uitree"
    inputs = out / "input"
    logs = out / "logs"
    for directory in (frames, uitree, inputs, logs):
        directory.mkdir(parents=True, exist_ok=True)

    steps = []
    sums: list[tuple[str, str]] = []
    last_canon = last_frame = ""
    for seq, step_id, count in (
        (1, "01-home-initial", 0),
        (2, "02-home-tap", 1),
    ):
        frame_bytes = d1_png(WIDTH, HEIGHT, pixels(count))
        frame_rel = f"frames/{seq:04}-{step_id}.png"
        (out / frame_rel).write_bytes(frame_bytes)
        sums.append((frame_rel, sha256(frame_bytes)))

        document = tree(count)
        raw_rel = f"uitree/{seq:04}-{step_id}.json"
        raw_bytes = dump_json(document)
        (out / raw_rel).write_bytes(raw_bytes)
        sums.append((raw_rel, sha256(raw_bytes)))

        canon_text = canonical(document)
        canon_rel = f"uitree/{seq:04}-{step_id}.canon.txt"
        (out / canon_rel).write_bytes(canon_text.encode())
        sums.append((canon_rel, sha256(canon_text.encode())))

        log_rel = f"logs/{seq:04}-{step_id}.hilog.txt"
        log_bytes = f"HAPSIM_P6 step={step_id} count={count}\n".encode()
        (out / log_rel).write_bytes(log_bytes)
        sums.append((log_rel, sha256(log_bytes)))

        last_canon = sha256(canon_text.encode())
        last_frame = sha256(frame_bytes)
        steps.append(
            {
                "seq": seq,
                "id": step_id,
                "frame": {
                    "path": frame_rel,
                    "sha256": last_frame,
                    "w": WIDTH,
                    "h": HEIGHT,
                    "crop": [0, 0, WIDTH, HEIGHT],
                    "maskRects": [],
                },
                "uitree": {
                    "raw": raw_rel,
                    "rawSha256": sha256(raw_bytes),
                    "canon": canon_rel,
                    "canonSha256": last_canon,
                },
                "log": {
                    "path": log_rel,
                    "sha256": sha256(log_bytes),
                    "truncated": False,
                },
                "inputs": [1] if seq == 1 else [],
            }
        )

    events = {
        "schemaVersion": 1,
        "kind": "hapsim-o5-input",
        "events": [
            {
                "seq": 1,
                "kind": "click",
                "id": "p6_home_tap",
                "x": 20,
                "y": 25,
                "durationMs": 0,
                "step": "01-home-initial",
                "canonSha256": steps[0]["uitree"]["canonSha256"],
            }
        ],
    }
    events_bytes = dump_json(events)
    (inputs / "events.json").write_bytes(events_bytes)
    sums.append(("input/events.json", sha256(events_bytes)))

    manifest = {
        "schemaVersion": 1,
        "kind": "hapsim-o5-recording",
        "bundle": BUNDLE,
        "module": "entry",
        "ability": "EntryAbility",
        "hap": {"sha256": sha256(b"synthetic-hap"), "size": 12},
        "environment": {
            "emulator": "synthetic",
            "hdc": "synthetic",
            "uitest": "synthetic",
            "signTool": "synthetic",
            "systemImage": {
                "apiVersion": "synthetic",
                "abi": "x86_64",
                "version": "synthetic",
                "sha256": "",
            },
            "profilePath": "config/profiles/phone.json",
            "profileSha256": sha256(b"synthetic-profile"),
        },
        "recordScript": {
            "path": "builtin:synthetic-fixture-v1",
            "sha256": sha256(b"synthetic-fixture-v1"),
        },
        "deviceSize": [WIDTH, HEIGHT],
        "maskRects": [],
        "steps": steps,
        "inputs": {
            "path": "input/events.json",
            "sha256": sha256(events_bytes),
        },
        "limits": {
            "manifestBytes": 1048576,
            "jsonDepth": 128,
            "jsonValues": 262144,
            "jsonStringBytes": 262144,
            "maxSteps": 4096,
            "maxEvents": 4096,
            "frameMaxPngBytes": 2097152,
            "frameMaxDim": 4096,
            "frameMaxPixels": 2097152,
            "maxDecodedBytes": 268435456,
        },
        "finalState": {
            "canonSha256": last_canon,
            "frameSha256": last_frame,
        },
    }
    manifest_bytes = dump_json(manifest)
    (out / "manifest.json").write_bytes(manifest_bytes)
    sums.append(("manifest.json", sha256(manifest_bytes)))

    sums.sort()
    (out / "SHA256SUMS").write_text(
        "".join(f"{digest}  {name}\n" for name, digest in sums), encoding="utf-8"
    )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--out",
        default=str(Path(__file__).resolve().parents[2] / "tests" / "fixtures" / "o5-synthetic"),
    )
    args = parser.parse_args()
    out = Path(args.out)
    build(out)
    print(f"wrote fixture to {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
