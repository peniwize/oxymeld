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

"""List the recent comparisons with the original's code, then add one; see recent.rs."""
import sys

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("GtkSource", "4")
from gi.repository import Gio, GLib, Gtk  # noqa: E402

sys.path.insert(0, sys.argv[1])
from meld.recent import RecentType, recent_comparisons as recent  # noqa: E402

items = recent._filter_items(recent.recent_filter, recent.recent_manager.get_items())
for i in items:
    kind, files = recent.read(i.get_uri())
    print(kind.value, "|", i.get_display_name(), "|", i.get_description().replace("\n", "/"), "|",
          i.get_private_hint(), "|", *[f.get_uri() for f in files])


class Tab:
    def get_comparison(self):
        return RecentType.Merge, [Gio.File.new_for_path(p) for p in sys.argv[2:]]


recent.add(Tab())
GLib.timeout_add(700, Gtk.main_quit)
Gtk.main()
