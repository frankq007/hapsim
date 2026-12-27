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
    HAPSIM-P8-VIEWPU-UPDATES flush=N seq=<ids in call order> ids=<unique>
        counts=<id:count,...> dirty=<drained> dependents=<recorded>
        created=<initial-render create count>
        (emitted by the facade only when options.updates is set)
    HAPSIM-P8-VIEWPU-FOREACH elmtId=<n>       (fixture ForEach, driver)
    HAPSIM-P8-VIEWPU-ROWIDS step=<...> ids=<key:elmtId,...>
        (fixture row identity; -1 means the key is not in the tree)
    HAPSIM-P8-VIEWPU-TRACE-EQUIV frames=<n>
    HAPSIM-P8-VIEWPU-TRACE-DELTA step=<n>
    HAPSIM-P8-VIEWPU-ASSERT-FAIL reason=...
    HAPSIM-P8-VIEWPU-STRICT-RED reason=...
    HAPSIM-P8-VIEWPU-BASELINE-OK state=...
    HAPSIM-P8-VIEWPU-BASELINE-MISMATCH expected=... observed=...
    HAPSIM-P8-VIEWPU-SKIPPED reason=...       (prerequisite missing, exit 2)
    HAPSIM-P8-VIEWPU-OK frames=...

Over-render assertion: for every drive frame with updates, the invocations
must be exactly the recorded dependents (no extra, none missing) and each
elmtId must run once.  Over-invalidating therefore prints a typed
``reason=over-render ids=... extra=...`` and goes STRICT-RED; dropping the
dirty marking prints ``reason=under-render ... missing=...``.  The trace
equivalence cell runs the same complex driver with options.updates false and
true and requires byte-identical n/text on every step.

Keyed ForEach assertion (fixture add/remove/reorder): each array change must
produce exactly ``{forEachElmtId: 1}`` in the update trace (ids, counts, dirty,
dependents and seq), and the ROWIDS observations must show survivor keys keep
their elmtId, new keys get fresh ones, and removed keys resolve to -1 with no
text residue.  A wrong multiset prints ``reason=foreach-multiset ...``.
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
UPDATES_RE = re.compile(
    r"^HAPSIM-P8-VIEWPU-UPDATES flush=(\d+) seq=(\S+) ids=(\S+) "
    r"counts=(\S+) dirty=(\S+) dependents=(\S+) created=(\d+)$")
ROWIDS_RE = re.compile(
    r"^HAPSIM-P8-VIEWPU-ROWIDS step=(\S+) ids=(\S+)$")
FOREACH_RE = re.compile(r"^HAPSIM-P8-VIEWPU-FOREACH elmtId=(-?\d+)$")
TRACE_MARK = "var TRACE_UPDATES = false; /* P8_TRACE_UPDATES */"

COMPLEX_TITLE = p8e.EXPECTED_TITLE
COMPLEX_ITEMS = p8e.EXPECTED_ITEMS
FIXTURE_ROWS = ["ROW one", "ROW two", "ROW three"]
FIXTURE_REORDER = ["ROW three", "ROW one", "ROW two"]
# Fixture drive frames: 1 first, 2 if/else, 3 @Link, 4 @Prop, 5 ForEach add,
# 6 ForEach remove, 7 ForEach reorder.  The array changes are 5/6/7.
FIXTURE_ARRAY_FRAMES = (5, 6, 7)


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


def build_trace_variant(prereq: dict, scratch: Path, shell: Path,
                        name: str, updates: bool) -> Path:
    """Build the same driver shell from the same source with only the
    TRACE_UPDATES literal flipped.  This is what makes the equivalence cell
    an observation test: the facade and the operations are identical."""
    text = shell.read_text(encoding="utf-8")
    if text.count(TRACE_MARK) != 1:
        raise GateRed(
            "HAPSIM-P8-VIEWPU-ASSERT-FAIL reason=trace-marker detail=%s"
            % shell.name)
    literal = "true" if updates else "false"
    text = text.replace(
        TRACE_MARK, "var TRACE_UPDATES = %s; /* P8_TRACE_UPDATES */" % literal)
    source = scratch / (name + ".js")
    source.write_text(text, encoding="utf-8")
    return build_preload(prereq, scratch, source, name + ".abc")


def _id_list(field: str) -> list[int]:
    if field == "-":
        return []
    return [int(part) for part in field.split(",") if part]


def parse_updates(log: str) -> dict[int, dict]:
    updates: dict[int, dict] = {}
    for line in log.splitlines():
        match = UPDATES_RE.match(line)
        if not match:
            continue
        counts = {}
        if match.group(4) != "-":
            for part in match.group(4).split(","):
                key, value = part.split(":", 1)
                counts[int(key)] = int(value)
        updates[int(match.group(1))] = {
            "seq": _id_list(match.group(2)),
            "ids": _id_list(match.group(3)),
            "counts": counts,
            "dirty": _id_list(match.group(5)),
            "dependents": _id_list(match.group(6)),
            "created": int(match.group(7)),
        }
    return updates


