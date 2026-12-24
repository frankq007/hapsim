#!/usr/bin/env python3
"""Cross-check reason/error/event tokens between the code and DESIGN.md.

This is a documentation audit helper, not a gate: it is deliberately not part
of tests/integration/run-all.sh (P6-I convention).  It uses only the Python
standard library and reads the checked-out tree.

Outputs these lists:
  * doc-only     -- tokens the design names but the code never produces;
  * code-only    -- tokens the code produces but the design never mentions
                    (events are listed for review; reason tokens are errors);
  * mismatches   -- reason tokens whose design exit code differs from the
                    exit code statically visible in the engine source;
  * anchor-symbol mismatches -- `symbol` file:line refs whose line or
                    enclosing definition lacks `symbol` (informational).

Exit status: 0 when there is no doc-only token, no reason token missing from
the design, and no exit-code mismatch; 1 otherwise (code-only *events* and
anchor-symbol mismatches are informational and do not fail the run).

Usage:
  python3 tools/docs-token-check.py [--root DIR] [--design FILE] [-v]
"""

from __future__ import annotations

import argparse
import glob
import re
import sys
from pathlib import Path

TOKEN_RE = re.compile(r"^[a-z][a-z0-9]*(?:-[a-z0-9]+)+$")
EVENT_RE = re.compile(r"HAPSIM-[A-Z0-9][A-Z0-9-]*[A-Z0-9]")

# Token families that DESIGN documents as reasons/error codes.  Other strings
# that happen to be hyphenated lowercase (tool names, component names) are
# ignored.
REASON_FAMILIES = (
    "abc-",
    "arkui-page-",
    "asset-",
    "bootstrap-",
    "bundle-",
    "canon-",
    "collect-",
    "conf-",
    "config-",
    "data-root-",
    "device-",
    "emulator-",
    "engine-",
    "etsstdlib-",
    "evidence-",
    "final-state-",
    "frame-",
    "fresh-",
    "hap-",
    "hdc-",
    "input-",
    "install-",
    "instance-",
    "internal-",
    "jsvm-",
    "launch-",
    "log-",
    "manifest-",
    "out-",
    "param-",
    "png-",
    "raster-",
    "record-",
    "runtime-",
    "sha256sums-",
    "socket-",
    "surface-",
    "uitree-",
    "usage-",
    "wm-",
    "world-writable",
    "write-",
)
SPECIAL_REASONS = {"ok", "symbols", "engine-error", "config-check", "config"}


def is_reason(token: str) -> bool:
    return token in SPECIAL_REASONS or token.startswith(REASON_FAMILIES)


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8", errors="replace")


def design_lines(design: str) -> list[str]:
    return design.splitlines()


def design_reason_tokens(lines: list[str]) -> set[str]:
    """Reason tokens the design states as current facts.

    Sources: the §7.13 reason table (rows with an exit column), the §19
    `| reason |` row, and the two token paragraphs for HAP/install errors.
    """
    tokens: set[str] = set()
    in_713 = False
    for line in lines:
        if line.startswith("### 7.13"):
            in_713 = True
            continue
        if line.startswith("## 8."):
            in_713 = False
        if in_713:
            m = re.match(r"\|\s*`([a-z][a-z0-9-]+)`\s*\|\s*[0-9]+\s*\|", line)
            if m:
                tokens.add(m.group(1))
        if re.match(r"\|\s*reason\s*\|", line):
            tokens.update(re.findall(r"`([a-z][a-z0-9-]+)`", line))
        if "token 表：" in line or line.startswith("安装拒绝（`install-*`"):
            tokens.update(
                t for t in re.findall(r"`([a-z][a-z0-9-]+)`", line) if is_reason(t)
            )
    return tokens


def design_exit_codes(lines: list[str]) -> dict[str, int]:
    """Exit codes stated by the §7.13 reason table."""
    out: dict[str, int] = {}
    in_713 = False
    for line in lines:
        if line.startswith("### 7.13"):
            in_713 = True
            continue
        if line.startswith("## 8."):
            in_713 = False
        if not in_713:
            continue
        m = re.match(r"\|\s*`([a-z][a-z0-9-]+)`\s*\|\s*([0-9]+)\s*\|", line)
        if m:
            out[m.group(1)] = int(m.group(2))
    return out


def design_mentions(design: str) -> set[str]:
    """Every token-shaped string the design mentions anywhere (fences included)."""
    return {t for t in re.findall(r"[a-z][a-z0-9]*(?:-[a-z0-9]+)+", design)}


def design_mentions_token(design: str, token: str) -> bool:
    """True when the design mentions `token`, including bare words like `ok`."""
    return re.search(rf"(?<![a-z0-9-]){re.escape(token)}(?![a-z0-9-])", design) is not None


