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

"""The original's side of dirdiff.rs.  Makes random folders, twice, and works on the first copy.

usage: dirdiff.py REFERENCE DIR FIRST_SEED COUNT

For each seed the folders are in DIR/SEED/{python,rust}, what to do with them is in DIR/SEED/ops,
and what the original did in DIR/SEED/python.txt.
"""
import html
import os
import random
import re
import shutil
import stat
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

from meld import settings  # noqa: E402

settings.create_settings()

import meld.meldapp  # noqa: E402, F401
from meld import dirdiff, misc, tree  # noqa: E402
from meld.dirdiff import DirDiff  # noqa: E402
from meld.ui.msgarea import MsgAreaController  # noqa: E402


def correct_original():
    """Correct the bugs that have been corrected on purpose in the new version."""
    # Texts of errors are not escaped, so that some are not shown.
    add_error = tree.DiffTreeStore.add_error
    tree.DiffTreeStore.add_error = lambda self, parent, msg, pane, defaults={}: add_error(
        self, parent, GLib.markup_escape_text(msg), pane, defaults)
    replace_folder = misc.modal_dialog
    misc.modal_dialog = lambda primary, secondary, *args, **kwargs: replace_folder(
        primary, secondary.replace("&amp;", "&").replace("&", "&amp;").replace("<", "&lt;")
        if primary.startswith("Replace") else secondary, *args, **kwargs)
    # Files that have been copied over others still count as different, because of the cache.
    files_same = dirdiff._files_same

    def without_cache(*args, **kwargs):
        dirdiff._cache.clear()
        return files_same(*args, **kwargs)

    dirdiff._files_same = without_cache
    # Rows without a file cannot be marked, but the attempt changes what is enabled.  Nothing
    # can be marked if the row that was marked has vanished.
    mark = DirDiff.action_mark

    def checked_mark(self, *args):
        if self.marked and not self.marked.row.valid():
            self.marked = None
        pane = self._get_focused_pane()
        paths = self._get_selected_paths(pane) if pane is not None else []
        if paths and self.model.value_path(self.model.get_iter(paths[0]), pane):
            mark(self, *args)

    DirDiff.action_mark = checked_mark
    # Comparing stops at the first row with a message in place of a file.
    run_diff = DirDiff.run_diff_from_iter
    DirDiff.run_diff_from_iter = lambda self, it: (
        None in self.model.value_paths(it) or run_diff(self, it))
    # The emblem of a file that is gone remains in the model, though it is hardly visible.
    update = DirDiff._update_item_state

    def update_all(self, it):
        different = update(self, it)
        for pane in range(self.model.ntree):
            if self.model.get_state(it, pane) == tree.STATE_NONEXIST:
                self.model.unsafe_set(it, pane, {
                    dirdiff.COL_EMBLEM: None, dirdiff.COL_TIME: dirdiff.MISSING_TIMESTAMP})
        return different

    DirDiff._update_item_state = update_all
    # Folders are not scanned again after an error, although files may have been copied.  Links
    # that are the same already are an error.  For a link, times and permissions are copied to
    # the file that the copy points to.
    copytree, symlink, copystat = misc.copytree, os.symlink, shutil.copystat

    def make_link(target, path):
        if not (os.path.islink(path) and os.readlink(path) == target):
            symlink(target, path)

    def copytree_and_go_on(src, dst):
        misc.copytree, os.symlink = copytree, make_link
        try:
            copytree(src, dst)
        except (OSError, shutil.Error) as err:
            escape = GLib.markup_escape_text
            misc.error_dialog("Error copying file", "Couldn’t copy {}\nto {}.\n\n{}".format(
                escape(src), escape(dst), escape(str(err))))
        misc.copytree, os.symlink = copytree_and_go_on, symlink

    misc.copytree = copytree_and_go_on
    shutil.copystat = lambda src, dst: os.path.islink(src) or copystat(src, dst)
    # The enabled actions and the changes to go to are not updated after copying and deleting.
    for name in ("file_created", "file_deleted", "action_mark", "on_file_changed"):
        def change(self, *args, method=getattr(DirDiff, name)):
            self.force_cursor_recalculate = True
            method(self, *args)
            self.force_cursor_recalculate = True
            self.update_action_sensitivity()

        setattr(DirDiff, name, change)
    # After copying several folders, only the last one gets a state again.  If the first one has
    # vanished from the tree meanwhile, nothing more can be copied or deleted.
    search = DirDiff._search_recursively_iter

    def search_and_update(self, path, *args):
        try:
            row = Gtk.TreeRowReference.new(self.model, path)
        except TypeError:
            self._scan_in_progress -= 1
            return
        yield from search(self, path, *args)
        if row.valid():
            self._update_item_state(self.model.get_iter(row.get_path()))

    DirDiff._search_recursively_iter = search_and_update
    # The names in messages are not escaped, so that some messages are not shown.
    # The title of one kind of errors is also used for the next panes.
    add_message = MsgAreaController.add_dismissable_msg

    def header(primary, secondary):
        found = [title for text, title in [
            ("Some files were in", "Files with invalid encodings found"),
            ("You are running a", "Files hidden by case insensitive comparison"),
            ("This comparison found", "Files had mismatched leading or trailing whitespace"),
        ] if text in secondary]
        return (found + [primary])[0] if len(found) < 2 else (
            "Multiple errors occurred while scanning this folder")

    MsgAreaController.add_dismissable_msg = lambda self, icon, primary, secondary, *args: (
        add_message(self, icon, header(primary, secondary),
                    GLib.markup_escape_text(secondary), *args))
    # Deleting stops at the first row with a message in place of a file.
    trash = dirdiff.trash_or_confirm

    class PatchedFile:
        @staticmethod
        def new_for_path(path):
            return path and Gio.File.new_for_path(path)

    class PatchedGio:
        File = PatchedFile

        def __getattr__(self, name):
            return getattr(Gio, name)

    dirdiff.Gio = PatchedGio()
    dirdiff.trash_or_confirm = lambda file: file and trash(file)
    # There is no application here.
    misc.get_modal_parent = lambda parent=None: None


