#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The Oxymeld authors
# SPDX-License-Identifier: GPL-2.0-or-later
#
# This file is part of Oxymeld.
#
# This program is free software; you can redistribute it and/or modify it under the terms of the GNU General
# Public License as published by the Free Software Foundation; either version 2 of the License, or (at your
# option) any later version.
#
# This program is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the
# implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU General Public License
# for more details.
#
# You should have received a copy of the GNU General Public License along with this program.  If not, see
# <https://www.gnu.org/licenses/>.

"""Do the same in the original Meld and in this one, and take pictures of many situations.

usage: scenarios.py [NAME...]     (all if none is given; pictures are in target/compare/NAME/both)

The pictures are to be looked at: the versions use different toolkits.  Only what the commands in the steps print
is compared, for example the contents of files that have been saved.
"""
import concurrent.futures
import contextlib
import json
import os
import pathlib
import subprocess
import sys
import tempfile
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


def prepare_repository(folder):
    """A git repository with files in all states"""
    path = lambda name: folder / name  # noqa: E731

    def git(*args, ok=(0,)):
        # Not in a repository above, whatever happens
        env = {**os.environ, "GIT_CEILING_DIRECTORIES": str(folder.parent), "GIT_CONFIG_GLOBAL": "/dev/null",
               "GIT_AUTHOR_DATE": "2024-01-02T03:04:05Z", "GIT_COMMITTER_DATE": "2024-01-02T03:04:05Z"}
        done = subprocess.run(["git", "-C", folder, "-c", "user.name=Test", "-c", "user.email=test@example.com",
                               *args], env=env, capture_output=True, text=True)
        assert done.returncode in ok, done.stderr

    git("init", "-q", "-b", "main")
    path("sub").mkdir()
    names = ["changed.py", "missing.txt", "removed.txt", "old name.txt", "conflict.txt", "sub/plain.txt", "ünï.txt", "same.txt"]
    for name in names:
        path(name).write_text(FILES["a.py"] + f"{name}\n")
    path(".gitignore").write_text("*.ignored\n")
    git("add", ".")
    git("commit", "-qm", "first")
    git("checkout", "-qb", "other")
    path("conflict.txt").write_text(FILES["b.py"])
    git("commit", "-qam", "theirs")
    git("checkout", "-q", "main")
    path("conflict.txt").write_text(FILES["c.py"])
    git("commit", "-qam", "ours")
    git("merge", "-q", "other", ok=(1,))
    git("rm", "-q", "removed.txt")
    git("mv", "old name.txt", "new name.txt")
    path("missing.txt").unlink()
    path("changed.py").write_text(FILES["b.py"])
    for name in ("sub/plain.txt", "ünï.txt"):
        path(name).write_text(FILES["b.py"])
    path("added.txt").write_text("added\n")
    git("add", "added.txt")
    path("untracked.txt").write_text("new\n")
    path("x.ignored").write_text("ignored\n")
    for file in folder.rglob("*"):
        if ".git" not in file.parts:
            os.utime(file, (1.7e9, 1.7e9))


