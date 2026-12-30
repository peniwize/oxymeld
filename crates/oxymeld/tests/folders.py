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

"""The original's side of folders.rs: makes cases and writes what the original gives for them.

usage: folders.py REFERENCE DIR        writes DIR/cases and the files for them
       folders.py list DIR...          prints everything about the files in folders
"""
import os
import random
import re
import shutil
import stat
import sys


def describe(folder):
    for root, dirs, files in os.walk(folder):
        dirs.sort()
        for name in sorted(files + dirs + ["."]):
            path = os.path.join(root, name)
            s = os.lstat(path)
            kind = stat.filemode(s.st_mode)
            line = [os.path.relpath(path, folder), kind]
            if stat.S_ISREG(s.st_mode):
                line += [s.st_size, s.st_mtime_ns]
                if os.access(path, os.R_OK):
                    with open(path, "rb") as f:
                        line.append(hash(f.read()))
            if stat.S_ISLNK(s.st_mode):
                line.append(os.readlink(path))
            elif name != "." and os.access(path, os.R_OK):
                line += [(a, os.getxattr(path, a)) for a in sorted(os.listxattr(path))
                         if a.startswith("user.")]
            # Times of folders change when something is put into them, except where they are copied.
            if stat.S_ISDIR(s.st_mode) and s.st_mtime < 1.51e9 and s.st_mtime_ns % 1000 == 1:
                line.append(s.st_mtime_ns)
            print(*line)


if sys.argv[1] == "list":
    for folder in sys.argv[2:]:
        print("==")
        describe(folder)
    sys.exit()

import gi  # noqa: E402

gi.require_version("Gtk", "3.0")
gi.require_version("GtkSource", "4")
from gi.repository import Gio, Gtk  # noqa: E402

sys.path.insert(0, sys.argv[1])
Gio.resources_register(Gio.resource_load("/usr/share/meld/org.gnome.Meld.gresource"))
import meld.conf  # noqa: E402, F401
import meld.meldapp  # noqa: E402, F401
from meld import dirdiff, misc, treehelpers  # noqa: E402
from meld.ui import cellrenderers  # noqa: E402

top = sys.argv[2]
rng = random.Random(3)
out = open(f"{top}/cases", "w")


def emit(*args):
    out.write(" ".join(map(str, args)) + "\n")


def comparisons(count):
    """Files whose interesting parts are around the borders of blocks."""
    patterns = [rb"#.*", rb"a+(b)?", rb"\d$", rb"(?m)^x.*$", rb"x"]
    os.mkdir(f"{top}/cmp")
    tokens = [b"\r", b"\n", b"\r\n", b"x", b"y", b"#a", b"aab", b"1", b" ", b"\xe4", b"\n\n",
              b"\x0b", b"\x0c", b"\x1c", b"\x85"]

    def text(length):
        return b"".join(rng.choice(tokens) for _ in range(length))

    def vary(data):
        kind = rng.randrange(8)
        if kind == 0:
            return data.replace(b"\r\n", b"\n")
        if kind == 1:
            return b"\n".join(data.splitlines())
        if kind == 2:
            return b"\n".join(filter(bool, data.splitlines()))
        if kind == 3:
            return data + rng.choice(tokens)
        if kind == 4:
            i = rng.randrange(len(data) + 1)
            return data[:i] + rng.choice(tokens + [b"\0"]) + data[i:]
        if kind == 5:
            return data.replace(b"\n", b"\r\n")
        return data

    for case in range(count):
        panes = rng.choice([2, 2, 3])
        if case % 3:
            data = text(rng.randrange(8))
        else:
            border = rng.choice([4096, 65536, 131072])
            data = text(rng.randrange(4)) + rng.choice([b"z", b"\n", b"\r"]) * (
                border - rng.randrange(8)) + text(rng.randrange(8))
        files, stats = [], []
        for pane in range(panes):
            files.append(f"{top}/cmp/{case}_{pane}")
            data = vary(data)
            with open(files[-1], "wb") as f:
                f.write(data)
            time = 1_600_000_000_000_000_000 + rng.choice(
                [0, 0, 1, 99, 100, 150, 999_999_999, 10**9, 2 * 10**9, 3 * 10**9])
            os.utime(files[-1], ns=(time, time))
        shallow, apply, blank = rng.random() < 0.15, rng.random() < 0.7, rng.random() < 0.5
        resolution = rng.choice([-1, 1, 100, 10**9, 2 * 10**9])
        chosen = [p for p in patterns if rng.random() < 0.2]
        try:
            result = dirdiff._files_same(files, [re.compile(p) for p in chosen], {
                "shallow-comparison": shallow, "time-resolution": resolution,
                "ignore_blank_lines": blank, "apply-text-filters": apply})
        except AssertionError:
            # A filter has matched a newline.
            continue
        emit("cmp", panes, case, int(shallow), int(apply), int(blank), resolution, result,
             *[p.hex() for p in chosen])