def parse_rowids(log: str) -> tuple[int, dict[str, dict[str, int]]]:
    """Return (forEach elmtId, {step: {key: elmtId}}).  The driver prints one
    ROWIDS line per snapshot; elmtId -1 means the key's node is not in the
    tree, which is how a removed key is proven gone."""
    foreach_id = -1
    rows: dict[str, dict[str, int]] = {}
    for line in log.splitlines():
        match = FOREACH_RE.match(line)
        if match:
            foreach_id = int(match.group(1))
            continue
        match = ROWIDS_RE.match(line)
        if not match:
            continue
        step = match.group(1)
        ids: dict[str, int] = {}
        if match.group(2) != "-":
            for part in match.group(2).split(","):
                key, value = part.split(":", 1)
                ids[key] = int(value)
        rows[step] = ids
    return foreach_id, rows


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
                 preload: Path, instance: str
                 ) -> tuple[int, list[dict], str, dict[int, dict], list[str],
                            int, dict[str, dict[str, int]]]:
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
    update_lines = [line for line in log.splitlines()
                    if line.startswith(("HAPSIM-P8-VIEWPU-UPDATES ",
                                        "HAPSIM-P8-VIEWPU-ROWIDS ",
                                        "HAPSIM-P8-VIEWPU-FOREACH "))]
    foreach_id, rowids = parse_rowids(log)
    return (rc, frames, lifecycle, parse_updates(log), update_lines,
            foreach_id, rowids)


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
    if len(frames) != 7:
        return ["frames=%d-want-7" % len(frames)]
    first, branch, link, prop, added, removed, reordered = frames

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

    # ForEach reorder: the tree is the projection of the new array, in the new
    # order, and the removed key stays gone.
    requirement(row_texts(reordered["texts"]) == FIXTURE_REORDER,
                reasons, "reorder-rows")
    requirement(reordered["n"] == first["n"], reasons, "reorder-n")
    requirement("ROW four" not in reordered["texts"],
                reasons, "residue=four")
    requirement(reordered["texts"].count("ROW one") == 1 and
                reordered["texts"].count("ROW two") == 1 and
                reordered["texts"].count("ROW three") == 1,
                reasons, "reorder-duplicate")

    requirement(lifecycle == "aboutToAppear=appeared aboutToDisappear=1",
                reasons, "lifecycle=%s" % (lifecycle or "missing"))
    return reasons


def assert_keyed_for_each(frames: list[dict], updates: dict[int, dict],
                          for_each_id: int, rowids: dict[str, dict[str, int]]
                          ) -> list[str]:
    """The keyed-diff contract, asserted from the update trace and the
    identity observations:
      * exactly one updateFn runs per array change (the ForEach elmtId), once;
      * survivors keep their elmtId; new keys get fresh ones; removed keys
        resolve to -1 and leave no text residue.
    """
    reasons = []
    if for_each_id < 0:
        return ["foreach-id-missing"]
    for frame in FIXTURE_ARRAY_FRAMES:
        update = updates.get(frame)
        if update is None:
            reasons.append("updates-missing flush=%d label=fixture" % frame)
            continue
        if update["ids"] != [for_each_id] or \
                update["counts"].get(for_each_id) != 1:
            reasons.append(
                "foreach-multiset flush=%d ids=%s counts=%s want=%d:1"
                % (frame, fmt_ids(update["ids"]), counts_text(update),
                   for_each_id))
        if update["dirty"] != [for_each_id]:
            reasons.append("foreach-dirty flush=%d dirty=%s"
                           % (frame, fmt_ids(update["dirty"])))
        if update["dependents"] != [for_each_id]:
            reasons.append("foreach-dependents flush=%d dependents=%s"
                           % (frame, fmt_ids(update["dependents"])))
        if update["seq"] != [for_each_id]:
            reasons.append("foreach-seq flush=%d seq=%s"
                           % (frame, fmt_ids(update["seq"])))

    if len(frames) != 7:
        return reasons
    _, _, _, _, added, removed, reordered = frames
    step_names = ("initial", "add", "remove", "reorder")
    for name in step_names:
        if name not in rowids:
            reasons.append("rowids-missing step=%s" % name)
    if reasons:
        return reasons

    initial = rowids["initial"]
    add = rowids["add"]
    remove = rowids["remove"]
    reorder = rowids["reorder"]

    if sorted(initial) != ["one", "three", "two"] or \
            any(v < 0 for v in initial.values()) or \
            len(set(initial.values())) != 3:
        reasons.append("rowids-initial ids=%s" % _rowids_text(initial))
    # Survivors: same key -> same elmtId across add, and one/two across
    # remove and reorder.
    for key in ("one", "two", "three"):
        if add.get(key) != initial.get(key):
            reasons.append("rowids-survivor step=add key=%s %s!=%s"
                           % (key, add.get(key), initial.get(key)))
    for key in ("one", "two"):
        if remove.get(key) != initial.get(key):
            reasons.append("rowids-survivor step=remove key=%s %s!=%s"
                           % (key, remove.get(key), initial.get(key)))
        if reorder.get(key) != initial.get(key):
            reasons.append("rowids-survivor step=reorder key=%s %s!=%s"
                           % (key, reorder.get(key), initial.get(key)))
    if add.get("four", -1) < 0:
        reasons.append("rowids-new key=four elmtId=%s" % add.get("four"))
    # Removed keys: gone from the tree and, in particular, no stale node kept
    # alive.  three is re-added by the reorder, so it must be fresh there.
    for key in ("three", "four"):
        if remove.get(key) != -1:
            reasons.append("rowids-removed key=%s elmtId=%s"
                           % (key, remove.get(key)))
    if reorder.get("three", -1) < 0:
        reasons.append("rowids-new key=three elmtId=%s"
                       % reorder.get("three"))
    elif reorder.get("three") == initial.get("three"):
        reasons.append("rowids-reused-deleted key=three elmtId=%s"
                       % reorder.get("three"))
    # Text residue across the removed snapshots.
    for key in ("three", "four"):
        needle = "ROW %s" % key
        if needle in removed["texts"]:
            reasons.append("residue=%s" % key)
    return reasons