def click(x, y, button=1, new=None):
    """A click at the same place in both versions, or at `new` in the new one"""
    old = ["click", x, y, button]
    return {"python": [old], "rust": [["click", *new, button]]} if new else old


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
    "menu-comparison": (AB, [*DOWN, click(884, 66, new=(898, 67)), click(841, 354, new=(800, 414)), shot(1)]),
    "patch": (AB, [["sh", "rm -f /mnt/out.patch"], *DOWN, click(884, 66, new=(898, 67)), click(841, 354, new=(800, 414)), click(841, 275, new=(810, 305)), shot(1), click(764, 635, new=(880, 112)), ["wait", 500],
                    ["type", "/mnt/out.patch"], *key("Return"), ["wait", 700], shot(2), ["sh", "test -s /mnt/out.patch && echo && sha1sum </mnt/out.patch"]]),
    "patch-copy": (AB, [*DOWN, click(884, 66, new=(898, 67)), click(841, 354, new=(800, 414)), click(841, 275, new=(810, 305)), click(260, 182, new=(166, 156)), shot(1),
                        click(456, 635, new=(745, 112)), *key("ctrl+a", "ctrl+v"), shot(2), *key("ctrl+Home"), shot(3)]),
    "blank": (["-n"], [shot(1), click(300, 400), shot(2)]),
    "file-changed": (AB, [*DOWN, ["sh", "echo new >> /mnt/a.py"], ["wait", 1500], REDRAW, shot(1)]),
    "file-changed-edited": (AB, [*DOWN, ["type", "zz"], ["sh", "echo new >> /mnt/b.py"], ["wait", 1500], REDRAW, shot(1)]),
    "file-replaced": (AB, [*DOWN, ["sh", "(cat /mnt/a.py; echo new) > /mnt/new && mv /mnt/new /mnt/a.py"],
                           ["wait", 1500], REDRAW, shot(1)]),
    "file-saved": (AB, [*DOWN, *key("alt+Right"), *key("ctrl+s"), ["wait", 1500], REDRAW, shot(1),
                        ["sh", "cksum /mnt/a.py /mnt/b.py && echo new >> /mnt/b.py"], ["wait", 1500], REDRAW, shot(2)]),
    "file-deleted": (AB, [*DOWN, ["sh", "rm /mnt/a.py"], ["wait", 1500], shot(1), *key("alt+Left"), shot(2)]),
    "gutter-shift": (AB, [*DOWN, ["hold", "Shift_L"], shot(1), click(485, 278), ["release", "Shift_L"], shot(2)]),
    "gutter-ctrl": (AB, [*DOWN, ["hold", "Control_L"], shot(1), click(485, 278), shot("menu"),
                          ["release", "Control_L"], *key("Down", "Return"), shot(2)]),
    "rtl-text": (["rtl1.txt", "rtl2.txt"], [*DOWN, shot(1), *key("alt+Down", "alt+Right"), shot(2)]),
    "rtl-language": (AB, [*DOWN, shot(1), *key("alt+Down", "alt+Right"), shot(2), click(100, 66, new=(182, 67)), shot(3)],
                     "", {"LANG": "he_IL.UTF-8", "LANGUAGE": "he"}),
    "german": (ABC, [*DOWN, shot(1), click(884, 66, new=(898, 67)), shot(2)], "", {"OVERLAY": "1", "LANG": "de_DE.UTF-8", "LANGUAGE": "de"}),
    "wrap": (["wide1.txt", "wide2.txt"], [*DOWN, shot(1), *key("ctrl+End"), shot(2)], "wrap-mode='word'"),
    "source-map": (AB, [*DOWN, shot(1), ["drag", 1028, 200, 1028, 500], shot(2)],
                   "show-overview-map=true\noverview-map-style='compact-sourcemap'"),
    "chunk-map": (AB, [*DOWN, ["drag", 1015, 200, 1015, 500], shot(1), click(1015, 650), shot(2)],
                  "show-overview-map=true\noverview-map-style='chunkmap'"),
    "dark": (ABC, [*DOWN, shot(1), *key("alt+Down", "ctrl+f"), shot(2)],
             "prefer-dark-theme=true\nstyle-scheme='cobalt'\nshow-line-numbers=true\n"
             "highlight-syntax=true\nhighlight-current-line=true\ndraw-spaces=['space', 'tab']"),
    "drop-text": (AB, [["drop", 250, 400, "/mnt/c.py"], ["wait", 800], *DOWN, shot(1)]),
    "drop-label": (AB, [["drop", 750, 112, "/mnt/c.py"], ["wait", 800], *DOWN, shot(1)]),
    "drop-two": (AB, [["drop", 250, 400, "/mnt/c.py", "/mnt/a.py"], ["wait", 800], *DOWN, shot(1)]),
    "drop-three": (AB, [["drop", 250, 400, "/mnt/c.py", "/mnt/a.py", "/mnt/b.py"], ["wait", 800], shot(1)]),
    "drop-window": (AB, [["drop", 500, 65, "/mnt/c.py", "/mnt/a.py"], ["wait", 800], click(700, 500), shot(1)]),  # The original focuses the new tab.
    "drop-unsaved": (AB, [*DOWN, ["type", "zz"], ["drop", 750, 400, "/mnt/c.py"], shot(1), *key("Escape"), shot(2),
                          ["drop", 250, 400, "/mnt/c.py"], ["wait", 800], shot(3)]),
    "drop-new": ([], [["drop", 500, 400, "/mnt/c.py", "/mnt/a.py"], ["wait", 800], shot(1)]),
    "vc": (["REPOSITORY"], [shot(1), ["key", "F8"], shot("all"), *key("Escape", "F9"), shot("console"),
                            *key("Down", "Down"), shot("selected"), click(300, 300, 3), shot("menu")]),
    "vc-compare": (["REPOSITORY"], [*key("alt+Down", "Return"), ["wait", 1000], *DOWN, shot(1), *key("ctrl+w"),
                                    *key("alt+Down", "Return"), ["wait", 1000], *DOWN, shot(2)]),
    "vc-commit": (["REPOSITORY"], [*key("Down", "Down", "ctrl+m"), ["wait", 300], shot("dialog"),
                                       ["type", "A message"], shot("message")],
                  "vc-show-commit-margin=true\nvc-commit-margin=20\nvc-break-commit-message=true"),
    "vc-file": (["REPOSITORY/changed.py"], [["wait", 500], *DOWN, shot(1), *key("alt+Down", "alt+Right"), shot(2)]),
    "vc-file-conflict": (["REPOSITORY/conflict.txt"], [["wait", 500], *DOWN, shot(1)]),
    "vc-dark": (["REPOSITORY"], [*key("ctrl+a"), shot(1)],
                "prefer-dark-theme=true\nvc-status-filters=['flatten', 'modified', 'normal', 'unknown', 'ignored']"),
    "margin": (AB, [*DOWN, shot(1)], "show-line-numbers=true\nindent-width=2\nenable-space-drawer=true"),
}


