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

The reason-exit table (`tools/reason-exits.tsv`) is the machine-readable
token -> allowed-exit-codes contract (PM 2026-12-24 ruling).  It is checked in
both directions and against both implementations:
  * every reason the code emits must have a table row;
  * every table token must be mentioned in DESIGN.md;
  * every exit code visible in the C engine (`code_exits`) and in the O5 Rust
    sources (`O5Error::new(..., N)`, `invalid()`, `mismatch()`) must be allowed
    by the row;
  * every token in DESIGN's structured reason tables must document an exit
    code that the row allows.

Anchor-symbol strictness was deliberately NOT tightened in this batch (PM
2026-12-24, following item 154: the anchors were re-taken in d8c0d26 and the
backfill/repair cost outweighs the return).  `anchor_holds`, its interval rule
and its failure weighting are unchanged.

Exit status: 0 when there is no doc-only token, no reason token missing from
the design, no exit-code mismatch, and no reason-exit-table violation; 1
otherwise (code-only *events* and anchor-symbol mismatches are informational
and do not fail the run).

Usage:
  python3 tools/docs-token-check.py [--root DIR] [--design FILE]
                                    [--table FILE] [-v]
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
    "entry-",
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

# Machine-readable token -> allowed exit codes (PM 2026-12-24 ruling).
DEFAULT_TABLE = "tools/reason-exits.tsv"
TABLE_TOKEN_RE = re.compile(r"^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$")
EXIT_SET_RE = re.compile(r"^[0-9]+(?:,[0-9]+)*$")
# `以上 \`hap-*\` 拒绝全部 exit 2` assigns an exit to a whole token family.
GROUP_EXIT_RE = re.compile(r"以上 `([a-z][a-z0-9]*-)\*` 拒绝全部 exit ([0-9]+)")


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


def parse_reason_table(path: Path) -> tuple[dict[str, tuple[str, set[int] | None, str]], list[str]]:
    """Parse `token<TAB>side<TAB>allowed-exit-codes<TAB>note`.

    `allowed` is None for `n/a` (a diagnostic reason with no exit of its own).
    Returns the rows plus parse errors.
    """
    rows: dict[str, tuple[str, set[int] | None, str]] = {}
    errors: list[str] = []
    for lineno, line in enumerate(read(path).splitlines(), 1):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        parts = line.split("\t")
        if len(parts) != 4:
            errors.append(f"{path.name}:{lineno}: expected 4 columns, got {len(parts)}")
            continue
        token, side, codes, note = parts
        if not TABLE_TOKEN_RE.match(token):
            errors.append(f"{path.name}:{lineno}: bad token {token!r}")
            continue
        if token in rows:
            errors.append(f"{path.name}:{lineno}: duplicate token {token}")
            continue
        if not side.strip():
            errors.append(f"{path.name}:{lineno}: empty side for {token}")
            continue
        if codes == "n/a":
            allowed = None
        elif EXIT_SET_RE.match(codes):
            allowed = {int(c) for c in codes.split(",")}
        else:
            errors.append(f"{path.name}:{lineno}: bad exit set {codes!r} for {token}")
            continue
        rows[token] = (side, allowed, note)
    return rows, errors


def split_md_row(line: str) -> list[str]:
    return [c.strip() for c in line.strip().strip("|").split("|")]


def design_table_exits(lines: list[str]) -> dict[str, set[int]]:
    """Per-token exits from every DESIGN markdown table with token/reason and
    an `exit` column (the §7.13 table, the §19 run table and the P7-A table).
    """
    out: dict[str, set[int]] = {}
    i = 0
    while i < len(lines):
        line = lines[i]
        if not line.startswith("|"):
            i += 1
            continue
        cells = split_md_row(line)
        low = [c.lower() for c in cells]
        tok_col = next((low.index(h) for h in ("token", "reason") if h in low), None)
        exit_col = low.index("exit") if "exit" in low else None
        if tok_col is None or exit_col is None:
            i += 1
            continue
        i += 1
        while i < len(lines) and lines[i].startswith("|"):
            row = split_md_row(lines[i])
            i += 1
            if len(row) <= max(tok_col, exit_col):
                continue
            if all(re.fullmatch(r":?-+:?", c) for c in row if c):
                continue
            m = re.fullmatch(r"([0-9]+(?:,[0-9]+)*)", row[exit_col])
            if not m:
                continue
            codes = {int(c) for c in m.group(1).split(",")}
            for token in re.findall(r"`([a-z][a-z0-9-]+)`", row[tok_col]):
                out.setdefault(token, set()).update(codes)
    return out


