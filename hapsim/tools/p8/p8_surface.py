#!/usr/bin/env python3
"""P8-A ArkUI facade surface census and host-engine gap gate.

Two jobs, one parser:

  extract  Read the committed HAPs under tools/apps/, recover the page and
           ability records from ets/modules.abc (via ark_disasm), and print the
           real ArkUI global surface as TSV:
               app  record  kind  name  calls  pa-line  provenance
           The provenance is a source file:line when the name occurs in the
           app's .ets/.ts sources, otherwise the build product path plus the
           record and the disassembly line of the first load.

  gate     Generate one plain-JS probe per app from the records and globals
           found above, compile it with arkts/page/build.sh, and actually run
           it in the host engine (native/engine/out/hapsim_engine_ohos).  The
           probe resolves every global by direct identifier reference, so an
           absent global is a real ReferenceError, not a string match.  The
           gate is red until the facade owns every global.

Fixed output tokens (documented in docs/P8-FACADE-GAP.md):
    HAPSIM-P8-ENTRY              one per page/ability record
    HAPSIM-P8-GLOBAL-MISSING     one per absent global per record
    HAPSIM-P8-GLOBAL-PRESENT     one per present global per record
    HAPSIM-P8-ASSERT             one per shape assertion, status=ok|fail
    HAPSIM-P8-ASSERTION-MISSING  an implemented global has no assertion
    HAPSIM-P8-FACADE-GAP         the aggregate census (strict/summary)
    HAPSIM-P8-FACADE-OK          no gap and every assertion passed
    HAPSIM-P8-FACADE-GATE-BASELINE-OK
    HAPSIM-P8-FACADE-GATE-STRICT-RED
    HAPSIM-P8-BASELINE-NEW / HAPSIM-P8-BASELINE-STALE
    HAPSIM-P8-* error tokens (HAP sha, records, probe, timeout)

Exit codes: 0 green, 1 red, 2 prerequisite missing (nothing faked).

Standard library only.  The probe execution is the only thing that can
declare a global missing; source grep is used only for provenance text.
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
from collections import OrderedDict
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]

# The three committed apps, in the order the PM names them.  The app token is
# the directory name; it is also the `app=` field of every probe event.
APPS = ("complex", "components", "multi-module")

SENTINEL_NAME = "__hapsim_p8_absent_global__"
SENTINEL_RECORD = "sentinel"

# Same defaults as arkts/page/build.sh and evidence-o5/d1_frame.sh.
DEFAULT_DISASM = "/opt/command-line-tools/sdk/default/openharmony/toolchains/ark_disasm"
DEFAULT_ES2ABC = (
    "/opt/command-line-tools/sdk/default/openharmony/ets/build-tools/"
    "ets-loader/bin/ark/build/bin/es2abc"
)
GLOBAL_LOAD_RE = re.compile(r'tryldglobalbyname 0x[0-9a-f]+, "([^"]+)"')
RECORD_RE = re.compile(r"&(entry\.src\.main\.ets\.[^&]+)&")
SCOPE_PREFIXES = (
    "entry.src.main.ets.pages.",
    "entry.src.main.ets.entryability.",
)
BUDGET_SECONDS = 110.0
ENGINE_TIMEOUT = 30


class GateError(RuntimeError):
    """A red gate finding, not a prerequisite problem."""


class PrereqMissing(RuntimeError):
    """A prerequisite is absent; exit 2 so a skip never looks like a pass."""


# ---------------------------------------------------------------------------
# HAP / disassembly
# ---------------------------------------------------------------------------


def app_dir(app: str) -> Path:
    return REPO / "tools" / "apps" / app


def hap_path(app: str) -> Path:
    return app_dir(app) / "dist" / "entry-default-signed.hap"


def verify_hap_sha(app: str) -> str:
    """The .hap.sha256 next to the artifact must describe the artifact."""
    hap = hap_path(app)
    sidecar = hap.with_name(hap.name + ".sha256")
    if not hap.is_file():
        raise PrereqMissing(f"HAPSIM-P8-SKIPPED reason=hap app={app} path={hap}")
    if not sidecar.is_file():
        raise GateError(f"HAPSIM-P8-HAP-SHA-MISSING app={app} path={sidecar}")
    want = sidecar.read_text(encoding="utf-8").split()[0].strip().lower()
    got = hashlib.sha256(hap.read_bytes()).hexdigest()
    if want != got:
        raise GateError(
            f"HAPSIM-P8-HAP-SHA-MISMATCH app={app} want={want} got={got}"
        )
    return got


def read_hap_json(app: str, member: str):
    import json

    with zipfile.ZipFile(hap_path(app)) as zf:
        with zf.open(member) as fh:
            return json.load(fh)


def extract_abc(app: str, dest: Path) -> Path:
    with zipfile.ZipFile(hap_path(app)) as zf:
        with zf.open("ets/modules.abc") as fh:
            dest.write_bytes(fh.read())
    return dest


def disassemble(abc: Path, pa: Path, disasm: str) -> None:
    proc = subprocess.run(
        [disasm, str(abc), str(pa)], capture_output=True, text=True
    )
    if proc.returncode != 0 or not pa.is_file():
        raise GateError(
            "HAPSIM-P8-DISASM-FAIL rc=%d detail=%s"
            % (proc.returncode, (proc.stderr or proc.stdout).strip()[:160])
        )


def record_from_src_entry(src_entry: str) -> str:
    """./ets/entryability/EntryAbility.ets -> entry.src.main.ets.entryability.EntryAbility"""
    path = src_entry.strip()
    if path.startswith("./ets/"):
        path = path[len("./ets/") :]
    if path.endswith(".ets") or path.endswith(".ts"):
        path = path.rsplit(".", 1)[0]
    return "entry.src.main.ets." + path.replace("/", ".")


def expected_records(app: str) -> list[tuple[str, str]]:
    """Manifest truth: pages from main_pages.json, abilities from module.json.

    Returns [(kind, record)] in manifest order.  A manifest entry with no
    matching disassembled record is a hard gate error; this function only
    states what must exist.
    """
    module = read_hap_json(app, "module.json")
    pages = read_hap_json(app, "resources/base/profile/main_pages.json")
    abilities = module.get("module", {}).get("abilities", [])
    out: list[tuple[str, str]] = []
    for src in pages.get("src", []):
        out.append(("page", "entry.src.main.ets." + src.replace("/", ".")))
    for ability in abilities:
        out.append(("ability", record_from_src_entry(ability["srcEntry"])))
    return out


def parse_records(pa: Path) -> "OrderedDict[str, OrderedDict[str, list[int]]]":
    """record -> ordered {global: [calls, first_pa_line]} for in-scope records.

    The current record is the `&<record>&` in a `.function` line; only
    entry.src.main.ets.pages.* and entry.src.main.ets.entryability.* count.
    First-appearance order is preserved per record.
    """
    records: "OrderedDict[str, OrderedDict[str, list[int]]]" = OrderedDict()
    current = None
    with pa.open(encoding="utf-8", errors="replace") as fh:
        for lineno, line in enumerate(fh, 1):
            if line.startswith(".function"):
                match = RECORD_RE.search(line)
                if match:
                    current = match.group(1)
                    records.setdefault(current, OrderedDict())
                else:
                    current = None
                continue
            match = GLOBAL_LOAD_RE.search(line)
            if match and current is not None and current.startswith(SCOPE_PREFIXES):
                name = match.group(1)
                slot = records[current].setdefault(name, [0, lineno])
                slot[0] += 1
    return OrderedDict(
        (record, names)
        for record, names in records.items()
        if record.startswith(SCOPE_PREFIXES)
    )


def check_record_coverage(
    app: str, expected: list[tuple[str, str]], records
) -> None:
    want = {record for _kind, record in expected}
    for kind, record in expected:
        if record not in records:
            raise GateError(
                "HAPSIM-P8-RECORD-MISSING app=%s kind=%s record=%s"
                % (app, kind, record)
            )
    for record in records:
        if record not in want:
            raise GateError(
                "HAPSIM-P8-RECORD-UNEXPECTED app=%s record=%s" % (app, record)
            )


def strip_source_comments(text: str) -> str:
    """Blank out /* ... */ and // comments while preserving line numbers.

    Every consumed character becomes a space except '\\n', so an offset or a
    line index into the result is the same as in the input.  String and
    template literals are kept intact (so `https://` is not a comment), and a
    backslash escape inside a string does not end it.
    """
    out: list[str] = []
    index = 0
    length = len(text)
    in_line = False
    in_block = False
    quote = None
    while index < length:
        char = text[index]
        nxt = text[index + 1] if index + 1 < length else ""
        if in_line:
            if char == "\n":
                in_line = False
                out.append(char)
            else:
                out.append(" ")
            index += 1
            continue
        if in_block:
            if char == "*" and nxt == "/":
                out.append("  ")
                in_block = False
                index += 2
                continue
            out.append("\n" if char == "\n" else " ")
            index += 1
            continue
        if quote is not None:
            out.append(char)
            if char == "\\" and index + 1 < length:
                out.append(text[index + 1])
                index += 2
                continue
            if char == quote:
                quote = None
            index += 1
            continue
        if char in ('"', "'", "`"):
            quote = char
            out.append(char)
            index += 1
            continue
        if char == "/" and nxt == "*":
            out.append("  ")
            in_block = True
            index += 2
            continue
        if char == "/" and nxt == "/":
            out.append("  ")
            in_line = True
            index += 2
            continue
        out.append(char)
        index += 1
    return "".join(out)


def source_provenance(app: str, name: str, record: str) -> str | None:
    """The record's own .ets/.ts code line that mentions the name, or None.

    A page record maps to entry/src/main/ets/pages/<Page>.ets (or .ts) and an
    ability record to entry/src/main/ets/entryability/<Ability>.ets.  Only
    that file counts as source provenance.  Comments are blanked first, so a
    name that appears only in a block/line comment is not a source use and
    falls back to the build-product path + record/line (the same fallback as a
    compiler-generated name such as ViewPU or registerNamedRoute).  The
    word-boundary match keeps `Text` from matching `TextAlign`.
    """
    base = app_dir(app) / "entry" / "src" / "main" / "ets"
    rel = record
    if rel.startswith("entry.src.main.ets."):
        rel = rel[len("entry.src.main.ets.") :]
    files = [base / (rel.replace(".", "/") + ext) for ext in (".ets", ".ts")]
    pattern = re.compile(
        r"(?<![A-Za-z0-9_$])" + re.escape(name) + r"(?![A-Za-z0-9_$])"
    )
    for path in files:
        if not path.is_file():
            continue
        try:
            text = path.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            continue
        for lineno, line in enumerate(
            strip_source_comments(text).splitlines(), 1
        ):
            if pattern.search(line):
                return "%s:%d" % (path.relative_to(REPO).as_posix(), lineno)
    return None


def generated_provenance(app: str, record: str, pa_line: int) -> str:
    return "%s:ets/modules.abc record=%s pa-line=%d" % (
        hap_path(app).relative_to(REPO).as_posix(),
        record,
        pa_line,
    )


def load_surface(app: str, disasm: str, scratch: Path):
    """Returns (expected, records, sha).  Provenance is extract-only."""
    sha = verify_hap_sha(app)
    expected = expected_records(app)
    abc = extract_abc(app, scratch / (app + ".abc"))
    pa = scratch / (app + ".pa")
    disassemble(abc, pa, disasm)
    records = parse_records(pa)
    check_record_coverage(app, expected, records)
    return expected, records, sha


# ---------------------------------------------------------------------------
# Probe generation
# ---------------------------------------------------------------------------


def js_str(text: str) -> str:
    """A double-quoted JS string literal (the inputs are ASCII identifiers)."""
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"') + '"'


def parse_assertions(path: Path) -> "OrderedDict[str, list[tuple[str, str]]]":
    """TSV: name<TAB>js-expression[<TAB>detail]; '#' comments and blanks ignored."""
    table: "OrderedDict[str, list[tuple[str, str]]]" = OrderedDict()
    if not path.is_file():
        return table
    for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        parts = raw.split("\t")
        if len(parts) < 2:
            raise GateError(
                "HAPSIM-P8-ASSERTIONS-BAD line=%d detail=missing-tab" % lineno
            )
        name = parts[0].strip()
        expr = parts[1].strip()
        detail = parts[2].strip() if len(parts) > 2 else "shape"
        if not name or not expr:
            raise GateError(
                "HAPSIM-P8-ASSERTIONS-BAD line=%d detail=empty-field" % lineno
            )
        table.setdefault(name, []).append((expr, detail))
    return table


def build_probe(
    app: str,
    expected: list[tuple[str, str]],
    records,
    assertions,
    implemented: list[str],
) -> str:
    """A plain-JS module: one function per record plus arkuiRender.

    No decorators, no ArkTS syntax: es2abc --module compiles the direct
    identifier references to tryldglobalbyname, the same load the HAP uses.
    """
    chunks: list[str] = []
    chunks.append("/* generated by tools/p8/p8_surface.py: P8-A facade probe */\n")

    for index, (_kind, record) in enumerate(expected):
        names = records[record]
        chunks.append(
            "function record_%d() {\n  var present = [];\n  var missing = [];\n"
            % index
        )
        for name in names:
            safe = re.sub(r"[^A-Za-z0-9]", "_", name)
            chunks.append(
                '  try { var v_%s = %s; if (typeof v_%s === "undefined") '
                "missing.push(%s); else present.push(%s); }\n"
                '  catch (e) { if (e && e.name === "ReferenceError") '
                "missing.push(%s); else throw e; }\n"
                % (safe, name, safe, js_str(name), js_str(name), js_str(name))
            )
        chunks.append("  return {present: present, missing: missing};\n}\n")

    # Sentinel: no fallback may turn an unknown global into an object.
    chunks.append(
        """
