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

"""Run operations with Meld's own version control modules and print the results.

Usage: oracle.py <reference dir> <plugin> <location>; the operations are read from stdin.
The Rust side of this protocol is in mod.rs; both must print the same.
"""

import gettext
import os
import re
import sys
import tempfile

sys.path.insert(0, sys.argv[1])

import gi  # noqa: E402

gi.require_version("Gtk", "3.0")

import meld.conf  # noqa: E402

# As bin/meld does it
trans = gettext.translation("meld", localedir=meld.conf.LOCALEDIR, fallback=True)
meld.conf._ = trans.gettext
meld.conf.ngettext = trans.ngettext

from meld.vc import (  # noqa: E402
    VC_PLUGINS, _null, _vc, bzr, cvs, darcs, get_vcs, git, mercurial, svn)

PLUGINS = {
    "git": git, "hg": mercurial, "bzr": bzr, "svn": svn, "darcs": darcs,
    "cvs": cvs, "null": _null,
}


def quote(value):
    """Percent-encode everything unusual"""
    if isinstance(value, str):
        value = os.fsencode(value)
    return "".join(
        chr(c) if 33 <= c < 127 and chr(c) not in "%|," else "%%%02x" % c
        for c in value)


def unquote(text):
    raw = re.sub(rb"%(..)", lambda m: bytes([int(m[1], 16)]), text.encode())
    return os.fsdecode(raw)


def error_name(e):
    if isinstance(e, _vc.InvalidVCPath):
        return "InvalidPath " + quote(str(e))
    if isinstance(e, NotImplementedError):
        return "NotImplemented"
    if isinstance(e, AttributeError):
        return "Unsupported"
    return "CRASH " + type(e).__name__


def show_file(path, is_temp, suffix):
    with open(path, "rb") as f:
        content = quote(f.read())
    if not is_temp:
        return "file %s %s" % (quote(path), content)
    mode = os.stat(path).st_mode
    os.remove(path)
    folder, name = os.path.split(path)
    assert folder == tempfile.gettempdir()
    assert name.endswith(suffix)
    name = name[:len(name) - len(suffix)]
    assert re.fullmatch("[a-z0-9_]{8}", name[-8:])
    return "temp %s*%s %o %s" % (
        quote(name[:-8]), quote(suffix), mode & 0o7777, content)


def runner(command, files, refresh, working_dir):
    if not all(isinstance(arg, str) for arg in command):
        # The view would fail to quote the command.
        raise TypeError
    print("run %s | %s | %s | %s" % (
        " ".join(map(quote, command)), " ".join(map(quote, files)),
        refresh, quote(working_dir)))


def show_entry(e):
    return "entry %s | %s | %d | %s | %s | %s" % (
        quote(e.path), quote(e.name), e.state, e.isdir, quote(e.options),
        quote(e.get_status()))


def walk(vc, folder, out):
    for e in vc.get_entries(folder):
        out.append(show_entry(e) + " | " + "".join(
            str(int(bool(f(e)))) for f in (
                e.is_modified, e.is_normal, e.is_nonvc, e.is_ignored,
                lambda e: e.is_present())))
        if e.isdir and e.state != _vc.STATE_IGNORED:
            walk(vc, e.path, out)


def run(vc, plugin, op, args):
    if op == "refresh":
        vc.refresh_vc_state(*args)
    elif op == "walk":
        out = []
        walk(vc, vc.location, out)
        for line in sorted(out):
            print(line)
    elif op == "entry":
        print(show_entry(vc.get_entry(*args)))
    elif op == "repo_file":
        print(show_file(
            vc.get_path_for_repo_file(*args), True, os.path.splitext(args[0])[1]))
    elif op == "conflict":
        path, is_temp = vc.get_path_for_conflict(args[0], conflict=int(args[1]))
        print(show_file(path, is_temp, os.path.splitext(args[0])[1]))
    elif op == "commit":
        vc.commit(runner, args[1:], args[0])
    elif op in ("update", "push"):
        getattr(vc, op)(runner)
    elif op in ("add", "remove", "revert", "resolve", "unstage"):
        getattr(vc, op)(runner, args)
    elif op == "prefill":
        message = vc.get_commit_message_prefill()
        print("none" if message is None else "message " + quote(message))
    elif op == "summary":
        print("summary", quote(vc.get_commits_to_push_summary()))
    elif op == "to_commit":
        for name in vc.get_files_to_commit(args):
            print("commits", quote(name))
    elif op == "actions":
        states = {p: int(s) for p, s in zip(args[::2], args[1::2])}
        print("actions", " ".join(sorted(vc.get_valid_actions(states))))
    elif op == "valid":
        print("valid", bool(plugin.valid_repo(*args)))
    elif op == "installed":
        print("installed", plugin.is_installed())
    elif op == "get_vcs":
        for found, enabled in get_vcs(*args):
            print("vcs", found.NAME, enabled)
    elif op == "in_repo":
        root, location = plugin.is_in_repo(*args)
        print("root", "none" if root is None else quote(root), quote(location))
    else:
        raise SystemExit("unknown operation " + op)


def main():
    plugin = PLUGINS[sys.argv[2]].Vc
    try:
        vc = plugin(sys.argv[3])
        print("open", quote(vc.NAME), quote(vc.CMD or ""), quote(vc.root),
              quote(vc.location))
    except ValueError:
        print("NotInRepository")
        return
    for line in sys.stdin:
        print("#", line.rstrip("\n"))
        op, *args = line.split()
        try:
            run(vc, plugin, op, [unquote(a) for a in args])
        except Exception as e:
            print("error", error_name(e))


assert len(VC_PLUGINS) == 6
main()
