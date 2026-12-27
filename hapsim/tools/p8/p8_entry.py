#!/usr/bin/env python3
"""P8-C entry gate: drive the *product* CLI to the committed HAP's Index first
frame and assert it.

The gate no longer builds a test-only host.  It builds the real artifacts
(`target/debug/hapsim`, `native/engine/out/hapsim_engine_ohos`, and the P8
preload abc from the single shared `arkts/facade/facade.js`) and runs:

    hapsim run com.hapsim.p6complex --hap <committed HAP>
        --entry-ohm '@bundle:&entry/src/main/ets/pages/Index&'
        --entry-preload-abc <preload.abc> ...

so the path under test is exactly the product path: CLI -> launcher.conf ->
engine/runtime-shim -> preload script -> HAP's own ets/modules.abc record.

Two modes, one gate (wired through tests/integration/p8-facade-entry.sh):

  strict (default)   exit 0 only when the entry runs with no pending
                     exception AND the first-frame tree assertions pass;
                     otherwise print HAPSIM-P8-ENTRY-STRICT-RED and exit 1.

  --baseline FILE    ratchet.  Read the committed baseline and compare the
                     observed state (missing name/stage or ok+tree) exactly.
                     A changed missing name, an early success, or a changed
                     tree is HAPSIM-P8-ENTRY-BASELINE-MISMATCH, exit 1.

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
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]

HAP = REPO / "tools" / "apps" / "complex" / "dist" / "entry-default-signed.hap"
BUNDLE = "com.hapsim.p6complex"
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

# The real tree has exactly 22 nodes (Column, 8 fixed children, List+ForEach,
# and five ListItem>Button rows).  Requiring n>=22 is the P8-C product-entry
# guard: a placeholder Column>Text tree cannot pass.
MIN_NODES = 22

ENTRY_TIMEOUT = 60
TOTAL_BUDGET = 120.0

DEFAULT_ES2ABC = (
    "/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/"
    "ets-loader/bin/ark/build/bin/es2abc"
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
    sysroot keeps libffrt under lib64/ndk, so prepend that when lib64 lacks it.
    The CLI's engine spawn inherits this environment (the shim is not
    injected), so the engine and libark resolve their dependencies."""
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


def find_cargo() -> tuple[list[str], dict]:
    env = os.environ.copy()
    toolchain = REPO / ".work" / "toolchain"
    cargo = os.environ.get("CARGO")
    if cargo:
        return [cargo], env
    which = shutil.which("cargo")
    if which:
        return [which], env
    local = toolchain / "cargo" / "bin" / "cargo"
    if local.is_file():
        env["RUSTUP_HOME"] = str(toolchain / "rustup")
        env["CARGO_HOME"] = str(toolchain / "cargo")
        return [str(local)], env
    raise PrereqMissing("HAPSIM-P8-ENTRY-SKIPPED reason=cargo")


def prerequisites() -> dict:
    sysroot = Path(os.environ.get("HAPSIM_IMAGE_SYSROOT",
                                  REPO / ".work" / "sysroot"))
    loader = sysroot / "system" / "lib" / "ld-musl-x86_64.so.1"
    ark = sysroot / "system" / "lib64" / "platformsdk" / "libark_jsruntime.so"
    if not loader.is_file() or not ark.is_file():
        raise PrereqMissing("HAPSIM-P8-ENTRY-SKIPPED reason=image-sysroot")
    es2abc = Path(os.environ.get("ES2ABC", DEFAULT_ES2ABC))
    if not es2abc.is_file():
        raise PrereqMissing("HAPSIM-P8-ENTRY-SKIPPED reason=es2abc")
    cargo, cargo_env = find_cargo()
    return {"sysroot": sysroot, "es2abc": es2abc, "cargo": cargo,
            "cargo_env": cargo_env}


def run_checked(cmd: list[str], env: dict | None = None,
                timeout: int = 180) -> subprocess.CompletedProcess:
    try:
        return subprocess.run(cmd, capture_output=True, text=True, env=env,
                              timeout=timeout)
    except subprocess.TimeoutExpired:
        raise GateRed("HAPSIM-P8-ENTRY-ASSERT-FAIL reason=build-timeout")


