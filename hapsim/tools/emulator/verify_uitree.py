#!/usr/bin/env python3
"""Assert the O4 demo app's real UITree dump.

The dump is the JSON written by `uitest dumpLayout`. With `--canon` the script
prints a stable `id|type|text` line per demo node so two runs can be diffed.
With `--state initial|clicked` it asserts the counter text and button label,
which is what proves that a real click reached ArkUI state.

Exit codes: 0 pass, 1 assertion failed, 2 bad input.
"""

from __future__ import annotations

import argparse
import json
import sys

DEMO_IDS = ("o4_title", "o4_bundle", "o4_swatch", "o4_count", "o4_button", "o4_last")


def walk(node, out):
    attrs = node.get("attributes") or {}
    node_id = attrs.get("id", "")
    if node_id.startswith("o4_"):
        out[node_id] = {
            "type": attrs.get("type", ""),
            "text": attrs.get("text", ""),
            "bounds": attrs.get("bounds", ""),
            "background": attrs.get("backgroundColor", ""),
        }
    for child in node.get("children") or []:
        walk(child, out)


def load(path: str) -> dict:
    with open(path, encoding="utf-8") as fh:
        return json.load(fh)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("dump")
    ap.add_argument("--canon", action="store_true", help="print canonical id|type|text lines")
    ap.add_argument("--state", choices=("initial", "clicked"))
    ap.add_argument("--allow-missing", action="append", default=[],
                    help="demo id that may be absent (repeatable)")
    ap.add_argument("--bounds", metavar="ID", help="print 'x0 y0 x1 y1' for ID")
    ap.add_argument("--center", metavar="ID", help="print 'x y' centre for ID")
    args = ap.parse_args()

    try:
        tree = load(args.dump)
    except (OSError, json.JSONDecodeError) as exc:
        print(f"ERROR: cannot read dump: {exc}", file=sys.stderr)
        return 2

    nodes: dict[str, dict] = {}
    walk(tree, nodes)

    if args.bounds or args.center:
        node_id = args.bounds or args.center
        if node_id not in nodes:
            print(f"ERROR: node {node_id} not present", file=sys.stderr)
            return 1
        raw = nodes[node_id]["bounds"]
        try:
            left, rest = raw.split("][")
            x0, y0 = (int(v) for v in left.strip("[]").split(","))
            x1, y1 = (int(v) for v in rest.strip("[]").split(","))
        except ValueError:
            print(f"ERROR: cannot parse bounds {raw!r}", file=sys.stderr)
            return 2
        if args.center:
            print(f"{(x0 + x1) // 2} {(y0 + y1) // 2}")
        else:
            print(f"{x0} {y0} {x1} {y1}")
        return 0

    if args.canon:
        print(f"node_count={len(nodes)}")
        for node_id in DEMO_IDS:
            if node_id in nodes:
                n = nodes[node_id]
                print(f"{node_id}|{n['type']}|{n['text']}")

    allow = set(args.allow_missing)
    problems: list[str] = []
    for node_id in DEMO_IDS:
        if node_id not in nodes and node_id not in allow:
            problems.append(f"missing node {node_id}")

    if args.state and not problems:
        count = nodes["o4_count"]["text"]
        button = nodes["o4_button"]["text"]
        last = nodes["o4_last"]["text"]
        if args.state == "initial":
            want = {
                "o4_count": "HAPSIM-O4-COUNT: 0",
                "o4_button": "TAP ME (0)",
                "o4_last": "HAPSIM-O4-LAST: none",
            }
        else:
            want = {
                "o4_count": "HAPSIM-O4-COUNT: 1",
                "o4_button": "TAP ME (1)",
                "o4_last": "HAPSIM-O4-LAST: tap-1",
            }
        got = {"o4_count": count, "o4_button": button, "o4_last": last}
        for key, expected in want.items():
            if got[key] != expected:
                problems.append(f"{key}: got {got[key]!r}, want {expected!r}")
        if nodes["o4_title"]["text"] != "HAPSIM O4 DEMO":
            problems.append(f"o4_title: got {nodes['o4_title']['text']!r}")
        if nodes["o4_swatch"]["background"].upper() != "#FFFF3366":
            problems.append(f"o4_swatch background: got {nodes['o4_swatch']['background']!r}")

    if problems:
        for p in problems:
            print(f"FAIL {p}", file=sys.stderr)
        return 1
    print("OK uitree assertions passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
