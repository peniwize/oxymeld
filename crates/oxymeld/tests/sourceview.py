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

"""Draw the original's views in various states; see sourceview.rs."""
import sys
import time

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
gi.require_version("GtkSource", "4")
from gi.repository import Gdk, Gio, Gtk, GtkSource  # noqa: E402

sys.path.insert(0, sys.argv[1])
Gio.resources_register(Gio.resource_load("/usr/share/meld/org.gnome.Meld.gresource"))
manager = GtkSource.StyleSchemeManager.get_default()
manager.append_search_path("/usr/share/meld/styles")

from meld import settings  # noqa: E402

settings.create_settings()
s = settings.settings

from meld.sourceview import MeldSourceMap  # noqa: E402

Gtk.Settings.get_default().props.gtk_cursor_blink = False
# Created as from Meld's UI files; this makes a difference for the initial bottom margin.
builder = Gtk.Builder.new_from_string(
    "<interface><object class='MeldSourceView' id='view'/></interface>", -1)
view = builder.get_object("view")
CHUNKS = [
    ("replace", 1, 3, 1, 2), ("insert", 5, 5, 4, 6), ("delete", 7, 8, 8, 8),
    ("conflict", 10, 12, 10, 11), ("replace", 38, 40, 38, 40),
]
view.chunk_iter = lambda b: [c for c in CHUNKS if c[2] >= b[0] and c[1] <= b[1]]
view.current_chunk_check = lambda c: c[1] == 1
buf = view.get_buffer()
buf.set_text("".join(f"line {i}\tä {'long text ' * (i % 13)}\n" for i in range(40)))
# Neither scroll bars nor the cursor at the places whose colours are compared
view.set_cursor_visible(False)
scrolled = Gtk.ScrolledWindow(hscrollbar_policy=Gtk.PolicyType.EXTERNAL,
                              vscrollbar_policy=Gtk.PolicyType.EXTERNAL)
scrolled.add(view)
source_map = MeldSourceMap()
source_map.set_view(view)
box = Gtk.Box()
box.pack_start(scrolled, True, True, 0)
box.pack_start(source_map, False, False, 0)
window = Gtk.Window()
window.add(box)
window.resize(500, 400)
window.show_all()


def shot(name):
    """Print the colours at some places of each line that is completely visible."""
    end = time.monotonic() + 0.4
    while time.monotonic() < end:
        Gtk.main_iteration_do(False)
        time.sleep(0.001)
    print("state", name, view.props.wrap_mode_bool, view.get_wrap_mode().value_nick,
          view.get_tab_width(), view.is_focus())
    pixbuf = Gdk.pixbuf_get_from_window(window.get_window(), 0, 0, 500, 400)
    pixbuf.savev(f"{sys.argv[2]}/{name}-original.png", "png", [], [])
    pixels, stride, channels = pixbuf.get_pixels(), pixbuf.get_rowstride(), pixbuf.get_n_channels()

    def show(line, place, x, y):
        x, y = view.translate_coordinates(window, *view.buffer_to_window_coords(
            Gtk.TextWindowType.WIDGET, x, y))
        start = y * stride + x * channels
        print("colour", name, line, place, *pixels[start:start + 3])

    shown = view.get_visible_rect()
    for line in range(buf.get_line_count()):
        it = buf.get_iter_at_line(line)
        y, height = view.get_line_yrange(it)
        if y < shown.y or y + height > shown.y + shown.height:
            continue
        end = it.copy()
        end.forward_to_line_end()
        right = shown.x + shown.width - 2
        for place, x in ("left", shown.x + 1), ("right", right):
            if place == "right" and view.get_iter_location(end).x >= right:
                continue  # There can be a letter.
            show(line, place + "-top", x, y)
            show(line, place, x, y + height // 2)
            show(line, place + "-bottom", x, y + height - 1)
        it.forward_find_char(lambda c, _: c == "\t", None, None)
        place = view.get_iter_location(it)
        if place.width and place.x > shown.x:
            show(line, "tab", place.x + place.width // 2, y + 2)


view.grab_focus()
buf.place_cursor(buf.get_iter_at_line(4))
shot("plain")
s.set_boolean("highlight-current-line", True)
view.syncpoints = [buf.create_mark(None, buf.get_iter_at_line(6), True), None]
view.queue_draw()
shot("line")
s.set_enum("wrap-mode", 2)
s.set_int("indent-width", 3)
s.set_boolean("enable-space-drawer", True)
shot("wrap")
view.props.wrap_mode_bool = False
shot("nowrap")
view.props.wrap_mode_bool = True
source_map.props.compact_view = True
s.set_string("style-scheme", "meld-dark")
s.set_boolean("prefer-dark-theme", True)
shot("dark")
view.props.overscroll_num_lines = 9
buf.apply_tag_by_name("inline", buf.get_iter_at_line(38), buf.get_iter_at_line(39))
buf.apply_tag_by_name("dimmed", buf.get_iter_at_line(36), buf.get_iter_at_line(37))
s.set_string("custom-font", "monospace 14")
s.set_boolean("use-system-font", False)
shot("font")
adjustment = scrolled.get_vadjustment()
adjustment.set_value(adjustment.get_upper())
shot("end")
