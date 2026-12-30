# Facts and design notes (each one checked, evidence in brackets)

## Bindings
* `gtk` 0.18.2 + `sourceview4` 0.5.0 build and run on rustc 1.100 [spike]. `sourceview4` 0.5 needs `gtk` 0.18, not 0.19.
* No subclassing support in the crates for TextView, SourceView/Buffer/Map, GutterRendererText, Grid,
  Notebook, ComboBox, MessageDialog, Alignment, Statusbar.  Possible anyway: `unsafe impl
  IsSubclassable<OurImp> for gtk::Grid` is allowed by the orphan rule because `OurImp` is local.
* GTK3 crates have `CompositeTemplate` but no template callbacks.  `gtk_widget_class_set_connect_func`
  exists in gtk-sys; `template.rs` uses it to dispatch `<signal handler=...>` to a Rust method.
* Verified by `crates/meld/tests/foundation.rs`: the template's widget is found with
  `gtk_builder_get_object(builder, <type name>)`; handlers are per instance, honour `after`, return values and
  weak references; vfuncs of GtkSourceView/GtkTextView can be replaced in `class_init`.
* While a widget is being initialised its reference is floating.  `from_glib_none` sinks it, so dropping that handle
  destroys the widget (crash in `g_object_new`).  Use `from_glib_borrow` there.
* The bindings replace `get_path_for_child` in every container class.  GTK then matches style sheets against the
  children by path, without internal nodes, and themes look wrong (e.g. close buttons in tabs).  Every container
  must call `subclass::keep_style_path::<Self>(class)` first in `class_init`.  [found by comparing screenshots]
* `#[template(string = ...)]` does not compile in gtk3-macros 0.18.2; use `file` or `resource`.
* `xvfb-run` sets only DISPLAY.  In a Wayland session GTK then still uses the user's desktop, so also set
  `GDK_BACKEND=x11` and unset `WAYLAND_DISPLAY`.  `xvfb-run -a` also races when several are started at once.
  Use `tools/headless.sh`, which isolates display, input, D-Bus, clipboard, home directory and settings.
* A MeldSourceView made by GtkBuilder has a bottom margin of 5 lines from the start; one made by calling the Python
  class has none until `overscroll-num-lines` changes.  Meld only does the former (except to look up a colour).
* Run GUI tests with `tools/test.sh meld` (one Xvfb per test, in parallel).

## Behaviour of the Python version that is easy to get wrong
* Scheduler: a task (or generator step) that returns/yields a false value is removed.  One iteration per idle call.
* Window scheduler is LIFO, document schedulers FIFO; a document scheduler is re-added to the window
  scheduler each time a task is added to it.
* `UndoSequence` groups follow the buffers' begin/end-user-action, groups of one action collapse.
* Text filter/inline highlight/line data are computed on `get_text` in characters (code points), not bytes.
* `FileDiff` never live-updates the comparison while sync points are active.
* CSS names: meld-file-diff, meld-folder-diff, meld-vc-view, meld-find-bar, link-map, action-gutter;
  `meld.css` binds keys to the action signals `move-diff(int)` and `activate-secondary()`.

* Lines of a GtkTextBuffer are not always where its text would be split: "\\r" and "\\n" inserted one by one are two
  line ends, and a "\\r" whose "\\n" was deleted is none.  `bufferlines::LineTexts` checks this.  [tests/filediff.rs]
* `GPropertyAction` owns its object, so a document with one is never freed (the original has this leak).  Use
  `ui::gtkutil::property_action`.
* Without a focused pane the original acts on pane -1, i.e. the last of three.  Here nothing happens.

## Performance baseline
* 200k lines / 3k edits, matcher only: Python 0.27 s, 91 MB; Rust 0.03 s, 24 MB.  Python's matcher is not the
  bottleneck for sparse differences, so measure loading/filtering/drawing before optimising.

## Test approach
* `meld-core/tests/matcher_cases.py` generates random cases and the original's answers; 25,200 cases equal.
* GUI: same C widgets, so screenshots of both programs under Xvfb can be compared pixel by pixel.
* Use `dbus-run-session` per instance: both versions own the D-Bus name org.gnome.Meld.
