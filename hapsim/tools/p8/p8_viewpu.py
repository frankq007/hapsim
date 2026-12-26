#!/usr/bin/env python3
"""P8-D ViewPU semantics gate.

Drives the *product* entry path (CLI -> launcher.conf -> engine/runtime-shim
-> shared facade preload -> a committed HAP record) twice:

  1. the committed P6 complex HAP's ``pages/Index`` with a gate driver shell
     (arkts/p8/driver-complex.js) that changes one real @State and mutates the
     ForEach array (add/remove);
  2. the committed ViewPU fixture HAP (tools/apps/viewpu, unsigned) with
     arkts/p8/driver-viewpu.js for if/else, @Prop, @Link, ForEach and
     aboutToAppear/aboutToDisappear.

Both driver shells are compiled by arkts/p8/build.sh ahead of the *same*
arkts/facade/facade.js that the production arkts/p8/preload.js uses; there is
no test-only facade copy.  The facade flushes the UITree after every driver
step, so the gate asserts before/after snapshots rather than "no error".

Modes (wired through tests/integration/p8-facade-viewpu.sh):

  strict (default)  run both scenarios, assert every snapshot, print typed
                    HAPSIM-P8-VIEWPU-* tokens; exit 1 on any mismatch.
  --baseline FILE   additionally compare the observed n/text-sha facts with
                    the committed ratchet (tools/p8/viewpu-expected.tsv).
  --emit-baseline   print the canonical key<TAB>value facts for a real run
                    (used to regenerate the baseline; does not compare).

Fixed tokens:
    HAPSIM-P8-VIEWPU-START complex=... fixture=...
    HAPSIM-P8-VIEWPU-FIRST n=<n>
    HAPSIM-P8-VIEWPU-STATE n=<n> text="<P6-COUNT: 1>"
    HAPSIM-P8-VIEWPU-LIST-ADD n=<n>
    HAPSIM-P8-VIEWPU-LIST-REMOVE n=<n>
    HAPSIM-P8-VIEWPU-IF-ELSE n=<n> text="<BRANCH other>"
    HAPSIM-P8-VIEWPU-PROP-LINK n=<n> text="<PROP beta|CHILD beta|LINK 5>"
    HAPSIM-P8-VIEWPU-LIFECYCLE aboutToAppear=<...> aboutToDisappear=<0|1>
    HAPSIM-P8-VIEWPU-ASSERT-FAIL reason=...
    HAPSIM-P8-VIEWPU-STRICT-RED reason=...
    HAPSIM-P8-VIEWPU-BASELINE-OK state=...
    HAPSIM-P8-VIEWPU-BASELINE-MISMATCH expected=... observed=...
    HAPSIM-P8-VIEWPU-SKIPPED reason=...       (prerequisite missing, exit 2)
    HAPSIM-P8-VIEWPU-OK frames=...
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]


def _load_entry_module():
    spec = importlib.util.spec_from_file_location(
        "hapsim_p8_entry", REPO / "tools" / "p8" / "p8_entry.py")
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


p8e = _load_entry_module()

COMPLEX_HAP = p8e.HAP
COMPLEX_BUNDLE = p8e.BUNDLE
COMPLEX_OHM = p8e.OHM
COMPLEX_RECORD = p8e.RECORD
COMPLEX_SHELL = REPO / "arkts" / "p8" / "driver-complex.js"

FIXTURE_HAP = (REPO / "tools" / "apps" / "viewpu" / "dist" /
               "entry-default-unsigned.hap")
FIXTURE_BUNDLE = "com.hapsim.p8viewpu"
FIXTURE_OHM = "@bundle:&entry/src/main/ets/pages/Index&"
FIXTURE_RECORD = "entry.src.main.ets.pages.Index"
FIXTURE_SHELL = REPO / "arkts" / "p8" / "driver-viewpu.js"

RUN_TIMEOUT = 60
TOTAL_BUDGET = 120.0

TREE_RE = p8e.TREE_RE
QUOTED_RE = p8e.QUOTED_RE
LIFECYCLE_RE = re.compile(
    r"^HAPSIM-P8-LIFECYCLE aboutToAppear=(\S*) aboutToDisappear=(\S+)$")

COMPLEX_TITLE = p8e.EXPECTED_TITLE
COMPLEX_ITEMS = p8e.EXPECTED_ITEMS
FIXTURE_ROWS = ["ROW one", "ROW two", "ROW three"]


class GateRed(RuntimeError):
    pass


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def verify_hap(path: Path, skip_token: str) -> None:
    if not path.is_file():
        raise p8e.PrereqMissing(
            "HAPSIM-P8-VIEWPU-SKIPPED reason=%s" % skip_token)
    sidecar = path.with_name(path.name + ".sha256")
    if not sidecar.is_file():
        raise p8e.PrereqMissing(
            "HAPSIM-P8-VIEWPU-SKIPPED reason=%s-sha-missing" % skip_token)
    want = sidecar.read_text(encoding="utf-8").split()[0].strip().lower()
    got = sha256_file(path)
    if want != got:
        raise GateRed(
            "HAPSIM-P8-VIEWPU-ASSERT-FAIL reason=%s-sha-mismatch" % skip_token)


def build_preload(prereq: dict, scratch: Path, shell: Path,
                  name: str) -> Path:
    env = os.environ.copy()
    env["ES2ABC"] = str(prereq["es2abc"])
    out = scratch / name
    proc = p8e.run_checked(
        [str(REPO / "arkts" / "p8" / "build.sh"), str(out), str(shell)],
        env=env)
    if proc.returncode != 0 or not out.is_file():
        raise GateRed(
            "HAPSIM-P8-VIEWPU-ASSERT-FAIL reason=preload-build detail=%s"
            % shell.name)
    return out


def parse_frames(log: str) -> list[dict]:
    frames = []
    for line in log.splitlines():
        parsed = TREE_RE.match(line)
        if not parsed:
            continue
        frames.append({
            "n": int(parsed.group(1)),
            "types": parsed.group(2),
            "text_field": parsed.group(3),
            "texts": QUOTED_RE.findall(parsed.group(3)),
        })
    return frames


def run_scenario(prereq: dict, cli: Path, engine: Path, host: Path,
                 scratch: Path, *, hap: Path, bundle: str, ohm: str,
                 preload: Path, instance: str) -> tuple[int, list[dict], str]:
    rc, log = p8e.run_entry(prereq, cli, engine, preload, scratch, host,
                            hap=hap, bundle=bundle, ohm=ohm,
                            instance=instance)
    frames = parse_frames(log)
    lifecycle = ""
    for line in log.splitlines():
        match = LIFECYCLE_RE.match(line)
        if match:
            lifecycle = "aboutToAppear=%s aboutToDisappear=%s" % (
                match.group(1), match.group(2))
    return rc, frames, lifecycle


def open_rows(texts: list[str]) -> list[str]:
    return [t for t in texts if t.startswith("OPEN ")]


def row_texts(texts: list[str]) -> list[str]:
    return [t for t in texts if t.startswith("ROW ")]


def requirement(condition: bool, reasons: list[str], reason: str) -> None:
    if not condition:
        reasons.append(reason)


def assert_complex(frames: list[dict]) -> list[str]:
    reasons = []
    if len(frames) != 4:
        return ["frames=%d-want-4" % len(frames)]
    first, state, added, removed = frames

    requirement(first["n"] >= p8e.MIN_NODES, reasons, "first-n<22")
    requirement(COMPLEX_TITLE in first["texts"], reasons, "first-title")
    requirement(open_rows(first["texts"])[:len(COMPLEX_ITEMS)] == COMPLEX_ITEMS,
                reasons, "first-items")

    # One real @State change: the two nodes that read `count` update, no
    # sibling changes and no node is added/removed.
    requirement(state["n"] == first["n"], reasons, "state-n-changed")
    requirement("P6-COUNT: 1" in state["texts"], reasons, "state-count-text")
    requirement("TAP (1)" in state["texts"], reasons, "state-tap-text")
    requirement("P6-COUNT: 0" not in state["texts"], reasons, "state-old-count")
    requirement("TAP (0)" not in state["texts"], reasons, "state-old-tap")
    requirement(state["texts"].count("P6-LOCALE:") == 1 and
                "P6-ASYNC: pending" in state["texts"],
                reasons, "state-sibling-churn")

    # ForEach add: one ListItem>Button row pair appears, in order.
    requirement(added["n"] == first["n"] + 2, reasons, "add-n")
    requirement(open_rows(added["texts"]) ==
                COMPLEX_ITEMS + ["OPEN foxtrot"], reasons, "add-items")
    requirement("P6-COUNT: 1" in added["texts"], reasons, "add-lost-state")

    # ForEach remove: slice(0,4) drops echo and foxtrot.
    requirement(removed["n"] == first["n"] - 2, reasons, "remove-n")
    requirement(open_rows(removed["texts"]) == COMPLEX_ITEMS[:4],
                reasons, "remove-items")
    return reasons


def assert_fixture(frames: list[dict], lifecycle: str) -> list[str]:
    reasons = []
    if len(frames) != 6:
        return ["frames=%d-want-6" % len(frames)]
    first, branch, link, prop, added, removed = frames

    requirement("PHASE appeared" in first["texts"],
                reasons, "lifecycle-appear-text")
    requirement("BRANCH picked" in first["texts"], reasons, "first-branch")
    requirement("PROP alpha" in first["texts"], reasons, "first-prop")
    requirement("CHILD alpha" in first["texts"], reasons, "first-child-prop")
    requirement("LINK 0" in first["texts"], reasons, "first-link")
    requirement("VALUE 0" in first["texts"], reasons, "first-value")
    requirement(row_texts(first["texts"]) == FIXTURE_ROWS,
                reasons, "first-rows")

    # if/else: the Text branch is replaced by the Button branch.
    requirement("BRANCH other" in branch["texts"], reasons, "ifelse-other")
    requirement("BRANCH picked" not in branch["texts"], reasons, "ifelse-old")
    requirement(branch["n"] == first["n"], reasons, "ifelse-n")
    requirement("If>Text" in first["types"], reasons, "ifelse-first-type")
    requirement("If>Button" in branch["types"], reasons, "ifelse-branch-type")

    # @Link: the child reads the parent's backing property through the
    # SynchedPropertySimpleTwoWayPU bridge.
    requirement("LINK 5" in link["texts"], reasons, "link-child")
    requirement("VALUE 5" in link["texts"], reasons, "link-parent")
    requirement("CHILD alpha" in link["texts"], reasons, "link-churn-prop")

    # @Prop: the parent's Child elmtId update pushes the new label into the
    # child's updateStateVars.
    requirement("PROP beta" in prop["texts"], reasons, "prop-parent")
    requirement("CHILD beta" in prop["texts"], reasons, "prop-child")
    requirement("LINK 5" in prop["texts"], reasons, "prop-lost-link")

    # ForEach add/remove on the fixture too.
    requirement(row_texts(added["texts"]) == FIXTURE_ROWS + ["ROW four"],
                reasons, "fixture-add")
    requirement(added["n"] == first["n"] + 2, reasons, "fixture-add-n")
    requirement(row_texts(removed["texts"]) == FIXTURE_ROWS[:2],
                reasons, "fixture-remove")
    requirement(removed["n"] == first["n"] - 2, reasons, "fixture-remove-n")

    requirement(lifecycle == "aboutToAppear=appeared aboutToDisappear=1",
                reasons, "lifecycle=%s" % (lifecycle or "missing"))
    return reasons


def facts_of(complex_frames: list[dict], fixture_frames: list[dict],
             lifecycle: str) -> dict[str, str]:
    facts = {
        "complex_record": COMPLEX_RECORD,
        "complex_ohm": COMPLEX_OHM,
        "fixture_record": FIXTURE_RECORD,
        "fixture_ohm": FIXTURE_OHM,
        "fixture_lifecycle": lifecycle,
    }
    for i, frame in enumerate(complex_frames, 1):
        facts["complex_frame%d_n" % i] = str(frame["n"])
        facts["complex_frame%d_text_sha256" % i] = hashlib.sha256(
            frame["text_field"].encode()).hexdigest()
    for i, frame in enumerate(fixture_frames, 1):
        facts["fixture_frame%d_n" % i] = str(frame["n"])
        facts["fixture_frame%d_text_sha256" % i] = hashlib.sha256(
            frame["text_field"].encode()).hexdigest()
    return facts


def read_baseline(path: Path) -> dict[str, str]:
    if not path.is_file():
        raise p8e.PrereqMissing(
            "HAPSIM-P8-VIEWPU-SKIPPED reason=baseline-missing")
    facts: dict[str, str] = {}
    with path.open(encoding="utf-8") as fh:
        for lineno, raw in enumerate(fh, 1):
            line = raw.strip()
            if not line or line.startswith("#"):
                continue
            parts = line.split("\t")
            if len(parts) != 2 or not parts[0]:
                raise GateRed(
                    "HAPSIM-P8-VIEWPU-BASELINE-MISMATCH expected=tsv "
                    "observed=bad-line-%d" % lineno)
            if parts[0] in facts:
                raise GateRed(
                    "HAPSIM-P8-VIEWPU-BASELINE-MISMATCH "
                    "expected=duplicate-key observed=%s" % parts[0])
            facts[parts[0]] = parts[1]
    return facts


def baseline_mismatch(facts: dict[str, str],
                      observed: dict[str, str]) -> str | None:
    for key in sorted(set(facts) | set(observed)):
        if key not in observed:
            return "missing-key=%s" % key
        if key not in facts:
            return "new-key=%s" % key
        if facts[key] != observed[key]:
            return "%s=%s want=%s" % (key, observed[key], facts[key])
    return None


def main() -> int:
    parser = argparse.ArgumentParser(add_help=True)
    parser.add_argument("--baseline")
    parser.add_argument("--emit-baseline", action="store_true")
    args = parser.parse_args()

    started = time.monotonic()
    scratch = Path(tempfile.mkdtemp(prefix="hapsim-p8-viewpu."))
    try:
        prereq = p8e.prerequisites()
        verify_hap(COMPLEX_HAP, "complex-hap")
        verify_hap(FIXTURE_HAP, "fixture-hap")
        host = p8e.host_pack(prereq["sysroot"], scratch)
        print("HAPSIM-P8-VIEWPU-START complex=%s fixture=%s"
              % (COMPLEX_RECORD, FIXTURE_RECORD))
        cli, engine, _ = p8e.build_artifacts(prereq, scratch)

        complex_preload = build_preload(
            prereq, scratch, COMPLEX_SHELL, "complex-driver.abc")
        fixture_preload = build_preload(
            prereq, scratch, FIXTURE_SHELL, "fixture-driver.abc")

        c_rc, c_frames, c_life = run_scenario(
            prereq, cli, engine, host, scratch, hap=COMPLEX_HAP,
            bundle=COMPLEX_BUNDLE, ohm=COMPLEX_OHM, preload=complex_preload,
            instance="p8-viewpu-complex")
        f_rc, f_frames, f_life = run_scenario(
            prereq, cli, engine, host, scratch, hap=FIXTURE_HAP,
            bundle=FIXTURE_BUNDLE, ohm=FIXTURE_OHM, preload=fixture_preload,
            instance="p8-viewpu-fixture")

        # Echo every snapshot's n/text so a reviewer (and the mutation drill)
        # sees which layer produced each frame.
        for frame in c_frames + f_frames:
            print("HAPSIM-VIEW-TREE n=%d text=%s"
                  % (frame["n"], frame["text_field"]))

        reasons = []
        if c_rc != 0:
            reasons.append("complex-rc=%d" % c_rc)
        if f_rc != 0:
            reasons.append("fixture-rc=%d" % f_rc)
        reasons.extend(assert_complex(c_frames))
        reasons.extend(assert_fixture(f_frames, f_life))

        observed = facts_of(c_frames, f_frames, f_life)

        if args.emit_baseline:
            for key in sorted(observed):
                print("%s\t%s" % (key, observed[key]))
            return 0

        if args.baseline:
            facts = read_baseline(Path(args.baseline))
            mismatch = baseline_mismatch(facts, observed)
            if mismatch is not None:
                print("HAPSIM-P8-VIEWPU-BASELINE-MISMATCH expected=%s "
                      "observed=%s" % (args.baseline, mismatch))
                return 1

        if reasons:
            print("HAPSIM-P8-VIEWPU-ASSERT-FAIL reason=%s"
                  % ",".join(reasons))
            print("HAPSIM-P8-VIEWPU-STRICT-RED reason=assert")
            return 1

        first_c, state_c, add_c, remove_c = c_frames
        first_f, branch_f, link_f, prop_f, _add_f, _rem_f = f_frames
        print("HAPSIM-P8-VIEWPU-FIRST n=%d" % first_c["n"])
        print('HAPSIM-P8-VIEWPU-STATE n=%d text="P6-COUNT: 1"'
              % state_c["n"])
        print("HAPSIM-P8-VIEWPU-LIST-ADD n=%d" % add_c["n"])
        print("HAPSIM-P8-VIEWPU-LIST-REMOVE n=%d" % remove_c["n"])
        print('HAPSIM-P8-VIEWPU-IF-ELSE n=%d text="BRANCH other"'
              % branch_f["n"])
        prop_link_text = "|".join(
            t for t in ["PROP beta", "CHILD beta", "LINK 5"]
            if t in prop_f["texts"])
        print('HAPSIM-P8-VIEWPU-PROP-LINK n=%d text="%s"'
              % (prop_f["n"], prop_link_text))
        print("HAPSIM-P8-VIEWPU-LIFECYCLE %s" % f_life)

        if args.baseline:
            print("HAPSIM-P8-VIEWPU-BASELINE-OK state=ok frames=%d"
                  % (len(c_frames) + len(f_frames)))
        print("HAPSIM-P8-VIEWPU-OK frames=%d" % (len(c_frames) + len(f_frames)))
        return 0
    except p8e.PrereqMissing as exc:
        print(str(exc))
        return 2
    except GateRed as exc:
        print(str(exc))
        return 1
    finally:
        shutil.rmtree(scratch, ignore_errors=True)
        elapsed = time.monotonic() - started
        if elapsed > TOTAL_BUDGET:
            print("HAPSIM-P8-VIEWPU-BUDGET elapsed=%ds limit=%ds"
                  % (int(elapsed), int(TOTAL_BUDGET)))


if __name__ == "__main__":
    sys.exit(main())
