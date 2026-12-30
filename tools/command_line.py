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

"""Compare output, exit status and windows of whole runs of both versions.

usage: command_line.py [CASE...]          OXYMELD: the program, by default target/debug/oxymeld

Each case is a list of steps: a list of arguments starts the program (again, while the others still
run), a text is typed as a key, and SIGNAL is sent to the first process.  After each step the
windows and the finished processes are noted.
"""
import concurrent.futures
import json
import os
import pathlib
import re
import subprocess
import sys
import time

import original

top = pathlib.Path(__file__).resolve().parent.parent
programs = {"python": original.program(), "rust": os.environ.get("OXYMELD", str(top / "target/debug/oxymeld"))}

SIGINT, SIGTERM = 2, 15
# Here the original does not open a window and hangs, or does not start; what Meld should do
FAILURES = {name: [[["Oxymeld"], [None]]] * 2 for name in (
    "bad-scheme", "http", "not-utf-8", "diff-bad", "diff-bad-first")}
# Depending on the time, the comparison in the hidden tab takes the focus in the original, and then all keys
# are lost.  The new version must always do this: type, ask before closing, cancel, ask again.
SOMETIMES = {"diffs-type": [[["Oxymeld"], [None]], [["Oxymeld"], [None]], [["Oxymeld"], [None]],
                            [["Oxymeld"], [None]], [["Oxymeld"], [None]]]}
# Here the original does the same, but may print an error of GTK about the hidden tab.
SOMETIMES["diffs-files"] = [[["Oxymeld"], [None]]] * 3
# In the original this second process fails and waits for ever; now it gets a window with a message.
FAILURES["second-bad"] = [[["Oxymeld"], [None]], [["Oxymeld"], [None, 2]], [["Oxymeld"], [None, 2, 2]],
                          [["Oxymeld", "Oxymeld"], [None, 2, 2, None]], [["Oxymeld", "Oxymeld"], [None, 2, 2, None, 0]],
                          [["Oxymeld", "Oxymeld"], [None, 2, 2, 0, 0]]]