def listings(count):
    alphabet = ["a", "A", " ", "\u00e9", "e\u0301", "\u00c9", "\u03a3", "\u03c3", "\u03c2",
                "\u0130", "\u1e9e", "\t", "\u2003", ".", "\ud55c", "\u1112\u1161\u11ab"]
    for _ in range(count):
        panes = rng.randint(1, 3)
        case, encoding = rng.random() < 0.5, rng.random() < 0.5
        listing = dirdiff.CanonicalListing(panes, dirdiff.ComparisonOptions(
            ignore_case=case, normalize_encoding=encoding))
        names = []
        for pane in range(panes):
            found = {"".join(rng.choice(alphabet) for _ in range(rng.randint(1, 4)))
                     for _ in range(rng.randrange(12))}
            for name in sorted(found, key=lambda _: rng.random()):
                listing.add(pane, name)
                names.append(f"{pane}:{name.encode().hex()}")
        emit("list", panes, int(case), int(encoding), ",".join(names) or "-", "|".join([
            ";".join(",".join(n.encode().hex() for n in row) for row in listing.get()),
            ";".join(f"{p},{a.encode().hex()},{b.encode().hex()}" for p, a, b in listing.errors),
            ";".join(f"{p},{a.encode().hex()}" for p, a in listing.whitespace)]))


def characters():
    options = dirdiff.ComparisonOptions(ignore_case=True, normalize_encoding=True)
    for code in range(0x110000):
        if 0xD800 <= code < 0xE000:
            continue
        c = chr(code)
        listing = dirdiff.CanonicalListing(1, options)
        listing.add(0, c)
        key, = listing.items
        lower, space = c.islower(), not c.strip()
        # Python's version of Unicode is newer than that of glib or Rust, or not.
        if key != c or lower or space:
            emit("char", c.encode().hex(), key.encode().hex(), int(lower), int(space))


def copies(count):
    names = ["f", "g", "d", "e", "l", "dangling"]

    def fill(folder, depth, case_rng):
        os.makedirs(folder, exist_ok=True)
        for name in case_rng.sample(names, case_rng.randint(1, 6)):
            path = f"{folder}/{name}"
            when = 1_500_000_000_000_000_001 + case_rng.randrange(10**6) * 1000
            mode = case_rng.choice([0o644, 0o600, 0o755, 0o444, 0o640, 0o4755, 0])
            if name in "fg":
                with open(path, "wb") as f:
                    f.write(case_rng.randbytes(case_rng.choice([0, 5, 70000])))
                if case_rng.random() < 0.5:
                    os.setxattr(path, "user.test", case_rng.randbytes(8))
            elif name in "de" and depth < 3:
                fill(path, depth + 1, case_rng)
                mode |= 0o700
            else:
                os.symlink(case_rng.choice(["f", "d", "../f", "nowhere"]), path)
                continue
            os.chmod(path, mode)
            os.utime(path, ns=(when, when))

    symlink, copystat = os.symlink, shutil.copystat
    for case in range(count):
        for side in ("python", "rust"):
            case_rng = random.Random(case)
            fill(f"{top}/copy/{side}/{case}/one", 0, case_rng)
            fill(f"{top}/copy/{side}/{case}/two", 0, case_rng)
        folder = f"{top}/copy/python/{case}"
        name, kind = rng.choice(names), rng.choice(["copy2", "copy2", "tree", "tree", "alltree"])
        src, dst = f"{folder}/one/{name}", f"{folder}/two/{name}"
        if kind == "alltree":
            src, dst = f"{folder}/one", f"{folder}/two"
        elif kind == "copy2" and rng.random() < 0.5:
            dst = os.path.dirname(dst)
        # The deviations that are described in fileops.rs
        os.symlink = lambda target, path: (
            os.path.islink(path) and os.readlink(path) == target) or symlink(target, path)
        shutil.copystat = lambda a, b: os.path.islink(a) or copystat(a, b)
        try:
            (misc.copy2 if kind == "copy2" else misc.copytree)(src, dst)
            result = "ok"
        except shutil.Error:
            result = "error"
        except OSError as e:
            result = e.errno or "error"
        os.symlink, shutil.copystat = symlink, copystat
        emit("copy", case, kind, src.replace(folder + "/", ""), dst.replace(folder + "/", ""),
             result)


