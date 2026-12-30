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

"""The original's side of vcview.rs.  Makes random repositories, twice, and works on the first.

usage: vcview.py REFERENCE DIR FIRST_SEED COUNT

DIR must not be below any repository, because Meld would find that one.
For each seed the folders are in DIR/SEED/{python,rust}, what to do with them is in DIR/SEED/ops,
and what the original did in DIR/SEED/python.txt.
"""
import codecs
import glob
import hashlib
import html
import os
import random
import re
import shutil
import stat
import subprocess
import sys

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("GtkSource", "4")
from gi.repository import Gio, GLib, Gtk, GtkSource  # noqa: E402

reference, top, first_seed, count = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
sys.path.insert(0, reference)
Gio.resources_register(Gio.resource_load("/usr/share/meld/org.gnome.Meld.gresource"))
Gtk.IconTheme.get_default().add_resource_path("/org/gnome/meld/icons")
GtkSource.StyleSchemeManager.get_default().append_search_path("/usr/share/meld/styles")

import meld.conf  # noqa: E402

meld.conf.ngettext = lambda one, many, n: one if n == 1 else many

from meld import settings  # noqa: E402

settings.create_settings()

import meld.meldapp  # noqa: E402, F401
from meld import misc, tree, vcview  # noqa: E402
from meld.vc import _vc, bzr, cvs, darcs, git  # noqa: E402
from meld.vcview import VcView  # noqa: E402


def check_place(folder):
    """The commands must never run in a repository that has nothing to do with this test."""
    while True:
        for name in (".git", ".hg", ".bzr", ".svn", "CVS", "_darcs"):
            assert not os.path.lexists(os.path.join(folder, name)), f"{name} in {folder}"
        if folder == os.path.dirname(folder):
            return
        folder = os.path.dirname(folder)


