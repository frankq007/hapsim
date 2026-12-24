#!/usr/bin/env python3
"""Assert the P6 complex app's real UITree dump.

Input is the JSON written by `uitest dumpLayout`. With `--canon` the script
prints one stable `id|type|text` line per node whose inspector id starts with
`p6_`, in document order, so two runs of the same step can be diffed (bounds,
status-bar text and clocks are deliberately excluded). The other modes make
per-step assertions and derive click coordinates from the real bounds, never
from hard-coded pixels.

Exit codes: 0 pass, 1 assertion failed, 2 bad input.
"""

from __future__ import annotations

import argparse
import json
import sys


def walk(node, out):
    attrs = node.get("attributes") or {}
    node_id = attrs.get("id", "")
    if node_id.startswith("p6_"):
        out.append(
            {
                "id": node_id,
                "type": attrs.get("type", ""),
                "text": attrs.get("text", ""),
                "bounds": attrs.get("bounds", ""),
            }
        )
    for child in node.get("children") or []:
        walk(child, out)


def load(path: str) -> list[dict]:
    with open(path, encoding="utf-8") as fh:
        tree = json.load(fh)
    out: list[dict] = []
    walk(tree, out)
    return out


def node_ids(nodes: list[dict]) -> dict[str, dict]:
    return {node["id"]: node for node in nodes}


def parse_bounds(raw: str) -> tuple[int, int, int, int]:
    left, rest = raw.split("][")
    x0, y0 = (int(v) for v in left.strip("[]").split(","))
    x1, y1 = (int(v) for v in rest.strip("[]").split(","))
    return x0, y0, x1, y1


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("dump")
    ap.add_argument("--canon", action="store_true", help="print canonical id|type|text lines")
    ap.add_argument("--bounds", metavar="ID", help="print 'x0 y0 x1 y1' for ID")
    ap.add_argument("--center", metavar="ID", help="print 'x y' centre for ID")
    ap.add_argument("--has", action="append", default=[], metavar="ID",
                    help="fail unless ID is present (repeatable)")
    ap.add_argument("--text", metavar="ID", help="print ID's text")
    ap.add_argument("--assert-eq", action="append", default=[], metavar="ID=VALUE",
                    help="fail unless ID's text equals VALUE (repeatable)")
    ap.add_argument("--assert-contains", action="append", default=[], metavar="ID=SUB",
                    help="fail unless ID's text contains SUB (repeatable)")
    args = ap.parse_args()

    try:
        nodes = load(args.dump)
    except (OSError, json.JSONDecodeError, ValueError, KeyError) as exc:
        print(f"ERROR: cannot read dump: {exc}", file=sys.stderr)
        return 2
    index = node_ids(nodes)

    if args.bounds or args.center:
        node_id = args.bounds or args.center
        if node_id not in index:
            print(f"ERROR: node {node_id} not present", file=sys.stderr)
            return 1
        try:
            x0, y0, x1, y1 = parse_bounds(index[node_id]["bounds"])
        except (ValueError, IndexError):
            print(f"ERROR: cannot parse bounds {index[node_id]['bounds']!r}", file=sys.stderr)
            return 2
        if args.center:
            print(f"{(x0 + x1) // 2} {(y0 + y1) // 2}")
        else:
            print(f"{x0} {y0} {x1} {y1}")
        return 0

    if args.text:
        if args.text not in index:
            print(f"ERROR: node {args.text} not present", file=sys.stderr)
            return 1
        print(index[args.text]["text"])
        return 0

    if args.canon:
        print(f"node_count={len(nodes)}")
        for node in nodes:
            print(f"{node['id']}|{node['type']}|{node['text']}")

    problems: list[str] = []
    for node_id in args.has:
        if node_id not in index:
            problems.append(f"missing node {node_id}")
    for spec in args.assert_eq:
        node_id, _, want = spec.partition("=")
        if node_id not in index:
            problems.append(f"missing node {node_id}")
        elif index[node_id]["text"] != want:
            problems.append(f"{node_id}: got {index[node_id]['text']!r}, want {want!r}")
    for spec in args.assert_contains:
        node_id, _, sub = spec.partition("=")
        if node_id not in index:
            problems.append(f"missing node {node_id}")
        elif sub not in index[node_id]["text"]:
            problems.append(f"{node_id}: {index[node_id]['text']!r} does not contain {sub!r}")

    if problems:
        for problem in problems:
            print(f"FAIL {problem}", file=sys.stderr)
        return 1
    if args.has or args.assert_eq or args.assert_contains:
        print("OK p6 uitree assertions passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
