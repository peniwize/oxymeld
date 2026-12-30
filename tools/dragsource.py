"""A small window from which files can be dragged; used by drive.py.   usage: dragsource.py FILE..."""
import pathlib
import sys

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, Gtk  # noqa: E402

window = Gtk.Window(type=Gtk.WindowType.POPUP)
window.move(1100, 800)
window.resize(100, 100)
source = Gtk.EventBox()
source.drag_source_set(Gdk.ModifierType.BUTTON1_MASK, [], Gdk.DragAction.COPY)
source.drag_source_add_uri_targets()
uris = [pathlib.Path(name).as_uri() for name in sys.argv[1:]]
sent = []


def send(_widget, _context, data, _info, _time):
    data.set_uris(uris)
    sent.append(True)


source.connect("drag-data-get", send)
source.connect("drag-end", lambda *_: Gtk.main_quit())
window.add(source)
window.show_all()
Gtk.main()
sys.exit(not sent)