def correct_original():
    """Correct the bugs that have been corrected on purpose in the new version."""
    # Files are searched for by the start of the name: "ab" in the folder "a".
    def find(self, name):
        row = self.model.get_iter_first()
        while row:
            path = self.model.get_file_path(row)
            if path == name:
                return row
            if path and name.startswith(path.rstrip("/") + "/"):
                child = self.model.iter_children(row)
                row = child or None
                exact = child
                while exact and self.model.get_file_path(exact) != name:
                    exact = self.model.iter_next(exact)
                if exact:
                    return exact
            else:
                row = self.model.iter_next(row)
        return None

    VcView.find_iter_by_name = find
    # Nothing is updated if commands run in a folder above the one that is shown.  A complete
    # update terminates commands that are still running.
    refresh_partial, refresh = VcView.refresh_partial, VcView.refresh

    def refresh_shown(self, where):
        if self.get_action_state("vc-flatten") or not os.path.isdir(self.location):
            self.scheduler.add_task(lambda: GLib.idle_add(refresh, self) and None)
            return
        if where and self.location.startswith(where.rstrip("/") + "/"):
            where = self.location
        refresh_partial(self, where)

    VcView.refresh_partial = refresh_shown
    # The row of the folder that is updated loses its state and the unpushed commits.
    search = VcView._search_recursively_iter

    def search_and_update(self, path, replace=False):
        yield from search(self, path, replace)
        row = self.model.get_iter(path)
        if replace and self.model.iter_parent(row):
            self._update_item_state(row, self.vc.get_entry(self.model.get_file_path(row)))
        elif replace:
            try:
                summary = self.vc.get_commits_to_push_summary()
            except NotImplementedError:
                return
            self.model.set_value(row, vcview.COL_OPTIONS, summary)

    VcView._search_recursively_iter = search_and_update
    # Some actions are enabled although the system does not have them.
    changed = VcView.on_treeview_selection_changed

    def selection_changed(self, selection=None):
        changed(self, selection)
        for name in ("add", "unstage", "commit", "push", "remove", "resolve", "revert", "update"):
            if not hasattr(self.vc, name):
                self.set_action_enabled(f"vc-{name}", False)

    VcView.on_treeview_selection_changed = selection_changed
    # When a folder is expanded again, those in it stay collapsed.  The folder comparison of the
    # original restores them, and the new version does so in both views.
    activated = VcView.on_row_activated

    def activate(self, treeview, path, column):
        kept = self.__dict__.setdefault("kept", [])
        if treeview.row_expanded(path):
            model = treeview.get_model()
            treeview.map_expanded_rows(lambda _, p: p.is_descendant(path) and kept.append(
                Gtk.TreeRowReference.new(model, p)))
            # Not itself, if the folder above it is collapsed and expanded later
            kept[:] = [row for row in kept if row.valid() and row.get_path() != path]
        activated(self, treeview, path, column)

    def restore(self, treeview, _, path):
        for row in self.__dict__.get("kept", []):
            inner = row.get_path()
            if inner and inner.get_depth() == path.get_depth() + 1 and inner.is_descendant(path):
                treeview.expand_row(inner, False)

    VcView.on_row_activated, VcView.restore = activate, restore
    # Errors are only written to the log.
    run_diff = VcView.run_diff

    def run_diff_or_tell(self, path):
        try:
            # None for a row with a message
            if path:
                run_diff(self, path)
        except Exception as err:
            self.consolestream.error(f"{err}".rstrip() + "\n")
            self.console_vbox.show()

    VcView.run_diff = run_diff_or_tell
    command_iter = VcView._command_iter

    def checked_command(self, command, files, refresh, working_dir):
        assert working_dir.startswith(top + "/"), working_dir
        return command_iter(self, command, files, refresh, working_dir)

    VcView._command_iter = checked_command
    # CVS 1.11 has no command "ls", with which the original tests the repository.
    cvs.Vc.valid_repo = classmethod(lambda cls, path: True)
    # A list of numbers is compared with one of strings, and the test of the repository uses an
    # option that newer versions of Darcs do not have.
    darcs.Vc.is_installed = darcs.Vc.valid_repo = classmethod(lambda cls, *args: True)
    # Unversioned files in Bazaar are shown as normal ones.
    bzr.Vc.state_2_map[" "] = tree.STATE_IGNORED
    # The "@" that marks symbolic links in Bazaar is taken for a part of their names.
    update_bzr = bzr.Vc._update_tree_state_cache

    def update_and_strip(self, path):
        update_bzr(self, path)
        for name in [name for name in self._tree_cache if name.endswith("@")]:
            if not os.path.islink(name[:-1]) and os.path.lexists(name):
                continue
            for cache in self._tree_cache, self._tree_meta_cache:
                if name in cache:
                    cache[name[:-1]] = cache.pop(name)
            folder, base = os.path.split(name)
            if base in self._tree_missing_cache[folder]:
                self._tree_missing_cache[folder].remove(base)
                self._tree_missing_cache[folder].add(base[:-1])

    bzr.Vc._update_tree_state_cache = update_and_strip
    # Adding and committing with Bazaar fails, because the command has a list in the list.
    runner = VcView.runner
    VcView.runner = lambda self, command, *args, **kwargs: runner(
        self, sum((c if isinstance(c, list) else [c] for c in command), []), *args, **kwargs)
    # States are only ever added when a part of the tree is updated.
    refresh_state = _vc.Vc.refresh_vc_state

    def forget_and_refresh(self, path=None):
        def is_below(name):
            return path and (name + "/").startswith(path.rstrip("/") + "/")

        for cache in self._tree_cache, self._tree_meta_cache:
            for name in [name for name in cache if is_below(name)]:
                del cache[name]
        for folder, names in self._tree_missing_cache.items():
            names -= {name for name in names if is_below(os.path.join(folder, name))}
        # Refreshing a folder in CVS looks for files of the same names in the location.
        is_cvs = path and isinstance(self, cvs.Vc)
        refresh_state(self, None if is_cvs and os.path.isdir(path) else path)

    _vc.Vc.refresh_vc_state = forget_and_refresh
    # Darcs does not remember deleted files.  Names are relative to the root, but taken as
    # relative to the location.
    update_darcs = darcs.Vc._update_tree_state_cache

    def update_and_remember(self, path):
        location, self.location = self.location, self.root
        try:
            update_darcs(self, path)
        finally:
            self.location = location
        for name, state in self._tree_cache.items():
            if not os.path.lexists(name):
                self._add_missing_cache_entry(name, state)

    darcs.Vc._update_tree_state_cache = update_and_remember
    # Names of files to commit are relative to the root, but taken as relative to the location.
    # Some are quoted.
    get_files = git.Vc.get_files_to_commit

    def unquote(name):
        if not name.startswith('"'):
            return name
        return codecs.escape_decode(name[1:-1].encode("latin1"))[0].decode()

    def get_files_in_root(self, paths):
        location, self.location = self.location, self.root
        try:
            return sorted({unquote(name) for name in get_files(self, paths)})
        finally:
            self.location = location

    git.Vc.get_files_to_commit = get_files_in_root
    # A single file that is not in the repository is shown as a normal one.
    update_git = git.Vc._update_tree_state_cache

    def update_and_check(self, path):
        update_git(self, path)
        if os.path.isfile(path) and self._tree_cache.get(path) == tree.STATE_NORMAL:
            for state, args in [(tree.STATE_IGNORED, ["--ignored", "--directory"]),
                                (tree.STATE_NONE, [])]:
                names = self.run("ls-files", "--others", *args, "--exclude-standard",
                                 path).stdout.read().splitlines()
                # As in a scan of everything: only the folder is ignored, not what is in it.
                if path in [os.path.join(self.location, unquote(name)) for name in names]:
                    self._tree_cache[path] = state

    git.Vc._update_tree_state_cache = update_and_check
    # The files that Subversion makes for a conflict are used in no defined order.
    find_files = glob.glob
    glob.glob = lambda pattern: sorted(find_files(pattern))
    # A name that starts with "-" is taken for an option.
    call = _vc.call_temp_output
    _vc.call_temp_output = lambda cmd, *args, **kwargs: call(
        cmd[:-1] + ["./" + cmd[-1] if cmd[-1].startswith("-") else cmd[-1]], *args, **kwargs)
    # There is no application here.
    misc.get_modal_parent = lambda parent=None: None


