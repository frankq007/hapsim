#!/usr/bin/env python3
"""P7-A hard gate: host replay of the committed O5 fixture + hostile matrix.

Standard library only, no network, no emulator, no KVM.  The oracle is the
real CLI (`hapsim replay`), so the shipped validator is what is under test.

Positive cases:
  * primary, tests/fixtures/o5: a real phone7 recording cropped to the
    P6-COUNT/TAP region (300x120 per frame, 323 KB total), proving a real ACE
    fixture replays deterministically;
  * secondary, tests/fixtures/o5-synthetic: the tiny 48x32 hand-built case,
    also covering `--frame-format pam|rgba` and the D1 size boundary.
  Both assert per-frame sha, output PNG == committed frame, canonical UITree,
  `replay.json` manifest/final-state binding, output SHA256SUMS, and two
  byte-identical replays into different directories.

Negative matrix (each case clones the fixture into a scratch dir):
  tampered frame -> frame-sha-mismatch / 1
  missing frame -> asset-missing / 2
  unreferenced file -> asset-extra / 2
  duplicate/skipped seq -> frame-order / 2
  symlinked asset -> asset-unsafe-path / 2
  `../` asset path -> asset-unsafe-path / 2
  oversized manifest -> manifest-invalid / 2
  oversized PNG file -> frame-size-invalid / 2
  IDAT longer than its declaration -> frame-decode-failed / 2
  nonzero exit never leaves a partial output directory behind.

Usage: python3 -I tests/integration/p7a_replay.py --cli target/debug/hapsim \
           --fixture tests/fixtures/o5 \
           --synthetic-fixture tests/fixtures/o5-synthetic
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import zlib
from pathlib import Path

PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
FRAME_MAX_PNG_BYTES = 2 * 1024 * 1024
MANIFEST_MAX_BYTES = 1024 * 1024


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def fail(message: str) -> None:
    print(f"p7a-replay: {message}", file=sys.stderr)
    raise SystemExit(1)


def tree_hashes(root: Path) -> dict[str, str]:
    hashes: dict[str, str] = {}
    for path in sorted(root.rglob("*")):
        if path.is_file():
            hashes[str(path.relative_to(root))] = sha256(path.read_bytes())
    return hashes


def run(
    cli: Path,
    bundle: str,
    manifest: Path,
    out: Path,
    *extra: str,
) -> tuple[int, dict, str]:
    proc = subprocess.run(
        [
            str(cli),
            "replay",
            "--bundle",
            bundle,
            "--manifest",
            str(manifest),
            "--out",
            str(out),
            *extra,
        ],
        capture_output=True,
        text=True,
        timeout=60,
    )
    try:
        document = json.loads(proc.stdout)
    except json.JSONDecodeError:
        fail(f"replay stdout is not JSON (rc={proc.returncode}): {proc.stdout!r}")
    return proc.returncode, document, proc.stderr


def load_manifest(fixture: Path) -> dict:
    return json.loads((fixture / "manifest.json").read_text(encoding="utf-8"))


def write_manifest(fixture: Path, manifest: dict) -> None:
    (fixture / "manifest.json").write_text(
        json.dumps(manifest, sort_keys=True, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )


def set_sum(fixture: Path, rel: str, digest: str) -> None:
    path = fixture / "SHA256SUMS"
    lines = path.read_text(encoding="utf-8").splitlines()
    replaced = False
    for index, line in enumerate(lines):
        name = line.split("  ", 1)[-1]
        if name == rel:
            lines[index] = f"{digest}  {rel}"
            replaced = True
    if not replaced:
        lines.append(f"{digest}  {rel}")
    path.write_text("\n".join(sorted(lines)) + "\n", encoding="utf-8")


def chunk(kind: bytes, data: bytes) -> bytes:
    return (
        struct.pack(">I", len(data))
        + kind
        + data
        + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    )


def stored_deflate(raw: bytes) -> bytes:
    out = bytearray(b"\x78\x01")
    pos = 0
    while pos < len(raw):
        n = min(65535, len(raw) - pos)
        out.append(1 if pos + n == len(raw) else 0)
        out += struct.pack("<H", n)
        out += struct.pack("<H", (~n) & 0xFFFF)
        out += raw[pos : pos + n]
        pos += n
    out += struct.pack(">I", zlib.adler32(raw) & 0xFFFFFFFF)
    return bytes(out)


def png_over_declaration(width: int, height: int) -> bytes:
    """IHDR says width x height, the IDAT decompresses to one extra row."""
    row = width * 4
    raw = b"\x00" * (row + 1) * (height + 1)
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return (
        PNG_SIGNATURE
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", stored_deflate(raw))
        + chunk(b"IEND", b"")
    )


def clone(fixture: Path, root: Path, name: str) -> Path:
    target = root / name
    shutil.copytree(fixture, target)
    return target


def no_partial_output(out: Path, keep: Path | None = None) -> None:
    if keep is None:
        if out.exists():
            fail(f"{out} exists after a failed replay (partial output)")
    else:
        if not keep.exists():
            fail(f"{keep} was removed by a failed replay")
        if (out / "frames").exists() or (out / "replay.json").exists():
            fail(f"{out} gained replay outputs after a failure")
    for leftover in out.parent.glob(f".{out.name}.hapsim-replay-tmp-*"):
        fail(f"failed replay left a temp directory behind: {leftover}")


def expect_failure(
    cli: Path,
    bundle: str,
    fixture: Path,
    out: Path,
    want_reason: str,
    want_exit: int,
    keep: Path | None = None,
) -> None:
    rc, document, stderr = run(cli, bundle, fixture / "manifest.json", out)
    if rc != want_exit:
        fail(
            f"{fixture.name}: expected exit {want_exit}, got {rc}; stderr={stderr!r}"
        )
    if document.get("failureReason") != want_reason:
        fail(
            f"{fixture.name}: expected reason {want_reason}, got {document.get('failureReason')}"
        )
    if document.get("exitCode") != want_exit:
        fail(
            f"{fixture.name}: stdout exitCode {document.get('exitCode')} != {want_exit}"
        )
    if f"HAPSIM-REPLAY-FAIL reason={want_reason}" not in stderr:
        fail(f"{fixture.name}: missing HAPSIM-REPLAY-FAIL reason={want_reason}")
    if "HAPSIM-REPLAY-DONE" in stderr:
        fail(f"{fixture.name}: failure still printed HAPSIM-REPLAY-DONE")
    no_partial_output(out, keep)


def positive(
    cli: Path,
    fixture: Path,
    root: Path,
    label: str,
    formats: bool,
) -> int:
    manifest = load_manifest(fixture)
    bundle = manifest["bundle"]
    manifest_bytes = (fixture / "manifest.json").read_bytes()
    steps = manifest["steps"]

    out1 = root / f"{label}-out1"
    out2 = root / f"{label}-out2"
    for out in (out1, out2):
        rc, document, stderr = run(cli, bundle, fixture / "manifest.json", out)
        if rc != 0:
            fail(f"{label}: positive replay failed rc={rc}: {stderr}")
        if document.get("exitCode") != 0:
            fail(f"{label}: success document exitCode != 0")
        markers = [
            "HAPSIM-REPLAY-START",
            f"HAPSIM-REPLAY-DONE steps={len(steps)} frames={len(steps)}",
        ]
        for step in steps:
            markers.append(f"HAPSIM-REPLAY-FRAME seq={step['seq']} ")
            markers.append(f"HAPSIM-REPLAY-UITREE seq={step['seq']} ")
        for marker in markers:
            if marker not in stderr:
                fail(f"{label}: missing event {marker!r}")

    hashes1 = tree_hashes(out1)
    hashes2 = tree_hashes(out2)
    if hashes1 != hashes2:
        fail(f"{label}: two replays of the same fixture are not byte-identical")

    expected = ["SHA256SUMS", "replay.json"]
    expected += [f"frames/{Path(step['frame']['path']).name}" for step in steps]
    expected += [f"uitree/{Path(step['uitree']['canon']).name}" for step in steps]
    if sorted(hashes1) != sorted(expected):
        fail(f"{label}: unexpected replay output set: {sorted(hashes1)}")

    for step in steps:
        seq = step["seq"]
        frame_rel = step["frame"]["path"]
        out_frame = out1 / "frames" / Path(frame_rel).name
        if out_frame.read_bytes() != (fixture / frame_rel).read_bytes():
            fail(f"{label}: step {seq} output PNG is not byte-identical to the recording")
        if hashes1[f"frames/{out_frame.name}"] != step["frame"]["sha256"]:
            fail(f"{label}: step {seq} output frame sha != manifest frame sha")
        canon_out = out1 / "uitree" / Path(step["uitree"]["canon"]).name
        if canon_out.read_bytes() != (fixture / step["uitree"]["canon"]).read_bytes():
            fail(f"{label}: step {seq} canonical output differs from the recording")
        if sha256(canon_out.read_bytes()) != step["uitree"]["canonSha256"]:
            fail(f"{label}: step {seq} canonical sha != manifest canon sha")

    document = json.loads((out1 / "replay.json").read_text(encoding="utf-8"))
    if document.get("manifestSha256") != sha256(manifest_bytes):
        fail(f"{label}: replay.json manifestSha256 does not bind the manifest bytes")
    if document.get("finalCanonSha256") != manifest["finalState"]["canonSha256"]:
        fail(f"{label}: replay.json finalCanonSha256 != manifest finalState")
    if document.get("finalFrameSha256") != manifest["finalState"]["frameSha256"]:
        fail(f"{label}: replay.json finalFrameSha256 != manifest finalState")
    if len(document.get("steps", [])) != len(steps):
        fail(f"{label}: replay.json steps length mismatch")

    for line in (out1 / "SHA256SUMS").read_text(encoding="utf-8").splitlines():
        digest, rel = line.split("  ", 1)
        if sha256((out1 / rel).read_bytes()) != digest:
            fail(f"{label}: output SHA256SUMS does not verify: {rel}")

    if not formats:
        return 0

    # D1-compatible PAM and raw RGBA outputs (secondary synthetic case: it is
    # also the tiny size boundary, 48x32).
    by_name = {
        Path(step["frame"]["path"]).name: step["frame"] for step in steps
    }
    checks = 0
    for fmt, extension in (("pam", "pam"), ("rgba", "rgba")):
        out = root / f"{label}-fmt-{fmt}"
        rc, document, stderr = run(
            cli, bundle, fixture / "manifest.json", out, "--frame-format", fmt
        )
        if rc != 0:
            fail(f"{label}: --frame-format {fmt} failed: {stderr}")
        if document.get("frameFormat") != fmt:
            fail(
                f"{label}: --frame-format {fmt}: replay.json reports "
                f"{document.get('frameFormat')}"
            )
        frames = sorted((out / "frames").glob(f"*.{extension}"))
        if len(frames) != len(steps):
            fail(f"{label}: --frame-format {fmt}: expected {len(steps)} frames")
        for frame in frames:
            png_name = frame.stem + ".png"
            meta = by_name.get(png_name)
            if meta is None:
                fail(f"{label}: --frame-format {fmt}: unknown frame {frame.name}")
            width, height = meta["w"], meta["h"]
            data = frame.read_bytes()
            if fmt == "pam":
                header = (
                    f"P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH 4\n"
                    "MAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n"
                ).encode()
                body = data[len(header) :] if data.startswith(header) else b""
                if not data.startswith(header):
                    fail(f"{label}: --frame-format pam: {frame.name} has the wrong header")
            else:
                prefix = b"HAPSIMFRAME 1\nformat=rgba8\n"
                if not data.startswith(prefix) or b"ENDHDR\n" not in data:
                    fail(f"{label}: --frame-format rgba: {frame.name} has the wrong header")
                head, body = data.split(b"ENDHDR\n", 1)
                if f"width={width}\n".encode() not in head:
                    fail(f"{label}: --frame-format rgba: {frame.name} width mismatch")
            if len(body) != width * 4 * height:
                fail(
                    f"{label}: --frame-format {fmt}: {frame.name} payload is "
                    f"{len(body)} != {width * 4 * height}"
                )
            checks += 1
    return checks


def negative(cli: Path, fixture: Path, root: Path) -> int:
    manifest = load_manifest(fixture)
    bundle = manifest["bundle"]
    frame_rel = manifest["steps"][0]["frame"]["path"]
    cases = 0

    # 1. tampered frame bytes, SHA256SUMS updated -> consistency failure (1).
    case = clone(fixture, root, "bad-sha")
    frame = bytearray((case / frame_rel).read_bytes())
    frame[-1] ^= 0xFF
    (case / frame_rel).write_bytes(frame)
    set_sum(case, frame_rel, sha256(frame))
    expect_failure(cli, bundle, case, root / "out-bad-sha", "frame-sha-mismatch", 1)
    cases += 1

    # 2. missing frame -> asset-missing (2).
    case = clone(fixture, root, "missing")
    (case / frame_rel).unlink()
    expect_failure(cli, bundle, case, root / "out-missing", "asset-missing", 2)
    cases += 1

    # 3. unreferenced asset -> asset-extra (2).
    case = clone(fixture, root, "extra")
    (case / "frames" / "9999-extra.png").write_bytes(b"not referenced")
    expect_failure(cli, bundle, case, root / "out-extra", "asset-extra", 2)
    cases += 1

    # 4. duplicate/skipped seq -> frame-order (2).
    case = clone(fixture, root, "order")
    manifest = load_manifest(case)
    manifest["steps"][1]["seq"] = 3
    write_manifest(case, manifest)
    expect_failure(cli, bundle, case, root / "out-order", "frame-order", 2)
    cases += 1

    # 5. symlinked asset -> asset-unsafe-path (2).
    case = clone(fixture, root, "symlink")
    target = root / "outside.png"
    shutil.copyfile(case / frame_rel, target)
    (case / frame_rel).unlink()
    os.symlink(target, case / frame_rel)
    expect_failure(cli, bundle, case, root / "out-symlink", "asset-unsafe-path", 2)
    cases += 1

    # 6. `../` asset path -> asset-unsafe-path (2).
    case = clone(fixture, root, "escape")
    manifest = load_manifest(case)
    manifest["steps"][0]["frame"]["path"] = "../escape.png"
    write_manifest(case, manifest)
    expect_failure(cli, bundle, case, root / "out-escape", "asset-unsafe-path", 2)
    cases += 1

    # 7. manifest over the JSON byte limit -> manifest-invalid (2).
    case = clone(fixture, root, "big-manifest")
    with open(case / "manifest.json", "ab") as handle:
        handle.write(b" " * MANIFEST_MAX_BYTES)
    expect_failure(cli, bundle, case, root / "out-big-manifest", "manifest-invalid", 2)
    cases += 1

    # 8. PNG file over 2 MiB -> frame-size-invalid (2).  Size is judged before
    #    the manifest sha, so only SHA256SUMS needs to follow the new bytes.
    case = clone(fixture, root, "big-frame")
    padded = (case / frame_rel).read_bytes() + b"\x00" * FRAME_MAX_PNG_BYTES
    (case / frame_rel).write_bytes(padded)
    set_sum(case, frame_rel, sha256(padded))
    expect_failure(cli, bundle, case, root / "out-big-frame", "frame-size-invalid", 2)
    cases += 1

    # 9. IDAT decompresses to more than H*(W*4+1) -> frame-decode-failed (2).
    case = clone(fixture, root, "idat-over")
    step = load_manifest(case)["steps"][0]
    over = png_over_declaration(step["frame"]["w"], step["frame"]["h"])
    (case / frame_rel).write_bytes(over)
    set_sum(case, frame_rel, sha256(over))
    manifest = load_manifest(case)
    manifest["steps"][0]["frame"]["sha256"] = sha256(over)
    write_manifest(case, manifest)
    expect_failure(cli, bundle, case, root / "out-idat-over", "frame-decode-failed", 2)
    cases += 1

    # 10. bundle binding -> bundle-mismatch (2).
    case = clone(fixture, root, "bundle")
    expect_failure(
        cli, "com.example.not.this.one", case, root / "out-bundle", "bundle-mismatch", 2
    )
    cases += 1

    # 11. existing output without --force -> out-exists (2), untouched.
    case = clone(fixture, root, "out-exists")
    out = root / "out-exists-out"
    out.mkdir()
    keep = out / "keep.txt"
    keep.write_text("keep\n", encoding="utf-8")
    expect_failure(cli, bundle, case, out, "out-exists", 2, keep=keep)
    cases += 1

    return cases


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", required=True)
    parser.add_argument("--fixture", required=True)
    parser.add_argument("--synthetic-fixture", required=True)
    args = parser.parse_args()

    cli = Path(args.cli).resolve()
    fixture = Path(args.fixture).resolve()
    synthetic = Path(args.synthetic_fixture).resolve()
    if not cli.is_file():
        fail(f"missing CLI at {cli}")
    for name, path in (("real", fixture), ("synthetic", synthetic)):
        if not (path / "manifest.json").is_file():
            fail(f"missing {name} fixture at {path}")
    real_bundle = load_manifest(fixture)["bundle"]
    if real_bundle != "com.hapsim.p6complex":
        fail(f"primary fixture bundle is {real_bundle}, expected com.hapsim.p6complex")

    started = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="hapsim-p7a-replay.") as tmp:
        root = Path(tmp)
        # Primary: the committed real (cropped) recording.
        positive(cli, fixture, root, "real", formats=False)
        # Secondary: the tiny synthetic fixture covers the D1 PAM/RGBA
        # formats and the 48x32 size boundary.
        frames = positive(cli, synthetic, root, "synthetic", formats=True)
        cases = negative(cli, fixture, root)
    elapsed = time.monotonic() - started
    if elapsed > 5.0:
        fail(f"gate body took {elapsed:.2f}s (budget 5s)")
    print(
        f"HAPSIM-P7A-REPLAY-OK cases={2 + cases} format-frames={frames} "
        f"elapsed={elapsed:.3f}s"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