CASES = {
    "help": [["--help"]],
    "version": [["--version"]],
    "unknown-option": [["--wrong"]],
    "missing-value": [["a", "b", "-o"]],
    "too-many": [["a", "b", "c", "a"]],
    "auto-merge-two": [["--auto-merge", "a", "b"]],
    "auto-merge-folders": [["--auto-merge", "a", "b", "folder1"]],
    "nothing": [[], "ctrl+w"],
    "one-file": [["a"], "ctrl+w"],
    "one-folder": [["folder1"], "ctrl+w"],
    "two": [["a", "b"], "ctrl+w"],
    "two-quit": [["a", "b"], "ctrl+q"],
    "three": [["a", "b", "c"], "ctrl+w"],
    "folders": [["folder1", "folder2"], "ctrl+w"],
    "file-and-folder": [["a", "folder1"], "ctrl+w"],
    "folder-and-file": [["folder1", "b"], "ctrl+w"],
    "file-and-folder-without": [["binary", "folder1"], "ctrl+w"],
    "missing": [["a", "missing"], "ctrl+w"],
    "both-missing": [["missing1", "missing2"], "ctrl+w"],
    "missing-folder": [["folder1", "missing"], "ctrl+w"],
    "missing-one": [["missing"], "ctrl+w"],
    "special": [["/dev/null", "a"], "ctrl+w"],
    "blank": [["a", "@blank"], "ctrl+w"],
    "blank-only": [["@blank", "@blank"], "ctrl+w"],
    "uri": [["file:///mnt/a", "b"], "ctrl+w"],
    "colon": [["with:colon", "b"], "ctrl+w"],
    "bad-scheme": [["nothing://x/y", "b"], "ctrl+w"],
    "http": [["http://localhost:1/x", "b"], "ctrl+w"],
    "names": [["ünï & <b>", "with space"], "ctrl+w"],
    "not-utf-8": [["\udcff\udcfe", "b"], "ctrl+w"],
    "binary": [["binary", "b"], "ctrl+w"],
    "labels": [["-L", "First & one", "--label=Second", "a", "b"], "ctrl+w"],
    "too-many-labels": [["-L1", "-L2", "-L3", "-L4", "a", "b"], "ctrl+w"],
    "output": [["a", "b", "c", "-o", "result"], "ctrl+w"],
    "output-missing-folder": [["a", "b", "c", "-o", "missing/result"], "ctrl+w"],
    "diffs": [["--diff", "a", "b", "--diff", "folder1", "folder2"], "ctrl+w", "ctrl+w"],
    "diffs-files": [["--diff", "a", "b", "--diff", "a", "c"], "ctrl+w", "ctrl+w"],
    "diffs-type": [["a", "b", "--diff", "a", "c"], "z", "ctrl+w", "Escape", "ctrl+w"],
    "diff-one": [["--diff", "a"], "ctrl+w"],
    "diff-none": [["--diff"], "ctrl+w"],
    "diff-four": [["--diff", "a", "b", "c", "a"], "ctrl+w"],
    "diff-bad": [["a", "b", "--diff", "nothing://x", "b"], "ctrl+w"],
    "diff-bad-first": [["nothing://x", "b", "--diff", "a", "b"], "ctrl+w"],
    "dash": [["--", "a", "-b"], "ctrl+w"],
    "newtab-first": [["-n", "a", "b"], "ctrl+w"],
    "unified": [["-u", "a", "b"], "ctrl+w"],
    "comparison": [["saved.meldcmp"], "ctrl+w"],
    "comparison-option": [["--comparison-file", "saved.meldcmp"], "ctrl+w"],
    "comparison-bad": [["bad.meldcmp"]],
    "comparison-missing": [["--comparison-file=missing.meldcmp"]],
    "second-window": [["a", "b"], ["a", "c"], "ctrl+w", "ctrl+w"],
    "second-window-quit": [["a", "b"], ["a", "c"], "ctrl+q"],
    "second-tab": [["a", "b"], ["-n", "a", "c"], "ctrl+w", "ctrl+w"],
    "second-tab-quit": [["a", "b"], ["--newtab", "a", "c"], "ctrl+q"],
    "second-nothing": [["a", "b"], [], "ctrl+w", "ctrl+w"],
    "second-bad": [["a", "b"], ["--wrong"], ["a", "b", "c", "a"], ["nothing://x", "b"], ["--version"], "ctrl+w"],
    "second-missing": [["a", "b"], ["a", "missing"], "ctrl+w", "ctrl+w"],
    "second-comparison": [["a", "b"], ["saved.meldcmp"], "ctrl+w", "ctrl+w"],
    "second-comparison-bad": [["a", "b"], ["bad.meldcmp"], "ctrl+w"],
    "three-processes": [["a", "b"], ["-n", "folder1", "folder2"], ["b", "c"], "ctrl+w", "ctrl+w", "ctrl+w"],
    "interrupt": [["a", "b"], SIGINT],
    "terminate": [["a", "b"], SIGTERM],
    "interrupt-with-second": [["a", "b"], ["a", "c"], SIGINT],
    "changed": [["a", "b"], "z", "ctrl+w", "Escape", "ctrl+q", "Escape", "ctrl+z", "ctrl+w"],
}


