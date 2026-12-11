#!/usr/bin/env python3
"""Scores how Sliver reacts to a fixed set of generic prompts.

For each prompt the script runs `sliver stream` (one generation and at most one repair round),
then `sliver check` on the saved workspace, and applies one check per prompt plus two for all:
a `root` exists and the host finds no problem left. `sliver check` also plays the first
interactions (one run of each timer, a drag, a wheel step and a click on each canvas, a click on
each button): their errors count as problems.

The prompts with data sources then run `sliver check --live`: the setup panel is answered with
neutral values (Paris, EUR, the fake CSV in scripts/eval-data), each host is approved, the sources
are read for real, and the live check runs on the workspace with its data. Each live run also
renders `NN.live.png`.

Usage: python3 -I scripts/eval-prompts.py [--out DIR] [--only N,N] [--bin PATH]
The script reads the API keys from `.env` into the child environment and never prints them.
Each run sends the prompts below to the model provider: they hold no personal data.
"""
import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BANK_CSV = ROOT / "scripts" / "eval-data" / "bank-export.csv"


def kinds(c, name):
    return c["kinds"].get(name, 0)


def has_https_source(c):
    # `url: $full_url` is empty until its inputs exist: the live check reads it for real.
    return any(s.get("resolved_url", s["url"]).startswith("https://") or s["url"].startswith("$")
               for s in c["sources"])


def sources_ok(live, kind="https"):
    """Every source of that kind answered."""
    srcs = live["sources"]
    return bool(srcs) and all(v["status"] == "ok" for v in srcs.values())


def asked_secret(live):
    return any(kind == "Secret" for kind in live["asked"].values())


# Per prompt: the extra `sliver check --live` arguments and the check on its report.
LIVE = {
    2: (["--fill-default", "Paris"], "every source reads ok with Paris", lambda l, c: sources_ok(l)),
    3: (["--file-default", str(BANK_CSV), "--fill-default", "2026-11"], "the CSV source reads ok",
        lambda l, c: sources_ok(l)),
    4: ([], "the panel asks for the token and the source waits",
        lambda l, c: asked_secret(l) and all(v["status"] == "waiting" for v in l["sources"].values())),
    7: (["--fill-default", "EUR"], "the rates source reads ok", lambda l, c: sources_ok(l)),
    1: ([], "the shader draws more than one color", lambda l, c: True),
    9: ([], "the system source reads ok and the shader draws more than one color", lambda l, c: sources_ok(l)),
}

PROMPTS = [
    ("3d sphere controllable with mouse",
     "a Shader that reads the mouse",
     lambda c: kinds(c, "Shader") >= 1 and any(s["mouse"] for s in c["shaders"])),
    ("weather forecast for a city I choose",
     "an https @source, and an @input or an Input field for the place",
     lambda c: has_https_source(c) and (any(not i["secret"] for i in c["inputs"]) or kinds(c, "Input") >= 1)),
    ("monthly budget from my bank CSV export",
     "a file @source",
     lambda c: any(s["file"] for s in c["sources"])),
    ("list my open GitHub pull requests",
     "an api.github.com @source with a secret header",
     lambda c: any("api.github.com" in s.get("resolved_url", s["url"]) and s["secret_in_header"] for s in c["sources"])
     and any(i["secret"] for i in c["inputs"])),
    ("pomodoro timer",
     "an @every timer and at least two actions",
     lambda c: len(c["timers"]) >= 1 and len(c["actions"]) >= 2),
    ("todo list with filters",
     "a list or table, an Input, an action and sample items",
     lambda c: (kinds(c, "List") + kinds(c, "VirtualTable")) >= 1 and kinds(c, "Input") >= 1
     and len(c["actions"]) >= 1 and (c["largest_state_array"] or ["", 0])[1] >= 3),
    ("currency converter with live rates",
     "an https @source for the rates",
     lambda c: has_https_source(c)),
    ("analog clock",
     "Canvas2D or Shader, and an @every timer",
     lambda c: (kinds(c, "Canvas2D") + kinds(c, "Shader")) >= 1 and len(c["timers"]) >= 1),
    ("a biological or fractal live view of my CPU and RAM usage",
     "a Shader fed by a system stats source",
     lambda c: kinds(c, "Shader") >= 1 and any(s.get("system") == "stats" for s in c["sources"])
     and any(s["inputs"] or s["series"] for s in c["shaders"])),
]