def design_event_tokens(design: str) -> set[str]:
    """Event tokens, expanding the `FOO-BAR/BAZ/QUX` shorthand used in prose."""
    tokens = set(EVENT_RE.findall(design))
    for group in re.findall(r"HAPSIM-[A-Z0-9-]+(?:/[A-Z0-9-]+)+", design):
        parts = group.split("/")
        head = parts[0]
        prefixes = [head.rsplit("-", 1)[0] + "-" + part for part in parts[1:]]
        tokens.update([head] + prefixes)
    return tokens


def drop_prefix_fragments(tokens: set[str]) -> set[str]:
    """Remove `HAPSIM-FRAME` when `HAPSIM-FRAME-WRITE` exists (format-string prefix)."""
    return {
        t
        for t in tokens
        if not any(other.startswith(t + "-") for other in tokens)
    }


def code_reason_tokens(root: Path) -> tuple[set[str], dict[str, int]]:
    """Tokens produced as reasons plus the exit codes visible in the source."""
    tokens: set[str] = set()
    exits: dict[str, int] = {}

    # Rust: stable reason constants (dscore reason module, emulator codes, ...).
    for path in glob.glob(str(root / "crates" / "*" / "src" / "**" / "*.rs"), recursive=True):
        text = read(Path(path))
        for tok in re.findall(r'pub const [A-Z0-9_]+: &str = "([a-z0-9-]+)";', text):
            tokens.add(tok)

    engine = root / "native" / "engine"
    ctext = ""
    for path in sorted(glob.glob(str(engine / "*.[ch]"))):
        ctext += read(Path(path)) + "\n"
    # die_v(token, code, ...) and status_fail(token, code) carry the exit code.
    for tok, code in re.findall(r'die_v\("([a-z0-9-]+)",\s*([0-9]+)', ctext):
        tokens.add(tok)
        exits[tok] = int(code)
    for tok, code in re.findall(r'status_fail\("([a-z0-9-]+)",\s*([0-9]+)\)', ctext):
        tokens.add(tok)
        exits[tok] = int(code)
    # hapsim_die_reason(token, ...) always exits 2.
    for tok in re.findall(r'hapsim_die_reason\("([a-z0-9-]+)"', ctext):
        tokens.add(tok)
        exits.setdefault(tok, 2)
    # runtime_result_fields(): *reason = "token"; followed by *code = N;
    for tok, code in re.findall(
        r'\*reason = "([a-z0-9-]+)";\s*\n\s*\*code = ([0-9]+);', ctext
    ):
        tokens.add(tok)
        exits[tok] = int(code)

    # Native helpers that own their own failure tokens.
    for pat in (
        "native/framesink/*.c",
        "native/wm/*.cpp",
        "native/runtime-shim/*.c",
    ):
        for path in glob.glob(str(root / pat)):
            text = read(Path(path))
            tokens.update(
                re.findall(
                    r'"(frame-[a-z-]+|wm-[a-z-]+|surface-unavailable|raster-failed|'
                    r"png-encode-failed|instance-unresolved)\"",
                    text,
                )
            )

    return {t for t in tokens if is_reason(t) and t != "hapsim-shim-status"}, exits


def code_event_tokens(root: Path) -> set[str]:
    files: list[str] = []
    for pat in (
        "crates/*/src/**/*.rs",
        "native/**/*.[ch]",
        "native/**/*.cpp",
        "arkts/bootstrap/*.js",
        "arkts/page/*.js",
        "tests/integration/*.sh",
        "tools/**/*.sh",
    ):
        files += glob.glob(str(root / pat), recursive=True)
    tokens: set[str] = set()
    for path in files:
        tokens.update(EVENT_RE.findall(read(Path(path))))
    return tokens


# `symbol` file:line references (`` `xxx` lib.rs:423 ``, optional `（`/backtick
# before the path).  Qualified names (`Type::method`) do not match: they are not
# declarations.  Ranges (`file:717-723`) are checked at both endpoints.  Loose
# "inside this function" anchors pass when the line is in the symbol's
# definition region; ambiguous basenames (several lib.rs) pass on any candidate.
ANCHOR_RE = re.compile(
    r"`([A-Za-z_][A-Za-z0-9_]*)`\s*(?:[（(]\s*`?)?"
    r"((?:[A-Za-z0-9_.-]+/)*[A-Za-z0-9_.-]+\.(?:rs|c|h|cpp|sh|py)):(\d+)(?:-(\d+))?"
)
ANCHOR_DIRS = ("crates", "native", "tools", "tests", "arkts", "spikes")
DEF_RE = re.compile(
    r"^(\s*)(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?"
    r"(?:fn|struct|enum|const|static|mod)\s+(\w+)"
)


