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

"""Open files with the original's functions, and print what happens; see external.rs.

usage: external.py MELD_SOURCE LOG_FILE ; reads lines "editor command<tab>system editor<tab>line<tab>file"
"""
import os
import sys
import time

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("GtkSource", "4")
from gi.repository import Gio, GLib, Gtk, GtkSource, Pango  # noqa: E402

sys.path.insert(0, sys.argv[1])
Gio.resources_register(Gio.resource_load("/usr/share/meld/org.gnome.Meld.gresource"))
GtkSource.StyleSchemeManager.get_default().append_search_path("/usr/share/meld/styles")
from meld import externalhelpers, misc, settings  # noqa: E402

settings.create_settings()
misc.get_modal_parent = lambda parent: None
log = sys.argv[2]


def look():
    for window in Gtk.Window.list_toplevels():
        if isinstance(window, Gtk.MessageDialog) and window.get_visible():
            secondary = Pango.parse_markup(window.props.secondary_text, -1, "\0")[2]
            print("dialog", window.props.text, "|", secondary, "|", int(window.props.message_type))
            window.response(Gtk.ResponseType.CLOSE)
    return True


GLib.timeout_add(20, look)
for case in sys.stdin.buffer.read().split(b"\0")[:-1]:
    command, system, line, file = case.split(b"\t")
    settings.settings.set_string("custom-editor-command", command.decode())
    settings.settings.set_boolean("use-system-editor", system == b"1")
    externalhelpers.open_files_external([Gio.File.new_for_path(os.fsdecode(file))], line=int(line))
    end = time.monotonic() + 0.4
    while time.monotonic() < end:
        Gtk.main_iteration_do(False)
        time.sleep(0.005)
    if os.path.exists(log):
        with open(log, "rb") as f:
            print("started", f.read().hex())
        os.remove(log)
    print("--")
