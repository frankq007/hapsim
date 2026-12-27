#!/usr/bin/env python3
"""P8-E interaction-chain gate.

Drives the *product* CLI through the committed complex HAP's seven-step chain
(the P7-B six steps from docs/P7-B-NOTES.md §1.1 with P6's 02-home-tap inserted
after 01-home-initial) on the image 1.1 runtime:

    hapsim run com.hapsim.p6complex --hap <committed HAP>
        --entry-ohm '@bundle:&entry/src/main/ets/pages/Index&'
        --entry-preload-abc <driver-chain.abc>
        --entry-mocks-abc <mock abc built from arkts/mocks>
        --entry-chain

The engine registers the runtime's own SetBundleName + SetMockModuleList and
pre-executes the mock records (no symbol interposition), the preload installs
the shared facade, and the chain loop calls __hapsimP8Step.  Sibling page
records are executed by the engine on the same VM/abc when the step reply is
`nav:push:<ohm>`.

Modes:
  strict (default)     parse the seven snapshots, assert the chain facts,
                       compare each snapshot's id|type|text projection against
                       the P6 canonical UITrees with the documented 1:1 mapping
                       and diffs.  Red is HAPSIM-P8-CHAIN-STRICT-RED.
  --baseline FILE      compare the committed ratchet (observed facts).
  --emit-baseline      print the observed facts as key<TAB>value for review.
  --negative KIND      rebuild the driver with NEGATIVE=KIND and expect the
                       typed event red (event-missing | event-import-missing).
  --expect-red TOKEN   run and require that TOKEN's typed line is present and
                       the run failed (mutation drills).
  --expect-no-echo     with --expect-red: also require zero CHAIN-HILOG and
                       zero CHAIN-ROUTER lines (the product-form gutted-mock
                       drill must fail without any fake success output).

Fixed tokens include HAPSIM-P8-CHAIN-OK/FAIL, -STEP-OK, -NODE, -CANON-DIFF,
-CLICK-CHANGE, -SCROLL-OK, -MUTATION-OK/-MUTATION-FAIL and the two EVENT-*
reds.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import re
import shlex
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import p8_entry  # noqa: E402  (shared prereq/build helpers, same tool dir)

REPO = p8_entry.REPO
HAP = p8_entry.HAP
BUNDLE = p8_entry.BUNDLE
ENTRY_OHM = p8_entry.OHM
ENTRY_RECORD = p8_entry.RECORD
DRIVER = REPO / "arkts" / "p8" / "driver-chain.js"
MOCKS_BUILD = REPO / "arkts" / "mocks" / "build.sh"
CANON_DIR = REPO / "tools" / "apps" / "complex" / "evidence" / "run1"
EXPECTED = REPO / "tools" / "p8" / "chain-expected.tsv"
BASELINE = REPO / "tools" / "p8" / "chain-baseline.tsv"

ENTRY_TIMEOUT = 90
TOTAL_BUDGET = 120.0

STEPS = [
    "01-home-initial",
    "02-home-tap",
    "03-detail",
    "04-home-back",
    "05-settings",
    "06-settings-toggle",
    "07-settings-scrolled",
]
APP_OF = {
    "01-home-initial": "Index",
    "02-home-tap": "Index",
    "03-detail": "Detail",
    "04-home-back": "Index",
    "05-settings": "Settings",
    "06-settings-toggle": "Settings",
    "07-settings-scrolled": "Settings",
}
# Chain step -> P6 canonical directory: 1:1 for all seven P6 dirs.  The chain
# now taps p6_home_tap before opening Detail (like the P6 short script), so the
# canonical 02-home-tap and 04-home-return trees both match.
CANON_OF = {
    "01-home-initial": "01-home-initial",
    "02-home-tap": "02-home-tap",
    "03-detail": "03-detail",
    "04-home-back": "04-home-return",
    "05-settings": "05-settings",
    "06-settings-toggle": "06-settings-toggle",
    "07-settings-scrolled": "07-settings-scrolled",
}

# Documented structural differences from the P6 canonical UITrees.
RESOURCE_IDS = {"p6_home_locale", "p6_settings_locale"}
ROW_RE = re.compile(r"^p6_settings_row_(\d+)$")

BEGIN_RE = re.compile(
    r"^HAPSIM-P8-CHAIN-BEGIN step=(\S+) app=(\S+) appStarted=false$")
NODE_RE = re.compile(
    r'^HAPSIM-P8-CHAIN-NODE step=(\S+) i=(\d+) id=(\S*) type=(\S+) text="(.*)"$')
END_RE = re.compile(
    r"^HAPSIM-P8-CHAIN-END step=(\S+) n=(\d+) appStarted=false$")
SCROLL_RE = re.compile(
    r"^HAPSIM-P8-CHAIN-SCROLL app=(\S+) offset=(\d+) built=(\d+) "
    r"mode=full-build-offset virtualization=none appStarted=false$")
ROUTER_RE = re.compile(r"^HAPSIM-P8-CHAIN-ROUTER (\S+) url=(\S+)$")
HILOG_RE = re.compile(r"^HAPSIM-P8-CHAIN-HILOG (\S+) (\S+) (.*)$")
CHAIN_OK_RE = re.compile(r"^HAPSIM-P8-CHAIN-OK steps=(\d+) nav=(\d+)")
CHAIN_FAIL_RE = re.compile(r"^HAPSIM-P8-CHAIN-FAIL reason=(\S+)")
EVENT_MISSING = "HAPSIM-P8-CHAIN-EVENT-MISSING"
EVENT_IMPORT_MISSING = "HAPSIM-P8-CHAIN-EVENT-IMPORT-MISSING"

REQUIRED_HILOG = [
    ("info", "HAPSIM_P6", "HAPSIM_P6_TAP count=1"),
    ("info", "HAPSIM_P6", "HAPSIM_P6_NAV_DETAIL item=alpha"),
    ("info", "HAPSIM_P6", "HAPSIM_P6_DETAIL_APPEAR item=alpha"),
    ("info", "HAPSIM_P6", "HAPSIM_P6_BACK_DETAIL"),
    ("info", "HAPSIM_P6", "HAPSIM_P6_NAV_SETTINGS"),
    ("info", "HAPSIM_P6", "HAPSIM_P6_SETTINGS_APPEAR"),
    ("info", "HAPSIM_P6", "HAPSIM_P6_TOGGLE on=true"),
]
REQUIRED_ROUTER = [("pushUrl", "pages/Detail"), ("back", "-"),
                   ("pushUrl", "pages/Settings")]


class GateRed(RuntimeError):
    pass


def sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def projection_sha(rows: list[tuple[str, str, str]]) -> str:
    return sha256_text("".join("%s|%s|%s\n" % row for row in rows))


def build_driver(prereq: dict, scratch: Path, negative: str) -> Path:
    shell = scratch / "driver-chain.js"
    text = DRIVER.read_text(encoding="utf-8")
    if negative not in ("none", "event-missing", "event-import-missing"):
        raise GateRed("HAPSIM-P8-CHAIN-STRICT-RED reason=negative-unknown")
    if negative != "none":
        text = text.replace('var NEGATIVE = "none"; /* P8_CHAIN_NEGATIVE */',
                            'var NEGATIVE = "%s"; /* P8_CHAIN_NEGATIVE */'
                            % negative)
        if 'var NEGATIVE = "%s"' % negative not in text:
            raise GateRed("HAPSIM-P8-CHAIN-STRICT-RED reason=driver-literal")
        shell.write_text(text, encoding="utf-8")
    else:
        shell = DRIVER
    preload = scratch / "driver-chain.abc"
    env = os.environ.copy()
    env["ES2ABC"] = str(prereq["es2abc"])
    proc = p8_entry.run_checked(
        [str(REPO / "arkts" / "p8" / "build.sh"), str(preload), str(shell)],
        env=env)
    if proc.returncode != 0 or not preload.is_file():
        raise GateRed("HAPSIM-P8-CHAIN-STRICT-RED reason=driver-build")
    return preload


def build_mocks(prereq: dict, scratch: Path) -> Path:
    mocks = scratch / "hapsim-p8-mocks.abc"
    env = os.environ.copy()
    env["ES2ABC"] = str(prereq["es2abc"])
    proc = p8_entry.run_checked(
        [str(MOCKS_BUILD), str(mocks)], env=env)
    if proc.returncode != 0:
        detail = (proc.stdout or "") + (proc.stderr or "")
        if "sha256 mismatch" in detail:
            raise GateRed("HAPSIM-P8-CHAIN-STRICT-RED reason=mock-abc-drift")
        raise GateRed("HAPSIM-P8-CHAIN-STRICT-RED reason=mocks-build")
    return mocks


def run_chain(prereq: dict, cli: Path, engine: Path, preload: Path,
              mocks: Path, scratch: Path, host: Path) -> tuple[int, str]:
    sysroot = prereq["sysroot"]
    data_root = scratch / "data"
    env = os.environ.copy()
    env["LD_LIBRARY_PATH"] = p8_entry.image_libpath(sysroot)
    cmd = [
        str(cli), "run", BUNDLE,
        "--hap", str(HAP),
        "--entry-ohm", ENTRY_OHM,
        "--entry-preload-abc", str(preload),
        "--entry-mocks-abc", str(mocks),
        "--entry-chain",
        "--instance", "p8-chain",
        "--data-root", str(data_root),
        "--host", str(host),
        "--sysroot", str(sysroot),
        "--engine", str(engine),
    ]
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, env=env,
                              timeout=ENTRY_TIMEOUT)
    except subprocess.TimeoutExpired:
        return 124, "HAPSIM-P8-CHAIN-STRICT-RED reason=timeout"
    return proc.returncode, (proc.stdout or "") + "\n" + (proc.stderr or "")


def parse_chain(log: str) -> dict:
    out = {
        "steps": {}, "order": [], "hilog": [], "router": [], "scroll": [],
        "chain_ok": None, "fail": [], "events": [],
        "entry_ok": "HAPSIM-ENTRY-OK " in log,
        "facade_ok": "HAPSIM-P8-FACADE-OK " in log,
        "mocks_ok": "HAPSIM-P8-MOCKS-OK " in log,
    }
    open_steps = {}
    errors = []
    for lineno, line in enumerate(log.splitlines(), 1):
        m = BEGIN_RE.match(line)
        if m:
            label, app = m.group(1), m.group(2)
            if label in out["steps"]:
                errors.append("duplicate-step %s" % label)
            out["steps"][label] = {"app": app, "nodes": [], "ended": False,
                                   "closed": False}
            out["order"].append(label)
            open_steps[label] = True
            continue
        m = NODE_RE.match(line)
        if m:
            label, idx, nid, ntype, text = m.groups()
            step = out["steps"].get(label)
            if step is None or step["ended"]:
                errors.append("orphan-node %s" % label)
                continue
            step["nodes"].append((int(idx), nid, ntype, text))
            continue
        m = END_RE.match(line)
        if m:
            label, n = m.group(1), int(m.group(2))
            step = out["steps"].get(label)
            if step is None or step["ended"]:
                errors.append("orphan-end %s" % label)
                continue
            step["ended"] = True
            step["end_n"] = n
            continue
        m = SCROLL_RE.match(line)
        if m:
            out["scroll"].append(
                {"app": m.group(1), "offset": int(m.group(2)),
                 "built": int(m.group(3))})
            continue
        m = ROUTER_RE.match(line)
        if m:
            out["router"].append((m.group(1), m.group(2)))
            continue
        m = HILOG_RE.match(line)
        if m:
            out["hilog"].append((m.group(1), m.group(2), m.group(3)))
            continue
        m = CHAIN_OK_RE.match(line)
        if m:
            out["chain_ok"] = (int(m.group(1)), int(m.group(2)))
            continue
        m = CHAIN_FAIL_RE.match(line)
        if m:
            out["fail"].append(m.group(1))
            continue
        if line.startswith(EVENT_MISSING):
            out["events"].append(EVENT_MISSING)
        elif line.startswith(EVENT_IMPORT_MISSING):
            out["events"].append(EVENT_IMPORT_MISSING)
    # Structure: every step opened, ended once, contiguous indices, n match.
    for label, step in out["steps"].items():
        if not step["ended"]:
            step["closed"] = False
            continue
        step["closed"] = True
        indices = [n[0] for n in step["nodes"]]
        if indices != list(range(len(indices))):
            errors.append("node-index %s" % label)
        if step.get("end_n") != len(indices):
            errors.append("node-count %s" % label)
    out["errors"] = errors
    return out


def projection(step: dict) -> list[tuple[str, str, str]]:
    return [(nid, ntype, text) for _, nid, ntype, text in step["nodes"]
            if nid != "-"]


def read_expected(path: Path) -> dict[str, list[tuple[str, str, str]]]:
    if not path.is_file():
        raise p8_entry.PrereqMissing(
            "HAPSIM-P8-CHAIN-SKIPPED reason=expected-missing")
    expected: dict[str, list[tuple[str, str, str]]] = {s: [] for s in STEPS}
    seen: set[tuple[str, int]] = set()
    with path.open(encoding="utf-8") as fh:
        for lineno, raw in enumerate(fh, 1):
            line = raw.rstrip("\n")
            if not line or line.startswith("#"):
                continue
            parts = line.split("\t")
            if len(parts) != 5:
                raise GateRed("HAPSIM-P8-CHAIN-STRICT-RED reason=expected-tsv "
                              "line=%d" % lineno)
            step, index, nid, ntype, text = parts
            if step not in expected:
                raise GateRed("HAPSIM-P8-CHAIN-STRICT-RED reason=expected-step "
                              "step=%s" % step)
            try:
                i = int(index)
            except ValueError:
                raise GateRed("HAPSIM-P8-CHAIN-STRICT-RED reason=expected-index")
            if (step, i) in seen:
                raise GateRed("HAPSIM-P8-CHAIN-STRICT-RED "
                              "reason=expected-duplicate step=%s i=%d"
                              % (step, i))
            seen.add((step, i))
            if i != len(expected[step]):
                raise GateRed("HAPSIM-P8-CHAIN-STRICT-RED "
                              "reason=expected-order step=%s" % step)
            expected[step].append((nid, ntype, "" if text == "-" else text))
    return expected


def read_canonical(path: Path) -> list[tuple[str, str, str]]:
    if not path.is_file():
        raise p8_entry.PrereqMissing(
            "HAPSIM-P8-CHAIN-SKIPPED reason=canonical-missing")
    rows = []
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("node_count="):
            continue
        parts = line.split("|", 2)
        if len(parts) != 3:
            raise GateRed("HAPSIM-P8-CHAIN-STRICT-RED reason=canonical-format")
        rows.append((parts[0], parts[1], parts[2]))
    return rows


def canonical_compare(step_label: str, observed: list[tuple[str, str, str]],
                      canonical: list[tuple[str, str, str]]) -> list[str]:
    """Return failure strings; print every documented diff with its reason."""
    canon_step = CANON_OF[step_label]
    obs_by_id = {row[0]: row for row in observed}
    canon_ids = {row[0] for row in canonical}
    allowed_extra = set()
    for nid in obs_by_id:
        if nid in canon_ids:
            continue
        if ROW_RE.match(nid) or nid == "p6_settings_tail":
            allowed_extra.add(nid)
        else:
            print("HAPSIM-P8-CHAIN-CANON-FAIL step=%s canonical=%s id=%s "
                  "reason=observed-not-in-canonical"
                  % (step_label, canon_step, nid))
            return ["observed-not-in-canonical %s" % nid]
    fails = []
    diffs = 0
    last_pos = -1
    order = [nid for nid, _, _ in observed]
    for nid, ntype, text in canonical:
        row = obs_by_id.get(nid)
        if row is None:
            print("HAPSIM-P8-CHAIN-CANON-FAIL step=%s canonical=%s id=%s "
                  "reason=canonical-node-missing" % (step_label, canon_step, nid))
            fails.append("canonical-node-missing %s" % nid)
            continue
        pos = order.index(nid)
        if pos <= last_pos:
            print("HAPSIM-P8-CHAIN-CANON-FAIL step=%s canonical=%s id=%s "
                  "reason=order" % (step_label, canon_step, nid))
            fails.append("order %s" % nid)
            continue
        last_pos = pos
        if row[1] != ntype:
            print("HAPSIM-P8-CHAIN-CANON-FAIL step=%s canonical=%s id=%s "
                  "reason=type observed=%s canonical=%s"
                  % (step_label, canon_step, nid, row[1], ntype))
            fails.append("type %s" % nid)
            continue
        if row[2] == text:
            continue
        reason = None
        if nid == "p6_home_async" and row[2].endswith("pending") and \
                text.endswith("done"):
            reason = "async-timer-not-modeled"
        elif nid in RESOURCE_IDS and row[2] == "":
            reason = "resource-string-not-resolved"
        if reason is None:
            print("HAPSIM-P8-CHAIN-CANON-FAIL step=%s canonical=%s id=%s "
                  "reason=text observed=%s canonical=%s"
                  % (step_label, canon_step, nid,
                     shlex.quote(row[2]), shlex.quote(text)))
            fails.append("text %s" % nid)
            continue
        diffs += 1
        print('HAPSIM-P8-CHAIN-CANON-DIFF step=%s canonical=%s id=%s '
              'observed="%s" canonical="%s" reason=%s'
              % (step_label, canon_step, nid, row[2], text, reason))
    for nid in order:
        if nid in canon_ids:
            continue
        if nid in allowed_extra:
            diffs += 1
            kind = "offscreen-below" if step_label != "07-settings-scrolled" \
                else "offscreen-above"
            print('HAPSIM-P8-CHAIN-CANON-DIFF step=%s canonical=%s id=%s '
                  'observed="%s" canonical=- reason=list-full-build-%s'
                  % (step_label, canon_step, nid,
                     obs_by_id[nid][2], kind))
    if not fails:
        print("HAPSIM-P8-CHAIN-CANON-OK step=%s canonical=%s diffs=%d"
              % (step_label, canon_step, diffs))
    return fails


def fact_rows(chain: dict) -> dict[str, str]:
    facts = {"state": "ok", "steps": str(len(chain["order"]))}
    if chain["chain_ok"] is not None:
        facts["chain_ok"] = "steps=%d nav=%d" % chain["chain_ok"]
    for label in chain["order"]:
        step = chain["steps"][label]
        rows = projection(step)
        facts["step.%s.app" % label] = step["app"]
        facts["step.%s.n" % label] = str(len(rows))
        facts["step.%s.raw_n" % label] = str(len(step["nodes"]))
        facts["step.%s.projection_sha256" % label] = projection_sha(rows)
    facts["hilog.count"] = str(len(chain["hilog"]))
    facts["router.pushUrl"] = str(sum(1 for kind, _ in chain["router"]
                                      if kind == "pushUrl"))
    facts["router.back"] = str(sum(1 for kind, _ in chain["router"]
                                   if kind == "back"))
    if chain["scroll"]:
        facts["scroll.built"] = str(chain["scroll"][0]["built"])
        facts["scroll.offset"] = str(chain["scroll"][0]["offset"])
    return facts


def read_baseline(path: Path) -> dict[str, str]:
    if not path.is_file():
        raise p8_entry.PrereqMissing(
            "HAPSIM-P8-CHAIN-SKIPPED reason=baseline-missing")
    facts: dict[str, str] = {}
    for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split("\t")
        if len(parts) != 2 or not parts[0]:
            raise GateRed("HAPSIM-P8-CHAIN-BASELINE-MISMATCH expected=tsv "
                          "observed=bad-line-%d" % lineno)
        if parts[0] in facts:
            raise GateRed("HAPSIM-P8-CHAIN-BASELINE-MISMATCH "
                          "expected=duplicate-key observed=%s" % parts[0])
        facts[parts[0]] = parts[1]
    if "state" not in facts:
        raise GateRed("HAPSIM-P8-CHAIN-BASELINE-MISMATCH expected=state "
                      "observed=absent")
    return facts


def strict_check(chain: dict, rc: int, log: str,
                 expected: dict) -> None:
    reds = []

    def red(reason: str) -> None:
        reds.append(reason)
        print("HAPSIM-P8-CHAIN-STRICT-RED reason=%s" % reason)

    if not chain["facade_ok"]:
        red("facade")
    if not chain["mocks_ok"]:
        red("mocks")
    if rc != 0:
        red("exit")
    if chain["chain_ok"] is None:
        red("chain-ok-missing")
    else:
        # native `steps` counts __hapsimP8Step calls (the seven snapshots plus
        # the two nav continuations); `nav` counts executed sibling records.
        if chain["chain_ok"][0] < len(STEPS) or chain["chain_ok"][1] != 2:
            red("step-count")
    if chain["fail"]:
        red("chain-fail:%s" % chain["fail"][0])
    if chain["events"]:
        red("event:%s" % chain["events"][0])
    if chain["errors"]:
        red("structure:%s" % chain["errors"][0])
    if chain["order"] != STEPS:
        red("step-order")
    for label in STEPS:
        step = chain["steps"].get(label)
        if step is None:
            red("step-missing:%s" % label)
            continue
        if step["app"] != APP_OF[label]:
            red("app:%s=%s" % (label, step["app"]))
        rows = projection(step)
        want = expected.get(label, [])
        if rows != want:
            for i, (got, exp) in enumerate(zip(rows, want)):
                if got != exp:
                    print("HAPSIM-P8-CHAIN-NODE-MISMATCH step=%s i=%d "
                          "observed=%r expected=%r" % (label, i, got, exp))
                    break
            if len(rows) != len(want):
                print("HAPSIM-P8-CHAIN-NODE-MISMATCH step=%s observed_n=%d "
                      "expected_n=%d" % (label, len(rows), len(want)))
            red("nodes:%s" % label)
            continue
        print("HAPSIM-P8-CHAIN-STEP-OK step=%s app=%s n=%d"
              % (label, step["app"], len(rows)))

    # Real handler evidence: the compiled hilog calls went through the mock.
    for want in REQUIRED_HILOG:
        if want not in chain["hilog"]:
            red("hilog:%s" % want[2].split(" ")[0])
    if chain["router"] != REQUIRED_ROUTER:
        red("router-events")
    # Detail shows the real router param, not a placeholder.
    detail = chain["steps"].get("03-detail")
    if detail is not None:
        item = next((t for i, _n, _y, t in detail["nodes"]
                     if _n == "p6_detail_item"), None)
        if item != "P6-DETAIL-ITEM: alpha":
            red("detail-param")
    # Click-induced change proofs (all three are required).
    home = chain["steps"].get("01-home-initial")
    home_tap = chain["steps"].get("02-home-tap")
    if home is not None and home_tap is not None:
        a = projection(home)
        b = projection(home_tap)
        by_a = {row[0]: row[2] for row in a}
        by_b = {row[0]: row[2] for row in b}
        differing = sorted(nid for nid in by_a
                           if nid in by_b and by_a[nid] != by_b[nid])
        if (len(a) != len(b) or differing != ["p6_home_count",
                                              "p6_home_tap"] or
                by_a.get("p6_home_count") != "P6-COUNT: 0" or
                by_b.get("p6_home_count") != "P6-COUNT: 1" or
                by_a.get("p6_home_tap") != "TAP (0)" or
                by_b.get("p6_home_tap") != "TAP (1)"):
            red("click-nochange-home-tap")
        else:
            print("HAPSIM-P8-CHAIN-CLICK-CHANGE proof=home-tap "
                  "from=01-home-initial to=02-home-tap "
                  "id=p6_home_count,p6_home_tap")
    if home is not None and detail is not None:
        if projection(home) == projection(detail):
            red("click-nochange-nav")
        else:
            print("HAPSIM-P8-CHAIN-CLICK-CHANGE proof=nav-item "
                  "from=02-home-tap to=03-detail")
    before = chain["steps"].get("05-settings")
    after = chain["steps"].get("06-settings-toggle")
    if before is not None and after is not None:
        a = projection(before)
        b = projection(after)
        differing = [x for x, y in zip(a, b) if x != y]
        if len(a) != len(b) or len(differing) != 1 or \
                differing[0][0] != "p6_settings_state":
            red("click-nochange-toggle")
        else:
            print("HAPSIM-P8-CHAIN-CLICK-CHANGE proof=toggle "
                  "from=05-settings to=06-settings-toggle "
                  "id=p6_settings_state")
    # Honest scroll: full build + offset, nothing virtualized or rebuilt.
    if len(chain["scroll"]) != 1:
        red("scroll-line")
    else:
        scroll = chain["scroll"][0]
        if scroll["app"] != "p6_settings_rows" or scroll["offset"] != 13:
            red("scroll-target")
        if scroll["built"] != 25:
            red("scroll-built:%d" % scroll["built"])
        if before is not None and after is not None and \
                chain["steps"].get("07-settings-scrolled") is not None:
            last = chain["steps"]["07-settings-scrolled"]
            if len(last["nodes"]) != len(after["nodes"]):
                red("scroll-rebuild")
            if projection(last) != projection(after):
                red("scroll-projection")
            if not reds:
                print("HAPSIM-P8-CHAIN-SCROLL-OK app=p6_settings_rows "
                      "offset=13 built=%d consistent=1"
                      % scroll["built"])

    # Structural comparison against the P6 canonical UITrees.
    canon_ok = 0
    for label in STEPS:
        step = chain["steps"].get(label)
        if step is None:
            continue
        canon_step = CANON_OF[label]
        canon = read_canonical(CANON_DIR / canon_step / "uitree-canon.txt")
        fails = canonical_compare(label, projection(step), canon)
        if fails:
            red("canon:%s" % label)
        else:
            canon_ok += 1

    if reds:
        raise GateRed("HAPSIM-P8-CHAIN-STRICT-RED reasons=%d first=%s"
                      % (len(reds), reds[0]))
    print("HAPSIM-P8-CHAIN-OK steps=%d canon=%d appStarted=false"
          % (len(STEPS), canon_ok))


def baseline_compare(facts: dict[str, str], observed: dict[str, str]) -> None:
    if facts["state"] != "ok":
        raise GateRed("HAPSIM-P8-CHAIN-BASELINE-MISMATCH expected=state "
                      "observed=%s" % facts["state"])
    for key, want in facts.items():
        got = observed.get(key)
        if got != want:
            raise GateRed("HAPSIM-P8-CHAIN-BASELINE-MISMATCH expected=%s "
                          "observed=%s key=%s" % (want, got, key))
    for key in observed:
        if key not in facts:
            raise GateRed("HAPSIM-P8-CHAIN-BASELINE-MISMATCH "
                          "expected=absent observed=%s key=%s"
                          % (observed[key], key))
    print("HAPSIM-P8-CHAIN-BASELINE-OK steps=%s" % facts.get("steps"))


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(add_help=True)
    parser.add_argument("--baseline", type=Path, default=None)
    parser.add_argument("--emit-baseline", action="store_true")
    parser.add_argument("--emit-expected", action="store_true")
    parser.add_argument("--expected", type=Path, default=EXPECTED)
    parser.add_argument("--negative", default="none",
                        choices=["none", "event-missing",
                                 "event-import-missing"])
    parser.add_argument("--expect-red", default=None)
    parser.add_argument("--expect-no-echo", action="store_true")
    # Mutation drills rebuild a deliberately altered mock abc; the normal gate
    # never passes this and always builds from the committed sources with the
    # sha256 sidecar check.
    parser.add_argument("--mocks-abc", type=Path, default=None)
    args = parser.parse_args(argv)

    started = time.monotonic()
    try:
        p8_entry.verify_hap()
        prereq = p8_entry.prerequisites()
        scratch = Path(tempfile.mkdtemp(prefix="hapsim-p8-chain-"))
        host = p8_entry.host_pack(prereq["sysroot"], scratch)
        # build_mocks() below owns the mock build so that its mock-abc-drift
        # red (and --mocks-abc for the mutation drill) is the only path.
        cli, engine, _preload, _mocks = p8_entry.build_artifacts(
            prereq, scratch, with_mocks=False)
        preload = build_driver(prereq, scratch, args.negative)
        mocks = args.mocks_abc if args.mocks_abc is not None \
            else build_mocks(prereq, scratch)
        if not mocks.is_file():
            raise GateRed("HAPSIM-P8-CHAIN-STRICT-RED reason=mocks-missing")
        rc, log = run_chain(prereq, cli, engine, preload, mocks, scratch, host)
        elapsed = time.monotonic() - started
        if elapsed > TOTAL_BUDGET:
            raise GateRed("HAPSIM-P8-CHAIN-STRICT-RED reason=budget")
        chain = parse_chain(log)

        if args.emit_expected:
            for label in STEPS:
                step = chain["steps"].get(label)
                if step is None:
                    continue
                for i, row in enumerate(projection(step)):
                    print("%s\t%d\t%s\t%s\t%s"
                          % (label, i, row[0], row[1], row[2] or "-"))
            return 0
        if args.emit_baseline:
            for key, value in fact_rows(chain).items():
                print("%s\t%s" % (key, value))
            return 0 if rc == 0 else 1
        if args.expect_red is not None:
            token = args.expect_red
            if token not in log:
                print("HAPSIM-P8-CHAIN-MUTATION-MISSING token=%s rc=%d"
                      % (token, rc))
                return 1
            if rc == 0:
                print("HAPSIM-P8-CHAIN-MUTATION-MISSING token=%s rc=0" % token)
                return 1
            if args.expect_no_echo:
                # The product-form "no usable mocks" drill must be a typed red
                # with no echoed handler work: a CHAIN-HILOG or CHAIN-ROUTER
                # line would mean the gutted mock still served a call (fake
                # success), so reject it.
                hilog_echo = sum(1 for line in log.splitlines()
                                 if line.startswith("HAPSIM-P8-CHAIN-HILOG"))
                router_echo = sum(1 for line in log.splitlines()
                                  if line.startswith("HAPSIM-P8-CHAIN-ROUTER"))
                if hilog_echo or router_echo:
                    print("HAPSIM-P8-CHAIN-MUTATION-FAIL token=%s reason=echo "
                          "hilog=%d router=%d"
                          % (token, hilog_echo, router_echo))
                    return 1
                print("HAPSIM-P8-CHAIN-MUTATION-OK token=%s rc=%d echo=0"
                      % (token, rc))
                return 0
            print("HAPSIM-P8-CHAIN-MUTATION-OK token=%s rc=%d" % (token, rc))
            return 0
        expected = read_expected(args.expected)
        strict_check(chain, rc, log, expected)
        if args.baseline is not None:
            baseline_compare(read_baseline(args.baseline), fact_rows(chain))
        return 0
    except p8_entry.PrereqMissing as exc:
        print(str(exc))
        return 2
    except GateRed as exc:
        print(str(exc))
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
