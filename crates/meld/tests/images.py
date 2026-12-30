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
    for box, image in zip(doc.image_event_box, doc.image_main):
        size = image.get_preferred_width()[1], image.get_preferred_height()[1]
        kind = image.get_storage_type().value_nick
        print(int(box.get_visible()), int(image.get_visible()), kind, *size)
    doc.close_signal.connect(lambda doc, code: print("closed", code))
    doc.tab_state_changed.connect(lambda doc, old, new: print("state", int(old), int(new)))
    print(int(doc.on_delete_event()))
