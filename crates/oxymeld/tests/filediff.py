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

"""Operate the original's file comparison at random; the original's side of filediff.rs.

usage: filediff.py MELD_SOURCE SEED COUNT FOLDER

Prints the operations (lines starting with ">") and the state after each of them.
"""
import json
import logging
import multiprocessing
import os
import random
import subprocess
import sys
import time

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("GtkSource", "4")
from gi.repository import Gio, GLib, Gtk, GtkSource  # noqa: E402

sys.path.insert(0, sys.argv[1])
Gio.resources_register(Gio.resource_load("/usr/share/meld/org.gnome.Meld.gresource"))
GtkSource.StyleSchemeManager.get_default().append_search_path("/usr/share/meld/styles")

from meld import settings  # noqa: E402

settings.create_settings()
settings.settings.set_boolean("ignore-blank-lines", False)
import meld.ui.gladesupport  # noqa: E402,F401 (registers types used by the templates)
from meld.filediff import FileDiff  # noqa: E402
from meld.const import FileComparisonMode  # noqa: E402

logging.disable(logging.CRITICAL)
Gtk.IconTheme.get_default().add_resource_path("/org/gnome/meld/icons")
# The worker processes must not run this file.
multiprocessing.set_start_method("fork")
if not os.environ.get("TRACEBACKS"):
    sys.excepthook = lambda *a: None