def run(name):
    arguments, steps, settings, environment = (*SCENARIOS[name], "", {})[:4] if len(
        SCENARIOS[name]) == 2 else (*SCENARIOS[name], {})[:4]
    is_repository = any(a.startswith("REPOSITORY") for a in arguments)
    # Not in this project, which is a repository
    temporary = tempfile.TemporaryDirectory() if is_repository else contextlib.nullcontext(data / name)
    with temporary as root:
        return run_in(pathlib.Path(root), name, arguments, steps, settings, environment, is_repository)


def run_in(root, name, arguments, steps, settings, environment, is_repository):
    for side in ("python", "rust"):
        folder = root / side
        folder.mkdir(parents=True, exist_ok=True)
        if is_repository:
            prepare_repository(folder)
            continue
        for file, text in FILES.items():
            (folder / file).write_text(text)
            os.utime(folder / file, (1.7e9, 1.7e9))
    arguments = [f"/mnt/{a}" if a in FILES else a.replace("REPOSITORY", "/mnt") for a in arguments]
    steps = [["wait", LONG], *steps]
    done = subprocess.run(
        [sys.executable, top / "tools/compare.py", name, json.dumps(steps), *arguments],
        env={**os.environ, "MELD_SETTINGS": settings,
             "COMPARE_FOLDER": f"{root}/{{side}}", **environment}, capture_output=True, text=True)
    lines = [line for line in done.stdout.splitlines() + done.stderr.splitlines()
             if line != "notes equal"]
    return done.returncode == 0, "\n    ".join([f"{name}: {'done' if done.returncode == 0 else 'DIFFERENT'}", *lines])


def main():
    program = pathlib.Path(os.environ.get("OXYMELD", top / "target/debug/oxymeld"))
    print(f"testing {program}, built {time.ctime(program.stat().st_mtime)}")
    names = sys.argv[1:] or list(SCENARIOS)
    good = True
    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        for equal, report in pool.map(run, names):
            good &= equal
            print(report, flush=True)
    sys.exit(not good)


if __name__ == "__main__":
    main()
