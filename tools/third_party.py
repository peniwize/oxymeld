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

"""Write THIRD-PARTY.txt: the licences of the Rust libraries that are compiled into the program.

To be run after a change of Cargo.lock.
"""
import json
import pathlib
import subprocess

top = pathlib.Path(__file__).resolve().parents[1]
data = json.loads(subprocess.run(["cargo", "metadata", "--format-version=1", "--locked", "--offline",
                                  "--filter-platform=x86_64-unknown-linux-gnu"],
                                 cwd=top, check=True, capture_output=True, text=True).stdout)
packages = {p["id"]: p for p in data["packages"]}
nodes = {n["id"]: n for n in data["resolve"]["nodes"]}


def is_macro(package):
    return any("proc-macro" in t["kind"] for t in package["targets"])


# What is only used while building is not part of the program.
todo, used = [i for i, p in packages.items() if p["name"] == "oxymeld"], set()
while todo:
    this = todo.pop()
    if this in used or is_macro(packages[this]):
        continue
    used.add(this)
    todo += [d["pkg"] for d in nodes[this]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]

texts = {}
for package in sorted((packages[i] for i in used), key=lambda p: p["name"]):
    if package["source"] is None:
        continue
    folder = pathlib.Path(package["manifest_path"]).parent
    name = f"{package['name']} {package['version']} ({package['license']})"
    files = sorted(f for f in folder.iterdir()
                   if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "UNLICENSE")))
    # One of several licences is enough; the MIT licence is always among them.
    files = [f for f in files if "MIT" in f.name.upper()] or files
    if not files:
        print("no licence text in", name)
    for file in files or [None]:
        text = file.read_text().strip() if file else "See the folder LICENSES."
        texts.setdefault(text, []).append(name)
out = ["Oxymeld contains the following libraries.  The source code of each is at",
       "https://crates.io/crates/NAME, and in the source package of a release.\n"]
for text, names in texts.items():
    out += ["=" * 78, *names, "-" * 78, text + "\n"]
(top / "THIRD-PARTY.txt").write_text("\n".join(out))
print(len(used), "packages,", len(texts), "texts")