def host_pack(sysroot: Path, scratch: Path) -> Path:
    """P3's dev-sysroot libffrt overlay: the documented runtime order has no
    ndk entry, so a full image has libffrt under /system/lib64.  When the dev
    sysroot keeps it in ndk, build a symlink forest so ${H} resolves the same
    libraries the engine expects."""
    src = sysroot / "system"
    if (src / "lib64" / "libffrt.so").is_file():
        return src
    if not (src / "lib64" / "ndk" / "libffrt.so").is_file():
        raise PrereqMissing("HAPSIM-P8-ENTRY-SKIPPED reason=libffrt-missing")
    overlay = scratch / "host"
    (overlay / "lib64").mkdir(parents=True, exist_ok=True)
    for entry in src.iterdir():
        if entry.name == "lib64":
            continue
        (overlay / entry.name).symlink_to(entry)
    for entry in (src / "lib64").iterdir():
        if entry.name == "libffrt.so":
            continue
        (overlay / "lib64" / entry.name).symlink_to(entry)
    (overlay / "lib64" / "libffrt.so").symlink_to(
        src / "lib64" / "ndk" / "libffrt.so")
    return overlay


def build_artifacts(prereq: dict, scratch: Path,
                    shell: Path | None = None,
                    with_mocks: bool = True
                    ) -> tuple[Path, Path, Path, Path | None]:
    cargo, cargo_env = prereq["cargo"], prereq["cargo_env"]
    proc = run_checked(cargo + ["build", "-q", "-p", "hapsim-cli"],
                       env=cargo_env)
    if proc.returncode != 0:
        raise GateRed("HAPSIM-P8-ENTRY-ASSERT-FAIL reason=cli-build")
    cli = REPO / "target" / "debug" / "hapsim"
    if not cli.is_file():
        raise GateRed("HAPSIM-P8-ENTRY-ASSERT-FAIL reason=cli-missing")
    proc = run_checked([str(REPO / "native" / "engine" / "build-ohos.sh")])
    engine = REPO / "native" / "engine" / "out" / "hapsim_engine_ohos"
    if proc.returncode != 0 or not engine.is_file():
        raise GateRed("HAPSIM-P8-ENTRY-ASSERT-FAIL reason=engine-build")
    env = os.environ.copy()
    env["ES2ABC"] = str(prereq["es2abc"])
    preload = scratch / ("hapsim-p8-preload.abc" if shell is None
                         else "hapsim-p8-driver.abc")
    build_cmd = [str(REPO / "arkts" / "p8" / "build.sh"), str(preload)]
    if shell is not None:
        build_cmd.append(str(shell))
    proc = run_checked(build_cmd, env=env)
    if proc.returncode != 0 or not preload.is_file():
        raise GateRed("HAPSIM-P8-ENTRY-ASSERT-FAIL reason=preload-build")
    # P8-E: the entry gate runs with the runtime's kit-mock registration
    # active, so the first frame is proven under the product registration
    # shape.  The mock abc is rebuilt from the committed arkts/mocks sources
    # and its committed sha256 sidecar is verified by build.sh.
    if not with_mocks:
        # A caller supplying its own abc (the pushUrl mutation drill) must not
        # trigger the canonical build: the mutated source would fail the
        # committed sha256 sidecar check, which is the point of the drill.
        return cli, engine, preload, None
    mocks = scratch / "hapsim-p8-mocks.abc"
    proc = run_checked([str(REPO / "arkts" / "mocks" / "build.sh"),
                        str(mocks)], env=env)
    if proc.returncode != 0 or not mocks.is_file():
        raise GateRed("HAPSIM-P8-ENTRY-ASSERT-FAIL reason=mocks-build")
    return cli, engine, preload, mocks


