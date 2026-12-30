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