START = 1_600_000_000
NAMES = ["a", "b", "B", "c.txt", "C.txt", " c.txt", "d&e", "f<g>", "h.o", "\u00e9", "e\u0301",
         "\u00c9", "i~", "j\nk", "z.bak", "CVS"]
CONTENTS = [b"", b"x\n", b"y\n", b"x\r\n", b"x", b"x\n\ny\n", b"x\ny\n", b"\n\nx\ny", b"\0x",
            b"\0y", b"# 1\nx\n", b"# 2\nx\n", b"x" * 70000 + b"\r\ny", b"x" * 70000 + b"\ny",
            b"x" * 70000 + b"\ny\n\n"]


def make_folders(rng, sides, panes):
    """Make the same random folders below each of `sides`."""
    entries = []

    def fill(folders, depth):
        for name in rng.sample(NAMES, rng.randint(0, 6 if depth else 9)):
            kind = rng.choices(["file", "dir", "link", "fifo", "bad"], [10, 6 if depth < 3 else 0,
                                                                        2, 0.3, 0.4])[0]
            present = [f for f in folders if rng.random() < 0.8]
            content, when = rng.choice(CONTENTS), rng.choice([0, 1, 100])
            mode = rng.choice([0o644, 0o644, 0o644, 0o755, 0o600, 0])
            target = rng.choice(NAMES + ["nowhere", name, "."])
            for f in present:
                if rng.random() < 0.3:
                    content = rng.choice(CONTENTS)
                if rng.random() < 0.3:
                    when = rng.choice([0, 1, 1.5, 100])
                if rng.random() < 0.05:
                    kind = rng.choice(["file", "dir"])
                entries.append((kind, f"{f}/{name}", content, when, mode, target))
            if kind == "dir":
                fill([f"{f}/{name}" for f in present], depth + 1)

    fill(["one", "two", "three"][:panes], 0)
    for side in sides:
        for folder in ["one", "two", "three"][:panes]:
            os.makedirs(f"{side}/{folder}")
        folders = []
        for kind, name, content, when, mode, target in entries:
            path = f"{side}/{name}"
            if not os.path.isdir(os.path.dirname(path)) or os.path.lexists(path):
                continue
            if kind == "dir":
                os.mkdir(path)
                folders.append((path, when, mode))
            elif kind == "link":
                os.symlink(target, path)
                os.utime(path, (START, START + when), follow_symlinks=False)
            elif kind == "fifo":
                os.mkfifo(path)
                os.utime(path, (START, START + when))
            else:
                path = path.encode()
                if kind == "bad":
                    path += b"\xff"
                with open(path, "wb") as f:
                    f.write(content)
                os.chmod(path, mode)
                os.utime(path, (START, START + when))
        for path, when, mode in reversed(folders):
            os.utime(path, (START, START + when))
            if mode in (0, 0o600) and when == 1:
                os.chmod(path, 0)
        for folder in ["one", "two", "three"][:panes]:
            os.utime(f"{side}/{folder}", (START, START))


