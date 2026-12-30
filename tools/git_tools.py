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

"""Use `git difftool` and `git mergetool` with the original Meld and with this one, and compare.

usage: git_tools.py [SCENARIO...]

Files, git's output, exit status and state afterwards must be equal, and so must the pictures, except
for the title and file labels, because `git difftool` uses folders with random names.
Pictures are in target/compare/git-SCENARIO/{python,rust}.
"""
import json
import os
import pathlib
import re
import subprocess
import sys
import time

import original

top = pathlib.Path(__file__).resolve().parents[1]
programs = {"python": original.program(), "rust": os.environ.get("OXYMELD", str(top / "target/debug/oxymeld"))}

# The configuration in use by many (see `git help difftool`), and git's own support for Meld
OWN = {"diff.tool": "meld", "difftool.prompt": "false", "merge.tool": "meld",
       "difftool.meld.cmd": "meld $LOCAL $REMOTE",
       "mergetool.meld.cmd": "meld $LOCAL $MERGED $REMOTE --output $MERGED"}
BUILT_IN = {"diff.tool": "meld", "difftool.prompt": "false", "merge.tool": "meld"}
AUTO = {**BUILT_IN, "mergetool.meld.useAutoMerge": "true"}
QUOTED = {**BUILT_IN, "difftool.meld.cmd": 'meld "$LOCAL" "$REMOTE"'}

# Scenario: configuration, preparation, command, what to type, and the keys for each window.
# Each window is closed with ctrl+q after its keys.  In a pair, the second keys answer a question.
SCENARIOS = {
    "merge-own": (OWN, "conflict", "mergetool", "n\n", [(["alt+Down", "ctrl+End", "X", "ctrl+s"], ["alt+w"])]),
    "merge-quit": (OWN, "conflict", "mergetool", "n\n", [([], ["alt+w"])]),
    "merge-discard": (OWN, "conflict", "mergetool", "n\n", [(["X"], ["alt+w"])]),
    "merge-ask-save": (OWN, "conflict", "mergetool", "n\n", [(["X"], ["alt+s"])]),
    "merge-built-in": (BUILT_IN, "conflict", "mergetool", "n\n", [(["alt+Down", "X", "ctrl+s"], ["alt+w"])]),
    "merge-auto": (AUTO, "conflict", "mergetool", "n\n", [(["ctrl+s"], ["alt+w"])]),
    "merge-auto-edit": (AUTO, "conflict", "mergetool", "n\n", [(["ctrl+Home", "ctrl+shift+Down", "ctrl+d", "X", "ctrl+s"], ["alt+w"])]),
    "merge-many": (OWN, "many", "mergetool", "m\nn\ny\nn\n", [(["X", "ctrl+s"], ["alt+w"]), ([], ["alt+w"]), (["Y", "ctrl+s"], ["alt+w"])]),
    "diff": (OWN, "changes", "difftool", "", [["alt+Down"]] * 4),
    "diff-edit": (OWN, "changes", "difftool -- a.txt", "", [["alt+Down", "alt+Right", "ctrl+s"]]),
    "diff-built-in": (QUOTED, "changes", "difftool", "", [["alt+Down"]] * 4),
    "diff-commits": (OWN, "commits", "difftool HEAD~1 HEAD", "", [["alt+Down"]] * 3),
    "diff-cached": (OWN, "staged", "difftool --cached --trust-exit-code", "", [[]]),
    "diff-folder": (BUILT_IN, "changes", "difftool --dir-diff", "", [["Down", "Down"]]),
    "diff-folder-edit": (OWN, "changes", "difftool -d", "", [["Down", "Down", "Down", "Return", "alt+Down", "alt+Right", "ctrl+s"]]),
}

BASE = [f"line {i} of the text" for i in range(1, 60)]


def git(*args, **options):
    return subprocess.run(["git", *args], check=options.pop("check", True), capture_output=True,
                          text=True, **options)


def write(name, lines, end="\n"):
    path = pathlib.Path(name)
    path.parent.mkdir(exist_ok=True, parents=True)
    path.write_text("".join(line + end for line in lines))


def changed(changes):
    lines = BASE[:]
    for number, text in sorted(changes.items(), reverse=True):
        lines[number:number + (text != "+")] = [] if text is None else [text]
    return lines


def commit(message):
    git("add", "-A")
    git("commit", "-q", "-m", message)


