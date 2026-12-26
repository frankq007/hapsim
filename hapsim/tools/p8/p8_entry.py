#!/usr/bin/env python3
"""P8-B entry gate: execute the committed complex HAP's Index record on the
image 1.1 runtime with the P8-B facade and assert the first static frame.

Two modes, one gate (wired through tests/integration/p8-facade-entry.sh):

  strict (default)   exit 0 only when the entry runs with no pending
                     exception AND the first-frame tree assertions pass;
                     otherwise print HAPSIM-P8-ENTRY-STRICT-RED and exit 1.

  --baseline FILE    ratchet.  Read the committed baseline and compare the
                     observed state (missing name/stage or ok+tree) exactly.
                     A changed missing name, an early success, or a changed
                     tree is HAPSIM-P8-ENTRY-BASELINE-MISMATCH, exit 1.

The gate is red until the facade owns the real global surface; the baseline
records only what the host actually observed, never a hand-written name.

Fixed tokens:
    HAPSIM-P8-ENTRY-START record=... ohm=...
    HAPSIM-P8-ENTRY-MISSING name=<name> stage=<n>
    HAPSIM-P8-ENTRY-TREE n=<n> text="<required title>|<required item>"
    HAPSIM-P8-ENTRY-ASSERT-FAIL reason=...
    HAPSIM-P8-ENTRY-OK record=... n=...
    HAPSIM-P8-ENTRY-STRICT-RED reason=...
    HAPSIM-P8-ENTRY-BASELINE-OK state=...
    HAPSIM-P8-ENTRY-BASELINE-MISMATCH expected=... observed=...
    HAPSIM-P8-ENTRY-BASELINE-MISMATCH expected=duplicate-key observed=<key>
    HAPSIM-P8-ENTRY-SKIPPED reason=...        (prerequisite missing, exit 2)

The HAP, record and replay contracts are not modified: the gate reads the
committed HAP's sha256 sidecar and extracts ets/modules.abc to a scratch
directory.  The facade is installed only because the gate passes
--hapsim-p8-facade to tools/p8/entry_host; the default engine path is
untouched.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import zipfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]

HAP = REPO / "tools" / "apps" / "complex" / "dist" / "entry-default-signed.hap"
RECORD = "entry.src.main.ets.pages.Index"
# The committed modules.abc stores the record key with ampersands:
#   &entry/src/main/ets/pages/Index&
# This is the ohm URL that actually resolves the record on the image runtime.
OHM = "@bundle:&entry/src/main/ets/pages/Index&"

# First-frame expectations from tools/apps/complex/entry/src/main/ets/pages/
# Index.ets: `Text('P6 COMPLEX HOME')` at line 38 and the ForEach rows at
# lines 80-82 (`Button(`OPEN ${item}`)`) over the default items
# ['alpha', 'bravo', 'charlie', 'delta', 'echo'] (line 22).
EXPECTED_TITLE = "P6 COMPLEX HOME"
EXPECTED_ITEMS = ["OPEN alpha", "OPEN bravo", "OPEN charlie", "OPEN delta",
                  "OPEN echo"]

# The real tree has 22 nodes: Column, 8 fixed children, List+ForEach, and five
# ListItem>Button rows.  An empty/placeholder Column>Text tree is 2 or 3
# nodes, so 12 rejects a stub while leaving room for minor node bookkeeping.
MIN_NODES = 12

ENTRY_TIMEOUT = 30
TOTAL_BUDGET = 120.0

DEFAULT_DISASM = "/opt/command-line-tools/sdk/default/openharmony/toolchains/ark_disasm"
DEFAULT_ES2ABC = (
    "/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/"
    "ets-loader/bin/ark/build/bin/es2abc"
)
DEFAULT_CLANG = (
    "/opt/command-line-tools/sdk/default/openharmony/native/llvm/bin/"
    "x86_64-unknown-linux-ohos-clang"
)

TREE_RE = re.compile(
    r"^HAPSIM-VIEW-TREE n=(\d+) types=(\S+) text=(.*) appStarted=false$"
)
QUOTED_RE = re.compile(r'"([^"]*)"')
NOT_DEFINED_RE = re.compile(r"^([A-Za-z_$][A-Za-z0-9_$]*) is not defined$")


class PrereqMissing(RuntimeError):
    pass


class GateRed(RuntimeError):
    pass


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def verify_hap() -> str:
    if not HAP.is_file():
        raise PrereqMissing("HAPSIM-P8-ENTRY-SKIPPED reason=hap-missing")
    sidecar = HAP.with_name(HAP.name + ".sha256")
    if not sidecar.is_file():
        raise PrereqMissing("HAPSIM-P8-ENTRY-SKIPPED reason=hap-sha-missing")
    want = sidecar.read_text(encoding="utf-8").split()[0].strip().lower()
    got = sha256_file(HAP)
    if want != got:
        raise GateRed("HAPSIM-P8-ENTRY-ASSERT-FAIL reason=hap-sha-mismatch")
    return got


def image_libpath(sysroot: Path) -> str:
    """Same LD_LIBRARY_PATH order as `hapsim run --config-only`; the dev
    sysroot keeps libffrt under lib64/ndk, so prepend that when lib64 lacks
    it (the p5d0 host-pack overlay does the same with a symlink)."""
    h = sysroot / "system"
    parts = [
        h / "lib64",
        h / ".." / "vendor" / "lib64",
        h / ".." / "vendor" / "lib64" / "chipsetsdk",
        h / ".." / "vendor" / "lib64" / "chipset-sdk",
        h / "lib64" / "chipset-pub-sdk",
        h / "lib64" / "chipset-sdk",
        h / "lib64" / "platformsdk",
        h / "lib64" / "priv-platformsdk",
        h / "lib64" / "priv-module",
        h / "lib64" / "module",
        h / "lib64" / "module" / "data",
        h / "lib64" / "module" / "multimedia",
        h / "lib64" / "module" / "security",
        h / ".." / "lib64",
        h / "lib64" / "llndk",
        h / "lib64" / "chipset-sdk-sp",
        h / ".." / "vendor" / "lib64" / "chipset-sdk-sp",
        h / "lib64" / "module" / "ani",
    ]
    ndk = h / "lib64" / "ndk"
    if (h / "lib64" / "libffrt.so").is_file():
        extra = []
    elif (ndk / "libffrt.so").is_file():
        extra = [ndk]
    else:
        raise PrereqMissing("HAPSIM-P8-ENTRY-SKIPPED reason=libffrt-missing")
    return ":".join(str(p) for p in extra + parts)


def prerequisites() -> dict[str, Path]:
    sysroot = Path(os.environ.get("HAPSIM_IMAGE_SYSROOT",
                                  REPO / ".work" / "sysroot"))
    loader = sysroot / "system" / "lib" / "ld-musl-x86_64.so.1"
    ark = sysroot / "system" / "lib64" / "platformsdk" / "libark_jsruntime.so"
    if not loader.is_file() or not ark.is_file():
        raise PrereqMissing("HAPSIM-P8-ENTRY-SKIPPED reason=image-sysroot")
    es2abc = Path(os.environ.get("ES2ABC", DEFAULT_ES2ABC))
    clang = Path(os.environ.get("OHOS_CLANG", DEFAULT_CLANG))
    if not es2abc.is_file():
        raise PrereqMissing("HAPSIM-P8-ENTRY-SKIPPED reason=es2abc")
    if not clang.is_file():
        raise PrereqMissing("HAPSIM-P8-ENTRY-SKIPPED reason=ohos-clang")
    return {"sysroot": sysroot, "loader": loader, "ark": ark,
            "es2abc": es2abc, "clang": clang}


def extract_modules(scratch: Path) -> Path:
    dest = scratch / "modules.abc"
    try:
        with zipfile.ZipFile(HAP) as zf:
            with zf.open("ets/modules.abc") as src, dest.open("wb") as out:
                shutil.copyfileobj(src, out)
    except (zipfile.BadZipFile, KeyError) as exc:
        raise GateRed(
            "HAPSIM-P8-ENTRY-ASSERT-FAIL reason=modules-abc-missing detail=%s"
            % exc
        )
    return dest


def run_checked(cmd: list[str], env: dict | None = None,
                timeout: int = 60) -> subprocess.CompletedProcess:
    try:
        return subprocess.run(cmd, capture_output=True, text=True, env=env,
                              timeout=timeout)
    except subprocess.TimeoutExpired:
        raise GateRed("HAPSIM-P8-ENTRY-ASSERT-FAIL reason=build-timeout")


def build_artifacts(prereq: dict[str, Path], scratch: Path) -> tuple[Path, Path]:
    env = os.environ.copy()
    env["ES2ABC"] = str(prereq["es2abc"])
    facade = scratch / "hapsim-p8-facade.abc"
    proc = run_checked([str(REPO / "arkts" / "p8" / "build.sh"), str(facade)],
                       env=env)
    if proc.returncode != 0 or not facade.is_file():
        raise GateRed("HAPSIM-P8-ENTRY-ASSERT-FAIL reason=facade-build")
    host = scratch / "entry_host"
    env = os.environ.copy()
    env["OHOS_CLANG"] = str(prereq["clang"])
    env["HAPSIM_IMAGE_SYSROOT"] = str(prereq["sysroot"])
    # Build directly to scratch so a gate run leaves no binary in the repo.
    env["OUT"] = str(host)
    proc = run_checked(
        [str(REPO / "tools" / "p8" / "build-entry-host.sh")], env=env
    )
    if proc.returncode != 0 or not host.is_file():
        raise GateRed("HAPSIM-P8-ENTRY-ASSERT-FAIL reason=host-build")
    return facade, host


def run_entry(prereq: dict[str, Path], facade: Path, host: Path,
              modules: Path) -> tuple[int, str]:
    env = os.environ.copy()
    env["LD_LIBRARY_PATH"] = image_libpath(prereq["sysroot"])
    cmd = [str(host), "--lib", str(prereq["ark"]),
           "--modules", str(modules), "--ohm", OHM,
           "--hapsim-p8-facade", str(facade)]
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, env=env,
                              timeout=ENTRY_TIMEOUT)
    except subprocess.TimeoutExpired:
        return 124, "HAPSIM-P8-ENTRY-TIMEOUT budget=%ds" % ENTRY_TIMEOUT
    return proc.returncode, (proc.stdout or "") + (proc.stderr or "")


def parse_observation(rc: int, log: str) -> dict:
    lines = log.splitlines()
    obs = {"state": "unknown", "missing": "", "stage": "",
           "n": None, "texts": [], "text_field": "", "rc": rc}

    facade_line = next((l for l in lines
                        if l.startswith("HAPSIM-P8-ENTRY-HOST FACADE")), "")
    if "ok=1 pending=0" not in facade_line:
        obs["state"] = "facade-fail"
        return obs

    exc = next((l for l in lines
                if l.startswith("HAPSIM-P8-ENTRY-EXCEPTION")), "")
    match = re.search(r'message="([^"]*)"', exc)
    message = match.group(1) if match else ""
    not_defined = NOT_DEFINED_RE.match(message)
    if not_defined:
        obs["state"] = "missing"
        obs["missing"] = not_defined.group(1)
        obs["stage"] = "1"
        return obs

    tree_line = next((l for l in lines if l.startswith("HAPSIM-VIEW-TREE ")),
                     "")
    parsed = TREE_RE.match(tree_line)
    if parsed:
        obs["n"] = int(parsed.group(1))
        obs["text_field"] = parsed.group(3)
        obs["texts"] = QUOTED_RE.findall(parsed.group(3))

    module_line = next((l for l in lines
                        if l.startswith("HAPSIM-P8-ENTRY-HOST MODULE")), "")
    if obs["n"] is not None and "ok=1 pending=0" in module_line and rc == 0:
        obs["state"] = "ok"
    elif "reason=record-not-found" in log:
        obs["state"] = "record-not-found"
    elif "EXCEPTION" in log:
        obs["state"] = "exception"
    else:
        obs["state"] = "fail"
    return obs


def tree_assert_failures(obs: dict) -> list[str]:
    reasons = []
    if obs["n"] is None:
        reasons.append("no-tree")
        return reasons
    if obs["n"] < MIN_NODES:
        reasons.append("n<%.0f" % MIN_NODES)
    if EXPECTED_TITLE not in obs["texts"]:
        reasons.append("title-missing")
    open_rows = [t for t in obs["texts"] if t.startswith("OPEN ")]
    if open_rows[:len(EXPECTED_ITEMS)] != EXPECTED_ITEMS:
        reasons.append("items-order")
    if EXPECTED_ITEMS[0] not in obs["texts"]:
        reasons.append("OPEN-alpha-missing")
    return reasons


def describe(obs: dict) -> str:
    if obs["state"] == "missing":
        return "missing:%s" % obs["missing"]
    if obs["state"] == "ok":
        return "ok:n=%d" % obs["n"]
    return obs["state"]


def read_baseline(path: Path) -> dict[str, str]:
    if not path.is_file():
        raise PrereqMissing("HAPSIM-P8-ENTRY-SKIPPED reason=baseline-missing")
    facts: dict[str, str] = {}
    with path.open(encoding="utf-8") as fh:
        for lineno, raw in enumerate(fh, 1):
            line = raw.strip()
            if not line or line.startswith("#"):
                continue
            parts = line.split("\t")
            if len(parts) != 2 or not parts[0]:
                raise GateRed(
                    "HAPSIM-P8-ENTRY-BASELINE-MISMATCH expected=tsv "
                    "observed=bad-line-%d" % lineno
                )
            if parts[0] in facts:
                # Same rule as P8-A: a duplicate key could hide a changed
                # value or a set difference, so reject it outright.
                raise GateRed(
                    "HAPSIM-P8-ENTRY-BASELINE-MISMATCH expected=duplicate-key "
                    "observed=%s" % parts[0]
                )
            facts[parts[0]] = parts[1]
    if "state" not in facts:
        raise GateRed(
            "HAPSIM-P8-ENTRY-BASELINE-MISMATCH expected=state "
            "observed=absent"
        )
    return facts


def baseline_compare(facts: dict[str, str], obs: dict) -> str | None:
    """Return a mismatch description, or None when the ratchet matches."""
    if facts.get("record") not in (None, RECORD):
        return "record=%s" % facts.get("record")
    if facts.get("ohm") not in (None, OHM):
        return "ohm=%s" % facts.get("ohm")
    want = facts["state"]
    if want == "missing":
        if obs["state"] != "missing":
            return "state=%s want=missing" % obs["state"]
        if obs["missing"] != facts.get("missing"):
            return "missing=%s want=%s" % (obs["missing"],
                                           facts.get("missing"))
        if obs["stage"] != facts.get("stage"):
            return "stage=%s want=%s" % (obs["stage"], facts.get("stage"))
        return None
    if want == "ok":
        if obs["state"] != "ok":
            return "state=%s want=ok" % obs["state"]
        if tree_assert_failures(obs):
            return "tree-assert=%s" % ",".join(tree_assert_failures(obs))
        if str(obs["n"]) != facts.get("tree_n"):
            return "tree_n=%s want=%s" % (obs["n"], facts.get("tree_n"))
        got_sha = hashlib.sha256(obs["text_field"].encode()).hexdigest()
        if got_sha != facts.get("tree_text_sha256"):
            return "tree_text_sha256=%s want=%s" % (
                got_sha, facts.get("tree_text_sha256"))
        return None
    return "baseline-state=%s" % want


def main() -> int:
    parser = argparse.ArgumentParser(add_help=True)
    parser.add_argument("--baseline")
    args = parser.parse_args()

    started = time.monotonic()
    scratch = Path(tempfile.mkdtemp(prefix="hapsim-p8-entry."))
    try:
        prereq = prerequisites()
        verify_hap()
        modules = extract_modules(scratch)
        print("HAPSIM-P8-ENTRY-START record=%s ohm=%s" % (RECORD, OHM))
        facade, host = build_artifacts(prereq, scratch)
        rc, log = run_entry(prereq, facade, host, modules)
        for line in log.splitlines():
            if line.startswith("HAPSIM-P8-"):
                print(line)
        obs = parse_observation(rc, log)

        if obs["state"] == "missing":
            print("HAPSIM-P8-ENTRY-MISSING name=%s stage=%s"
                  % (obs["missing"], obs["stage"]))
        if obs["n"] is not None:
            print('HAPSIM-P8-ENTRY-TREE n=%d text="%s|%s"'
                  % (obs["n"], EXPECTED_TITLE, EXPECTED_ITEMS[0]))

        if args.baseline:
            facts = read_baseline(Path(args.baseline))
            mismatch = baseline_compare(facts, obs)
            if mismatch is not None:
                print("HAPSIM-P8-ENTRY-BASELINE-MISMATCH expected=%s "
                      "observed=%s" % (facts["state"], mismatch))
                return 1
            print("HAPSIM-P8-ENTRY-BASELINE-OK state=%s"
                  % describe(obs))
            return 0

        if obs["state"] != "ok":
            print("HAPSIM-P8-ENTRY-STRICT-RED reason=%s"
                  % describe(obs).replace(":", "-"))
            return 1
        failures = tree_assert_failures(obs)
        if failures:
            print("HAPSIM-P8-ENTRY-ASSERT-FAIL reason=%s"
                  % ",".join(failures))
            print("HAPSIM-P8-ENTRY-STRICT-RED reason=assert")
            return 1
        print("HAPSIM-P8-ENTRY-OK record=%s n=%d" % (RECORD, obs["n"]))
        return 0
    except PrereqMissing as exc:
        print(str(exc))
        return 2
    except GateRed as exc:
        print(str(exc))
        return 1
    finally:
        shutil.rmtree(scratch, ignore_errors=True)
        # The shell wrapper enforces the 120 s budget with `timeout`; this
        # keeps the measured time visible for debugging without changing a
        # completed verdict.
        elapsed = time.monotonic() - started
        if elapsed > TOTAL_BUDGET:
            print("HAPSIM-P8-ENTRY-BUDGET elapsed=%ds limit=%ds"
                  % (int(elapsed), int(TOTAL_BUDGET)))


if __name__ == "__main__":
    sys.exit(main())
