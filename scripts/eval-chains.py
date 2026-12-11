#!/usr/bin/env python3
"""Multi-turn eval: replays prompt chains (create, then edit with Enter) through `sliver chain`.

Each scenario runs N times. A run passes when every turn answered, the final workspace has no
problem, and the checks on the final folded state hold. The report gives, per scenario, the
pass count, pass@k (at least one run passes) and pass^k (every run passes).

Usage: python3 -I scripts/eval-chains.py --bin ~/.cargo/bin/sliver --out DIR [--runs 5]
       [--only NAME] [--context transcript]   (the old context, for an A/B baseline)
Generated files go to DIR (SLIVER_WORKSPACE_DIR), never to ~/.sliver/workspaces.
"""
import argparse
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

# Checks read the final folded state (`text`, lower case), its title, and the state before the
# last turn (`prev`).

# A 3-number literal such as [-c, cb, -c] or [0.5, 1, -0.5]: one vertex of a 3D shape.
VERTEX = re.compile(r"\[\s*-?[\w.$*+\-/ ]+\s*,\s*-?[\w.$*+\-/ ]+\s*,\s*-?[\w.$*+\-/ ]+\s*\]")
# A 2-index literal such as [0, 4]: one edge of a wireframe.
EDGE = re.compile(r"\[\s*\d+\s*,\s*\d+\s*\]")


def vertices(text: str) -> int:
    return len(VERTEX.findall(text))


def edges(text: str) -> int:
    return len(EDGE.findall(text))


def code(text: str) -> str:
    """The workspace without its `@meta` line (the title)."""
    return "\n".join(l for l in text.splitlines() if not l.lstrip().startswith("@meta"))


def green_button(text: str) -> bool:
    """A Button the renderer paints green: variant "success" or "green", or `color:` green."""
    for line in text.splitlines():
        for call in re.findall(r"button\((.*?)\)", line):
            if re.search(r'"(success|green)"', call) or re.search(r'color: ?"(green|lime)"', call):
                return True
            for hx in re.findall(r'color: ?"#([0-9a-f]{6})"', call):
                r, g, b = (int(hx[i:i + 2], 16) for i in (0, 2, 4))
                if g > r + 40 and g > b + 20:
                    return True
    return False

SCENARIOS = [
    {
        # The 2026-12-11 failure: the edit rebuilt the first, stale sphere.
        "name": "sphere-cube-pyramid",
        "turns": ["3d sphere", "3d cube", "3d pyramid", "add a cube on top of it"],
        "checks": [
            ("the title does not go back to the sphere", lambda t, title: "sphere" not in title),
            # A shader keeps its name across edits: `@shader sphere` drawing a pyramid is fine.
            ("no sphere code is left", lambda t, title: "sphere" not in re.sub(r'(@shader |name: ")sphere\b', "", t)),
            ("a pyramid is still there", lambda t, title: any(w in t for w in ("pyramid", "apex"))),
            # The title says "cube" in any case, and the model names its variables freely (cube,
            # cv, V2) or builds vertices in a loop: "cube" newly in the code, 8 new 3D vertices, or
            # the 12 edges of a cube.
            ("a cube is added", lambda t, title, prev: ("cube" in code(t) and "cube" not in code(prev))
             or vertices(t) >= vertices(prev) + 8 or edges(t) >= edges(prev) + 12
             or code(t).count("box(") > code(prev).count("box(")),
        ],
    },
    {
        # The 2026-12-11 session: 2D charts made 3D drew lines in 3D, then an empty "hourglass".
        "name": "cpu-ram-3d",
        "turns": ["cpu and ram live charts", "make it 3d", "use geometric 3d shapes"],
        "checks": [
            ("the system source is still read", lambda t, title: 'system: "stats"' in t),
            ("the 3D view is a shader", lambda t, title: "@shader" in t and "shader(" in t),
            ("the shader gets the data", lambda t, title: bool(re.search(r"shader\([^\n]*(inputs|series):", t))),
        ],
    },
    {
        # Anaphora on the last turn, and nothing else lost.
        "name": "counter-reset-bigger",
        "turns": ["a counter with + and - buttons", "add a reset button", "make the number bigger"],
        "checks": [
            ("the reset button is still there", lambda t, title: "reset" in t),
            ("the + and - buttons are still there", lambda t, title: '"+"' in t and ('"-"' in t or '"−"' in t)),
            ("the number got a larger style", lambda t, title: bool(re.search(r"level: ?1\b|size: ?(4[0-9]|[5-9][0-9]|1[0-9]{2})|font_?size", t))),
        ],
    },
    {
        # An edit that must keep the earlier edits (no rebuild from the first version).
        "name": "todo-priority-color",
        "turns": ["todo list", "add a priority (low, medium, high) to each task", "make the add button green"],
        "checks": [
            ("the priority is still there", lambda t, title: "priority" in t),
            ("the add button is green", lambda t, title: green_button(t)),
        ],
    },
]