def prepare(kind):
    git("init", "-q", "-b", "main")
    names = ["a.txt"] if kind == "conflict" else ["a.txt", "sub/b c.txt", "ünï.py", "gone.txt"]
    for name in names:
        write(name, BASE)
    commit("base")
    ours = {5: "ours alone", 20: "both: ours", 40: None}
    theirs = {10: "theirs alone", 20: "both: theirs", 41: "near"}
    if kind in ("conflict", "many"):
        git("checkout", "-q", "-b", "other")
        for name in names:
            write(name, changed(theirs), "\r\n" if name == "ünï.py" else "\n")
        commit("theirs")
        git("checkout", "-q", "main")
        for name in names:
            write(name, changed(ours))
        if kind == "many":
            os.remove("gone.txt")
        commit("ours")
        git("merge", "other", check=False)
    else:
        write("a.txt", changed(ours))
        write("sub/b c.txt", changed(theirs))
        os.remove("gone.txt")
        write("new.txt", ["new"])
        git("add", "-N", "new.txt")
        if kind == "commits":
            git("checkout", "-q", "--", "ünï.py")
            write("gone.txt", BASE)
            commit("second")
        if kind == "staged":
            git("reset", "-q")
            git("add", "a.txt")


def xdotool(*args):
    return subprocess.run(["xdotool", *map(str, args)], capture_output=True, text=True).stdout.split()


def side(program, name, out):
    """Everything with one version; runs in headless.sh."""
    import gi

    gi.require_version("Gdk", "3.0")
    from gi.repository import Gdk

    config, kind, command, answers, windows = SCENARIOS[name]
    home = pathlib.Path(os.environ["HOME"])
    (home / "bin").mkdir()
    (home / "bin/meld").symlink_to(program)
    os.environ["PATH"] = f"{home}/bin:{os.environ['PATH']}"
    (home / ".config/gtk-3.0").mkdir(parents=True)
    (home / ".config/gtk-3.0/settings.ini").write_text(
        "[Settings]\ngtk-cursor-blink=0\ngtk-enable-animations=0\n")
    for key, value in {"user.name": "Test", "user.email": "test@example.com", **config}.items():
        git("config", "--global", key, value)
    # A place with the same name for both; only in this mount namespace
    (home / "repo").mkdir()
    subprocess.run(["mount", "--bind", home / "repo", "/mnt"], check=True)
    os.chdir("/mnt")
    prepare(kind)

    out.mkdir(parents=True, exist_ok=True)
    root = Gdk.get_default_root_window()

    def grab():
        return Gdk.pixbuf_get_from_window(root, 0, 0, root.get_width(), root.get_height())

    def settled():
        last, since, end = None, time.monotonic(), time.monotonic() + 5
        while time.monotonic() < end:
            pixels, now = grab().get_pixels(), time.monotonic()
            if pixels != last:
                last, since = pixels, now
            elif now - since > 0.35:
                return
            time.sleep(0.05)

    def visible():
        """Window and process: the window of the next program often gets the number of the one before."""
        return [(w, *xdotool("getwindowpid", w)) for w in xdotool("search", "--onlyvisible", "--class", "meld")]

    def until(condition, timeout=12):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if condition():
                return True
            time.sleep(0.05)
        return False

    quiet = subprocess.DEVNULL
    log = open(home / "log", "w+")
    wm = subprocess.Popen(["openbox", "--sm-disable"], stdout=quiet, stderr=quiet)
    time.sleep(1)  # so that it starts no more processes
    pathlib.Path("/proc/sys/kernel/ns_last_pid").write_text("1000")
    tool = subprocess.Popen(["git", *command.split()], stdin=subprocess.PIPE, stdout=log,
                            stderr=subprocess.STDOUT, text=True)
    tool.stdin.write(answers)
    tool.stdin.close()
    for number, keys in enumerate(windows):
        if not until(lambda: visible() or tool.poll() is not None) or tool.poll() is not None:
            print(f"window {number} did not appear")
            break
        shown = visible()[-1]
        window = shown[0]
        xdotool("windowsize", "--sync", window, 1000, 700, "windowmove", window, 40, 40)
        xdotool("mousemove", 1270, 1000)
        settled()
        time.sleep(0.8)
        # Once more, in case the program has just set its own size.  With --sync this would wait 15 seconds
        # for a change if the size is right already.
        xdotool("windowsize", window, 1000, 700, "windowmove", window, 40, 40)
        settled()
        keys, answer = keys if isinstance(keys, tuple) else (keys, [])
        for key in keys:
            xdotool("key", "--clearmodifiers", key)
            settled()
        grab().savev(str(out / f"{number}.png"), "png", [], [])
        xdotool("key", "--clearmodifiers", "ctrl+q")
        until(lambda: shown not in visible(), 1.5)
        if shown in visible():
            settled()
            grab().savev(str(out / f"{number}-question.png"), "png", [], [])
            print(f"window {number} asks")
        for key in answer:
            xdotool("key", "--clearmodifiers", key)
            settled()
        if not until(lambda: shown not in visible()):
            print(f"window {number} did not close")
            break
    try:
        print("exit status", tool.wait(12))
    except subprocess.TimeoutExpired:
        print("git still runs, windows:", len(visible()))
        tool.kill()
        subprocess.run(["pkill", "-f", f"^{re.escape(program)}|{home}/bin/meld"])
    wm.terminate()
    log.seek(0)
    text = log.read().replace(str(home), "HOME")
    text = re.sub(r"_(BASE|LOCAL|REMOTE|BACKUP)_\d+", r"_\1_N", text)
    text = re.sub(r"git-(blob|difftool)[-.]\w+", r"git-\1-X", text)
    print(text)
    print(re.sub(r"_(BASE|LOCAL|REMOTE|BACKUP)_\d+", r"_\1_N", git("status", "--porcelain", "-uall").stdout))
    print(re.sub(r"_(BASE|LOCAL|REMOTE|BACKUP)_\d+", r"_\1_N", git("ls-files", "-s").stdout))
    for path in sorted(pathlib.Path(".").rglob("*")):
        if path.is_file() and ".git" not in path.parts:
            name = re.sub(r"_(BASE|LOCAL|REMOTE|BACKUP)_\d+", r"_\1_N", str(path))
            print("file", name, json.dumps(path.read_bytes().decode()))


