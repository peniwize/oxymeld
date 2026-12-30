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

"""Do the same with the original Meld and with this one, and put the pictures side by side.

usage: compare.py NAME STEPS_JSON [MELD_ARGUMENT...]     (see drive.py for the steps)

With COMPARE_FOLDER=PATH, that folder is /mnt for the program, so that both see the same names.
"{side}" in PATH, an argument or a step becomes "python" or "rust".  Where the versions need different steps,
{"python": [STEP...], "rust": [STEP...]} can be used in place of a step.

The output of the commands in the steps must be equal.  The pictures are to be looked at, as the versions use
different toolkits: target/compare/NAME/both has the original at the left and the new version at the right.
"""
import json
import os
import pathlib
import subprocess
import sys

import original

import gi

gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf  # noqa: E402

top = pathlib.Path(__file__).resolve().parents[1]
name, args = sys.argv[1], sys.argv[3:]
steps = {side: [one for step in json.loads(sys.argv[2])
                for one in (step[side] if isinstance(step, dict) else [step])] for side in ("python", "rust")}
out = top / "target/compare" / name
programs = {"python": original.program(), "rust": os.environ.get("OXYMELD", str(top / "target/debug/oxymeld"))}
folder = os.environ.get("COMPARE_FOLDER")
for old in out.glob("*/*.png"):
    old.unlink()
mount = ["unshare", "--map-root-user", "--mount", "sh", "-c", 'mount --bind "$0" /mnt && exec "$@"']
running = {
    side: subprocess.Popen(
        ["timeout", "70", top / "tools/headless.sh",
         *([*mount, folder.replace("{side}", side)] if folder else []), "python3", top / "tools/drive.py",
         out / side, json.dumps(steps[side]).replace("{side}", side), program,
         *(a.replace("{side}", side) for a in args)],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    for side, program in programs.items()
}
notes = {side: p.communicate()[0] for side, p in running.items()}
if any(p.returncode for p in running.values()):
    sys.exit(f"the steps have not been completed: {notes}")
# The names of the windows are different on purpose.  In the original a question blocks the end of a drag.
IGNORED = {"python": ("WM_", "the drag has not ended"), "rust": ("WM_",)}
notes = {side: "".join(line for line in text.splitlines(True) if not line.startswith(IGNORED[side]))
         for side, text in notes.items()}
same = notes["python"] == notes["rust"]
print("notes equal" if same else f"notes differ:\n{notes['python']}\n--- rust\n{notes['rust']}")
for side in programs:
    log = [line for line in (out / side / "log.txt").read_text().splitlines()
           if line.strip() and "resource_tracker" not in line and "warnings.warn(" not in line]
    if log:
        print(f"{side} printed:", "\n".join(log)[-1500:])
(out / "both").mkdir(exist_ok=True)
for kind, *step in steps["rust"]:
    if kind == "shot":
        pictures = [GdkPixbuf.Pixbuf.new_from_file(str(out / side / f"{step[0]}.png")) for side in programs]
        width, height = pictures[0].get_width(), pictures[0].get_height()
        both = GdkPixbuf.Pixbuf.new(GdkPixbuf.Colorspace.RGB, False, 8, 2 * width, height)
        for number, picture in enumerate(pictures):
            picture.copy_area(0, 0, width, height, both, number * width, 0)
        both.savev(str(out / "both" / f"{step[0]}.png"), "png", [], [])
sys.exit(not same)
