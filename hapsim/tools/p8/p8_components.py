#!/usr/bin/env python3
"""P8-F components-app coverage gate.

Drives the *product* CLI through the committed components HAP's real records
(bundle com.hapsim.p6components, module entry, pages Index/Detail) on the image
1.1 runtime:

    hapsim run com.hapsim.p6components --hap <committed HAP>
        --entry-ohm '@bundle:&entry/src/main/ets/pages/Index&'
        --entry-preload-abc <driver-components.abc>
        --entry-mocks-abc <mock abc built for this bundle>
        --entry-chain

The engine registers the runtime's own SetBundleName + SetMockModuleList and
pre-executes the mock records (no symbol interposition); the preload installs
the shared facade and the driver's __hapsimP8Step drives three snapshots.
Sibling page records are executed by the engine on the same VM/abc when the
step reply is `nav:push:<ohm>`.

What this gate owns that P8-C/P8-D/P8-E do not:

  * the Grid/GridItem/ForEach surface of the home page: the exact 60 compiled
    cells under the Grid, and every cell Text's recorded TextAlign.Center;
  * the Swiper surface of the Detail page: two slides, each a Column with
    FlexAlign.Center, plus index/autoPlay/loop/indicator recorded inert;
  * the real tap -> hilog/router.pushUrl -> Detail record -> router.back ->
    restored home tree chain on a second app (no Toggle, no List).

Modes:
  strict (default)     parse the three snapshots, assert node/text/count
                       facts, real handler hilog lines, the pushUrl/back router
                       events, and that the restored home tree is unchanged.
                       Red is HAPSIM-P8-COMPONENTS-STRICT-RED.
  --baseline FILE      compare the committed ratchet (observed facts).
  --emit-baseline      print the observed facts as key<TAB>value for review.
  --expect-red TOKEN   run and require TOKEN in the output with a nonzero exit
                       (mutation drills).
  --mocks-abc FILE     use a caller-built mock abc instead of the canonical
                       build (mutation drills only; the normal path always
                       rebuilds from committed sources and sha-verifies).

The canonical mock build is sha-checked for THIS bundle: arkts/mocks/build.sh
reads the keyed sidecar entry `com.hapsim.p6components/entry`, so a stale or
wrong-bundle abc cannot silently serve the run.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import p8_entry  # noqa: E402  (shared prereq/build helpers, same tool dir)
import p8_chain  # noqa: E402  (snapshot parser, same tool dir)

REPO = p8_entry.REPO
HAP = REPO / "tools" / "apps" / "components" / "dist" / "entry-default-signed.hap"
BUNDLE = "com.hapsim.p6components"
MODULE = "entry"
RECORD = "entry.src.main.ets.pages.Index"
OHM = "@bundle:&entry/src/main/ets/pages/Index&"
DRIVER = REPO / "arkts" / "p8" / "driver-components.js"
MOCKS_BUILD = REPO / "arkts" / "mocks" / "build.sh"
ROSTER_FILE = REPO / "tools" / "p8" / "facade-required.txt"

ENTRY_TIMEOUT = 90
TOTAL_BUDGET = 120.0
CELLS = 60
LABELS = ["01-home-initial", "02-detail", "03-home-back"]
APP_OF = {"01-home-initial": "Index", "02-detail": "Detail",
          "03-home-back": "Index"}
REQUIRED_HILOG = [
    ("info", "HAPSIM_CMP", "HAPSIM_CMP_NAV_DETAIL"),
    ("info", "HAPSIM_CMP", "HAPSIM_CMP_DETAIL_APPEAR"),
    ("info", "HAPSIM_CMP", "HAPSIM_CMP_BACK_DETAIL"),
]
REQUIRED_ROUTER = [("pushUrl", "pages/Detail"), ("back", "-")]

HOME_RE = re.compile(
    r"^HAPSIM-P8-COMPONENTS-HOME step=(\S+) n=(\d+) grid=(\d+) cells=(\d+) "
    r"textalign=(\d+) image=(\d+) appStarted=false$")
DETAIL_RE = re.compile(
    r"^HAPSIM-P8-COMPONENTS-DETAIL step=(\S+) n=(\d+) swiper=(\d+) "
    r"slides=(\d+) justify=(\d+) appStarted=false$")
BACK_RE = re.compile(
    r"^HAPSIM-P8-COMPONENTS-BACK step=(\S+) n=(\d+) restored=(\d+) "
    r"appStarted=false$")
ASSERT_FAIL_RE = re.compile(
    r"^HAPSIM-P8-COMPONENTS-ASSERT-FAIL step=(\S+) reason=(\S+)")
FRAME_RE = re.compile(r"^HAPSIM-P8-ENTRY-FRAME frame=(\d+) n=(\d+)$")


class GateRed(RuntimeError):
    pass


def verify_hap() -> str:
    if not HAP.is_file():
        raise p8_entry.PrereqMissing(
            "HAPSIM-P8-COMPONENTS-SKIPPED reason=hap-missing")
    sidecar = HAP.with_name(HAP.name + ".sha256")
    if not sidecar.is_file():
        raise p8_entry.PrereqMissing(
            "HAPSIM-P8-COMPONENTS-SKIPPED reason=hap-sha-missing")
    want = sidecar.read_text(encoding="utf-8").split()[0].strip().lower()
    got = p8_entry.sha256_file(HAP)
    if want != got:
        raise GateRed("HAPSIM-P8-COMPONENTS-ASSERT-FAIL "
                      "reason=hap-sha-mismatch")
    return got


def build_mocks(prereq: dict, scratch: Path) -> Path:
    mocks = scratch / "hapsim-p8-components-mocks.abc"
    env = os.environ.copy()
    env["ES2ABC"] = str(prereq["es2abc"])
    proc = p8_entry.run_checked(
        [str(MOCKS_BUILD), str(mocks), BUNDLE, MODULE], env=env)
    if proc.returncode != 0 or not mocks.is_file():
        detail = (proc.stdout or "") + (proc.stderr or "")
        if "sha256 mismatch" in detail:
            raise GateRed("HAPSIM-P8-COMPONENTS-ASSERT-FAIL "
                          "reason=mock-abc-drift")
        raise GateRed("HAPSIM-P8-COMPONENTS-ASSERT-FAIL reason=mocks-build")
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
        "--entry-ohm", OHM,
        "--entry-preload-abc", str(preload),
        "--entry-mocks-abc", str(mocks),
        "--entry-chain",
        "--instance", "p8-components",
        "--data-root", str(data_root),
        "--host", str(host),
        "--sysroot", str(sysroot),
        "--engine", str(engine),
    ]
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, env=env,
                              timeout=ENTRY_TIMEOUT)
    except subprocess.TimeoutExpired:
        return 124, "HAPSIM-P8-COMPONENTS-STRICT-RED reason=timeout"
    return proc.returncode, (proc.stdout or "") + "\n" + (proc.stderr or "")


def parse_components(log: str) -> dict:
    out = {"home": None, "detail": None, "back": None,
           "assert_fail": [], "frames": []}
    for line in log.splitlines():
        m = HOME_RE.match(line)
        if m:
            out["home"] = {"step": m.group(1), "n": int(m.group(2)),
                           "grid": int(m.group(3)), "cells": int(m.group(4)),
                           "textalign": int(m.group(5)),
                           "image": int(m.group(6))}
            continue
        m = DETAIL_RE.match(line)
        if m:
            out["detail"] = {"step": m.group(1), "n": int(m.group(2)),
                             "swiper": int(m.group(3)),
                             "slides": int(m.group(4)),
                             "justify": int(m.group(5))}
            continue
        m = BACK_RE.match(line)
        if m:
            out["back"] = {"step": m.group(1), "n": int(m.group(2)),
                           "restored": int(m.group(3))}
            continue
        m = ASSERT_FAIL_RE.match(line)
        if m:
            out["assert_fail"].append((m.group(1), m.group(2)))
            continue
        m = FRAME_RE.match(line)
        if m:
            out["frames"].append(int(m.group(1)))
    return out


def projection(step: dict) -> list[tuple[str, str, str]]:
    return [(nid, ntype, text) for _, nid, ntype, text in step["nodes"]
            if nid != "-"]


def projection_sha(rows: list[tuple[str, str, str]]) -> str:
    return hashlib.sha256(
        "".join("%s|%s|%s\n" % row for row in rows).encode("utf-8")
    ).hexdigest()


def by_id(step: dict, app_id: str):
    return next((row for row in projection(step) if row[0] == app_id), None)


def strict_check(chain: dict, comp: dict, rc: int, log: str) -> None:
    reds: list[str] = []

    def red(reason: str) -> None:
        reds.append(reason)
        print("HAPSIM-P8-COMPONENTS-STRICT-RED reason=%s" % reason)

    if not chain["facade_ok"]:
        red("facade")
    if not chain["mocks_ok"]:
        red("mocks")
    if rc != 0:
        red("exit:%d" % rc)
    if comp["assert_fail"]:
        red("assert:%s" % comp["assert_fail"][0][1])
    if chain["chain_ok"] is None:
        red("chain-ok-missing")
    else:
        # Five __hapsimP8Step calls (three snapshots + tap/nav + done), one
        # sibling record executed by the engine.
        if chain["chain_ok"][0] < 5 or chain["chain_ok"][1] != 1:
            red("step-count:%d,%d" % chain["chain_ok"])
    if chain["fail"]:
        red("chain-fail:%s" % chain["fail"][0])
    if chain["events"]:
        red("event:%s" % chain["events"][0])
    if chain["errors"]:
        red("structure:%s" % chain["errors"][0])
    if chain["order"] != LABELS:
        red("step-order")

    home = chain["steps"].get("01-home-initial")
    detail = chain["steps"].get("02-detail")
    back = chain["steps"].get("03-home-back")
    for label, step in (("01-home-initial", home), ("02-detail", detail),
                        ("03-home-back", back)):
        if step is None:
            red("step-missing:%s" % label)
            continue
        if step["app"] != APP_OF[label]:
            red("app:%s=%s" % (label, step["app"]))
        print("HAPSIM-P8-COMPONENTS-STEP-OK step=%s app=%s n=%d"
              % (label, step["app"], len(projection(step))))

    # --- home first frame ------------------------------------------------
    if home is not None and comp["home"] is not None:
        facts = comp["home"]
        want = {"cmp_home_title": ("Text", "P6 COMPONENTS HOME"),
                "cmp_home_state": ("Text", "CMP-STATE: ready"),
                "cmp_home_open": ("Button", "OPEN DETAIL"),
                "cmp_home_image": ("Image", ""),
                "cmp_grid": ("Grid", "")}
        for app_id, (ntype, text) in want.items():
            row = by_id(home, app_id)
            if row is None:
                red("home-missing:%s" % app_id)
            elif row[1] != ntype:
                red("home-type:%s=%s" % (app_id, row[1]))
            elif text and row[2] != text:
                red("home-text:%s=%s" % (app_id, row[2]))
        cells = 0
        for n in range(CELLS):
            row = by_id(home, "cmp_cell_%d" % n)
            if row is None or row[1] != "Text" or row[2] != "CMP-CELL-%d" % n:
                red("home-cell:%d" % n)
                break
            cells += 1
        if cells != CELLS:
            red("home-cells:%d" % cells)
        if facts["cells"] != CELLS:
            red("home-grid-cells:%d" % facts["cells"])
        if facts["textalign"] != 1:
            red("home-textalign:%d" % facts["textalign"])
        if facts["grid"] != 1 or facts["image"] != 1:
            red("home-grid-image:%d,%d" % (facts["grid"], facts["image"]))
        if facts["n"] != len(home["nodes"]):
            red("home-n:%d!=%d" % (facts["n"], len(home["nodes"])))
        if not reds:
            print("HAPSIM-P8-COMPONENTS-GRID step=01-home-initial id=cmp_grid "
                  "cells=%d textalign=center appStarted=false" % cells)
    elif comp["home"] is None:
        red("home-facts-missing")

    # --- detail page -----------------------------------------------------
    if detail is not None and comp["detail"] is not None:
        facts = comp["detail"]
        want = {"cmp_detail_title": ("Text", "CMP DETAIL"),
                "cmp_detail_note": ("Text", "CMP-DETAIL: swiper"),
                "cmp_swiper": ("Swiper", ""),
                "cmp_slide_0": ("Text", "CMP-SLIDE-ONE"),
                "cmp_slide_1": ("Text", "CMP-SLIDE-TWO")}
        for app_id, (ntype, text) in want.items():
            row = by_id(detail, app_id)
            if row is None:
                red("detail-missing:%s" % app_id)
            elif row[1] != ntype:
                red("detail-type:%s=%s" % (app_id, row[1]))
            elif text and row[2] != text:
                red("detail-text:%s=%s" % (app_id, row[2]))
        if facts["swiper"] != 1 or facts["slides"] != 2:
            red("detail-swiper:%d,%d" % (facts["swiper"], facts["slides"]))
        if facts["justify"] != 1:
            red("detail-justify:%d" % facts["justify"])
        if facts["n"] != len(detail["nodes"]):
            red("detail-n:%d!=%d" % (facts["n"], len(detail["nodes"])))
        if not reds:
            print("HAPSIM-P8-COMPONENTS-SWIPER step=02-detail id=cmp_swiper "
                  "slides=2 justify=center appStarted=false")
    elif comp["detail"] is None:
        red("detail-facts-missing")

    # --- back restores the home tree ------------------------------------
    if back is not None and comp["back"] is not None:
        if comp["back"]["restored"] != 1:
            red("back-restored:%d" % comp["back"]["restored"])
        if home is not None and projection(back) != projection(home):
            red("back-projection")
        if comp["back"]["n"] != len(back["nodes"]):
            red("back-n:%d!=%d" % (comp["back"]["n"], len(back["nodes"])))
        if not reds:
            print("HAPSIM-P8-COMPONENTS-BACK-OK step=03-home-back "
                  "restored=1")

    # --- real handler / router evidence ---------------------------------
    for want in REQUIRED_HILOG:
        if want not in chain["hilog"]:
            red("hilog:%s" % want[2])
    if chain["router"] != REQUIRED_ROUTER:
        red("router-events")
    if detail is not None and home is not None:
        if projection(detail) == projection(home):
            red("no-nav-change")

    if reds:
        raise GateRed("HAPSIM-P8-COMPONENTS-STRICT-RED reasons=%d first=%s"
                      % (len(reds), reds[0]))
    frames = len(comp["frames"])
    print("HAPSIM-P8-COMPONENTS-OK steps=%d frames=%d home_n=%d cells=%d "
          "detail_n=%d slides=2 nav=1 hilog=%d router=%d appStarted=false"
          % (len(LABELS), frames, len(home["nodes"]) if home else -1,
             comp["home"]["cells"] if comp["home"] else -1,
             len(detail["nodes"]) if detail else -1,
             len(chain["hilog"]), len(chain["router"])))


def fact_rows(chain: dict, comp: dict) -> dict[str, str]:
    facts = {"state": "ok", "steps": str(len(chain["order"])),
             "frames": str(len(comp["frames"]))}
    if chain["chain_ok"] is not None:
        facts["chain_ok"] = "steps=%d nav=%d" % chain["chain_ok"]
    for label in chain["order"]:
        step = chain["steps"][label]
        rows = projection(step)
        facts["step.%s.app" % label] = step["app"]
        facts["step.%s.n" % label] = str(len(rows))
        facts["step.%s.raw_n" % label] = str(len(step["nodes"]))
        facts["step.%s.projection_sha256" % label] = projection_sha(rows)
    if comp["home"] is not None:
        facts["home.cells"] = str(comp["home"]["cells"])
        facts["home.textalign"] = str(comp["home"]["textalign"])
        facts["home.n"] = str(comp["home"]["n"])
    if comp["detail"] is not None:
        facts["detail.swiper"] = str(comp["detail"]["swiper"])
        facts["detail.slides"] = str(comp["detail"]["slides"])
        facts["detail.justify"] = str(comp["detail"]["justify"])
        facts["detail.n"] = str(comp["detail"]["n"])
    if comp["back"] is not None:
        facts["back.restored"] = str(comp["back"]["restored"])
        facts["back.n"] = str(comp["back"]["n"])
    facts["hilog.count"] = str(len(chain["hilog"]))
    facts["router.pushUrl"] = str(sum(1 for kind, _ in chain["router"]
                                      if kind == "pushUrl"))
    facts["router.back"] = str(sum(1 for kind, _ in chain["router"]
                                   if kind == "back"))
    return facts


def read_baseline(path: Path) -> dict[str, str]:
    if not path.is_file():
        raise p8_entry.PrereqMissing(
            "HAPSIM-P8-COMPONENTS-SKIPPED reason=baseline-missing")
    facts: dict[str, str] = {}
    for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split("\t")
        if len(parts) != 2 or not parts[0]:
            raise GateRed("HAPSIM-P8-COMPONENTS-BASELINE-MISMATCH "
                          "expected=tsv observed=bad-line-%d" % lineno)
        if parts[0] in facts:
            raise GateRed("HAPSIM-P8-COMPONENTS-BASELINE-MISMATCH "
                          "expected=duplicate-key observed=%s" % parts[0])
        facts[parts[0]] = parts[1]
    if "state" not in facts:
        raise GateRed("HAPSIM-P8-COMPONENTS-BASELINE-MISMATCH expected=state "
                      "observed=absent")
    return facts


def baseline_compare(facts: dict[str, str], observed: dict[str, str]) -> None:
    if facts["state"] != "ok":
        raise GateRed("HAPSIM-P8-COMPONENTS-BASELINE-MISMATCH expected=state "
                      "observed=%s" % facts["state"])
    for key, want in facts.items():
        got = observed.get(key)
        if got != want:
            raise GateRed("HAPSIM-P8-COMPONENTS-BASELINE-MISMATCH "
                          "expected=%s observed=%s key=%s" % (want, got, key))
    for key in observed:
        if key not in facts:
            raise GateRed("HAPSIM-P8-COMPONENTS-BASELINE-MISMATCH "
                          "expected=absent observed=%s key=%s"
                          % (observed[key], key))
    print("HAPSIM-P8-COMPONENTS-BASELINE-OK steps=%s cells=%s"
          % (facts.get("steps"), facts.get("home.cells")))


def read_roster() -> list[str]:
    """The committed expected roster, one name per line (P8-F roster guard)."""
    if not ROSTER_FILE.is_file():
        raise GateRed("HAPSIM-P8-ROSTER-FAIL reason=file-missing "
                      "file=tools/p8/facade-required.txt")
    names = [line.strip() for line in
             ROSTER_FILE.read_text(encoding="utf-8").splitlines()
             if line.strip()]
    dup = sorted({n for n in names if names.count(n) > 1})
    if dup:
        raise GateRed("HAPSIM-P8-ROSTER-FAIL reason=duplicate-expected "
                      "names=%s" % ",".join(dup))
    return names


def check_roster(log: str) -> None:
    """Assert the facade's own FACADE-OK roster equals the committed file.

    The facade prints `HAPSIM-P8-FACADE-OK globals=<names> appStarted=false`
    from the same REQUIRED array it checks on globalThis.  This cell compares
    that runtime set (exact names, exact count, no duplicates) against
    tools/p8/facade-required.txt, so a name silently dropped from BOTH REQUIRED
    and the install line still turns the gate red even though the facade's
    self-check would then pass.
    """
    expected = read_roster()
    line = next((l for l in log.splitlines()
                 if l.startswith("HAPSIM-P8-FACADE-OK globals=")), None)
    if line is None:
        raise GateRed("HAPSIM-P8-ROSTER-FAIL reason=missing-facade-ok")
    raw = line[len("HAPSIM-P8-FACADE-OK globals="):].split(" ", 1)[0]
    observed = [n for n in raw.split(",") if n]
    dup = sorted({n for n in observed if observed.count(n) > 1})
    missing = [n for n in expected if n not in observed]
    extra = [n for n in observed if n not in expected]
    if (len(observed) != len(expected) or set(observed) != set(expected)
            or dup):
        raise GateRed(
            "HAPSIM-P8-ROSTER-FAIL expected=%d got=%d missing=%s extra=%s "
            "duplicate=%s"
            % (len(expected), len(observed),
               ",".join(missing) or "-", ",".join(extra) or "-",
               ",".join(dup) or "-"))
    print("HAPSIM-P8-ROSTER-OK count=%d file=tools/p8/facade-required.txt"
          % len(expected))


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(add_help=True)
    parser.add_argument("--baseline", type=Path, default=None)
    parser.add_argument("--emit-baseline", action="store_true")
    parser.add_argument("--expect-red", default=None)
    parser.add_argument("--mocks-abc", type=Path, default=None)
    args = parser.parse_args(argv)

    started = time.monotonic()
    try:
        verify_hap()
        prereq = p8_entry.prerequisites()
        scratch = Path(tempfile.mkdtemp(prefix="hapsim-p8-components-"))
        host = p8_entry.host_pack(prereq["sysroot"], scratch)
        # build_artifacts builds CLI+engine and, with shell=DRIVER, the driver
        # preload from the single shared facade.  Mocks are built below so the
        # keyed sha check (and --mocks-abc) is the only path.
        cli, engine, preload, _unused = p8_entry.build_artifacts(
            prereq, scratch, shell=DRIVER, with_mocks=False)
        mocks = args.mocks_abc if args.mocks_abc is not None \
            else build_mocks(prereq, scratch)
        if not mocks.is_file():
            raise GateRed("HAPSIM-P8-COMPONENTS-ASSERT-FAIL reason=mocks-missing")
        rc, log = run_chain(prereq, cli, engine, preload, mocks, scratch, host)
        elapsed = time.monotonic() - started
        if elapsed > TOTAL_BUDGET:
            raise GateRed("HAPSIM-P8-COMPONENTS-STRICT-RED reason=budget")
        chain = p8_chain.parse_chain(log)
        comp = parse_components(log)

        if args.emit_baseline:
            for key, value in fact_rows(chain, comp).items():
                print("%s\t%s" % (key, value))
            return 0 if rc == 0 else 1
        if args.expect_red is not None:
            token = args.expect_red
            if token not in log:
                print("HAPSIM-P8-COMPONENTS-MUTATION-MISSING token=%s rc=%d"
                      % (token, rc))
                return 1
            if rc == 0:
                print("HAPSIM-P8-COMPONENTS-MUTATION-MISSING token=%s rc=0"
                      % token)
                return 1
            print("HAPSIM-P8-COMPONENTS-MUTATION-OK token=%s rc=%d"
                  % (token, rc))
            return 0
        check_roster(log)
        strict_check(chain, comp, rc, log)
        if args.baseline is not None:
            baseline_compare(read_baseline(args.baseline),
                             fact_rows(chain, comp))
        return 0
    except p8_entry.PrereqMissing as exc:
        print(str(exc))
        return 2
    except GateRed as exc:
        print(str(exc))
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