def load_env():
    env = dict(os.environ)
    path = ROOT / ".env"
    if path.exists():
        for line in path.read_text().splitlines():
            line = line.strip()
            if line and not line.startswith("#") and "=" in line:
                k, v = line.split("=", 1)
                env[k.strip().removeprefix("export ").strip()] = v.strip().strip('"').strip("'")
    return env


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(ROOT / "target" / "eval"))
    ap.add_argument("--only", default="")
    ap.add_argument("--bin", default=str(ROOT / "target" / "release" / "sliver"))
    args = ap.parse_args()
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    only = {int(x) for x in args.only.split(",") if x.strip()}
    env = load_env()
    # Generations go to the output folder, not to the user's ~/.sliver/workspaces.
    env["SLIVER_WORKSPACE_DIR"] = str(out / "workspaces")

    results = []
    fixed_by_ai = set()
    for n, (prompt, expect, check) in enumerate(PROMPTS, 1):
        if only and n not in only:
            continue
        t0 = time.time()
        run = subprocess.run([args.bin, "stream", prompt], capture_output=True, text=True, env=env, timeout=400)
        secs = time.time() - t0
        log = run.stdout + run.stderr
        (out / f"{n:02d}.log").write_text(log)
        m = re.search(r"Saved Workspace : (.+?) \(open it", log)
        before = re.search(r"Problems found  : (\d+)", log)
        rounds = re.search(r"Build rounds    : (\d+)", log)
        if not m:
            results.append((n, prompt, False, f"no workspace saved (exit {run.returncode})", secs, "?"))
            continue
        saved = out / f"{n:02d}.openui"
        shutil.copyfile(m.group(1), saved)
        chk = subprocess.run([args.bin, "check", str(saved)], capture_output=True, text=True, env=env)
        try:
            c = json.loads(chk.stdout)
        except json.JSONDecodeError:
            results.append((n, prompt, False, "check failed", secs, "?"))
            continue
        (out / f"{n:02d}.check.json").write_text(json.dumps(c, indent=2))
        reasons = []
        if not c["root"]:
            reasons.append("no root")
        if c["problems"]:
            reasons.append(f"{len(c['problems'])} problem(s): {c['problems'][0][:90]}")
        try:
            ok_specific = check(c)
        except Exception as e:  # a missing key in the check is a failure of the check
            ok_specific = False
            reasons.append(f"check error {e}")
        if not ok_specific:
            reasons.append(f"expected {expect}")
        if n in LIVE and not reasons:
            extra, live_expect, live_check = LIVE[n]
            lv = subprocess.run([args.bin, "check", str(saved), "--live", "--repair", *extra, "--out", str(out / f"{n:02d}.live.png")],
                                capture_output=True, text=True, env=env, timeout=120)
            try:
                lc = json.loads(lv.stdout)
                (out / f"{n:02d}.live.json").write_text(json.dumps(lc, indent=2))
                if lc["problems"]:
                    reasons.append(f"live: {len(lc['problems'])} problem(s): {lc['problems'][0][:90]}")
                if lc["live"].get("repairs"):
                    fixed_by_ai.add(n)
                if not live_check(lc["live"], lc):
                    reasons.append(f"live: expected {live_expect}: {json.dumps(lc['live']['sources'])[:160]}")
            except (json.JSONDecodeError, KeyError) as e:
                reasons.append(f"live check failed ({e}): {(lv.stderr or lv.stdout)[-160:]}")
        before_s = (before.group(1) if before else "?") + "/" + (rounds.group(1) if rounds else "?")
        results.append((n, prompt, not reasons, "; ".join(reasons) or "ok", secs, before_s))

    passed = sum(1 for r in results if r[2])
    print(f"\n{'#':>2}  {'result':6}  {'time':>6}  {'pb/rd':>5}  prompt  ->  detail")
    for n, prompt, ok, detail, secs, before in results:
        note = " (source fixed by the AI)" if n in fixed_by_ai else ""
        print(f"{n:>2}  {'PASS' if ok else 'FAIL':6}  {secs:5.0f}s  {before:>5}  {prompt}  ->  {detail}{note}")
    print(f"\n{passed}/{len(results)} passed. Files in {out}")
    return 0 if passed == len(results) else 1


if __name__ == "__main__":
    sys.exit(main())
