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

"""Print what Python's path functions do with the given paths and lists of names."""

import json
import ntpath
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parents[3] / "reference/meld-3.24.1"))

import gi  # noqa: E402

gi.require_version("Gtk", "3.0")

from meld import misc  # noqa: E402


def relpath(path, start):
    if ntpath.normcase(ntpath.splitdrive(path)[0]) != ntpath.normcase(ntpath.splitdrive(start)[0]):
        return ntpath.normpath(path)
    return ntpath.relpath(path, start)


given = json.load(sys.stdin)
paths = given["paths"]
absolute = [p for p in paths if ntpath.isabs(p) and not ntpath.splitdrive(p)[0].endswith("\\")]
misc.PurePath = pathlib.PureWindowsPath
json.dump({
    "splitroot": [ntpath.splitroot(p) for p in paths],
    "split": [ntpath.split(p) for p in paths],
    "normpath": [ntpath.normpath(p) for p in paths],
    "join": [[ntpath.join(a, b) for b in paths] for a in paths],
    "absolute": absolute,
    "relpath": [[relpath(a, b) for b in absolute] for a in absolute],
    "shorten_names": [misc.shorten_names(*names) for names in given["names"]],
}, sys.stdout)
