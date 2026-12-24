#!/usr/bin/env python3
"""Extract a host sysroot from a Huawei HarmonyOS emulator image set.

The emulator stores its root filesystem as ext2 images:

    system.img     -> mounted at /
    vendor.img     -> mounted at /vendor
    sys_prod.img   -> mounted at /sys_prod

We read them with debugfs (no root, no loop mount) and reassemble the
device layout under an output directory.  The interesting use case is
pulling the x86_64 musl runtime (libarkruntime, libace, ...) plus the
musl loader out of a HarmonyOS emulator image so the hapsim engine can
run against the *device* libraries instead of a desktop previewer.

Examples:

    # Index every file and resolve a library's DT_NEEDED closure
    ./extract_sysroot.py index --images ~/.Huawei/Emulator/deployed/phone7
    ./extract_sysroot.py closure --images ... --root /system/lib64/libarkruntime.so

    # Extract the closure of the Ark runtime plus loader/binaries
    ./extract_sysroot.py extract --images ... --out /tmp/sysroot \\
        --closure /system/lib64/libarkruntime.so \\
        --include /system/bin/hilog

`extract` fails closed when it selects zero entries: exit 2 with
`reason=extract-empty`.  A deployment directory holding only qcow2
overlays has no raw `system.img`, so it used to look like a successful
0-entry extraction.

The script never executes anything from the image.  Files are copied
byte-for-byte; symlinks inside the image are recreated as symlinks.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

DEBUGFS = shutil.which("debugfs")
READELF = shutil.which("readelf")

# device mount point -> image basename
IMAGE_MOUNTS = {
    "system.img": "/",
    "vendor.img": "/vendor",
    "sys_prod.img": "/sys_prod",
}

# directories in system.img that are mount points for other images (or
# runtime-only mounts) and must not shadow the real content.
SKIP_DIRS = {
    "/vendor",
    "/sys_prod",
    "/data",
    "/dev",
    "/proc",
    "/sys",
    "/mnt",
    "/storage",
    "/chip_prod",
    "/chipset",
}

LS_RE = re.compile(
    r"^\s*(\d+)\s+([0-7]+)\s+\(\d+\)\s+(\d+)\s+(\d+)\s+(\d+)\s+"
    r"(\S+)\s+(\S+)\s+(.*)$"
)
LINK_RE = re.compile(r'Fast link dest:\s*"(.*)"')


@dataclass
class Entry:
    image: str
    path: str            # device path, e.g. /system/lib64/libc.so
    inode: int
    mode: int
    size: int
    link: str | None = None

    @property
    def is_dir(self) -> bool:
        return (self.mode & 0o170000) == 0o040000

    @property
    def is_file(self) -> bool:
        return (self.mode & 0o170000) == 0o100000

    @property
    def is_link(self) -> bool:
        return (self.mode & 0o170000) == 0o120000


@dataclass
class Index:
    entries: dict[str, Entry] = field(default_factory=dict)
    image_paths: dict[str, Path] = field(default_factory=dict)

    def add(self, entry: Entry) -> None:
        # First image wins: system.img is indexed first so its files are
        # canonical; vendor/sys_prod only fill in their own trees.
        self.entries.setdefault(entry.path, entry)

    def resolve(self, path: str) -> Entry | None:
        """Resolve a device path through symlinks (within the index)."""
        seen = set()
        cur = path
        for _ in range(40):
            if cur in seen:
                return None
            seen.add(cur)
            e = self.entries.get(cur)
            if e is None:
                return None
            if not e.is_link:
                return e
            target = e.link
            if target is None:
                return None
            if target.startswith("/"):
                cur = os.path.normpath(target)
            else:
                cur = os.path.normpath(os.path.join(os.path.dirname(cur), target))
        return None


def run_debugfs(img: Path, request: str, *, binary: bool = False) -> bytes:
    proc = subprocess.run(
        ["debugfs", "-R", request, str(img)],
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        check=False,
    )
    return proc.stdout


def list_dir(img: Path, dpath: str) -> list[Entry]:
    raw = run_debugfs(img, f"ls -l {dpath}").decode("utf-8", "replace")
    out: list[Entry] = []
    for line in raw.splitlines():
        m = LS_RE.match(line)
        if not m:
            continue
        inode, mode_s, _uid, _gid, size_s, _date, _time, name = m.groups()
        name = name.strip()
        if name in (".", "..") or not name:
            continue
        mode = int(mode_s, 8)
        path = os.path.normpath(os.path.join(dpath, name))
        out.append(Entry(str(img), path, int(inode), mode, int(size_s)))
    return out


def link_target(img: Path, inode: int) -> str | None:
    raw = run_debugfs(img, f"stat <{inode}>").decode("utf-8", "replace")
    m = LINK_RE.search(raw)
    return m.group(1) if m else None


def resolve_images_dir(path: Path) -> Path:
    """Find the raw images behind an emulator deployment directory.

    `~/.Huawei/Emulator/deployed/<name>/` holds qcow2 overlays; the base
    images live under the SDK.  hardware-qemu.ini records their paths.
    """
    if (path / "system.img").is_file():
        return path
    ini = path / "hardware-qemu.ini"
    if ini.is_file():
        base = None
        for line in ini.read_text(errors="replace").splitlines():
            if "disk.systemPartition.initPath" in line and "=" in line:
                base = Path(line.split("=", 1)[1].strip()).parent
        if base and (base / "system.img").is_file():
            return base
    return path


def build_index(images_dir: Path) -> Index:
    index = Index()
    images_dir = resolve_images_dir(images_dir)
    for name, mount in IMAGE_MOUNTS.items():
        img = images_dir / name
        if not img.is_file():
            continue
        index.image_paths[mount] = img
        # Every image's own root is "/"; only system.img is mounted at the
        # device root.  vendor.img/sys_prod.img therefore must be traversed
        # from "/" and their paths re-prefixed with the mount point.  (Before
        # this, we asked debugfs for "/vendor" *inside* vendor.img, found
        # nothing, and silently indexed zero vendor entries.)
        stack = ["/"]
        while stack:
            d = stack.pop()
            # system.img has empty mount-point directories for the other
            # images; skip those so they cannot shadow the real content.
            if mount == "/" and d in SKIP_DIRS:
                continue
            entries = list_dir(img, d)
            for e in entries:
                if e.is_dir:
                    stack.append(e.path)
                elif e.is_link:
                    e.link = link_target(img, e.inode)
                if mount != "/":
                    e.path = os.path.normpath(mount + e.path)
                index.add(e)
    return index


def needed_libs(path: Path) -> list[str]:
    proc = subprocess.run(
        ["readelf", "-d", str(path)],
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        check=False,
    )
    out = []
    for line in proc.stdout.decode("utf-8", "replace").splitlines():
        if "NEEDED" in line and "[" in line and "]" in line:
            out.append(line.split("[", 1)[1].split("]", 1)[0])
    return out


def load_cache(path: Path) -> dict:
    if path.is_file():
        return json.loads(path.read_text())
    return {}


def save_cache(path: Path, cache: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(cache, indent=1, sort_keys=True))


# Exact search order for x86_64 from the image's
# /etc/ld-musl-namespace-x86_64.ini (namespace.default.lib.paths).
DEVICE_LIB_PATH = [
    "/system/lib64",
    "/vendor/lib64",
    "/vendor/lib64/chipsetsdk",
    "/vendor/lib64/chipset-sdk",
    "/system/lib64/chipset-pub-sdk",
    "/system/lib64/chipset-sdk",
    "/system/lib64/platformsdk",
    "/system/lib64/priv-platformsdk",
    "/system/lib64/priv-module",
    "/system/lib64/module",
    "/system/lib64/module/data",
    "/system/lib64/module/multimedia",
    "/system/lib64/module/security",
    "/lib64",
    "/lib64/llndk",
    "/lib64/chipset-sdk",
    "/lib64/chipset-sdk-sp",
    "/lib64/platformsdk",
    "/lib64/chipset-pub-sdk",
    "/sys_prod/lib64",
    "/chip_prod/lib64",
    "/system/lib64/llndk",
    "/system/lib64/chipset-sdk-sp",
    "/vendor/lib64/chipset-sdk-sp",
    "/system/lib64/module/ani",
    "/system/lib64/ndk",
]


def search_order(index: Index) -> list[str]:
    """Library directories in the order the device linker would see them."""
    dirs: list[str] = []
    for p in DEVICE_LIB_PATH:
        e = index.resolve(p)
        if (e is not None and e.is_dir) or p in index.entries:
            if p not in dirs:
                dirs.append(p)
    for e in sorted(index.entries.values(), key=lambda x: x.path):
        if e.is_dir and "/lib64" in e.path and e.path not in dirs:
            dirs.append(e.path)
    return dirs


def find_provider(index: Index, soname: str,
                  search_dirs: list[str]) -> tuple[Entry, Entry] | None:
    """Return (lookup entry, resolved file entry) for a needed soname."""
    for d in search_dirs:
        de = index.resolve(d)
        base = de.path if de is not None and de.is_dir else d
        cand = index.entries.get(os.path.join(base, soname))
        if cand is None:
            continue
        resolved = index.resolve(cand.path)
        if resolved is not None and resolved.is_file:
            return cand, resolved
    return None


def closure(index: Index, roots: list[str], cache_path: Path | None) -> dict[str, Entry]:
    """Walk DT_NEEDED until closed.  Returns device path -> Entry.

    Symlink aliases used by the linker are kept alongside the real files so
    the extracted sysroot resolves the same way the device does.
    """
    cache = load_cache(cache_path) if cache_path else {}
    search_dirs = search_order(index)
    chosen: dict[str, Entry] = {}
    queue: list[str] = []

    def enqueue_path(p: str) -> None:
        e = index.resolve(p)
        if e is None:
            print(f"warning: root not found: {p}", file=sys.stderr)
            return
        if e.path not in chosen:
            chosen[e.path] = e
        if e.is_file:
            queue.append(e.path)

    for r in roots:
        enqueue_path(r)

    visited: set[str] = set()
    while queue:
        path = queue.pop()
        if path in visited:
            continue
        visited.add(path)
        e = chosen[path]
        key = f"{e.image}:{e.inode}"
        if key in cache:
            deps = cache[key]
        else:
            deps = needed_from_image(index, e)
            cache[key] = deps
        for soname in deps:
            hit = find_provider(index, soname, search_dirs)
            if hit is None:
                print(f"warning: {os.path.basename(path)} needs {soname}, "
                      f"no provider in image", file=sys.stderr)
                continue
            alias, real = hit
            if alias.path not in chosen:
                chosen[alias.path] = alias
            if real.path not in chosen:
                chosen[real.path] = real
            # Queue unconditionally; `visited` de-duplicates.  (The alias is
            # frequently the real file, so "not chosen" is the wrong gate.)
            queue.append(real.path)
    if cache_path:
        save_cache(cache_path, cache)
    return chosen


def needed_from_image(index: Index, e: Entry) -> list[str]:
    key = f"{e.image}:{e.inode}"
    tmp = Path("/tmp") / f"hapsim_dep_{os.getpid()}_{e.inode}.so"
    dump_entry(index, e, tmp)
    try:
        return needed_libs(tmp)
    finally:
        tmp.unlink(missing_ok=True)


def dump_entry(index: Index, e: Entry, out: Path) -> None:
    img = Path(e.image)
    out.parent.mkdir(parents=True, exist_ok=True)
    if e.is_link:
        if e.link is None:
            raise RuntimeError(f"cannot read symlink target for {e.path}")
        if out.is_symlink() or out.exists():
            out.unlink()
        os.symlink(e.link, out)
        return
    proc = subprocess.run(
        ["debugfs", "-R", f"dump <{e.inode}> {out}", str(img)],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        check=False,
    )
    if not out.exists():
        raise RuntimeError(
            f"debugfs dump failed for {e.path}: "
            f"{proc.stderr.decode('utf-8', 'replace')}"
        )


def extract(index: Index, out_dir: Path, entries: dict[str, Entry]) -> None:
    for path, e in sorted(entries.items()):
        dest = out_dir / path.lstrip("/")
        dump_entry(index, e, dest)
        if e.is_file:
            os.chmod(dest, 0o755 if e.mode & 0o111 else 0o644)


def entry_sha256(index: Index, e: Entry) -> str:
    fd, name = tempfile.mkstemp(prefix="hapsim_sha_")
    os.close(fd)
    tmp = Path(name)
    tmp.unlink()
    try:
        dump_entry(index, e, tmp)
        h = hashlib.sha256()
        with open(tmp, "rb") as f:
            for chunk in iter(lambda: f.read(1 << 20), b""):
                h.update(chunk)
        return h.hexdigest()
    finally:
        tmp.unlink(missing_ok=True)


def cmd_index(args: argparse.Namespace) -> int:
    index = build_index(Path(args.images).expanduser())
    print(f"{len(index.entries)} entries from {len(index.image_paths)} images")
    if args.grep:
        pat = re.compile(args.grep)
        for p in sorted(index.entries):
            if pat.search(p):
                e = index.entries[p]
                target = f" -> {e.link}" if e.is_link else ""
                print(f"{e.size:>10} {p}{target}")
    return 0


def cmd_closure(args: argparse.Namespace) -> int:
    index = build_index(Path(args.images).expanduser())
    entries = closure(index, args.root, Path(args.cache) if args.cache else None)
    total = 0
    for p, e in sorted(entries.items()):
        total += e.size
        print(f"{e.size:>10} {p}")
    print(f"# {len(entries)} files, {total / 1e6:.1f} MB")
    return 0


def cmd_manifest(args: argparse.Namespace) -> int:
    """Write a closure manifest (paths, sizes, sha256/symlink targets).

    Packaging must consume this manifest rather than a hand-written list:
    the runtime closure contains many duplicate basenames in different
    directories, so a flattened lib directory is not faithful.
    """
    index = build_index(Path(args.images).expanduser())
    entries = closure(index, args.root,
                      Path(args.cache) if args.cache else None)
    files: dict[str, dict] = {}
    for path, e in sorted(entries.items()):
        rec: dict = {"size": e.size, "mode": e.mode & 0o7777}
        if e.is_link:
            rec["type"] = "symlink"
            rec["target"] = e.link
        else:
            rec["type"] = "file"
            rec["sha256"] = entry_sha256(index, e)
        files[path] = rec
    doc = {
        "schemaVersion": 1,
        "roots": args.root,
        "fileCount": len(files),
        "files": files,
    }
    text = json.dumps(doc, indent=1, sort_keys=True) + "\n"
    if args.out:
        Path(args.out).expanduser().write_text(text)
        print(f"wrote {len(files)} entries -> {args.out}")
    else:
        sys.stdout.write(text)
    return 0


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def cmd_verify(args: argparse.Namespace) -> int:
    """Check images (and optionally a sysroot) against a manifest."""
    manifest = json.loads(Path(args.manifest).expanduser().read_text())
    images_dir = resolve_images_dir(Path(args.images).expanduser())
    rc = 0
    checked = 0
    for name, rec in sorted(manifest.get("images", {}).items()):
        f = images_dir / name
        if not f.is_file():
            print(f"MISSING {name} in {images_dir}", file=sys.stderr)
            rc = 1
            continue
        size = f.stat().st_size
        if "size" in rec and size != rec["size"]:
            print(f"SIZE    {name}: manifest {rec['size']}, actual {size}",
                  file=sys.stderr)
            rc = 1
            continue
        got = sha256_file(f)
        checked += 1
        if got != rec.get("sha256"):
            print(f"SHA256  {name}: manifest {rec.get('sha256')}, actual {got}",
                  file=sys.stderr)
            rc = 1
    if args.sysroot:
        base = Path(args.sysroot).expanduser()
        for path, rec in sorted(manifest.get("runtimeLibraries", {}).items()):
            f = base / path.lstrip("/")
            if not f.is_file():
                print(f"MISSING {path} in {base}", file=sys.stderr)
                rc = 1
                continue
            got = sha256_file(f)
            checked += 1
            if got != rec.get("sha256"):
                print(f"SHA256  {path}: manifest {rec.get('sha256')}, "
                      f"actual {got}", file=sys.stderr)
                rc = 1
        ets = manifest.get("etsStdlib")
        if ets:
            f = base / ets["path"].lstrip("/")
            if f.is_file():
                got = sha256_file(f)
                checked += 1
                if got != ets.get("sha256"):
                    print(f"SHA256  {ets['path']}: manifest "
                          f"{ets.get('sha256')}, actual {got}", file=sys.stderr)
                    rc = 1
            else:
                print(f"note: {ets['path']} not extracted (not needed by 1.1)")
    print(f"verified {checked} file(s), rc={rc}")
    return rc


def cmd_extract(args: argparse.Namespace) -> int:
    index = build_index(Path(args.images).expanduser())
    wanted: dict[str, Entry] = {}
    for root in args.closure or []:
        wanted.update(closure(index, [root], None))
    for inc in args.include or []:
        e = index.resolve(inc)
        if e is None:
            print(f"error: not found: {inc}", file=sys.stderr)
            return 1
        wanted[e.path] = e
        # directories expand recursively
        if e.is_dir:
            for p, x in index.entries.items():
                if p == e.path or p.startswith(e.path + "/"):
                    wanted[p] = x
    # A zero-entry extraction is a failure, not a silent no-op: the caller
    # asked for a sysroot and got an empty directory.  This is the normal
    # shape of pointing --images at a deploy dir with only qcow2 overlays.
    if not wanted:
        print(
            "error: extracted 0 entries (reason=extract-empty): "
            "--closure/--include selected nothing; --images must contain "
            "raw system.img (a qcow2-only deploy dir has none)",
            file=sys.stderr,
        )
        return 2
    out = Path(args.out).expanduser()
    extract(index, out, wanted)
    print(f"extracted {len(wanted)} entries -> {out}")
    return 0


def main() -> int:
    if DEBUGFS is None:
        print("error: debugfs not found (e2fsprogs)", file=sys.stderr)
        return 1
    p = argparse.ArgumentParser(description=__doc__)
    sub = p.add_subparsers(dest="cmd", required=True)

    def common(sp: argparse.ArgumentParser) -> None:
        sp.add_argument("--images", default="~/.Huawei/Emulator/deployed/phone7",
                        help="directory holding system.img/vendor.img/sys_prod.img")

    pi = sub.add_parser("index", help="list image contents")
    common(pi)
    pi.add_argument("--grep")
    pi.set_defaults(func=cmd_index)

    pc = sub.add_parser("closure", help="resolve DT_NEEDED closure")
    common(pc)
    pc.add_argument("--root", action="append", required=True)
    pc.add_argument("--cache")
    pc.set_defaults(func=cmd_closure)

    pm = sub.add_parser("manifest", help="closure manifest with sha256")
    common(pm)
    pm.add_argument("--root", action="append", required=True)
    pm.add_argument("--cache")
    pm.add_argument("--out")
    pm.set_defaults(func=cmd_manifest)

    pv = sub.add_parser("verify", help="check images/sysroot against a manifest")
    common(pv)
    pv.add_argument("--manifest", required=True)
    pv.add_argument("--sysroot")
    pv.set_defaults(func=cmd_verify)

    pe = sub.add_parser("extract", help="extract closure into a sysroot")
    common(pe)
    pe.add_argument("--out", required=True)
    pe.add_argument("--closure", action="append")
    pe.add_argument("--include", action="append")
    pe.set_defaults(func=cmd_extract)

    args = p.parse_args()
    return args.func(args)


if __name__ == "__main__":
    raise SystemExit(main())
