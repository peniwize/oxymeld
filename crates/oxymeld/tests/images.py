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

"""Describe comparisons of images; the original's side of images.rs.

usage: images.py MELD_SOURCE ; each line of the input has the files of a comparison
"""
import sys

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("GtkSource", "4")
from gi.repository import Gio, Gtk, GtkSource  # noqa: E402

sys.path.insert(0, sys.argv[1])
Gio.resources_register(Gio.resource_load("/usr/share/meld/org.gnome.Meld.gresource"))
GtkSource.StyleSchemeManager.get_default().append_search_path("/usr/share/meld/styles")
from meld import settings  # noqa: E402

settings.create_settings()
from meld.imagediff import ImageDiff, files_are_images  # noqa: E402

for line in sys.stdin:
    files = [Gio.File.new_for_path(f) if f else None for f in line.rstrip("\n").split("\t")]
    print("images", int(files_are_images(files)))
    doc = ImageDiff(len(files))
    doc.label_changed.connect(lambda doc, label, tooltip: print("label", label, "|", tooltip.replace("\n", "|")))
    doc.set_files(files)
    for box, image in list(zip(doc.image_event_box, doc.image_main))[:len(files)]:
        size = image.get_preferred_width()[1], image.get_preferred_height()[1]
        shown = image.get_storage_type() in (Gtk.ImageType.PIXBUF, Gtk.ImageType.ANIMATION)
        print(*(size if shown else ["missing"]))
    doc.close_signal.connect(lambda doc, code: print("closed", code))
    doc.tab_state_changed.connect(lambda doc, old, new: print("state", int(old), int(new)))
    doc.on_delete_event()
