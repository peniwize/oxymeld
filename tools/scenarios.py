#!/usr/bin/env python3
"""Do the same in the original Meld and in this one, and compare the pictures of many situations.

usage: scenarios.py [NAME...]     (all if none is given; pictures are in target/compare/NAME)
"""
import concurrent.futures
import json
import os
import pathlib
import subprocess
import sys
import time

top = pathlib.Path(__file__).resolve().parents[1]
data = top / "target/compare/data"

LONG = 1800
TEXT = [f"def function_{i}(argument, other={i}):" if i % 6 == 0 else
        "" if i % 6 == 5 else f"    value_{i} = argument + {i * 7}  # a comment" for i in range(120)]


def variant(changes, text=TEXT):
    lines = list(text)
    for number, new in sorted(changes.items(), reverse=True):
        lines[number:number + 1] = new
    return "\n".join(lines) + "\n"


FILES = {
    "a.py": variant({}),
    "b.py": variant({7: ["    value_7 = argument - 49  # a comment"], 14: [], 20: ["new line 1", "new line 2"],
                     40: ["    changed = 'änderung'"], 41: [], 70: [], 71: [], 90: ["one", "two", "three"]}),
    "c.py": variant({7: ["    value_7 = other * 49  # comment"], 25: ["only here"], 40: [], 90: ["one", "2"],
                     110: ["    end = True", "    more = 1"]}),
    "rtl1.txt": "שלום עולם\nabc שלום def\nمرحبا\nlast\n",
    "rtl2.txt": "שלום עולם!\nabc עולם def\nمرحبا\nlast one\n",
    "wide1.txt": "word " * 80 + "\nshort\n",
    "wide2.txt": "word " * 60 + "changed " + "word " * 19 + "\nshort\n",
}


def click(x, y, button=1):
    return ["click", x, y, button]


def key(*names):
    return [["key", name] for name in names]


def shot(name):
    return ["shot", name]


AB, ABC = ["a.py", "b.py"], ["a.py", "b.py", "c.py"]
DOWN = key("alt+Down")
# The original does not redraw the gutters when a message moves the text, but it does after this.
REDRAW = ["key", "alt+Up"]
# Name: files or arguments, steps, settings of Meld, environment.
# The files are in /mnt, with copies for each side.
SCENARIOS = {
    "two": (AB, [*DOWN, shot(1), *key("alt+Down", "alt+Down"), shot(2), *key("alt+Up"), shot(3)]),
    "three": (ABC, [*DOWN, shot(1), *key("alt+Down", "alt+Down"), shot(2)]),
    "push": (AB, [*DOWN, *key("alt+Right"), shot(1), *key("alt+Down", "alt+Left"), shot(2), *key("ctrl+z"),
                  shot(3), *key("ctrl+shift+z"), shot(4)]),
    "wheel-link-map": (AB, [*DOWN, click(500, 400, 5), shot(1), click(500, 400, 5), click(500, 400, 5),
                            shot(2), click(500, 400, 4), shot(3)]),
    "menu-comparison": (AB, [*DOWN, click(884, 66), click(841, 354), shot(1)]),
    "patch": (AB, [["sh", "rm -f /mnt/out.patch"], *DOWN, click(884, 66), click(841, 354), click(841, 275), shot(1), click(764, 635), ["wait", 500],
                    ["type", "/mnt/out.patch"], *key("Return"), ["wait", 700], shot(2), ["sh", "test -s /mnt/out.patch && echo && sha1sum </mnt/out.patch"]]),
    "patch-copy": (AB, [*DOWN, click(884, 66), click(841, 354), click(841, 275), click(260, 182), shot(1),
                        click(456, 635), *key("ctrl+a", "ctrl+v"), shot(2), *key("ctrl+Home"), shot(3)]),
    "blank": (["-n"], [shot(1), click(300, 400), shot(2)]),
    "file-changed": (AB, [*DOWN, ["sh", "echo new >> /mnt/a.py"], ["wait", 1500], REDRAW, shot(1)]),
    "file-changed-edited": (AB, [*DOWN, ["type", "zz"], ["sh", "echo new >> /mnt/b.py"], ["wait", 1500], REDRAW, shot(1)]),
    "file-deleted": (AB, [*DOWN, ["sh", "rm /mnt/a.py"], ["wait", 1500], shot(1), *key("alt+Left"), shot(2)]),
    "gutter-shift": (AB, [*DOWN, ["hold", "Shift_L"], shot(1), click(485, 278), ["release", "Shift_L"], shot(2)]),
    "gutter-ctrl": (AB, [*DOWN, ["hold", "Control_L"], shot(1), click(485, 278), shot("menu"),
                          ["release", "Control_L"], *key("Down", "Return"), shot(2)]),
    "rtl-text": (["rtl1.txt", "rtl2.txt"], [*DOWN, shot(1), *key("alt+Down", "alt+Right"), shot(2)]),
    "rtl-language": (AB, [*DOWN, shot(1), *key("alt+Down", "alt+Right"), shot(2), click(100, 66), shot(3)],
                     "", {"LANG": "he_IL.UTF-8", "LANGUAGE": "he"}),
    "german": (ABC, [*DOWN, shot(1), click(884, 66), shot(2)], "", {"OVERLAY": "1", "LANG": "de_DE.UTF-8", "LANGUAGE": "de"}),
    "wrap": (["wide1.txt", "wide2.txt"], [*DOWN, shot(1), *key("ctrl+End"), shot(2)], "wrap-mode='word'"),
    "source-map": (AB, [*DOWN, shot(1), ["drag", 1028, 200, 1028, 500], shot(2)],
                   "show-overview-map=true\noverview-map-style='compact-sourcemap'"),
    "chunk-map": (AB, [*DOWN, ["drag", 1015, 200, 1015, 500], shot(1), click(1015, 650), shot(2)],
                  "show-overview-map=true\noverview-map-style='chunkmap'"),
    "dark": (ABC, [*DOWN, shot(1), *key("alt+Down", "ctrl+f"), shot(2)],
             "prefer-dark-theme=true\nstyle-scheme='cobalt'\nshow-line-numbers=true\n"
             "highlight-syntax=true\nhighlight-current-line=true\ndraw-spaces=['space', 'tab']"),
    "margin": (AB, [*DOWN, shot(1)], "show-line-numbers=true\nindent-width=2\nenable-space-drawer=true"),
}