def _rowids_text(ids: dict[str, int]) -> str:
    return ",".join("%s:%d" % (key, ids[key]) for key in sorted(ids)) or "-"


def fmt_ids(ids: list[int] | set[int]) -> str:
    values = sorted(ids)
    return "-" if not values else ",".join(str(i) for i in values)


def counts_text(update: dict | None) -> str:
    if not update or not update["ids"]:
        return "-"
    return ",".join("%d:%d" % (i, update["counts"][i])
                    for i in update["ids"])


def cumulative_counts(updates: dict[int, dict],
                      frames: list[int]) -> str:
    counts: dict[int, int] = {}
    for frame in frames:
        update = updates.get(frame)
        if update is None:
            continue
        for elmtId, count in update["counts"].items():
            counts[elmtId] = counts.get(elmtId, 0) + count
    ids = sorted(counts)
    return "-" if not ids else ",".join("%d:%d" % (i, counts[i])
                                       for i in ids)


def update_assertions(updates: dict[int, dict], frames: list[int],
                      label: str) -> list[str]:
    """The partial-update half of the promise: the elmtIds that really ran
    must be exactly the recorded dependents, each exactly once, and they must
    be exactly the dirt_ set that was drained.  `extra` is over-rendering;
    `missing` is the under-mark defect."""
    reasons = []
    for frame in frames:
        update = updates.get(frame)
        if update is None:
            reasons.append("updates-missing flush=%d label=%s"
                           % (frame, label))
            continue
        ran = set(update["ids"])
        dependents = set(update["dependents"])
        dirty = set(update["dirty"])
        extra = sorted(ran - dependents)
        missing = sorted(dependents - ran)
        if extra:
            reasons.append("over-render ids=%s extra=%s flush=%d label=%s"
                           % (fmt_ids(ran), fmt_ids(extra), frame, label))
        if missing:
            reasons.append("under-render ids=%s missing=%s flush=%d label=%s"
                           % (fmt_ids(ran), fmt_ids(missing), frame, label))
        if ran != dirty:
            reasons.append("dirty-mismatch ids=%s dirty=%s flush=%d label=%s"
                           % (fmt_ids(ran), fmt_ids(dirty), frame, label))
        repeated = [i for i in update["ids"] if update["counts"].get(i) != 1]
        if repeated:
            reasons.append("update-count ids=%s counts=%s flush=%d label=%s"
                           % (fmt_ids(ran), counts_text(update), frame, label))
    return reasons


def trace_equivalence(on_frames: list[dict], off_frames: list[dict],
                      on_updates: dict[int, dict],
                      off_updates: dict[int, dict]) -> list[str]:
    reasons = []
    if len(on_frames) != len(off_frames):
        print("HAPSIM-P8-VIEWPU-TRACE-DELTA step=0")
        reasons.append("trace-frames on=%d off=%d"
                       % (len(on_frames), len(off_frames)))
    for step, (on_frame, off_frame) in enumerate(
            zip(on_frames, off_frames), 1):
        if (on_frame["n"] != off_frame["n"] or
                on_frame["text_field"] != off_frame["text_field"]):
            print("HAPSIM-P8-VIEWPU-TRACE-DELTA step=%d" % step)
            reasons.append("trace-delta step=%d" % step)
    if not on_updates:
        reasons.append("trace-on-no-updates")
    if off_updates:
        reasons.append("trace-off-emitted flush=%d" % min(off_updates))
    return reasons


