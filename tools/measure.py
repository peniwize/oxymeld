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

"""Measure time and memory of both versions for a comparison.

usage: measure.py [--only python|rust] PATH PATH [PATH]

Prints when changes were first visible, when the program stopped working, its CPU time, and the peak of its memory
(with its child processes).  Each runs alone, in tools/headless.sh.
"""
import os
import pathlib
import subprocess
import sys
import time

top = pathlib.Path(__file__).resolve().parents[1]
programs = {"python": "/usr/bin/meld",
            "rust": os.environ.get("OXYMELD", str(top / "target/release/oxymeld"))}
# Also those of the lines around the changes, as nothing else is seen of small ones
CHANGE_COLOURS = [(0xBD, 0xDD, 0xFF), (0xD0, 0xFF, 0xA3), (0x65, 0xB2, 0xFF), (0xA5, 0xFF, 0x4C)]
TICK = os.sysconf("SC_CLK_TCK")


def processes(pid):
    found = [pid]
    for parent in found:
        try:
            for task in os.listdir(f"/proc/{parent}/task"):
                found += map(int, open(f"/proc/{parent}/task/{task}/children").read().split())
        except OSError:
            pass
    return found


LIMIT = float(os.environ.get("LIMIT", 170))


def shows_changes(root):
    """Whether the overview at the right shows a change (its colour in the default style scheme)"""
    pixels = Gdk.pixbuf_get_from_window(root, 0, 0, root.get_width(), root.get_height()).get_pixels()
    return any(bytes(colour) * 6 in pixels for colour in CHANGE_COLOURS)


def inside(arguments):
    global Gdk
    import gi

    gi.require_version("Gdk", "3.0")
    from gi.repository import Gdk

    root, shown = Gdk.get_default_root_window(), None
    start = time.monotonic()
    program = subprocess.Popen(arguments, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    peak, cpu, last, longest = {}, {}, start, 0
    while time.monotonic() - last < 2.5 and time.monotonic() - start < LIMIT:
        time.sleep(0.05)
        if shown is None and shows_changes(root):
            shown = time.monotonic() - start
        for pid in processes(program.pid):
            try:
                stat = open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()
                ticks = int(stat[11]) + int(stat[12])
                status = open(f"/proc/{pid}/status").read()
                peak[pid] = int(status.split("VmHWM:")[1].split()[0]) / 1024
            except (OSError, IndexError):
                continue
            # A blinking cursor needs a little time, too.
            if ticks - cpu.get(pid, (0, 0))[0] > 3:
                cpu[pid] = (ticks, time.monotonic())
                last = time.monotonic()
    name = "python" if arguments[0] == programs["python"] else "rust  "
    if time.monotonic() - start >= LIMIT:
        print(f"{name} stopped at the limit of {LIMIT:.0f} s: what follows is more in fact")
    changes = f"shown after {shown:5.1f} s" if shown else "never shown"
    print(f"{name} changes {changes}, idle after {last - start:6.1f} s, CPU {sum(c for c, _ in cpu.values()) / TICK:6.1f} s, "
          f"peak {sum(peak.values()):6.0f} MB")
    program.kill()


if sys.argv[1] == "--inside":
    inside(sys.argv[2:])
else:
    paths = sys.argv[1:]
    if paths[0] == "--only":
        programs = {paths[1]: programs[paths[1]]}
        paths = paths[2:]
    for program in programs.values():
        subprocess.run([top / "tools/headless.sh", "python3", __file__, "--inside", program,
                        *map(os.path.abspath, paths)])