function sentinel_check() {
  try { var v = %(name)s; return typeof v !== "undefined"; }
  catch (e) { if (e && e.name === "ReferenceError") return false; throw e; }
}
"""
        % {"name": SENTINEL_NAME}
    )

    # Shape assertions for the globals the facade already owns.  The
    # expression is evaluated in the engine; a removed global is a real
    # ReferenceError here, not a table lookup.
    chunks.append("function run_assertions() {\n")
    for name in implemented:
        for expr, detail in assertions.get(name, []):
            safe = re.sub(r"[^A-Za-z0-9]", "_", name)
            chunks.append(
                '  try { var ok_%s = (%s); '
                'print("HAPSIM-P8-ASSERT name=%s status=" + (ok_%s ? "ok" : "fail") '
                '+ " detail=%s"); }\n'
                '  catch (e) { print("HAPSIM-P8-ASSERT name=%s status=fail '
                'detail=throw-" + (e && e.name ? e.name : "?")); }\n'
                % (safe, expr, name, safe, detail, name)
            )
    chunks.append("}\n")

    chunks.append(
        """
export function arkuiRender() {
"""
    )
    for index, (_kind, record) in enumerate(expected):
        names = list(records[record])
        chunks.append(
            "  var r%d = record_%d();\n"
            '  print("HAPSIM-P8-ENTRY app=%s record=%s globals=%d present=" + '
            'r%d.present.length + " missing=" + r%d.missing.length + '
            ' " appStarted=false");\n'
            % (index, index, app, record, len(names), index, index)
        )
        # Calls are per-name; the lookup keeps the emitted calls= equal to the
        # disassembly count instead of a constant.
        chunks.append(
            "  for (var i%d = 0; i%d < r%d.missing.length; i%d++) {\n"
            % (index, index, index, index)
        )
        for name, (calls, _pa) in records[record].items():
            chunks.append(
                '    if (r%d.missing[i%d] === %s) print("HAPSIM-P8-GLOBAL-MISSING '
                "app=%s record=%s name=%s calls=%d appStarted=false\");\n"
                % (index, index, js_str(name), app, record, name, calls)
            )
        chunks.append("  }\n")
        chunks.append(
            "  for (var j%d = 0; j%d < r%d.present.length; j%d++) {\n"
            '    print("HAPSIM-P8-GLOBAL-PRESENT app=%s record=%s name=" + '
            'r%d.present[j%d] + " appStarted=false");\n'
            "  }\n"
            % (index, index, index, index, app, record, index, index)
        )

    chunks.append("  var sentinel = sentinel_check();\n")
    chunks.append(
        '  if (sentinel) print("HAPSIM-P8-GLOBAL-PRESENT app=%s record=%s '
        'name=%s appStarted=false");\n'
        % (app, SENTINEL_RECORD, SENTINEL_NAME)
    )
    chunks.append(
        '  else print("HAPSIM-P8-GLOBAL-MISSING app=%s record=%s name=%s '
        'calls=0 appStarted=false");\n'
        % (app, SENTINEL_RECORD, SENTINEL_NAME)
    )
    chunks.append("  run_assertions();\n")
    chunks.append("  return {code: 0};\n}\n")
    return "".join(chunks)


# ---------------------------------------------------------------------------
# Engine execution
# ---------------------------------------------------------------------------


def prerequisites() -> dict[str, str]:
    sysroot = Path(
        os.environ.get("HAPSIM_IMAGE_SYSROOT") or (REPO / ".work" / "sysroot")
    )
    engine = Path(
        os.environ.get("HAPSIM_ENGINE")
        or (REPO / "native" / "engine" / "out" / "hapsim_engine_ohos")
    )
    cli = Path(os.environ.get("HAPSIM_CLI") or (REPO / "target" / "debug" / "hapsim"))
    es2abc = Path(os.environ.get("ES2ABC") or DEFAULT_ES2ABC)
    disasm = Path(os.environ.get("ARK_DISASM") or DEFAULT_DISASM)
    loader = sysroot / "system" / "lib" / "ld-musl-x86_64.so.1"
    ark = sysroot / "system" / "lib64" / "platformsdk" / "libark_jsruntime.so"
    for label, path, want_exec in (
        ("sysroot-loader", loader, False),
        ("sysroot-ark", ark, False),
        ("engine", engine, True),
        ("cli", cli, True),
        ("es2abc", es2abc, True),
        ("ark_disasm", disasm, True),
    ):
        ok = path.is_file() and (not want_exec or os.access(path, os.X_OK))
        if not ok:
            raise PrereqMissing(
                "HAPSIM-P8-SKIPPED reason=%s path=%s" % (label, path)
            )
    return {
        "sysroot": str(sysroot),
        "engine": str(engine),
        "cli": str(cli),
        "es2abc": str(es2abc),
        "disasm": str(disasm),
    }


def make_host_pack(sysroot: Path, dest: Path) -> Path:
    """Mirror evidence-o5/d1_frame.sh: symlink the sysroot + libffrt fixup."""
    dest.mkdir(parents=True)
    (dest / "lib64").mkdir()
    system = sysroot / "system"
    for entry in sorted(system.glob("*")):
        if entry.name != "lib64":
            (dest / entry.name).symlink_to(entry)
    for entry in sorted((system / "lib64").glob("*")):
        (dest / "lib64" / entry.name).symlink_to(entry)
    ffrt = dest / "lib64" / "libffrt.so"
    nested = dest / "lib64" / "ndk" / "libffrt.so"
    if not ffrt.exists() and nested.exists():
        ffrt.symlink_to(nested)
    return dest


def build_probe_abc(source: Path, out: Path) -> None:
    env = os.environ.copy()
    env["HAPSIM_PAGE_SOURCE"] = str(source)
    proc = subprocess.run(
        [str(REPO / "arkts" / "page" / "build.sh"), str(out)],
        capture_output=True,
        text=True,
        env=env,
        timeout=60,
    )
    if proc.returncode != 0 or not out.is_file():
        raise GateError(
            "HAPSIM-P8-PROBE-BUILD-FAIL rc=%d detail=%s"
            % (
                proc.returncode,
                (proc.stderr or proc.stdout).strip().splitlines()[-1][:160]
                if (proc.stderr or proc.stdout).strip()
                else "no-output",
            )
        )


def write_conf(
    cli: str, sysroot: str, host: str, data_root: Path, instance: str
) -> Path:
    proc = subprocess.run(
        [
            cli,
            "run",
            "com.hapsim.bootstrap",
            "--config-only",
            "--profile",
            "phone",
            "--host",
            host,
            "--sysroot",
            sysroot,
            "--data-root",
            str(data_root),
            "--instance",
            instance,
            "--with-arkui",
        ],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise GateError(
            "HAPSIM-P8-CONF-FAIL rc=%d detail=%s"
            % (proc.returncode, (proc.stderr or proc.stdout).strip()[:160])
        )
    conf = data_root / "run" / instance / "launcher.conf"
    if not conf.is_file():
        raise GateError("HAPSIM-P8-CONF-MISSING path=%s" % conf)
    return conf


def rewrite_conf(conf: Path, abc: Path, host: str, sysroot: str) -> str:
    lines = conf.read_text(encoding="utf-8").splitlines()
    out = []
    for line in lines:
        if re.match(r"^arkui_page_abc\s*=", line):
            out.append("arkui_page_abc = %s" % abc)
        elif re.match(r"^arkui_page_exports\s*=", line):
            out.append("arkui_page_exports = %s.exports" % abc)
        else:
            out.append(line)
    conf.write_text("\n".join(out) + "\n", encoding="utf-8")
    libpath = ""
    for line in out:
        match = re.match(r"^env\s*=\s*LD_LIBRARY_PATH=(.*)$", line)
        if match:
            libpath = match.group(1)
            break
    if not libpath:
        raise GateError("HAPSIM-P8-CONF-FAIL detail=no-LD_LIBRARY_PATH")
    return libpath.replace("${H}", host).replace("${SYSROOT}", sysroot)


def run_engine(engine: str, conf: Path, libpath: str) -> tuple[int, str]:
    env = os.environ.copy()
    env["LD_LIBRARY_PATH"] = libpath
    try:
        proc = subprocess.run(
            [
                "timeout",
                str(ENGINE_TIMEOUT),
                engine,
                str(conf),
                "--bundle",
                "com.hapsim.bootstrap",
                "--module",
                "entry",
                "--headless",
            ],
            capture_output=True,
            text=True,
            env=env,
            timeout=ENGINE_TIMEOUT + 5,
        )
    except subprocess.TimeoutExpired:
        return 124, "HAPSIM-P8-ENGINE-TIMEOUT"
    return proc.returncode, (proc.stdout or "") + (proc.stderr or "")


# ---------------------------------------------------------------------------
# Gate
# ---------------------------------------------------------------------------


def parse_events(log: str) -> list[str]:
    return [line for line in log.splitlines() if line.startswith("HAPSIM-P8-")]


def app_probe(
    app: str,
    expected: list[tuple[str, str]],
    records,
    assertions,
    implemented: list[str],
    prereq: dict[str, str],
    scratch: Path,
    deadline: float,
) -> list[str]:
    if time.monotonic() > deadline:
        raise GateError("HAPSIM-P8-GATE-TIMEOUT budget=%ds" % int(BUDGET_SECONDS))
    source = scratch / (app + "-probe.js")
    source.write_text(
        build_probe(app, expected, records, assertions, implemented),
        encoding="utf-8",
    )
    abc = scratch / (app + "-probe.abc")
    build_probe_abc(source, abc)

    host = scratch / "host"
    if not host.is_dir():
        make_host_pack(Path(prereq["sysroot"]), host)

    data = scratch / ("data-" + app)
    instance = "p8-" + app
    conf = write_conf(
        prereq["cli"], prereq["sysroot"], str(host), data, instance
    )
    libpath = rewrite_conf(conf, abc, str(host), prereq["sysroot"])
    rc, log = run_engine(prereq["engine"], conf, libpath)
    events = parse_events(log)
    if rc != 0:
        raise GateError(
            "HAPSIM-P8-PROBE-FAIL app=%s rc=%d detail=%s"
            % (app, rc, "engine-timeout" if rc == 124 else "engine-nonzero")
        )
    entries = [e for e in events if e.startswith("HAPSIM-P8-ENTRY")]
    if len(entries) != len(expected):
        raise GateError(
            "HAPSIM-P8-PROBE-FAIL app=%s rc=0 detail=entries=%d-want=%d"
            % (app, len(entries), len(expected))
        )
    return events


def observed_gap(events: list[str]) -> "OrderedDict[str, list[tuple[str, str, int]]]":
    """(app, record, name) -> calls from MISSING events, sentinel excluded."""
    gap: "OrderedDict[str, list[tuple[str, str, int]]]" = OrderedDict()
    for event in events:
        if not event.startswith("HAPSIM-P8-GLOBAL-MISSING"):
            continue
        fields = dict(
            part.split("=", 1) for part in event.split(" ") if "=" in part
        )
        if fields.get("record") == SENTINEL_RECORD:
            continue
        key = fields["app"]
        gap.setdefault(key, []).append(
            (fields["record"], fields["name"], int(fields["calls"]))
        )
    return gap


def all_missing_rows(gap) -> list[tuple[str, str, str, int]]:
    rows: list[tuple[str, str, str, int]] = []
    for app, items in gap.items():
        for record, name, calls in items:
            rows.append((app, record, name, calls))
    return rows


def unique_missing(rows) -> set[str]:
    return {name for _app, _record, name, _calls in rows}


def read_baseline(path: Path) -> list[tuple[str, str, str, int]]:
    rows = []
    seen: set[tuple[str, str, str]] = set()
    for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split("\t")
        if len(parts) != 4:
            raise GateError(
                "HAPSIM-P8-BASELINE-BAD line=%d detail=want-4-fields" % lineno
            )
        key = (parts[0], parts[1], parts[2])
        if key in seen:
            raise GateError(
                "HAPSIM-P8-BASELINE-BAD line=%d detail=duplicate-key" % lineno
            )
        seen.add(key)
        try:
            calls = int(parts[3])
        except ValueError:
            raise GateError(
                "HAPSIM-P8-BASELINE-BAD line=%d detail=calls-not-int" % lineno
            )
        rows.append((parts[0], parts[1], parts[2], calls))
    return rows


def check_assertions(
    events: list[str], assertions, implemented: list[str]
) -> list[str]:
    """Print ASSERTION-MISSING/ASSERT-FAIL findings; return them."""
    findings: list[str] = []
    asserts: dict[str, list[str]] = {}
    for event in events:
        if event.startswith("HAPSIM-P8-ASSERT "):
            fields = dict(
                part.split("=", 1) for part in event.split(" ") if "=" in part
            )
            asserts.setdefault(fields.get("name", ""), []).append(
                fields.get("status", "")
            )
    for name in implemented:
        if not assertions.get(name):
            findings.append("HAPSIM-P8-ASSERTION-MISSING name=%s" % name)
            continue
        # The same table is compiled into one probe per app, and each probe
        # runs it after the facade install.  Require every copy to report.
        want = len(assertions[name]) * len(APPS)
        statuses = asserts.get(name, [])
        if len(statuses) != want:
            findings.append(
                "HAPSIM-P8-ASSERT-FAIL name=%s detail=ran-%d-want-%d"
                % (name, len(statuses), want)
            )
        elif any(status != "ok" for status in statuses):
            findings.append(
                "HAPSIM-P8-ASSERT-FAIL name=%s detail=shape" % name
            )
    return findings


def read_implemented(path: Path) -> list[str]:
    names = []
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if line and not line.startswith("#"):
            names.append(line)
    return names


def event_fields(event: str) -> dict[str, str]:
    return dict(part.split("=", 1) for part in event.split(" ") if "=" in part)


def check_sentinel(events: list[str], apps: tuple[str, ...]) -> list[str]:
    """Every app must have exactly one sentinel MISSING and no sentinel PRESENT.

    The sentinel is one unknown name per app probe.  Checking `any(...)` would
    let one app's fallback hide behind the other two; this requires a row per
    app and rejects any present sentinel outright.
    """
    findings: list[str] = []
    counts = {app: {"missing": 0, "present": 0} for app in apps}
    for event in events:
        if "name=" + SENTINEL_NAME not in event:
            continue
        fields = event_fields(event)
        if fields.get("record") != SENTINEL_RECORD:
            continue
        app = fields.get("app")
        if app not in counts:
            continue
        if event.startswith("HAPSIM-P8-GLOBAL-MISSING"):
            counts[app]["missing"] += 1
        elif event.startswith("HAPSIM-P8-GLOBAL-PRESENT"):
            counts[app]["present"] += 1
            findings.append(
                "HAPSIM-P8-SENTINEL-PRESENT app=%s record=sentinel name=%s"
                % (app, SENTINEL_NAME)
            )
    for app in apps:
        if counts[app] != {"missing": 1, "present": 0}:
            findings.append(
                "HAPSIM-P8-SENTINEL-FAIL app=%s missing=%d present=%d"
                % (app, counts[app]["missing"], counts[app]["present"])
            )
    return findings


def check_present_allowed(events: list[str], allowed: set[str]) -> list[str]:
    """Every present global (sentinel aside) must be owned or runtime-provided.

    A facade fallback that installs an unimplemented name as `{}`/Proxy would
    otherwise look present and turn the gap green.  A present name with no
    assertion coverage is a red gate, in strict and baseline mode alike.
    """
    findings: list[str] = []
    seen: set[tuple[str, str, str]] = set()
    for event in events:
        if not event.startswith("HAPSIM-P8-GLOBAL-PRESENT"):
            continue
        fields = event_fields(event)
        if fields.get("record") == SENTINEL_RECORD:
            continue
        name = fields.get("name", "")
        if name in allowed:
            continue
        key = (
            fields.get("app", ""),
            fields.get("record", ""),
            name,
        )
        if key in seen:
            continue
        seen.add(key)
        findings.append(
            "HAPSIM-P8-UNASSERTED-PRESENT app=%s record=%s name=%s"
            % key
        )
    return findings


def gate(args) -> int:
    if args.baseline and not Path(args.baseline).is_file():
        print(
            "HAPSIM-P8-SKIPPED reason=baseline path=%s" % args.baseline,
            file=sys.stderr,
        )
        return 2
    assertions_path = Path(args.assertions)
    if not assertions_path.is_file():
        print(
            "HAPSIM-P8-SKIPPED reason=assertions path=%s" % assertions_path,
            file=sys.stderr,
        )
        return 2
    implemented_path = Path(args.implemented)
    if not implemented_path.is_file():
        print(
            "HAPSIM-P8-SKIPPED reason=implemented path=%s" % implemented_path,
            file=sys.stderr,
        )
        return 2
    runtime_path = Path(args.runtime_provided)
    if not runtime_path.is_file():
        print(
            "HAPSIM-P8-SKIPPED reason=runtime-provided path=%s" % runtime_path,
            file=sys.stderr,
        )
        return 2

    try:
        prereq = prerequisites()
    except PrereqMissing as exc:
        print(str(exc), file=sys.stderr)
        return 2

    try:
        assertions = parse_assertions(assertions_path)
        implemented = read_implemented(implemented_path)
        runtime_provided = read_implemented(runtime_path)
    except GateError as exc:
        print(str(exc))
        return 1
    deadline = time.monotonic() + BUDGET_SECONDS
    scratch = Path(tempfile.mkdtemp(prefix="hapsim-p8-gate."))
    events: list[str] = []
    gap = OrderedDict()
    globals_union: set[str] = set()
    sites = 0
    entries = 0
    pages = 0
    abilities = 0
    try:
        for app in APPS:
            expected, records, _sha = load_surface(
                app, prereq["disasm"], scratch
            )
            for kind, _record in expected:
                entries += 1
                if kind == "page":
                    pages += 1
                else:
                    abilities += 1
            for names in records.values():
                globals_union.update(names)
                sites += sum(calls for calls, _line in names.values())
            app_events = app_probe(
                app,
                expected,
                records,
                assertions,
                implemented,
                prereq,
                scratch,
                deadline,
            )
            events.extend(app_events)
            gap.update(observed_gap(app_events))
    except PrereqMissing as exc:
        print(str(exc), file=sys.stderr)
        return 2
    except GateError as exc:
        print(str(exc))
        return 1
    finally:
        shutil.rmtree(scratch, ignore_errors=True)

    for event in events:
        print(event)

    findings = check_assertions(events, assertions, implemented)
    allowed_present = set(implemented) | set(runtime_provided)
    findings.extend(check_present_allowed(events, allowed_present))
    findings.extend(check_sentinel(events, APPS))
    for finding in findings:
        print(finding)

    rows = all_missing_rows(gap)
    unique = sorted(unique_missing(rows))
    missing_lines = len(rows)

    if args.baseline:
        try:
            baseline = read_baseline(Path(args.baseline))
        except GateError as exc:
            print(str(exc))
            return 1
        want = set(baseline)
        got = set(rows)
        new = sorted(got - want)
        stale = sorted(want - got)
        for app, record, name, calls in new:
            print(
                "HAPSIM-P8-BASELINE-NEW app=%s record=%s name=%s calls=%d"
                % (app, record, name, calls)
            )
        for app, record, name, calls in stale:
            print(
                "HAPSIM-P8-BASELINE-STALE app=%s record=%s name=%s calls=%d"
                % (app, record, name, calls)
            )
        ok = not new and not stale and not findings
        if not ok:
            return 1
        print(
            "HAPSIM-P8-FACADE-GATE-BASELINE-OK missing=%d unique=%d appStarted=false"
            % (missing_lines, len(unique))
        )
        return 0

    # Strict.
    if unique or findings:
        print(
            "HAPSIM-P8-FACADE-GAP apps=%d entries=%d pages=%d abilities=%d "
            "sites=%d globals=%d missing-unique=%d appStarted=false"
            % (
                len(APPS),
                entries,
                pages,
                abilities,
                sites,
                len(globals_union),
                len(unique),
            )
        )
        print(
            "HAPSIM-P8-FACADE-GATE-STRICT-RED missing=%d unique=%d appStarted=false"
            % (missing_lines, len(unique))
        )
        return 1

    print(
        "HAPSIM-P8-FACADE-OK apps=%d entries=%d appStarted=false"
        % (len(APPS), entries)
    )
    return 0


# ---------------------------------------------------------------------------
# extract
# ---------------------------------------------------------------------------


def extract(args) -> int:
    disasm = os.environ.get("ARK_DISASM") or DEFAULT_DISASM
    if not (Path(disasm).is_file() and os.access(disasm, os.X_OK)):
        print(
            "HAPSIM-P8-SKIPPED reason=ark_disasm path=%s" % disasm,
            file=sys.stderr,
        )
        return 2
    scratch = Path(tempfile.mkdtemp(prefix="hapsim-p8-extract."))
    try:
        for app in APPS:
            try:
                expected, records, _sha = load_surface(app, disasm, scratch)
            except GateError as exc:
                print(str(exc), file=sys.stderr)
                return 1
            kinds = {record: kind for kind, record in expected}
            for record, names in records.items():
                for name, (calls, pa_line) in names.items():
                    prov = source_provenance(app, name, record) or (
                        generated_provenance(app, record, pa_line)
                    )
                    print(
                        "\t".join(
                            [
                                app,
                                record,
                                kinds.get(record, "?"),
                                name,
                                str(calls),
                                str(pa_line),
                                prov,
                            ]
                        )
                    )
    finally:
        shutil.rmtree(scratch, ignore_errors=True)
    return 0


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)

    p_extract = sub.add_parser("extract", help="print the per-record surface TSV")
    p_extract.set_defaults(func=extract)

    p_gate = sub.add_parser("gate", help="run the host-engine facade gate")
    p_gate.add_argument(
        "--assertions", default="tools/p8/facade-assertions.tsv"
    )
    p_gate.add_argument(
        "--implemented", default="tools/p8/implemented.txt"
    )
    p_gate.add_argument(
        "--runtime-provided", default="tools/p8/runtime-provided.txt"
    )
    p_gate.add_argument("--baseline", default=None)
    p_gate.set_defaults(func=gate)

    args = parser.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