def design_group_exits(design: str) -> list[tuple[str, int]]:
    """`以上 `hap-*` 拒绝全部 exit 2` -> [("hap-", 2)]."""
    return [(prefix, int(code)) for prefix, code in GROUP_EXIT_RE.findall(design)]


def documented_design_exit(
    token: str,
    table_exits: dict[str, set[int]],
    groups: list[tuple[str, int]],
) -> set[int] | None:
    """Exit codes DESIGN documents for `token`, or None when it documents none."""
    codes = set(table_exits.get(token, ()))
    codes.update(code for prefix, code in groups if token.startswith(prefix))
    return codes or None


def split_rust_call(text: str, open_paren: int) -> str | None:
    """Return the inside of the call starting at `open_paren`, skipping string
    literals and nested brackets."""
    depth = 0
    i = open_paren
    in_str = False
    escaped = False
    while i < len(text):
        ch = text[i]
        if in_str:
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == '"':
                in_str = False
        elif ch == '"':
            in_str = True
        elif ch in "([{":
            depth += 1
        elif ch in ")]}":
            depth -= 1
            if depth == 0:
                return text[open_paren + 1 : i]
        i += 1
    return None


def split_rust_args(call: str) -> list[str]:
    args: list[str] = []
    depth = 0
    cur = ""
    in_str = False
    escaped = False
    for ch in call:
        if in_str:
            cur += ch
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == '"':
                in_str = False
            continue
        if ch == '"':
            in_str = True
            cur += ch
        elif ch in "([{":
            depth += 1
            cur += ch
        elif ch in ")]}":
            depth -= 1
            cur += ch
        elif ch == "," and depth == 0:
            args.append(cur)
            cur = ""
        else:
            cur += ch
    args.append(cur)
    return [a for a in args if a.strip()]


def rust_reason(expr: str, consts: dict[str, str]) -> str | None:
    expr = expr.strip()
    m = re.match(r'"([a-z0-9-]+)"', expr)
    if m:
        return m.group(1)
    m = re.fullmatch(r"[A-Za-z_][A-Za-z0-9_:]*", expr)
    if m:
        return consts.get(m.group(0).split("::")[-1])
    return None


def o5_rust_exits(root: Path) -> tuple[dict[str, set[int]], list[str]]:
    """reason -> exit codes statically visible in the O5 Rust sources.

    Sources: `O5Error::new(<const|literal>, ..., N)`, the local `invalid()`
    (always 2) and `mismatch()` (always 1) wrappers, plus `O5Error::invalid`
    and `O5Error::mismatch`.  Walks hapsim-o5 and the record driver.

    Mechanically limited: a bare `let exit = ...` that never becomes an
    `O5Error` (record_skipped's 2/0 skip pair) is invisible here.  Those rows
    are guarded by tests/integration/p7b-unattended.sh instead.
    """
    files = sorted(glob.glob(str(root / "crates" / "hapsim-o5" / "src" / "**" / "*.rs"), recursive=True))
    record = root / "crates" / "hapsim-run" / "src" / "o5record.rs"
    if record.is_file():
        files.append(str(record))
    consts: dict[str, str] = {}
    for path in files:
        for name, token in re.findall(
            r'pub const ([A-Z0-9_]+): &str = "([a-z0-9-]+)";', read(Path(path))
        ):
            consts[name] = token
    out: dict[str, set[int]] = {}

    def add(token: str | None, code: int | None) -> None:
        if token is not None and code is not None:
            out.setdefault(token, set()).add(code)

    for path in files:
        text = read(Path(path))
        for m in re.finditer(r"O5Error::new\(", text):
            call = split_rust_call(text, m.end() - 1)
            if call is None:
                continue
            args = split_rust_args(call)
            if len(args) < 2:
                continue
            try:
                code = int(args[-1].strip())
            except ValueError:
                continue
            add(rust_reason(args[0], consts), code)
        for pattern, code in (
            (r"O5Error::invalid\(\s*([^,]+)", 2),
            (r"O5Error::mismatch\(\s*([^,]+)", 1),
            (r"(?<![\w.])invalid\(\s*([^,)]+)", 2),
            (r"(?<![\w.])mismatch\(\s*([^,)]+)", 1),
        ):
            for m in re.finditer(pattern, text):
                add(rust_reason(m.group(1), consts), code)
    return out, sorted(consts.values())