def load_env(root: Path) -> dict:
    env = dict(os.environ)
    dotenv = root / ".env"
    if dotenv.exists():
        for line in dotenv.read_text().splitlines():
            line = line.strip()
            if line and not line.startswith("#") and "=" in line:
                k, v = line.split("=", 1)
                env[k.strip().removeprefix("export ").strip()] = v.strip().strip('"').strip("'")
    return env


def run_once(bin_: str, scenario: dict, run_dir: Path, env: dict) -> dict:
    t0 = time.time()
    proc = subprocess.run(
        [bin_, "chain", "--out", str(run_dir), *scenario["turns"]],
        capture_output=True, text=True, env=env, timeout=900,
    )
    try:
        report = json.loads(proc.stdout[proc.stdout.index("{"):])
    except (ValueError, json.JSONDecodeError):
        return {"ok": False, "why": ["no report: " + (proc.stderr.strip().splitlines() or ["?"])[-1][:160]], "secs": time.time() - t0}
    turns = report["turns"]
    why = []
    if len(turns) < len(scenario["turns"]) or any(t["error"] for t in turns):
        why.append("a turn failed: " + next((t["error"] or "" for t in turns if t["error"]), "missing turn")[:160])
    final = run_dir / f"v{len(turns)}.openui"
    text = final.read_text().lower() if final.exists() else ""
    title = (turns[-1].get("title") or "").lower() if turns else ""
    if turns and turns[-1]["problems"]:
        why.append(f"{len(turns[-1]['problems'])} problem(s): {turns[-1]['problems'][0][:140]}")
    before = run_dir / f"v{len(turns) - 1}.openui"
    prev = before.read_text().lower() if before.exists() else ""
    for label, check in scenario["checks"]:
        args = (text, title, prev) if check.__code__.co_argcount == 3 else (text, title)
        if not check(*args):
            why.append("failed: " + label)
    return {"ok": not why, "why": why, "secs": time.time() - t0, "titles": [t.get("title") for t in turns],
            "models": sorted({t["model"] for t in turns if t["model"]})}


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=os.path.expanduser("~/.cargo/bin/sliver"))
    ap.add_argument("--out", required=True)
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--only")
    ap.add_argument("--context", choices=["state", "transcript"], default="state")
    a = ap.parse_args()
    root = Path(__file__).resolve().parent.parent
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    env = load_env(root)
    env["SLIVER_WORKSPACE_DIR"] = str(out / "workspaces")
    if a.context == "transcript":
        env["SLIVER_CONTEXT"] = "transcript"
    summary = []
    for sc in SCENARIOS:
        if a.only and sc["name"] != a.only:
            continue
        results = []
        for r in range(1, a.runs + 1):
            res = run_once(a.bin, sc, out / sc["name"] / f"run{r}", env)
            results.append(res)
            mark = "PASS" if res["ok"] else "FAIL"
            print(f"{sc['name']:<22} run {r}: {mark} {res['secs']:4.0f}s titles={res.get('titles')} {'; '.join(res['why'])}", flush=True)
        passed = sum(r["ok"] for r in results)
        summary.append((sc["name"], passed, len(results)))
    print()
    print(f"context={a.context}")
    for name, passed, n in summary:
        print(f"{name:<22} {passed}/{n}  pass@{n}={'yes' if passed else 'no'}  pass^{n}={'yes' if passed == n else 'no'}")
    total = sum(p for _, p, _ in summary)
    runs = sum(n for _, _, n in summary)
    print(f"total {total}/{runs}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