def random_ops(rng, panes):
    ops = []
    for name, chance in [("folder-ignore-symlinks", 0.2), ("folder-shallow-comparison", 0.2),
                         ("ignore-blank-lines", 0.3)]:
        ops.append(f"set {name} {'true' if rng.random() < chance else 'false'}")
    ops.append(f"set folder-filter-text {'true' if rng.random() < 0.7 else 'false'}")
    ops.append(f"set folder-time-resolution {rng.choice([-1, 100, 1000000000, 2000000000])}")
    states = [s for s in ["'normal'", "'modified'", "'new'"] if rng.random() < 0.8]
    ops.append(f"set folder-status-filters @as [{','.join(states)}]")
    ops.append("set text-filters [('x', %s, '#.*'), ('y', %s, 'y$')]" % tuple(
        rng.choice(["true", "false"]) for _ in range(2)))
    ops.append("open")
    toggles = ["folder-status-same", "folder-status-new", "folder-status-modified",
               "folder-ignore-case", "folder-normalize-encoding", "folder-custom-filter-0",
               "folder-custom-filter-1", "folder-custom-filter-3", "show-overview-map"]
    for _ in range(rng.randint(6, 14)):
        rows = " ".join(str(rng.randint(0, 40)) for _ in range(rng.choice([1, 1, 1, 2, 4])))
        ops.append(f"select {rng.randrange(panes)} {rows}")
        action = rng.choices(
            ["folder-copy-left", "folder-copy-right", "folder-delete", "folder-compare",
             "folder-mark", "folder-compare-marked", "folder-collapse", "folder-expand",
             "next-change", "previous-change", "next-pane", "previous-pane", "refresh",
             "swap-2-panes", "copy-file-paths", "toggle", "touch", "auto", "activate", "labels"],
            [6, 6, 4, 2, 2, 2, 2, 2, 3, 3, 1, 1, 1, 1, 1, 6, 3, 1, 1, 1])[0]
        if action == "toggle":
            ops.append(f"action {rng.choice(toggles)}")
        elif action in ("touch", "auto", "activate", "labels"):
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
    def __init__(self, folder, panes, log):
        self.folder, self.panes, self.log = folder, panes, log
        self.window = Gtk.Window()
        self.window.set_default_size(900, 600)
        self.dialogs = 0
        GLib.timeout_add(20, self.answer)

    def print(self, *args):
        text = " ".join(map(str, args)).replace(self.folder, "$TOP").replace("\n", "\\n")
        self.log.write(text.encode(errors="backslashreplace").decode() + "\n")

    def answer(self):
        """Answer a dialog, alternately in different ways."""
        for window in Gtk.Window.list_toplevels():
            if isinstance(window, Gtk.MessageDialog) and window.get_visible():
                self.dialogs += 1
                # The new version leaves out "g-io-error-quark: ... (1)".
                text = re.sub(r"^[\w-]+-quark: (.*) \(\d+\)$", r"\1", window.props.secondary_text,
                              flags=re.DOTALL)
                # The first of several folders that cannot be read
                text = re.sub("directory '.*'", "directory", text, flags=re.DOTALL)
                self.print("dialog", html.unescape(window.props.text), "|", html.unescape(text))
                window.response([Gtk.ResponseType.OK, Gtk.ResponseType.CANCEL,
                                 Gtk.ResponseType.OK][self.dialogs % 3])
                break
        return True

    def open(self):
        self.doc = doc = DirDiff(self.panes)
        self.window.add(doc)
        self.window.show()
        self.views = doc.treeview[:self.panes]
        doc.connect("create-diff", lambda _, files, options: self.print(
            "create-diff", *[f.get_path() if f else None for f in files]))
        doc.connect("label-changed", lambda _, *args: self.print("label", *args))
        names = ["one", "two", "three"][:self.panes]
        doc.folders = [Gio.File.new_for_path(f"{self.folder}/{n}") for n in names]
        doc.set_locations()

    def run(self):
        """Do all that there is to do."""
        last = None
        while True:
            while Gtk.events_pending():
                Gtk.main_iteration()
            if not self.doc.scheduler.tasks_pending():
                return
            status = self.doc.scheduler.iteration()
            if isinstance(status, str) and status != last:
                last = status
                self.print("status", status)

    def visible_rows(self, view):
        rows = []
        model = view.get_model()

        def visit(it):
            while it:
                rows.append(model.get_path(it))
                if view.row_expanded(rows[-1]):
                    visit(model.iter_children(it))
                it = model.iter_next(it)

        visit(model.get_iter_first())
        return rows

    def do(self, op, *args):
        doc = self.doc
        if op in ("select", "touch", "labels") and not doc.model.get_iter_first():
            return
        if op == "select":
            view = self.views[int(args[0])]
            rows = self.visible_rows(view)
            view.grab_focus()
            if doc.focus_pane != view:
                # Without a window manager there is no event.
                doc.on_treeview_focus_in_event(view, None)
            for v in self.views:
                v.get_selection().unselect_all()
            chosen = [rows[int(i) % len(rows)] for i in args[1:]]
            view.set_cursor(chosen[0])
            for path in chosen:
                view.get_selection().select_path(path)
        elif op == "action":
            doc.view_action_group.activate_action(args[0])
        elif op == "touch":
            paths = [p for p in doc._get_selected_paths(0)] or [Gtk.TreePath.new_first()]
            for path in doc.model.value_paths(doc.model.get_iter(paths[0])):
                if path and os.path.isfile(path) and not os.path.islink(path):
                    os.chmod(path, 0o644)
                    with open(path, "wb") as f:
                        f.write(b"changed\n")
                    os.utime(path, (START, START + 50))
                    doc.on_file_changed(path)
        elif op == "auto":
            doc.scheduler.add_task(doc.auto_compare)
        elif op == "activate":
            path, _ = self.views[0].get_cursor()
            if path:
                self.views[0].row_activated(path, self.views[0].get_column(0))
        elif op == "labels":
            doc.set_labels(["", "second", "third", "fourth"])

    def dump(self):
        doc = self.doc
        group = doc.view_action_group
        is_empty = not doc.model.get_iter_first()
        for name in sorted(group.list_actions()):
            if is_empty and name.endswith("-change"):
                # The original forgets this when it has removed the last row.
                doc.set_action_enabled(name, False)
            state = group.get_action_state(name)
            self.print("action", name, int(group.get_action_enabled(name)),
                       "" if state is None else state.print_(False))
        for i, view in enumerate(self.views):
            path, _ = view.get_cursor()
            model, selected = view.get_selection().get_selected_rows()
            expanded = []
            view.map_expanded_rows(lambda _, path: expanded.append(path.to_string()))
            # In GTK 4 these are only in the view with the focus.
            cursor = ["cursor", path, "selected", *selected] if view.is_focus() and not is_empty else []
            self.print("view", i, *cursor, "expanded", *expanded)
        self.print("comparison", [f and f.get_path() for f in doc.get_comparison()[1]])
        for bar in walk(doc, Gtk.InfoBar):
            for label in walk(bar.get_content_area(), Gtk.Label):
                self.print("message", label.get_text())
            for button in walk(bar.get_action_area(), Gtk.Button):
                self.print("button", button.get_label())

        def show(it):
            while it:
                path = model.get_path(it)
                for pane, view in enumerate(self.views):
                    cells = []
                    is_dir = False
                    for column in view.get_columns():
                        column.cell_set_cell_data(model, it, False, False)
                        for cell in column.get_cells():
                            if hasattr(cell.props, "icon_name"):
                                is_dir = cell.props.icon_name in (
                                    "folder", "symbolic-link-symbolic")
                                tint = cell.props.icon_tint
                                cells += [cell.props.icon_name, cell.props.emblem_name,
                                          tint and tint.to_string()]
                                continue
                            if column.get_title() == "Name":
                                colour = cell.props.foreground_rgba
                                if not cell.props.foreground_set:
                                    colour = None
                                cells += [colour and colour.to_string(), int(cell.props.style),
                                          cell.props.weight, int(cell.props.strikethrough)]
                            text = cell.props.text or ""
                            if column.get_title() != "Name" and not model.value_path(it, pane):
                                # The new version has no size, time, etc. where there is no file.
                                text = ""
                            if column.get_title() == "Size" and is_dir and text:
                                text = "size"
                            if text.count(":") >= 2 and "2020" not in text:
                                text = "now"
                            cells.append(text)
                    self.print("row", path, pane, model.value_path(it, pane),
                               model.get_state(it, pane), *cells)
                show(model.iter_children(it))
                it = model.iter_next(it)

        show(model.get_iter_first())
        for root, dirs, files in os.walk(self.folder.encode()):
            dirs.sort()
            for name in sorted(dirs + files):
                path = os.path.join(root, name)
                s = os.lstat(path)
                when = s.st_mtime if s.st_mtime < START + 1000 else "now"
                size = "" if stat.S_ISDIR(s.st_mode) else s.st_size
                link = os.readlink(path) if stat.S_ISLNK(s.st_mode) else b""
                self.print("file", os.fsdecode(path), oct(s.st_mode), size, when,
                           os.fsdecode(link))


def main():
    correct_original()
    for seed in range(first_seed, first_seed + count):
        rng = random.Random(seed)
        panes = rng.choice([2, 2, 3, 3, 1])
        folder = f"{top}/{seed}"
        os.makedirs(folder)
        make_folders(rng, [f"{folder}/python", f"{folder}/rust"], panes)
        ops = random_ops(rng, panes)
        with open(f"{folder}/ops", "w") as f:
            f.write("\n".join([str(panes)] + ops) + "\n")
        dirdiff._cache.clear()
        with open(f"{folder}/python.txt", "w") as log:
            side = Side(f"{folder}/python", panes, log)
            for op in ops:
                side.print("==", op)
                words = op.split(" ")
                if words[0] == "set":
                    value = GLib.Variant.parse(None, " ".join(words[2:]), None, None)
                    settings.settings.set_value(words[1], value)
                    continue
                if words[0] == "open":
                    side.open()
                else:
                    side.do(*words)
                side.run()
                side.dump()
            side.doc.on_delete_event()
            side.window.destroy()


main()
os._exit(0)