def anchor_candidates(root: Path, name: str) -> list[Path]:
    if "/" in name:
        return [root / name] if (root / name).is_file() else []
    found: list[Path] = []
    for top in ANCHOR_DIRS:
        if (root / top).is_dir():
            found.extend(
                p for p in (root / top).rglob(name)
                if p.is_file() and "target" not in p.parts
            )
    return found


def anchor_holds(lines: list[str], symbol: str, line_no: int) -> bool:
    if not 1 <= line_no <= len(lines):
        return False
    if re.search(rf"(?<![A-Za-z0-9_]){re.escape(symbol)}(?![A-Za-z0-9_])",
                 lines[line_no - 1]):
        return True
    defs = [(i, len(m.group(1)), m.group(2))
            for i, line in enumerate(lines, 1) if (m := DEF_RE.match(line))]
    for start, indent, name in defs:
        if name != symbol or start > line_no:
            continue
        end = next((p for p in range(start + 1, len(lines) + 1)
                    if ((m := DEF_RE.match(lines[p - 1])) and len(m.group(1)) <= indent)
                    or (lines[p - 1].strip() == "}"
                        and len(lines[p - 1]) - len(lines[p - 1].lstrip()) <= indent)),
                   len(lines))
        if start <= line_no <= end:
            return True
    return False


def anchor_mismatches(root: Path, design: str) -> list[str]:
    out: list[str] = []
    for doc_line, line in enumerate(design.splitlines(), 1):
        for m in ANCHOR_RE.finditer(line):
            symbol, name = m.group(1), m.group(2)
            points = [int(m.group(3))] + ([int(m.group(4))] if m.group(4) else [])
            where = f"{name}:{m.group(3)}" + (f"-{m.group(4)}" if m.group(4) else "")
            candidates = anchor_candidates(root, name)
            if not candidates:
                out.append(f"DESIGN.md:{doc_line} `{symbol}` {where} (no such file)")
            elif not any(all(anchor_holds(read(p).splitlines(), symbol, n)
                             for n in points) for p in candidates):
                out.append(f"DESIGN.md:{doc_line} `{symbol}` {where}")
    return out


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", default=str(Path(__file__).resolve().parents[1]))
    parser.add_argument("--design", default=None)
    parser.add_argument("-v", "--verbose", action="store_true")
    args = parser.parse_args()

    root = Path(args.root)
    design_path = Path(args.design) if args.design else root / "DESIGN.md"
    design = read(design_path)
    lines = design_lines(design)

    doc_reasons = design_reason_tokens(lines)
    doc_exits = design_exit_codes(lines)
    doc_mentions = design_mentions(design)
    code_reasons, code_exits = code_reason_tokens(root)
    code_events = drop_prefix_fragments(code_event_tokens(root))
    doc_events = drop_prefix_fragments(design_event_tokens(design))

    doc_only_reasons = sorted(doc_reasons - code_reasons)
    code_only_reasons = sorted(
        t
        for t in code_reasons
        if t not in doc_mentions and not design_mentions_token(design, t)
    )
    mismatch = sorted(
        (tok, doc_exits[tok], code_exits[tok])
        for tok in doc_exits
        if tok in code_exits and doc_exits[tok] != code_exits[tok]
    )
    doc_only_events = sorted(doc_events - code_events)
    code_only_events = sorted(code_events - doc_events)
    anchor_bad = anchor_mismatches(root, design)

    def show(title: str, items: list) -> None:
        print(f"{title} ({len(items)}):")
        for item in items:
            print(f"  - {item}")
        if not items:
            print("  (none)")

    print(f"design: {design_path}")
    print(f"reason tokens: design={len(doc_reasons)} code={len(code_reasons)}")
    print()
    show("DOC-ONLY reason tokens (design names, code does not produce)", doc_only_reasons)
    print()
    show("CODE-ONLY reason tokens (code produces, design never mentions)", code_only_reasons)
    print()
    show(
        "MAPPING MISMATCH (token, design exit, code exit)",
        [f"{t}: design={d} code={c}" for t, d, c in mismatch],
    )
    print()
    show("DOC-ONLY event tokens (design names, no code/script emits)", doc_only_events)
    print()
    show("CODE-ONLY event tokens (informational; prefixes/selftest/gate tokens)", code_only_events)
    print()
    show("ANCHOR-SYMBOL MISMATCHES (informational; line/region lacks the symbol)", anchor_bad)

    failed = bool(doc_only_reasons or code_only_reasons or mismatch or doc_only_events)
    print()
    print("docs-token-check: " + ("FAIL" if failed else "OK"))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