def run_entry(prereq: dict, cli: Path, engine: Path, preload: Path,
              scratch: Path, host: Path, *, hap: Path | None = None,
              bundle: str | None = None, ohm: str | None = None,
              instance: str = "p8-entry",
              mocks: Path | None = None) -> tuple[int, str]:
    sysroot = prereq["sysroot"]
    data_root = scratch / "data"
    env = os.environ.copy()
    env["LD_LIBRARY_PATH"] = image_libpath(sysroot)
    cmd = [
        str(cli), "run", bundle or BUNDLE,
        "--hap", str(hap or HAP),
        "--entry-ohm", ohm or OHM,
        "--entry-preload-abc", str(preload),
        "--instance", instance,
        "--data-root", str(data_root),
        "--host", str(host),
        "--sysroot", str(sysroot),
        "--engine", str(engine),
    ]
    if mocks is not None:
        # Insert right after the preload so the conf keeps its key order.
        pos = cmd.index("--instance")
        cmd[pos:pos] = ["--entry-mocks-abc", str(mocks)]
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, env=env,
                              timeout=ENTRY_TIMEOUT)
    except subprocess.TimeoutExpired:
        return 124, "HAPSIM-P8-ENTRY-TIMEOUT budget=%ds" % ENTRY_TIMEOUT
    return proc.returncode, (proc.stdout or "") + "\n" + (proc.stderr or "")


def parse_observation(rc: int, log: str) -> dict:
    lines = log.splitlines()
    obs = {"state": "unknown", "missing": "", "stage": "",
           "n": None, "texts": [], "text_field": "", "rc": rc,
           "mocks": False}

    # P8-E: the entry gate runs with the kit-mock registration active, so the
    # first frame is observed under the product registration shape.  A missing
    # MOCKS-OK is a gate failure of its own, never a silently different run.
    obs["mocks"] = any(l.startswith("HAPSIM-P8-MOCKS-OK") for l in lines)

    # The shared facade runs first; its own roster check is the outer guard.
    if any(l.startswith("HAPSIM-P8-FACADE-FAIL") for l in lines):
        obs["state"] = "facade-fail"
        return obs
    if not any(l.startswith("HAPSIM-P8-FACADE-OK") for l in lines):
        # The preload never completed (config/preload failure, engine error).
        if "reason=entry-preload-" in log or "reason=abc-" in log:
            obs["state"] = "preload-fail"
        else:
            obs["state"] = "facade-fail"
        return obs

    # The product engine prints the module exception (name/message) from the
    # shim; a missing global is the committed record's own ReferenceError.
    exc = next((l for l in lines if l.startswith("HAPSIM-ENTRY-EXCEPTION")), "")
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

    if obs["n"] is not None and "HAPSIM-ENTRY-OK " in log and rc == 0:
        obs["state"] = "ok"
    elif "reason=entry-record-missing" in log:
        obs["state"] = "record-not-found"
    elif "reason=entry-preload-" in log:
        obs["state"] = "preload-fail"
    elif exc:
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
        reasons.append("n<%d" % MIN_NODES)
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
        host = host_pack(prereq["sysroot"], scratch)
        print("HAPSIM-P8-ENTRY-START record=%s ohm=%s" % (RECORD, OHM))
        cli, engine, preload, mocks = build_artifacts(prereq, scratch)
        rc, log = run_entry(prereq, cli, engine, preload, scratch, host,
                            mocks=mocks)
        # Echo the facade's own event lines (FACADE-OK/TREE/FRAME/FAIL), as the
        # P8-B host did: the mutation drill and a reviewer both need to see
        # which layer failed, not only the gate's synthesized verdict.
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
        failures = []
        # Acceptance A: the gate must prove the first frame is unchanged with
        # the kit-mock registration active, not merely that the flags were
        # accepted.
        if not obs["mocks"]:
            failures.append("mocks-inactive")
        failures.extend(tree_assert_failures(obs))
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
        elapsed = time.monotonic() - started
        if elapsed > TOTAL_BUDGET:
            print("HAPSIM-P8-ENTRY-BUDGET elapsed=%ds limit=%ds"
                  % (int(elapsed), int(TOTAL_BUDGET)))


if __name__ == "__main__":
    sys.exit(main())