NAMES = ["a", "ab", "b c", "d&e.txt", "f<g>", "h.o", "\u00e9", "z'q", "-x", "[i]*", "src", "srcs",
         "lib", "w\"x", "README"]
METADATA = {".git", ".hg", ".bzr", ".svn", "CVS", "_darcs"}
CONTENTS = ["", "1\n", "1\n2\n3\n", "a\nb\nc\nd\ne\nf\ng\n", "x", "\u00e9\r\n"]
MESSAGES = ["Short", "ab", "", "  \n", "First line\n\nA paragraph that is much too long for one "
            "line, so that it has to be broken somewhere, e.g. at a hyph-en.\nMore\n\n- a\n- b",
            "\u00e9 \U0001f389 \\n\ttab", "First line", "x = y: [z]"]


class Maker:
    """Makes a repository; does the same for each side, as it gets the same random numbers."""

    def __init__(self, rng, side):
        self.rng, self.side, self.work = rng, side, f"{side}/work"
        os.makedirs(self.work)

    def sh(self, *command, cwd=None, check=True):
        done = subprocess.run(command, cwd=cwd or self.work, stdin=subprocess.DEVNULL,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        if check and done.returncode:
            raise Exception(command, done.stdout)

    def write(self, name, content, append=False):
        path = f"{self.work}/{name}"
        if os.path.isdir(path):
            return
        try:
            os.makedirs(os.path.dirname(path), exist_ok=True)
        except OSError:  # a file or link in place of a folder
            return
        if not append and os.path.lexists(path):
            os.remove(path)
        with open(path, "a" if append else "w", newline="") as f:
            f.write(content)

    def fill(self, folder="", depth=0):
        rng = self.rng
        for name in rng.sample(NAMES, rng.randint(1, 6 - depth)):
            kind = rng.choices(["file", "folder", "link"], [6, 4 if depth < 2 else 0, 1])[0]
            path = f"{folder}{name}"
            if os.path.lexists(f"{self.work}/{path}"):
                continue
            if kind == "file":
                self.write(path, rng.choice(CONTENTS))
            elif kind == "link":
                os.symlink(rng.choice(NAMES), f"{self.work}/{path}")
            else:
                os.mkdir(f"{self.work}/{path}")
                self.fill(path + "/", depth + 1)

    def files(self, folders=False):
        found = []
        for root, dirs, files in os.walk(self.work):
            dirs[:] = sorted(d for d in dirs if d[0] not in "._" and d not in ("CVS", "sub"))
            found += [os.path.relpath(os.path.join(root, f), self.work)
                      for f in (dirs if folders else files)]
        return sorted(f for f in found if not f.startswith((".git", ".hg", ".bzr", ".svn")))

    def some(self, chance, folders=False):
        files = self.files(folders)
        return self.rng.sample(files, min(len(files), int(len(files) * chance + self.rng.random())))

    def change(self):
        """Change files without the version control system."""
        rng = self.rng
        for name in self.some(0.25):
            if not os.path.islink(f"{self.work}/{name}"):
                self.write(name, "changed\n", append=rng.random() < 0.7)
        for name in self.some(0.08):
            os.remove(f"{self.work}/{name}")
        for name in self.some(0.05):
            os.chmod(f"{self.work}/{name}", 0o755) if os.path.isfile(f"{self.work}/{name}") else 0
        folders = [""] + [f + "/" for f in self.files(folders=True)]
        for _ in range(rng.randint(0, 4)):
            self.write(rng.choice(folders) + rng.choice(["new", "new&", "x.o", "ig/x", "n/m/o"]), "n\n")
        if rng.random() < 0.15 and len(folders) > 1:
            shutil.rmtree(f"{self.work}/{rng.choice(folders[1:])}", ignore_errors=True)

    def conflicting_files(self):
        """Files that both sides change."""
        return [f"conflict{i}" for i in range(self.rng.randint(1, 3))]


class Git(Maker):
    status = ("git --no-optional-locks status --porcelain=v2 -b --ignored; "
              "git log --all --format='%h %an %s|%b'; git stash list")

    def make(self):
        rng = self.rng
        if rng.random() < 0.05:
            self.fill()
            return
        self.sh("git", "init", "-q", "-b", "main")
        self.configure(self.work)
        if rng.random() < 0.05:
            self.fill()
            return
        self.write(".gitignore", "*.o\nig/\n")
        self.fill()
        for name in self.conflicting_files():
            self.write(name, "1\n2\n3\n4\n5\n6\n7\n8\n9\n")
            self.write("src/deep/" + name, "1\n2\n3\n")
        if rng.random() < 0.3:
            sub = f"{self.side}/sub"
            self.sh("git", "init", "-q", "-b", "main", sub)
            self.configure(sub)
            with open(f"{sub}/file", "w") as f:
                f.write("sub\n")
            self.sh("git", "add", ".", cwd=sub)
            self.sh("git", "commit", "-qm", "sub", cwd=sub)
            self.sh("git", "-c", "protocol.file.allow=always", "submodule", "-q", "add", "../sub")
            self.configure(f"{self.work}/sub")
        self.sh("git", "add", "-A")
        self.sh("git", "commit", "-qm", "first")
        if rng.random() < 0.5:
            self.sh("git", "clone", "-q", "--bare", self.work, f"{self.side}/origin")
            self.sh("git", "remote", "add", "origin", "../origin")
            self.sh("git", "fetch", "-q")
            self.sh("git", "branch", "-qu", "origin/main")
            if rng.random() < 0.3:
                self.commit_other("upstream")
                self.sh("git", "push", "-q")
                self.sh("git", "reset", "-q", "--hard", "HEAD~")
        if rng.random() < 0.5:
            self.sh("git", "checkout", "-qb", "other")
            self.commit_other("other")
            self.sh("git", "checkout", "-q", "main")
            self.commit_other("ours")
            how = rng.choice([["merge"], ["merge"], ["cherry-pick"], ["rebase"]])
            self.sh("git", *how, "other", check=False)
        for name in self.some(0.1):
            self.sh("git", "mv", "--", name, name + rng.choice([" moved", ".o", "2"]), check=False)
        for name in self.some(0.06):
            self.sh("git", "rm", "-q", "--", name, check=False)
        self.change()
        if rng.random() < 0.6:
            for name in self.some(0.4):
                self.sh("git", "--literal-pathspecs", "add", "--", name, check=False)
            self.change()
        if rng.random() < 0.1:
            self.sh("hg", "init")

    def configure(self, folder):
        for key, value in [("user.name", "Test"), ("user.email", "test@example.org"),
                           ("pull.rebase", self.rng.choice(["true", "false"])),
                           ("gc.auto", "0"), ("maintenance.auto", "false")]:
            self.sh("git", "config", key, value, cwd=folder)

    def commit_other(self, text):
        for name in self.files():
            if "conflict" in name and self.rng.random() < 0.8:
                if self.rng.random() < 0.15:
                    os.remove(f"{self.work}/{name}")
                else:
                    self.write(name, f"1\n2\n3\n4 {text}\n5\n6\n7\n8\n9\n")
        self.write(f"file-{text}", text)
        self.sh("git", "add", "-A")
        self.sh("git", "commit", "-qm", text)


class Mercurial(Maker):
    status = "hg status -A; hg log -T '{rev} {desc}\\n'; hg resolve -l"

    def make(self):
        self.sh("hg", "init")
        self.write(".hg/hgrc", "[ui]\nusername = Test <test@example.org>\nmerge = internal:merge\n")
        self.write(".hgignore", "syntax: glob\n*.o\nig/\n")
        self.fill()
        self.write("conflict0", "1\n2\n3\n")
        self.sh("hg", "-q", "commit", "-Am", "first")
        if self.rng.random() < 0.4:
            self.write("conflict0", "1\nother\n3\n")
            self.sh("hg", "commit", "-m", "other")
            self.sh("hg", "update", "-q", "0")
            self.write("conflict0", "1\nours\n3\n")
            self.sh("hg", "-q", "commit", "-m", "ours")
            self.sh("hg", "merge", check=False)
        for name in self.some(0.1):
            self.sh("hg", "rm", "--", f"path:{name}", check=False)
        self.change()
        for name in self.some(0.1):
            self.sh("hg", "add", "--", f"path:{name}", check=False)


class Bazaar(Maker):
    status = "bzr status -S; bzr revno; bzr conflicts"

    def make(self):
        self.sh("bzr", "init", "-q")
        self.sh("bzr", "whoami", "--branch", "Test <test@example.org>")
        self.write(".bzrignore", "*.o\n./ig\n")
        self.fill()
        self.write("conflict0", "1\n2\n3\n")
        self.sh("bzr", "add", "-q")
        self.sh("bzr", "commit", "-qm", "first")
        if self.rng.random() < 0.6:
            other = f"{self.side}/other"
            self.sh("bzr", "branch", "-q", ".", other)
            self.sh("bzr", "whoami", "--branch", "Test <test@example.org>", cwd=other)
            with open(f"{other}/conflict0", "w") as f:
                f.write("1\nother\n3\n")
            self.sh("bzr", "commit", "-qm", "other", cwd=other)
            self.write("conflict0", "1\nours\n3\n")
            self.sh("bzr", "commit", "-qm", "ours")
            self.sh("bzr", "merge", "-q", "../other", check=False)
        for name in self.some(0.1):
            self.sh("bzr", "rm", "-q", "--", name, check=False)
        self.change()
        for name in self.some(0.1):
            self.sh("bzr", "add", "-q", "--", name, check=False)


class Subversion(Maker):
    status = "svn status --no-ignore; svn info --show-item revision"

    def make(self):
        url = f"file://{self.side}/repo"
        self.sh("svnadmin", "create", f"{self.side}/repo")
        self.sh("svn", "-q", "checkout", url, ".")
        self.fill()
        self.write("conflict0", "1\n2\n3\n")
        self.sh("svn", "-q", "add", "--force", ".")
        self.sh("svn", "-q", "commit", "-m", "first")
        self.sh("svn", "-q", "update")
        if self.rng.random() < 0.6:
            other = f"{self.side}/other"
            self.sh("svn", "-q", "checkout", url, other)
            with open(f"{other}/conflict0", "w") as f:
                f.write("1\nother\n3\n")
            self.sh("svn", "-q", "commit", "-m", "other", cwd=other)
            self.write("conflict0", "1\nours\n3\n")
            if self.rng.random() < 0.7:
                self.sh("svn", "-q", "--non-interactive", "update")
        for name in self.some(0.1):
            self.sh("svn", "-q", "rm", "--", f"{name}@", check=False)
        self.change()
        for name in self.some(0.1):
            self.sh("svn", "-q", "add", "--", f"{name}@", check=False)


class Cvs(Maker):
    status = "cvs -q status 2>/dev/null | grep Status"

    def make(self):
        root = f"{self.side}/root"
        self.sh("cvs", "-d", root, "init")
        os.mkdir(f"{self.side}/import")
        for name in ["same", "modified", "removed", "dir/same", "dir/modified", "dir/deep/x"]:
            path = f"{self.side}/import/{name}"
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w") as f:
                f.write(f"{name}\n")
        self.sh("cvs", "-Q", "-d", root, "import", "-m", "import", "work", "vendor", "release",
                cwd=f"{self.side}/import")
        self.sh("cvs", "-Q", "-d", root, "checkout", "work", cwd=self.side)
        self.write("modified", "1\n", append=True)
        self.write("dir/modified", "1\n", append=True)
        self.write("new", "n\n")
        self.sh("cvs", "-Q", "add", "new")
        self.write("unknown", "u\n")
        os.remove(f"{self.work}/removed")
        self.sh("cvs", "-Q", "remove", "removed")
        for name in ["modified", "dir/modified"]:
            os.utime(f"{self.work}/{name}", (978300000, 978300000))


class Darcs(Maker):
    status = "darcs whatsnew -s -l"

    def make(self):
        self.sh("darcs", "init", "-q")
        self.write("_darcs/prefs/author", "Test <test@example.org>\n")
        for name in ["same", "modified", "removed", "dir/same", "dir/modified", "s p"]:
            self.write(name, f"{name}\n")
        self.sh("darcs", "add", "-q", "-r", ".")
        self.sh("darcs", "record", "-q", "-a", "-m", "first")
        self.write("modified", "1\n", append=True)
        self.write("dir/modified", "1\n", append=True)
        self.write("new", "n\n")
        self.sh("darcs", "add", "-q", "new")
        self.write("unknown", "u\n")
        self.sh("darcs", "remove", "-q", "removed")


def random_ops(rng, maker):
    ops = []

    def boolean(chance):
        return "true" if rng.random() < chance else "false"

    filters = [f for f, chance in [("flatten", 0.4), ("modified", 0.9), ("normal", 0.4),
                                   ("unknown", 0.5), ("ignored", 0.3)] if rng.random() < chance]
    ops += [f"set vc-status-filters @as {filters}",
            f"set vc-left-is-local {boolean(0.5)}",
            "set vc-merge-file-order "
            f"'{rng.choice(['local-merge-remote', 'remote-merge-local'])}'",
            f"set vc-show-commit-margin {boolean(0.7)}",
            f"set vc-commit-margin {rng.choice([20, 40, 72])}",
            f"set vc-break-commit-message {boolean(0.6)}",
            f"set vc-console-visible {boolean(0.3)}"]
    places = [""] * 6 + ["/" + f for f in maker.files(folders=True) + maker.files()[:1]]
    ops.append(f"open {rng.choice(places)}")
    simple = isinstance(maker, Git)
    for _ in range(rng.randint(5, 10) if simple else rng.randint(4, 6)):
        rows = " ".join(str(rng.randint(0, 25)) for _ in range(rng.choice([1, 1, 1, 2, 3])))
        ops.append(f"select {rows}")
        action = rng.choices(
            ["vc-add", "vc-unstage", "vc-commit", "vc-delete-locally", "vc-push", "vc-remove",
             "vc-resolve", "vc-revert", "vc-update", "compare", "next-change", "previous-change",
             "refresh", "toggle", "touch", "auto", "activate", "labels", "resolve", "system",
             "open"],
            [5, 3, 5, 3, 1, 3, 3, 4, 1.5, 4, 2, 2, 1, 7, 3, 1, 5, 0.5, 3, 1, 0.5])[0]
        if action == "toggle":
            name = rng.choice(["vc-flatten", "vc-status-modified", "vc-status-normal",
                               "vc-status-unknown", "vc-status-ignored", "vc-console-visible"])
            ops.append(f"action {name}")
        elif action == "open":
            ops.append(f"location {rng.choice(places)}")
        elif action in ("touch", "auto", "activate", "labels", "resolve", "system"):
            ops.append(action)
        else:
            ops.append(f"action {action}")
    return ops


def walk(widget, kind):
    """The visible widgets of a type, not looking into them."""
    found = []

    def visit(w):
        if not w.get_visible():
            return
        if isinstance(w, kind):
            found.append(w)
        elif isinstance(w, Gtk.Container):
            w.forall(visit)

    visit(widget)
    return found


class Side:
    def __init__(self, folder, status, log):
        self.folder, self.status, self.log = folder, status, log
        self.window = Gtk.Window()
        self.window.set_default_size(900, 600)
        self.dialogs = 0
        self.conflict = None
        self.answering = GLib.timeout_add(10, self.answer)

    def print(self, *args):
        text = " ".join(map(str, args)).replace(self.folder, "$TOP").replace("\n", "\\n")
        self.log.write(text.encode(errors="backslashreplace").decode() + "\n")

    def answer(self):
        """Answer a dialog, alternately in different ways."""
        for window in Gtk.Window.list_toplevels():
            if not (isinstance(window, Gtk.Dialog) and window.get_visible()):
                continue
            self.dialogs += 1
            if isinstance(window, Gtk.MessageDialog):
                # The new version leaves out "g-io-error-quark: ... (1)".
                text = re.sub(r"^[\w-]+-quark: (.*) \(\d+\)$", r"\1", window.props.secondary_text,
                              flags=re.DOTALL)
                self.print("dialog", html.unescape(window.props.text), "|", html.unescape(text))
            else:
                for label in walk(window, Gtk.Label):
                    if label.get_text().startswith("(in "):
                        self.print("files", label.get_text())
                box, = walk(window, Gtk.ComboBox)
                self.print("history", [row[1] for row in box.get_model()])
                view, = walk(window, Gtk.TextView)
                buf = view.get_buffer()
                self.print("prefill", buf.props.text, buf.props.cursor_position)
                self.print("view", view.props.show_right_margin, view.props.right_margin_position,
                           view.get_pango_context().get_font_description().to_string(),
                           view.is_focus())
                if self.dialogs % 5 == 4 and len(box.get_model()):
                    box.set_active(self.dialogs % len(box.get_model()))
                elif not buf.props.text or self.dialogs % 2:
                    buf.props.text = MESSAGES[self.dialogs % len(MESSAGES)]
                self.print("message", buf.props.text)
            window.response(Gtk.ResponseType.CANCEL if self.dialogs % 5 == 2
                            else Gtk.ResponseType.OK)
            break
        return True

    def describe(self, path):
        """The name of a file of the user; of a temporary one the contents."""
        if path is None or path.startswith(self.folder):
            return path
        with open(path, "rb") as f:
            data = f.read()
        mode = stat.S_IMODE(os.stat(path).st_mode)
        return f"{hashlib.sha1(data).hexdigest()} {len(data)} {oct(mode)}"

    def on_create_diff(self, _, files, options):
        self.print("create-diff", *[self.describe(f.get_path()) for f in files])
        output, meta = options.get("merge_output"), options.get("meta")
        self.print("options", options.get("auto_merge", False), output and output.get_path())
        if meta:
            self.print("meta", meta["prompt_resolve"], meta["tablabel"], *meta["labels"])
            if meta["prompt_resolve"]:
                self.conflict = output.get_path()

    def open(self, place=""):
        self.doc = doc = VcView()
        self.window.add(doc)
        self.window.show()
        doc.connect("create-diff", self.on_create_diff)
        doc.treeview.connect("row-expanded", doc.restore)
        doc.connect("label-changed", lambda _, *args: self.print("tab", *args))
        doc.set_location(f"{self.folder}/work{place}")

    def run(self):
        """Do all that there is to do."""
        while True:
            while Gtk.events_pending():
                Gtk.main_iteration()
            if not self.doc.scheduler.tasks_pending():
                return
            self.doc.scheduler.iteration()

    def visible_rows(self):
        rows = []
        model, view = self.doc.model, self.doc.treeview

        def visit(it):
            while it:
                rows.append(model.get_path(it))
                if view.row_expanded(rows[-1]):
                    visit(model.iter_children(it))
                it = model.iter_next(it)

        visit(model.get_iter_first())
        return rows

    def do(self, op, *args):
        doc, view = self.doc, self.doc.treeview
        if op == "select":
            rows = self.visible_rows()
            view.grab_focus()
            view.get_selection().unselect_all()
            chosen = [rows[int(i) % len(rows)] for i in args]
            view.set_cursor(chosen[0])
            for path in chosen:
                view.get_selection().select_path(path)
        elif op == "action":
            doc.view_action_group.activate_action(args[0])
        elif op == "location":
            doc.set_location(f"{self.folder}/work{' '.join(args)}")
        elif op == "touch":
            for path in doc._get_selected_files():
                # With one system active, the data of another looks like ordinary files.
                if METADATA.intersection(path.split("/")):
                    continue
                if os.path.isfile(path) and not os.path.islink(path):
                    with open(path, "a") as f:
                        f.write("touched\n")
                    doc.on_file_changed(path)
        elif op == "auto":
            doc.scheduler.add_task(doc.auto_compare)
        elif op == "activate":
            path, _ = view.get_cursor()
            if path:
                view.row_activated(path, view.get_column(0))
        elif op == "labels":
            doc.set_labels(["first", "second"])
        elif op == "resolve":
            if self.conflict:
                self.print("can resolve", bool(doc.has_command("resolve")))
                if doc.has_command("resolve"):
                    doc.command("resolve", [self.conflict], sync=True)
        elif op == "system":
            box = doc.combobox_vcs
            usable = [i for i, row in enumerate(box.get_model()) if row[2]]
            box.set_active(usable[(usable.index(box.get_active()) + 1) % len(usable)])

    def dump(self):
        doc = self.doc
        group = doc.view_action_group
        for name in sorted(group.list_actions()):
            state = group.get_action_state(name)
            self.print("action", name, int(group.get_action_enabled(name)),
                       "" if state is None else state.print_(False))
        path, _ = doc.treeview.get_cursor()
        model, selected = doc.treeview.get_selection().get_selected_rows()
        expanded = []
        doc.treeview.map_expanded_rows(lambda _, path: expanded.append(path.to_string()))
        self.print("cursor", path, "selected", *selected, "expanded", *expanded)
        self.print("comparison", *[f.get_path() for f in doc.get_comparison()[1]])
        self.print("filters", *settings.settings.get_strv("vc-status-filters"))
        self.print("name", doc.filelabel.props.gfile.get_path(), doc.filelabel.props.custom_label)
        box = doc.combobox_vcs
        self.print("systems", box.get_active(), box.get_tooltip_text(),
                   *[f"{row[0]}={row[2]}" for row in box.get_model()])

        def show(it):
            while it:
                cells = []
                for column in doc.treeview.get_columns():
                    column.cell_set_cell_data(model, it, False, False)
                    for cell in column.get_cells():
                        if hasattr(cell.props, "icon_name"):
                            tint = cell.props.icon_tint
                            cells += [cell.props.icon_name, cell.props.emblem_name or "",
                                      tint and tint.to_string()]
                        elif column is doc.name_column:
                            # The name is escaped twice in the original.
                            colour = cell.props.foreground_set and cell.props.foreground_rgba
                            cells += [colour.to_string() if colour else None,
                                      int(cell.props.style), cell.props.weight,
                                      int(cell.props.strikethrough), html.unescape(cell.props.text)]
                        elif column in (doc.location_column, doc.extra_column):
                            # Not shown in the original if a name has an "&"
                            number = (vcview.COL_LOCATION if column is doc.location_column
                                      else vcview.COL_OPTIONS)
                            cells.append(model.get_value(it, number) or "")
                        else:
                            cells.append(cell.props.text or "")
                self.print("row", model.get_path(it), model.value_path(it, 0),
                           model.get_state(it, 0), "|".join(map(str, cells)))
                show(model.iter_children(it))
                it = model.iter_next(it)

        show(model.get_iter_first())
        self.print("console", doc.console_vbox.get_visible())
        buf = doc.consoleview.get_buffer()
        start = buf.get_start_iter()
        while not start.is_end():
            end = start.copy()
            end.forward_to_tag_toggle(None)
            names = [t.props.name for t in start.get_tags()]
            self.print("text", *names, buf.get_text(start, end, True))
            start = end
        buf.delete(*buf.get_bounds())
        history = os.path.join(GLib.get_user_config_dir(), "meld", "history.ini")
        if os.path.exists(history):
            with open(history) as f:
                self.print("history file", f.read())
        shown = subprocess.run(["sh", "-c", self.status], cwd=f"{self.folder}/work", text=True,
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.print("status", shown.stdout)


FILES = (r"; find . \( -name .git -o -name .hg -o -name .bzr -o -name .svn -o -name CVS -o "
         r"-name _darcs -o -name '*~' -o -name '.#*' \) -prune -o -printf '%p %y %m %l\n' | sort; "
         r"find . \( -name .git -o -name .hg -o -name .bzr -o -name .svn -o -name CVS -o "
         r"-name _darcs -o -name '*~' -o -name '.#*' \) -prune -o -type f -exec cksum {} + | sort")
OTHERS = [Mercurial, Bazaar, Subversion, Cvs, Darcs]


def main():
    check_place(os.path.realpath(top))
    correct_original()
    history = os.path.join(GLib.get_user_config_dir(), "meld", "history.ini")
    for seed in range(first_seed, first_seed + count):
        folder = f"{top}/{seed}"
        # Every third one is not Git.
        kind = OTHERS[seed // 3 % len(OTHERS)] if seed % 3 == 0 else Git
        for side in ("rust", "python"):
            maker = kind(random.Random(seed), f"{folder}/{side}")
            maker.make()
        ops = random_ops(random.Random(seed + 1000000), maker)
        status = kind.status + FILES
        with open(f"{folder}/ops", "w") as f:
            f.write("\n".join([status] + ops) + "\n")
        if os.path.exists(history):
            os.remove(history)
        with open(f"{folder}/python.txt", "w") as log:
            side = Side(f"{folder}/python", status, log)
            for op in ops:
                side.print("==", op)
                words = op.split(" ")
                if words[0] == "set":
                    value = GLib.Variant.parse(None, " ".join(words[2:]), None, None)
                    settings.settings.set_value(words[1], value)
                    continue
                if words[0] == "open":
                    side.open(op[5:])
                else:
                    side.do(*words)
                side.run()
                side.dump()
            side.doc.on_delete_event()
            side.window.destroy()
            GLib.source_remove(side.answering)


main()
vcview.cleanup_temp()
os._exit(0)
