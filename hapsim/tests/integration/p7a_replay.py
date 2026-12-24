#!/usr/bin/env python3
"""P7-A hard gate: host replay of the committed O5 fixture + hostile matrix.

Standard library only, no network, no emulator, no KVM.  The oracle is the
real CLI (`hapsim replay`), so the shipped validator is what is under test.

Positive case (tests/fixtures/o5):
  * every frame's output sha equals the manifest sha and the output PNG is
    byte-identical to the recorded frame, i.e. D1-compatible naming/format;
  * canonical UITree output equals the committed canonical text;
  * `replay.json` binds manifest sha, final canon sha and final frame sha;
  * the output `SHA256SUMS` verifies;
  * two replays into different directories are byte-identical;
  * `--frame-format pam|rgba` emit the D1 headers and RGBA8 payload.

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
           --fixture tests/fixtures/o5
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


def positive(cli: Path, fixture: Path, root: Path) -> int:
    bundle = load_manifest(fixture)["bundle"]
    manifest_bytes = (fixture / "manifest.json").read_bytes()
    manifest = load_manifest(fixture)

    out1 = root / "out1"
    out2 = root / "out2"
    for out in (out1, out2):
        rc, document, stderr = run(cli, bundle, fixture / "manifest.json", out)
        if rc != 0:
            fail(f"positive replay failed rc={rc}: {stderr}")
        if document.get("exitCode") != 0:
            fail("success document exitCode != 0")
        for marker in (
            "HAPSIM-REPLAY-START",
            "HAPSIM-REPLAY-FRAME seq=1 ",
            "HAPSIM-REPLAY-FRAME seq=2 ",
            "HAPSIM-REPLAY-UITREE seq=1 ",
            "HAPSIM-REPLAY-UITREE seq=2 ",
            "HAPSIM-REPLAY-DONE steps=2 frames=2",
        ):
            if marker not in stderr:
                fail(f"missing event {marker!r}")

    hashes1 = tree_hashes(out1)
    hashes2 = tree_hashes(out2)
    if hashes1 != hashes2:
        fail("two replays of the same fixture are not byte-identical")

    if sorted(hashes1) != sorted(
        [
            "SHA256SUMS",
            "frames/0001-01-home-initial.png",
            "frames/0002-02-home-tap.png",
            "replay.json",
            "uitree/0001-01-home-initial.canon.txt",
            "uitree/0002-02-home-tap.canon.txt",
        ]
    ):
        fail(f"unexpected replay output set: {sorted(hashes1)}")

    for step in manifest["steps"]:
        seq = step["seq"]
        frame_rel = step["frame"]["path"]
        out_frame = out1 / "frames" / Path(frame_rel).name
        if out_frame.read_bytes() != (fixture / frame_rel).read_bytes():
            fail(f"step {seq}: output PNG is not byte-identical to the recording")
        if hashes1[f"frames/{out_frame.name}"] != step["frame"]["sha256"]:
            fail(f"step {seq}: output frame sha != manifest frame sha")
        canon_out = out1 / "uitree" / Path(step["uitree"]["canon"]).name
        if canon_out.read_bytes() != (fixture / step["uitree"]["canon"]).read_bytes():
            fail(f"step {seq}: canonical output differs from the recording")
        if sha256(canon_out.read_bytes()) != step["uitree"]["canonSha256"]:
            fail(f"step {seq}: canonical sha != manifest canon sha")

    document = json.loads((out1 / "replay.json").read_text(encoding="utf-8"))
    if document.get("manifestSha256") != sha256(manifest_bytes):
        fail("replay.json manifestSha256 does not bind the manifest bytes")
    if document.get("finalCanonSha256") != manifest["finalState"]["canonSha256"]:
        fail("replay.json finalCanonSha256 != manifest finalState")
    if document.get("finalFrameSha256") != manifest["finalState"]["frameSha256"]:
        fail("replay.json finalFrameSha256 != manifest finalState")
    if len(document.get("steps", [])) != len(manifest["steps"]):
        fail("replay.json steps length mismatch")

    for line in (out1 / "SHA256SUMS").read_text(encoding="utf-8").splitlines():
        digest, rel = line.split("  ", 1)
        if sha256((out1 / rel).read_bytes()) != digest:
            fail(f"output SHA256SUMS does not verify: {rel}")

    # D1-compatible PAM and raw RGBA outputs.
    row = 0
    for step in manifest["steps"]:
        row = step["frame"]["w"] * 4 * step["frame"]["h"]
        break
    checks = 0
    for fmt, extension, header in (
        ("pam", "pam", b"P7\nWIDTH 48\nHEIGHT 32\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n"),
        ("rgba", "rgba", b"HAPSIMFRAME 1\nformat=rgba8\n"),
    ):
        out = root / f"fmt-{fmt}"
        rc, document, stderr = run(
            cli, bundle, fixture / "manifest.json", out, "--frame-format", fmt
        )
        if rc != 0:
            fail(f"--frame-format {fmt} failed: {stderr}")
        if document.get("frameFormat") != fmt:
            fail(f"--frame-format {fmt}: replay.json reports {document.get('frameFormat')}")
        frames = sorted((out / "frames").glob(f"*.{extension}"))
        if len(frames) != len(manifest["steps"]):
            fail(f"--frame-format {fmt}: expected {len(manifest['steps'])} frames")
        for frame in frames:
            data = frame.read_bytes()
            if not data.startswith(header):
                fail(f"--frame-format {fmt}: {frame.name} has the wrong header")
            body = data[len(header) :]
            if fmt == "rgba":
                # The rgba header carries width/height/stride/frame lines.
                body = body.split(b"ENDHDR\n", 1)[1]
            if len(body) != row:
                fail(f"--frame-format {fmt}: {frame.name} payload is {len(body)} != {row}")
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
    args = parser.parse_args()

    cli = Path(args.cli).resolve()
    fixture = Path(args.fixture).resolve()
    if not cli.is_file():
        fail(f"missing CLI at {cli}")
    if not (fixture / "manifest.json").is_file():
        fail(f"missing fixture at {fixture}")

    started = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="hapsim-p7a-replay.") as tmp:
        root = Path(tmp)
        frames = positive(cli, fixture, root)
        cases = negative(cli, fixture, root)
    elapsed = time.monotonic() - started
    if elapsed > 5.0:
        fail(f"gate body took {elapsed:.2f}s (budget 5s)")
    print(
        f"HAPSIM-P7A-REPLAY-OK cases={1 + cases} format-frames={frames} "
        f"elapsed={elapsed:.3f}s"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