def run(name):
    arguments, steps, settings, environment = (*SCENARIOS[name], "", {})[:4] if len(
        SCENARIOS[name]) == 2 else (*SCENARIOS[name], {})[:4]
    for side in ("python", "rust"):
        folder = data / name / side
        folder.mkdir(parents=True, exist_ok=True)
        for file, text in FILES.items():
            (folder / file).write_text(text)
            os.utime(folder / file, (1.7e9, 1.7e9))
    arguments = [f"/mnt/{a}" if a in FILES else a for a in arguments]
    steps = [["wait", LONG], *steps]
    done = subprocess.run(
        [sys.executable, top / "tools/compare.py", name, json.dumps(steps), *arguments],
        env={**os.environ, "MELD_SETTINGS": settings,
             "COMPARE_FOLDER": f"{data / name}/{{side}}", **environment}, capture_output=True, text=True)
    lines = [line for line in done.stdout.splitlines() + done.stderr.splitlines()
             if line != "notes equal" and not line.endswith(": equal")]
    count = done.stdout.count(": equal")
    return done.returncode == 0, "\n    ".join([f"{name}: {count} pictures equal", *lines])


def run_repeatedly(name):
    """Run a scenario again if it is different.

    On a busy machine the original draws the gutters and maps at times with old positions and does not
    draw them again.  A difference that is always there is one.
    """
    for attempt in range(1, 5):
        equal, report = run(name)
        if equal:
            break
    return equal, report + (f" (attempt {attempt})" if equal and attempt > 1 else "")


program = pathlib.Path(os.environ.get("MELD_RUST", top / "target/debug/meld"))
print(f"testing {program}, built {time.ctime(program.stat().st_mtime)}")
names = sys.argv[1:] or list(SCENARIOS)
good = True
with concurrent.futures.ThreadPoolExecutor(3) as pool:
    for equal, report in pool.map(run_repeatedly, names):
        good &= equal
        print(report, flush=True)
sys.exit(not good)
