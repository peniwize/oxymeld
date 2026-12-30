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

"""Print what the original command line parser does for each of the given argument lists."""

import json
import os
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parents[3] / "reference/meld-3.24.1"))

import gi  # noqa: E402

gi.require_version("Gtk", "3.0")
gi.require_version("GtkSource", "4")
from gi.repository import Gio, Gtk  # noqa: E402,F401

Gio.resources_register(Gio.resource_load(
    sys.argv[1] if len(sys.argv) > 1 else "/usr/share/meld/org.gnome.Meld.gresource"))

import meld.settings  # noqa: E402

# The modules read settings when they are imported; the parser does not need any.
import meld.conf  # noqa: E402

sys.path.insert(1, str(pathlib.Path(__file__).parents[3] / "tools"))
from original import renamed  # noqa: E402

meld.conf._ = renamed
meld.settings.create_settings()

from meld.meldapp import MeldApp  # noqa: E402

sys.argv[0] = "/usr/bin/meld"


class Stop(Exception):
    pass


class CommandLine:
    def __init__(self, args):
        self.args = args
        self.printed = []

    def do_print_literal(self, _self, text):
        self.printed.append(text)

    def get_arguments(self):
        return ["meld"] + self.args

    def get_is_remote(self):
        return False


class App:
    """Records which comparisons would be opened."""

    diff_files_callback = MeldApp.diff_files_callback

    def __init__(self):
        self.opened = []

    def quit(self):
        pass

    def get_active_window(self):
        app = self

        class Window:
            def append_recent(self, uri):
                app.opened.append(["recent", uri])

        return Window()

    def open_files(self, files, **kwargs):
        self.opened.append([files, kwargs["auto_compare"], kwargs["auto_merge"]])
        app = self

        class Tab:
            def set_labels(self, labels):
                app.opened.append(["labels", labels])

        return Tab()


for line in sys.stdin:
    columns, args = json.loads(line)
    os.environ["COLUMNS"] = str(columns)
    command_line = CommandLine(args)

    class File:
        def __init__(self, arg):
            self.arg = arg

    command_line.create_file_for_arg = lambda arg: FakeFile(arg)

    class FakeFile:
        def __init__(self, arg):
            self.arg = arg

        def query_exists(self, cancellable=None):
            return True

        def get_uri(self):
            return self.arg

        def query_file_type(self, *args):
            return None

        def is_native(self):
            return True

    app = App()
    status = MeldApp.parse_args(app, command_line)
    print(json.dumps(dict(
        status=status if isinstance(status, int) else None, printed=command_line.printed,
        opened=app.opened,
    ), default=lambda f: f.arg))
