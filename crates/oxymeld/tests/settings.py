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

"""Print fonts and colours for various settings; the original's side of settings.rs."""
import sys

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("GtkSource", "4")
from gi.repository import Gio, Gtk, GtkSource  # noqa: E402

sys.path.insert(0, sys.argv[1])
Gio.resources_register(Gio.resource_load("/usr/share/meld/org.gnome.Meld.gresource"))
manager = GtkSource.StyleSchemeManager.get_default()
manager.append_search_path("/usr/share/meld/styles")

from meld import settings, style  # noqa: E402

settings.create_settings()
meld = settings.get_meld_settings()
meld.connect("changed", lambda _, key: print("changed", key))


def show(title):
    print(title, meld.font.to_string(), style.base_style_scheme.props.id)
    for colours in style.get_common_theme():
        for name, c in sorted(colours.items()):
            print(name, *(round(v * 1000) for v in (c.red, c.green, c.blue, c.alpha)))


ids = sorted(manager.get_scheme_ids())
print("schemes", *ids)
show("initial")
for scheme in ids + ["missing"]:
    settings.settings.set_string("style-scheme", scheme)
    for dark in (True, False):
        settings.settings.set_boolean("prefer-dark-theme", dark)
        show(f"{scheme} {int(dark)}")
settings.settings.set_string("custom-font", "Serif Bold 17")
show("font")
settings.settings.set_boolean("use-system-font", False)
show("font")