def facts_of(complex_frames: list[dict], fixture_frames: list[dict],
             lifecycle: str, complex_updates: dict[int, dict],
             fixture_updates: dict[int, dict]) -> dict[str, str]:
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
    # Update-id facts exist only in the instrumented (ON) run.  The first
    # frame is initial component creation and the lifecycle teardown happens
    # after the last flush, so neither appears in these ratchet keys; this
    # keeps the counts independent of teardown order.
    complex_drive = list(range(2, len(complex_frames) + 1))
    fixture_drive = list(range(2, len(fixture_frames) + 1))
    for i in complex_drive:
        facts["complex_frame%d_updates" % i] = counts_text(
            complex_updates.get(i))
    facts["complex_drive_updates"] = cumulative_counts(
        complex_updates, complex_drive)
    for i in fixture_drive:
        facts["fixture_frame%d_updates" % i] = counts_text(
            fixture_updates.get(i))
    facts["fixture_drive_updates"] = cumulative_counts(
        fixture_updates, fixture_drive)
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
        cli, engine, _preload, _mocks = p8e.build_artifacts(prereq, scratch)

        # ON == options.updates true; OFF == the same shell/operations with
        # the literal false, i.e. the production-shaped default option.
        complex_preload = build_trace_variant(
            prereq, scratch, COMPLEX_SHELL, "complex-trace", True)
        fixture_preload = build_trace_variant(
            prereq, scratch, FIXTURE_SHELL, "fixture-trace", True)
        complex_off_preload = build_trace_variant(
            prereq, scratch, COMPLEX_SHELL, "complex-notrace", False)

        (c_rc, c_frames, c_life, c_updates, c_update_lines,
         _c_foreach, _c_rowids) = run_scenario(
            prereq, cli, engine, host, scratch, hap=COMPLEX_HAP,
            bundle=COMPLEX_BUNDLE, ohm=COMPLEX_OHM, preload=complex_preload,
            instance="p8-viewpu-complex")
        (f_rc, f_frames, f_life, f_updates, f_update_lines,
         f_foreach, f_rowids) = run_scenario(
            prereq, cli, engine, host, scratch, hap=FIXTURE_HAP,
            bundle=FIXTURE_BUNDLE, ohm=FIXTURE_OHM, preload=fixture_preload,
            instance="p8-viewpu-fixture")
        (o_rc, o_frames, _o_life, o_updates,
         o_update_lines, _o_foreach, _o_rowids) = run_scenario(
            prereq, cli, engine, host, scratch, hap=COMPLEX_HAP,
            bundle=COMPLEX_BUNDLE, ohm=COMPLEX_OHM,
            preload=complex_off_preload, instance="p8-viewpu-complex-off")

        # Echo every snapshot's n/text so a reviewer (and the mutation drill)
        # sees which layer produced each frame.
        for frame in c_frames + f_frames:
            print("HAPSIM-VIEW-TREE n=%d text=%s"
                  % (frame["n"], frame["text_field"]))
        # The update facts are emitted by the facade only in the ON runs;
        # echo them so the assertion sets are visible to a reviewer.
        for line in c_update_lines + f_update_lines:
            print(line)

        reasons = []
        if c_rc != 0:
            reasons.append("complex-rc=%d" % c_rc)
        if f_rc != 0:
            reasons.append("fixture-rc=%d" % f_rc)
        if o_rc != 0:
            reasons.append("complex-off-rc=%d" % o_rc)
        reasons.extend(assert_complex(c_frames))
        reasons.extend(assert_fixture(f_frames, f_life))
        reasons.extend(update_assertions(
            c_updates, list(range(2, len(c_frames) + 1)), "complex"))
        reasons.extend(update_assertions(
            f_updates, list(range(2, len(f_frames) + 1)), "fixture"))
        reasons.extend(assert_keyed_for_each(
            f_frames, f_updates, f_foreach, f_rowids))
        reasons.extend(trace_equivalence(
            c_frames, o_frames, c_updates, o_updates))
        if o_update_lines:
            reasons.append("trace-off-emitted-lines=%d"
                           % len(o_update_lines))

        observed = facts_of(c_frames, f_frames, f_life, c_updates, f_updates)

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
        first_f, branch_f, link_f, prop_f = f_frames[:4]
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

        print("HAPSIM-P8-VIEWPU-TRACE-EQUIV frames=%d" % len(o_frames))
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