def side(program, steps):
    """All steps with one version; runs in headless.sh."""
    home = pathlib.Path(os.environ["HOME"])
    for toolkit in ("gtk-3.0", "gtk-4.0"):
        settings = home / ".config" / toolkit
        settings.mkdir(parents=True)
        (settings / "settings.ini").write_text("[Settings]\ngtk-enable-animations=0\n")
    subprocess.run(["mount", "--bind", home, "/mnt"], check=True)
    os.chdir("/mnt")
    for number, name in enumerate(["a", "b", "c", "with:colon", "ünï & <b>", "with space", "-b", "\udcff\udcfe"]):
        pathlib.Path(name).write_text(f"same\ntext {number}\nsame\n")
    pathlib.Path("binary").write_bytes(b"a\0b\n\xff\n")
    for number in (1, 2):
        folder = pathlib.Path(f"folder{number}")
        folder.mkdir()
        for name in "abc"[number - 1:]:
            (folder / name).write_text(f"{name} {number}\n")
    pathlib.Path("saved.meldcmp").write_text(
        "[Comparison]\ntype = File\nuris = file:///mnt/a;file:///mnt/b;\n")
    pathlib.Path("bad.meldcmp").write_text("[Comparison]\ntype = Other\n")
    quiet = subprocess.DEVNULL
    manager = subprocess.Popen(["openbox", "--sm-disable"], stdout=quiet, stderr=quiet)
    time.sleep(0.3)

    def xdotool(*args):
        return subprocess.run(["xdotool", *args], capture_output=True, text=True).stdout.split("\n")[:-1]

    def windows():
        found = xdotool("search", "--onlyvisible", "--class", "meld")
        names = ["\n".join(xdotool("getwindowname", window)) for window in found]
        # The new version has dialogs in its window, whose title is that of the comparison.
        return ["Oxymeld" for name in names if name]

    processes = []

    def state():
        return [windows(), [p.poll() for p, _ in processes]]

    for number, step in enumerate(steps):
        started = time.monotonic()
        if isinstance(step, list):
            log = open(home / f"log{number}", "w+", errors="surrogateescape")
            process = subprocess.Popen([program, *step], stdout=log, stderr=subprocess.STDOUT, stdin=quiet)
            processes.append((process, log))
        elif isinstance(step, int):
            processes[0][0].send_signal(step)
        else:
            subprocess.run(["xdotool", "key", step])
        # Until something has happened, then until nothing happens any more
        before, last, since = None, None, started
        while time.monotonic() - started < 15:
            now = state()
            if now != last:
                last, since = now, time.monotonic()
            waiting = isinstance(step, list) and now[1][-1] is None and (not now[0] or "Oxymeld" == now[0])
            if not waiting and time.monotonic() - since > (1.5 if isinstance(step, list) else 0.9):
                break
            time.sleep(0.05)
        print(json.dumps(step), "->", json.dumps(last))
    for process, log in processes:
        if process.poll() is None:
            process.terminate()
            process.wait()
            time.sleep(0.7)  # The others may have something to say about it.
        log.seek(0)
        print("output:", log.read())
    manager.kill()


def run(case):
    """Whether both do the same, and a report"""
    results = {}
    for which, program in programs.items():
        done = subprocess.run(
            ["timeout", "100", top / "tools/headless.sh", "unshare", "--map-root-user", "--mount",
             "python3", __file__, "--side", program, json.dumps(CASES[case])],
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="backslashreplace")
        results[which] = done.stdout
        if which == "rust":
            # The version is different on purpose.
            results[which] = re.sub(r"^(output: )?oxymeld [0-9.]+$", r"\1oxymeld 3.24.1", results[which], flags=re.M)
    if results["python"] == results["rust"]:
        return case not in FAILURES, f"{case}: equal"
    expected = FAILURES.get(case) or SOMETIMES.get(case)
    if expected:
        states = [json.loads(line.split(" -> ")[1])
                  for line in results["rust"].splitlines() if " -> " in line]
        if states == expected:
            return True, f"{case}: as expected"
    return False, "\n".join([f"{case}: DIFFERENT", *(f"--- {w}\n{r}" for w, r in results.items())])


def main():
    print(f"testing {programs['rust']}, built {time.ctime(os.stat(programs['rust']).st_mtime)}")
    good = True
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        for same, report in pool.map(run, sys.argv[1:] or CASES):
            good &= same
            print(report, flush=True)
    sys.exit(not good)


if sys.argv[1:2] == ["--side"]:
    side(sys.argv[2], json.loads(sys.argv[3]))
else:
    main()