def cells():
    date, iso = cellrenderers.CellRendererDate(), cellrenderers.CellRendererISODate()
    size, mode = cellrenderers.CellRendererByteSize(), cellrenderers.CellRendererFileMode()
    times = [0.0, 1.5, -1.0, -0.5, 1.9999999, -86400.5, -2147483647.0, 253402300799.0,
             253402400800.0, 1e30, -1e11, 1604217599.9999996, 1583661600.0, 1604221200.0]
    times += [rng.uniform(-2e9, 5e9) for _ in range(500)]
    for value in times:
        date.set_property("timestamp", 0.1)
        date.set_property("timestamp", value)
        iso.set_property("timestamp", 0.1)
        iso.set_property("timestamp", value)
        emit("time", value.hex(), date.props.text or "", "|", iso.props.text or "")
    sizes = [-1, 0, 1, 999, 1000, 1001, 1049, 1050, 1051, 999949, 999950, 10**6, 10**6 + 1,
             2**63 - 1, -5] + [int(10 ** rng.uniform(0, 18.9)) for _ in range(500)]
    for value in sizes:
        size.set_property("bytesize", -1 if value != -1 else 0)
        size.set_property("bytesize", value)
        emit("size", value, size.props.text or "")
    for value in [-1, 0, 0o7777, 0o100644, 0o40755] + [rng.randrange(0o200000) for _ in range(50)]:
        mode.set_property("file-mode", 0 if value else -1)
        mode.set_property("file-mode", value)
        emit("mode", value, mode.props.text or "")


def trees(count):
    for _ in range(count):
        store = treehelpers.SearchableTreeStore(bool)
        iters, spec = [], []
        for i in range(rng.randrange(1, 14)):
            parent = rng.randrange(-1, i)
            if rng.random() < 0.3:
                parent = i - 1
            flag = rng.random() < 0.4
            iters.append(store.append(None if parent < 0 else iters[parent], [flag]))
            spec.append(f"{parent}{'+' if flag else '-'}")
        results = []
        paths = [store.get_path(it) for it in iters]
        for path in paths:
            found = store.get_previous_next_paths(path, lambda it: store.get_value(it, 0))
            results.append(",".join(p.to_string() if p else "-" for p in found))
        for path in paths:
            for tail in ([], [rng.randrange(4)], [rng.randrange(4), rng.randrange(4)]):
                indices = path.get_indices() + tail
                if rng.random() < 0.5:
                    indices[rng.randrange(len(indices))] += rng.randrange(1, 4)
                missing = Gtk.TreePath(indices)
                asked = missing.to_string()
                found = treehelpers.refocus_deleted_path(store, missing)
                results.append(f"{asked}>{Gtk.TreePath(found).to_string() if found else '-'}")
        emit("tree", ",".join(spec), *results)


comparisons(3000)
listings(3000)
characters()
copies(400)
cells()
trees(500)
out.close()