def code_event_tokens(root: Path) -> set[str]:
    files: list[str] = []
    for pat in (
        "crates/*/src/**/*.rs",
        "native/**/*.[ch]",
        "native/**/*.cpp",
        "arkts/bootstrap/*.js",
        "arkts/mocks/*.ts",
        "arkts/p8/*.js",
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
    # PM 2026-12-24: do NOT tighten this rule (item 154).  The anchors were
    # re-taken in d8c0d26 and the backfill return does not justify a stricter
    # interval/definition check, so this function and anchor_mismatches stay
    # byte-for-byte unchanged.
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
    parser.add_argument("--table", default=None)
    parser.add_argument("-v", "--verbose", action="store_true")
    args = parser.parse_args()

    root = Path(args.root)
    design_path = Path(args.design) if args.design else root / "DESIGN.md"
    table_path = Path(args.table) if args.table else root / DEFAULT_TABLE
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

    # ---- reason-exit table (tools/reason-exits.tsv) ----------------------
    table_rows, table_errors = parse_reason_table(table_path)
    table_tokens = set(table_rows)
    table_missing_code = sorted(code_reasons - table_tokens)
    table_not_in_design = sorted(
        t for t in table_tokens if not design_mentions_token(design, t)
    )
    rust_exits, _ = o5_rust_exits(root)

    exit_bad: list[str] = []
    for source, exits in (
        ("c", {t: {c} for t, c in code_exits.items()}),
        ("rust", rust_exits),
    ):
        for token in sorted(exits):
            row = table_rows.get(token)
            if row is None:
                exit_bad.append(f"{token}: {source} exit {sorted(exits[token])} has no table row")
                continue
            allowed = row[1]
            if allowed is None:
                exit_bad.append(
                    f"{token}: {source} exit {sorted(exits[token])} but the table says n/a"
                )
            elif not exits[token] <= allowed:
                exit_bad.append(
                    f"{token}: {source} exit {sorted(exits[token])} not in "
                    f"allowed {{{','.join(str(c) for c in sorted(allowed))}}}"
                )
    table_exits = design_table_exits(lines)
    groups = design_group_exits(design)
    design_exit_missing = sorted(
        t for t in doc_reasons if documented_design_exit(t, table_exits, groups) is None
    )
    design_exit_bad: list[str] = []
    for token in sorted(doc_reasons):
        documented = documented_design_exit(token, table_exits, groups)
        if documented is None:
            continue
        allowed = table_rows.get(token, (None, None, ""))[1]
        if allowed is None:
            continue
        if documented - allowed:
            design_exit_bad.append(
                f"{token}: DESIGN documents {sorted(documented)} but the table "
                f"allows {{{','.join(str(c) for c in sorted(allowed))}}}"
            )

    def show(title: str, items: list) -> None:
        print(f"{title} ({len(items)}):")
        for item in items:
            print(f"  - {item}")
        if not items:
            print("  (none)")

    print(f"design: {design_path}")
    print(f"reason tokens: design={len(doc_reasons)} code={len(code_reasons)}")
    print(f"reason-exit table: {table_path} rows={len(table_rows)}")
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
    print()
    print("REASON-EXIT TABLE")
    show("TABLE PARSE ERRORS", table_errors)
    print()
    show("TABLE MISSING CODE TOKENS (code emits, table has no row)", table_missing_code)
    print()
    show("TABLE TOKENS NOT MENTIONED IN DESIGN", table_not_in_design)
    print()
    show("EXIT NOT ALLOWED BY TABLE (source, token, code exit, allowed)", exit_bad)
    print()
    show("DESIGN EXIT UNDOCUMENTED (structured reason tokens with no exit)", design_exit_missing)
    print()
    show("DESIGN EXIT NOT ALLOWED BY TABLE (token, documented, allowed)", design_exit_bad)

    failed = bool(
        doc_only_reasons
        or code_only_reasons
        or mismatch
        or doc_only_events
        or table_errors
        or table_missing_code
        or table_not_in_design
        or exit_bad
        or design_exit_missing
        or design_exit_bad
    )
    print()
    print("docs-token-check: " + ("FAIL" if failed else "OK"))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
