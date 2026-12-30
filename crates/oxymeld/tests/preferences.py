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

"""Operate the original's preferences at random; the original's side of preferences.rs.

usage: preferences.py MELD_SOURCE SEED COUNT

Prints the operations (lines starting with ">") and what they did: the changed settings, in order,
and the state of the widgets.
"""
import logging
import random
import sys

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("GtkSource", "4")
from gi.repository import Gio, GLib, Gtk, GtkSource  # noqa: E402

sys.path.insert(0, sys.argv[1])
Gio.resources_register(Gio.resource_load("/usr/share/meld/org.gnome.Meld.gresource"))
manager = GtkSource.StyleSchemeManager.get_default()
manager.append_search_path("/usr/share/meld/styles")

from meld import settings  # noqa: E402

settings.create_settings()
from meld.preferences import PreferencesDialog  # noqa: E402

logging.disable(logging.CRITICAL)
rng = random.Random(int(sys.argv[2]))
prefs = settings.settings
stored = {}
# The original stores the wrap mode up to three times when the dialog opens.
opening = False


def changed(settings, key):
    """Print a changed setting, but not that the same value has been stored again"""
    value = settings.get_value(key).print_(False)
    if stored.get(key) != value and not opening:
        print("setting", key, value)
    stored[key] = value


for key in prefs.props.settings_schema.list_keys():
    stored[key] = prefs.get_value(key).print_(False)
prefs.connect("changed", changed)


def find(widget, found):
    """All widgets below the given one by name, or by type and number"""
    name = Gtk.Buildable.get_name(widget)
    if type(widget).__name__ in ("FilterList", "ColumnList"):
        name = type(widget).__name__ + str(sum(k.startswith("FilterList") for k in found))
        found[name] = widget
        return
    if name:
        found[name] = widget
    if isinstance(widget, Gtk.Container):
        widget.forall(find, found)


def list_parts(name):
    found = {}
    for child in widgets[name].get_children():
        find(child, found)
    return found


def labels(combo):
    return [row[1] for row in combo.get_model()]


def show():
    for name in sorted(widgets):
        w = widgets[name]
        if isinstance(w, Gtk.ComboBox):
            print(name, labels(w)[w.get_active()])
        elif isinstance(w, Gtk.CheckButton):
            print(name, int(w.get_active()), int(w.get_sensitive()))
        elif isinstance(w, Gtk.SpinButton):
            print(name, int(w.get_value()), int(w.get_sensitive()))
        elif isinstance(w, Gtk.FontButton):
            print(name, w.get_font(), int(w.get_sensitive()))
        elif isinstance(w, Gtk.Entry):
            print(name, w.get_text(), int(w.get_sensitive()))
        elif type(w).__name__ in ("FilterList", "ColumnList"):
            parts = list_parts(name)
            for row in parts["treeview"].get_model():
                values = list(row)[::2] if name[0] == "C" else row
                print(name, *(int(v) if isinstance(v, bool) else v for v in values))


def run(op, *args):
    args = [str(a) for a in args]
    print(">", op, *args, sep="\t")
    if op == "open":
        global dialog, widgets, opening
        opening = True
        dialog = PreferencesDialog()
        opening = False
        widgets = {}
        find(dialog, widgets)
        return
    if op == "close":
        dialog.response(Gtk.ResponseType.CLOSE)
        return
    if op == "set":
        prefs.set_value(args[0], GLib.Variant.parse(None, args[1]))
        return
    name, *args = args
    w = widgets[name]
    if op == "toggle":
        w.set_active(not w.get_active())
    elif op == "value":
        w.set_value(float(args[0]))
    elif op == "text":
        w.set_text(args[0])
    elif op == "font":
        w.set_font(args[0])
    elif op == "active":
        w.set_active(labels(w).index(args[0]))
    else:
        parts = list_parts(name)
        view = parts["treeview"]
        if op == "click":
            if len(args) > 1:
                view.get_selection().select_path(args[1])
            if parts[args[0]].get_sensitive():
                parts[args[0]].emit("clicked")
        else:
            column = view.get_column(int(args[1]))
            cell = column.get_cells()[-1]
            it = view.get_model().get_iter_from_string(args[0])
            column.cell_set_cell_data(view.get_model(), it, False, False)
            if op == "cell-toggle":
                cell.emit("toggled", args[0])
            elif op == "edit":
                cell.emit("edited", args[0], args[2])