seed, count, folder = int(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
rng = random.Random(seed)
wm = subprocess.Popen(["openbox", "--sm-disable"], stdout=subprocess.DEVNULL,
                      stderr=subprocess.DEVNULL)

LINES = ["", "", "a", "b", "alpha beta", "alpha  beta gamma", "x = 1  # comment", "x = 2 # comment",
         "    indented", "ünïcödé e\u0301e\u0301 🎉 z", "e\u0301", "// c++", "\tif (a) { return b; }",
         "a long line with many words, of which some are changed", "$Id: 1$",
         "a long line with many words, of which none was changed"]


def text(n):
    return [rng.choice(LINES) for _ in range(n)]


def mutate(lines):
    lines = lines[:]
    for _ in range(rng.randint(0, 6)):
        at = rng.randint(0, len(lines))
        end = min(len(lines), at + rng.choice([0, 0, 1, 1, 2, 5]))
        lines[at:end] = text(rng.choice([0, 1, 1, 2, 4]))
    return lines


panes = rng.choice([1, 2, 2, 3, 3, 3])
mode = "merge" if panes == 3 and rng.random() < 0.3 else "compare"
newline = rng.choice(["\n", "\n", "\r\n", "\r"])
base = text(rng.choice([0, 1, 5, 30, 60]))
contents = [newline.join(mutate(base)) + rng.choice(["", newline]) for _ in range(panes)]


def quit_now(status):
    sys.stdout.flush()
    for process in multiprocessing.active_children():
        process.kill()
    wm.kill()
    os._exit(status)


def emit(op, *args):
    print(">" + json.dumps([op, *args]))


def spin():
    """Handle all events and run all tasks."""
    end = time.monotonic() + 0.01
    limit = time.monotonic() + 10
    while True:
        if time.monotonic() > limit:
            quit_now(9)
        busy = False
        while Gtk.events_pending():
            Gtk.main_iteration()
            busy = True
        if doc.scheduler.tasks_pending():
            doc.scheduler.iteration()
            busy = True
        if busy:
            end = time.monotonic() + 0.005
        elif time.monotonic() > end:
            return


def tagged(buf, name):
    tag, it, out = buf.get_tag_table().lookup(name), buf.get_start_iter(), []
    if it.starts_tag(tag):
        out.append(0)
    while it.forward_to_tag_toggle(tag):
        out.append(it.get_offset())
    return out


def dimmed(buf):
    """The offsets of dimmed characters, except those of line ends, where it is not visible"""
    text, toggles = buf.get_text(*buf.get_bounds(), False), tagged(buf, "dimmed")
    return [i for start, end in zip(toggles[::2], toggles[1::2]) for i in range(start, end)
            if text[i] not in "\r\n"]


def messages(widget, found):
    if not widget.get_visible():
        return
    if type(widget).__name__ == "MsgAreaController":
        found.append([])
        labels(widget, found[-1])
    elif isinstance(widget, Gtk.Container):
        widget.forall(messages, found)


def labels(widget, found):
    if isinstance(widget, Gtk.Label):
        found.append(widget.get_text())
    elif isinstance(widget, Gtk.Container):
        widget.forall(labels, found)


def show():
    for i in range(doc.num_panes):
        buf = doc.textbuffer[i]
        print("text", json.dumps(buf.get_text(*buf.get_bounds(), False)))
        cursor = buf.get_iter_at_mark(buf.get_insert())
        print("pane", i, int(buf.get_modified()), int(doc.textview[i].get_editable()),
              cursor.get_line(), cursor.get_line_offset(), int(buf.get_has_selection()),
              int(doc.textview[i].is_focus()), tagged(buf, "inline"), dimmed(buf))
    changes = [[[c.tag, *c[1:]] if c else None for c in pair]
               for pair in doc.linediffer.all_changes()]
    print("changes", json.dumps(changes))
    c = doc.cursor
    print("cursor", json.dumps([c.pane, c.line, c.chunk, c.prev, c.next, c.prev_conflict,
                                c.next_conflict]))
    actions = doc.view_action_group
    # "text-filter" only opens a menu.
    print("actions", " ".join(n for n in sorted(actions.list_actions())
                              if actions.get_action_enabled(n) and n != "text-filter"))
    found = []
    messages(doc, found)
    print("messages", json.dumps(found).replace(folder, "DIR"))
    print("label", json.dumps(doc.label_text).replace(folder, "DIR"))


files = []
for i, content in enumerate(contents):
    files.append(os.path.join(folder, "abc"[i] + ".py"))
    with open(files[i], "w", newline="") as f:
        f.write(content)
emit("open", mode, contents)
window = Gtk.Window(default_width=900, default_height=600)
doc = FileDiff(panes, comparison_mode=getattr(
    FileComparisonMode, "AutoMerge" if mode == "merge" else "Compare"))
window.add(doc)
doc.show()
window.show()
window.present()
while not window.is_active():
    Gtk.main_iteration_do(False)
doc.set_files([Gio.File.new_for_path(f) for f in files])
while not doc.scheduler.tasks_pending():
    Gtk.main_iteration_do(False)
spin()
show()

ACTIONS = ["file-push-left", "file-push-right", "file-pull-left", "file-pull-right",
           "file-copy-left-up", "file-copy-right-up", "file-copy-left-down", "file-copy-right-down",
           "file-delete", "merge-all-left", "merge-all-right", "merge-all", "next-change",
           "previous-change", "file-next-conflict", "file-previous-conflict", "next-pane",
           "previous-pane", "refresh"]
RARE = ["add-sync-point", "add-sync-point", "remove-sync-point", "clear-sync-point",
        "text-custom-filter-0", "text-custom-filter-3", "text-custom-filter-5",
        "text-custom-filter-6", "save", "save-all", "swap-2-panes", "revert"]


def run(op, *args):
    if op == "insert":
        pane, offset, string = args
        buf = doc.textbuffer[pane]
        buf.begin_user_action()
        buf.insert(buf.get_iter_at_offset(offset), string)
        buf.end_user_action()
    elif op == "delete":
        pane, start, end = args
        buf = doc.textbuffer[pane]
        buf.delete(buf.get_iter_at_offset(start), buf.get_iter_at_offset(end))
    elif op == "cursor":
        pane, offset, bound = args
        buf = doc.textbuffer[pane]
        buf.select_range(buf.get_iter_at_offset(offset), buf.get_iter_at_offset(bound))
    elif op == "focus":
        doc.textview[args[0]].grab_focus()
    elif op == "blanks":
        doc.props.ignore_blank_lines = args[0]
    elif op == "action":
        doc.view_action_group.activate_action(args[0], None)
    elif op == "wait":
        # Until files have been written
        end = time.monotonic() + 0.1
        while time.monotonic() < end:
            Gtk.main_iteration_do(False)


for _ in range(count):
    pane = rng.randrange(panes)
    size = doc.textbuffer[pane].get_char_count()
    modified = any(b.get_modified() for b in doc.textbuffer[:panes])
    kind = rng.random()
    if kind < 0.2:
        string = rng.choice(["x", " ", "word", newline, newline.join(text(3)), "\u0301",
                             rng.choice(LINES) + newline, newline + "b"])
        op = ("insert", pane, rng.randint(0, size), string)
    elif kind < 0.35:
        start = rng.randint(0, size)
        op = ("delete", pane, start, min(size, start + rng.choice([1, 1, 3, 20, 100])))
    elif kind < 0.5:
        offset = rng.randint(0, size)
        op = ("cursor", pane, offset, rng.choice([offset, offset, rng.randint(0, size)]))
    elif kind < 0.6:
        op = ("focus", pane)
    elif kind < 0.7:
        op = ("action", rng.choice(["undo", "undo", "redo"]))
    elif kind < 0.92:
        op = ("action", rng.choice(ACTIONS))
    elif kind < 0.93:
        op = ("blanks", rng.random() < 0.5)
    else:
        op = ("action", rng.choice(RARE))
        if op[1] in ("swap-2-panes", "revert") and modified:
            continue
    if op[0] == "action" and doc._get_focused_pane() == -1 and op[1].startswith(
            ("next-pane", "previous-pane", "merge-all-", "file-push", "file-pull", "file-copy")):
        continue  # The original uses the last pane instead.
    if op[1] == "remove-sync-point":
        focused = doc._get_focused_pane()
        cursor = doc.textbuffer[focused].get_insert()
        if doc.syncpoints.action(focused, lambda: cursor).name != "DELETE":
            continue  # Not in the menu then; the original would remove another point.
    emit(*op)
    run(*op)
    if op[0] == "action" and op[1] in ("save", "save-all", "swap-2-panes", "revert"):
        emit("wait")
        run("wait")
    spin()
    show()
quit_now(0)
