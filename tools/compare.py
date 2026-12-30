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

"""Do the same with the original Meld and with this one, and compare the pictures.

usage: compare.py NAME STEPS_JSON [MELD_ARGUMENT...]     (see drive.py for the steps)

With COMPARE_FOLDER=PATH, that folder is /mnt for the program, so that both see the same names.
"{side}" in PATH, an argument or a step becomes "python" or "rust".  The pictures are in target/compare/NAME/{python,rust}, with the differences in diff/.
"""
import json
import os
import pathlib
import subprocess
import sys

import original

import gi

gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf, GLib  # noqa: E402

top = pathlib.Path(__file__).resolve().parents[1]
name, steps, args = sys.argv[1], sys.argv[2], sys.argv[3:]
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
         out / side, steps.replace("{side}", side), program,
         *(a.replace("{side}", side) for a in args)],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    for side, program in programs.items()
}
notes = {side: p.communicate()[0] for side, p in running.items()}
if any(p.returncode for p in running.values()):
    sys.exit(f"the steps have not been completed: {notes}")
same = notes["python"] == notes["rust"]
print("notes equal" if same else f"notes differ:\n{notes['python']}\n--- rust\n{notes['rust']}")
for side in programs:
    log = (out / side / "log.txt").read_text()
    if log.strip():
        print(f"{side} printed:", log[-1500:])
(out / "diff").mkdir(exist_ok=True)
for kind, *step in json.loads(steps):
    if kind != "shot":
        continue
    pictures = [GdkPixbuf.Pixbuf.new_from_file(str(out / side / f"{step[0]}.png"))
                for side in programs]
    a, b = (p.get_pixels() for p in pictures)
    width, height = pictures[0].get_width(), pictures[0].get_height()
    n, stride = pictures[0].get_n_channels(), pictures[0].get_rowstride()
    if a == b:
        print(f"{step[0]}: equal")
        continue
    same = False
    result, xs, ys = bytearray(width * height * 3), [], []
    for y in range(height):
        row_a, row_b = a[y * stride:y * stride + width * n], b[y * stride:y * stride + width * n]
        if row_a == row_b:
            continue
        for x in range(width):
            if row_a[x * n:x * n + 3] != row_b[x * n:x * n + 3]:
                xs.append(x)
                ys.append(y)
                result[(y * width + x) * 3] = 255
    print(f"{step[0]}: {len(xs)} pixels differ, in x {min(xs)}-{max(xs)}, y {min(ys)}-{max(ys)}")
    GdkPixbuf.Pixbuf.new_from_bytes(
        GLib.Bytes.new(bytes(result)), GdkPixbuf.Colorspace.RGB, False, 8, width, height, width * 3,
    ).savev(str(out / "diff" / f"{step[0]}.png"), "png", [], [])
sys.exit(not same)