def compare(name):
    """Compare one scenario; returns whether everything is equal, and a report."""
    from gi.repository import GdkPixbuf

    out = top / "target/compare" / f"git-{name}"
    for old in out.glob("*/*.png"):
        old.unlink()
    running = {
        which: subprocess.Popen(
            ["timeout", "60", top / "tools/headless.sh",
             # The same process ids for both, because git puts them into file names
             "unshare", "--map-root-user", "--mount", "--pid", "--fork", "--mount-proc", "python3", __file__, "--side", program, name,
             out / which], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        for which, program in programs.items()
    }
    notes = {which: p.communicate()[0] for which, p in running.items()}
    for which, text in notes.items():
        (out / f"{which}.txt").write_text(text)
    report, same = [], notes["python"] == notes["rust"]
    if not same:
        report.append(f"different: see {out}/python.txt and rust.txt")
    pictures = {which: {p.name for p in (out / which).glob("*.png")} for which in programs}
    if pictures["python"] != pictures["rust"]:
        same = False
        report.append(f"pictures {pictures}")
    for picture in sorted(pictures["python"] & pictures["rust"]):
        a, b = (GdkPixbuf.Pixbuf.new_from_file(str(out / which / picture)) for which in programs)
        stride, pixels = a.get_rowstride(), (a.get_pixels(), b.get_pixels())
        rows = [y for y in range(a.get_height())
                if pixels[0][y * stride:(y + 1) * stride] != pixels[1][y * stride:(y + 1) * stride]]
        if any(y > 150 for y in rows):
            same = False
            report.append(f"{picture}: rows {rows[0]}-{rows[-1]} differ")
    windows = len(pictures["python"])
    status = re.findall(r"^exit status.*|.*did not.*|.*still.*|.*asks", notes["python"], re.M)
    return same, f"{name}: {'equal' if same else 'DIFFERENT'} ({windows} pictures, {'; '.join(status)})" + "".join(
        "\n    " + line for line in report)


def compare_repeatedly(name):
    """Run a scenario again if it is different.

    On a busy machine the original draws the gutters and maps at times with old positions and does not
    draw them again.  A difference that is always there is one.
    """
    for attempt in range(1, 5):
        same, report = compare(name)
        if same:
            break
    return same, report + (f" (attempt {attempt})" if same and attempt > 1 else "")


def main():
    import concurrent.futures

    import gi

    gi.require_version("GdkPixbuf", "2.0")
    names = sys.argv[1:] or list(SCENARIOS)
    print(f"testing {programs['rust']}, built {time.ctime(os.stat(programs['rust']).st_mtime)}")
    good = True
    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        for same, report in pool.map(compare_repeatedly, names):
            good &= same
            print(report, flush=True)
    sys.exit(not good)


if len(sys.argv) > 1 and sys.argv[1] == "--side":
    side(sys.argv[2], sys.argv[3], pathlib.Path(sys.argv[4]))
else:
    main()