TEXTS = ["", "a", "é ü", "*.{o,so}", "[a-z]*.txt", "(", ")", "a(b", "[", "[z-a]", "{a", "a}", "x{2,1}",
         r"\d+", r"\p", "a|b", "(?i)x", "x(?i)", "$HOME 'x' & <b>", "  ", "(?P<n>a)(?P=n)", "**", "%s"]
SETS = [
    ("wrap-mode", ["'none'", "'char'", "'word'"]),
    ("style-scheme", ["'classic'", "'kate'", "'meld-dark'"]),
    ("folder-time-resolution", ["1", "2000000000", "-1"]),
    ("overview-map-style", ["'full-sourcemap'", "'chunkmap'"]),
    ("folder-columns", ["@a(sb) []", "[('size', false), ('unknown', true)]",
                        "[('permissions', true), ('size', true), ('permissions', false)]"]),
    ("text-filters", ["@a(sbs) []", "[('bad', true, '('), ('good', true, 'x')]"]),
    ("filename-filters", ["[('a', false, ''), ('b', true, 'x y')]"]),
    ("vc-show-commit-margin", ["true", "false"]),
    ("use-system-editor", ["true", "false"]),
    ("indent-width", ["3", "20"]),
]

run("open")
show()
checks = [n for n, w in widgets.items() if isinstance(w, Gtk.CheckButton)]
combos = [n for n, w in widgets.items() if isinstance(w, Gtk.ComboBox)]
lists = [n for n in widgets if n.startswith(("FilterList", "ColumnList"))]
for _ in range(int(sys.argv[3])):
    kind = rng.choices(
        ["toggle", "value", "text", "font", "active", "list", "set", "reopen"],
        [10, 3, 2, 2, 5, 24, 5, 3])[0]
    if kind == "toggle":
        run("toggle", rng.choice(checks))
    elif kind == "value":
        run("value", rng.choice(["spinbutton_tabsize", "spinbutton_commit_margin"]), rng.randrange(130))
    elif kind == "text":
        run("text", "custom_edit_command_entry", rng.choice(TEXTS))
    elif kind == "font":
        run("font", "fontpicker", rng.choice(["Serif Bold 17", "Monospace 9", "Sans Italic 11.5"]))
    elif kind == "active":
        combo = rng.choice(combos)
        choices = labels(widgets[combo])
        if combo == "combobox_style_scheme":
            choices = ["Classic", "Cobalt", "Kate", "Meld dark scheme", "Oblivion"]
        run("active", combo, rng.choice(choices))
    elif kind == "set":
        key, values = rng.choice(SETS)
        run("set", key, rng.choice(values))
    elif kind == "reopen":
        run("close")
        run("open")
    else:
        name = rng.choice(lists)
        rows = len(list_parts(name)["treeview"].get_model())
        if name[0] == "F" and rng.random() < 0.1:
            run("click", name, "add")
        elif rows == 0:
            continue
        elif rng.random() < 0.6:
            buttons = ["move_up", "move_down"] + ["remove"] * (name[0] == "F")
            run("click", name, rng.choice(buttons), rng.randrange(rows))
        elif name[0] == "C" or rng.random() < 0.3:
            run("cell-toggle", name, rng.randrange(rows), 0)
        else:
            run("edit", name, rng.randrange(rows), rng.choice([1, 2]), rng.choice(TEXTS))
    show()
