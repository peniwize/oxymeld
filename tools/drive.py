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

"""Run one version of Meld in a sandbox and take screenshots; used by compare.py.

usage: headless.sh python3 drive.py OUTPUT_DIR STEPS_JSON PROGRAM [ARGUMENT...]

Steps: ["wait", ms], ["key", "ctrl+n"], ["type", "text"], ["click", x, y, button], ["move", x, y],
["drag", x1, y1, x2, y2], ["hold", "Shift_L"], ["release", "Shift_L"], ["shot", "name"], ["sh", "command"], ["run", [program arguments of a second command]],
["start", [the same, but do not wait]], ["drop", x, y, "file", ...].

OVERLAY=1 shows overlay scrollbars, which is GTK's default.
MELD_SETTINGS can have settings in the format of a keyfile, e.g. "wrap-mode='word'".
"""
import json
import os
import subprocess
import sys
import time

if not os.environ.get("MELD_HEADLESS"):
    sys.exit("only to be run by headless.sh")

import gi  # noqa: E402

gi.require_version("Gdk", "3.0")
from gi.repository import Gdk  # noqa: E402

out, steps, program = sys.argv[1], json.loads(sys.argv[2]), sys.argv[3:]
os.makedirs(out, exist_ok=True)
for version in ("3.0", "4.0"):
    config = os.path.join(os.environ["HOME"], ".config/gtk-" + version)
    os.makedirs(config)
    with open(os.path.join(config, "settings.ini"), "w") as f:
        f.write("[Settings]\ngtk-cursor-blink=0\ngtk-enable-animations=0\n")
        if not os.environ.get("OVERLAY"):
            # Overlay scrollbars fade at a time that differs with each run.
            f.write("gtk-overlay-scrolling=0\n")
if os.environ.get("MELD_SETTINGS"):
    path = os.path.join(os.environ["HOME"], ".config/glib-2.0/settings")
    os.makedirs(path)
    with open(os.path.join(path, "keyfile"), "w") as f:
        f.write("[org/gnome/meld]\n" + os.environ["MELD_SETTINGS"] + "\n")
    os.environ["GSETTINGS_BACKEND"] = "keyfile"
devnull = subprocess.DEVNULL
wm = subprocess.Popen(["openbox", "--sm-disable"], stdout=devnull, stderr=devnull)
root = Gdk.get_default_root_window()


def grab():
    return Gdk.pixbuf_get_from_window(root, 0, 0, root.get_width(), root.get_height())


def settled(timeout=6.0):
    """Wait until the picture has not changed for a while."""
    last, since, end = None, time.monotonic(), time.monotonic() + timeout
    while time.monotonic() < end:
        pixels = grab().get_pixels()
        now = time.monotonic()
        if pixels != last:
            last, since = pixels, now
        elif now - since > 0.35:
            return
        time.sleep(0.05)
    print("note: the picture keeps changing")


def xdotool(*args):
    subprocess.run(["xdotool", *map(str, args)], check=True)


log = open(os.path.join(out, "log.txt"), "w")
proc = subprocess.Popen(program, stdout=log, stderr=log)
found = subprocess.run(
    ["timeout", "15", "xdotool", "search", "--sync", "--onlyvisible", "--class", "meld"],
    capture_output=True, text=True).stdout.split()
print("window", bool(found))
if found:
    resize = ["windowsize", "--sync", found[-1], 1000, 700, "windowmove", found[-1], 40, 40]
    xdotool(*resize)
    print(subprocess.run(["xprop", "-id", found[-1], "WM_CLASS", "WM_NAME"],
                         capture_output=True, text=True).stdout)
xdotool("mousemove", 1270, 1000)
settled()
if found:
    xdotool(*resize)  # Once more, in case the program has just set its own size
    settled()
started = []
for step in steps:
    kind, *args = step
    if kind == "wait":
        time.sleep(args[0] / 1000)
    elif kind == "key":
        xdotool("key", "--clearmodifiers", *args)
    elif kind == "type":
        xdotool("type", "--delay", 15, args[0])
    elif kind == "move":
        xdotool("mousemove", *args)
    elif kind == "click":
        xdotool("mousemove", args[0], args[1], "click", args[2] if len(args) > 2 else 1)
    elif kind == "drag":
        xdotool("mousemove", args[0], args[1], "mousedown", 1)
        for i in range(1, 11):
            xdotool("mousemove", *(a + (b - a) * i // 10 for a, b in zip(args[:2], args[2:])))
            time.sleep(0.05)
        xdotool("mouseup", 1)
    elif kind in ("hold", "release"):
        xdotool("keydown" if kind == "hold" else "keyup", args[0])
    elif kind == "sh":
        subprocess.run(args[0], shell=True, check=True)
    elif kind == "run":
        r = subprocess.run([program[0], *args[0]], capture_output=True, text=True, timeout=20)
        print("run", r.returncode, r.stdout, r.stderr)
    elif kind == "start":
        started.append(subprocess.Popen([program[0], *args[0]], stdout=log, stderr=log))
    elif kind == "drop":
        source = subprocess.Popen(["python3", os.path.join(os.path.dirname(__file__), "dragsource.py"), *args[2:]])
        time.sleep(1)
        xdotool("mousemove", 1150, 850, "mousedown", 1)
        for i in range(1, 11):
            xdotool("mousemove", 1150 + (args[0] - 1150) * i // 10, 850 + (args[1] - 850) * i // 10)
            time.sleep(0.05)
        xdotool("mouseup", 1)
        try:
            if source.wait(5):
                sys.exit("dropping files has not worked")
        except subprocess.TimeoutExpired:
            print("the drag has not ended")  # Usual if a question is shown
            source.kill()
        xdotool("mousemove", 1270, 1000)
    elif kind == "shot":
        grab().savev(f"{out}/{args[0]}.png", "png", [], [])
    if kind not in ("wait", "shot"):
        settled()
print("started", [p.poll() for p in started])
status = proc.poll()
print("exit", status)
if status is None:
    proc.terminate()
    proc.wait(10)
for p in started:
    p.kill()
wm.terminate()
