# Facts and design notes (each one checked, evidence in brackets)

## Bindings
* `gtk` 0.18.2 + `sourceview4` 0.5.0 build and run on rustc 1.100 [spike]. `sourceview4` 0.5 needs `gtk` 0.18, not 0.19.
* No subclassing support in the crates for TextView, SourceView/Buffer/Map, GutterRendererText, Grid,
  Notebook, ComboBox, MessageDialog, Alignment, Statusbar.  Possible anyway: `unsafe impl
  IsSubclassable<OurImp> for gtk::Grid` is allowed by the orphan rule because `OurImp` is local.
* GTK3 crates have `CompositeTemplate` but no template callbacks.  `gtk_widget_class_set_connect_func`
  exists in gtk-sys; `template.rs` uses it to dispatch `<signal handler=...>` to a Rust method.
* Verified by `crates/oxymeld/tests/foundation.rs`: the template's widget is found with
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
* Run GUI tests with `tools/test.sh oxymeld` (one Xvfb per test, in parallel).

* gtk-rs: `TreeModel::iter_next`/`iter_previous` must not be used (they loop forever in release builds; see
  `treehelpers` and `clippy.toml`).  `gdk::Window::destroy()` needs `mem::forget`.  `bool::then_some(guard)`
  evaluates its argument in any case, `then(||...)` does not.
* `sourceview4::FileSaver`/`FileLoader` hold only weak references to the buffer and the file: keep both until the
  callback runs, or nothing is saved.
* `scale(1.0)` in a text tag makes GTK measure a line again without changing it.

## GtkTextView and long texts  [gtktextview.c, gtktextlayout.c of 3.24.52; tools/measure.py]
* Lines are measured by an idle handler (priority 125; resizing 110, drawing 120, default 200), about 60 us each.
  Until then their height is 0.  Default idle handlers wait for all of them, so the original shows the changes of a
  long file late.  File comparisons therefore run at 122 (`DocImpl::is_urgent`).
* While lines above the visible part are measured, GTK moves the position before raising the upper limit of the
  adjustment, so the position gets clamped and lost.  `MeldSourceView` keeps it (`upper_edge`).
* Scrolling to a mark waits for all lines, and is an animation towards a fixed height.  `jump_to_line` does neither.
* Drawing where many lines are unmeasured takes seconds: `draw_later`.
* Nothing asks for a redraw of gutters and maps when heights change; done at `changed` of the adjustments.  The
  original draws them with old positions at times (busy machine, message bar appearing).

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
* A dialog must not be run from a task: its main loop calls the idle function of the scheduler again and again.  Use
  `glib::idle_add_local_once` in the task.
* `gtk_window_show` gives the focus to the first sensitive widget, so disabling actions before the window is shown
  moves the focus.
* The type of a column in a template must exist before `bind_template`: "PyObject" in `vcview.ui` is a boxed type
  that `vcview.rs` registers under this name.
* The version control view finds repositories in all folders above.  Tests must not have their repositories below
  this one, or commands run here; `tests/vcview.rs` checks this.
* `history.ini` has Python's `unicode-escape` for texts, and is read in the order of the keys (item10 before item2).
* Without a focused pane the original acts on pane -1, i.e. the last of three.  Here nothing happens.

## Performance baseline
* 200k lines / 3k edits, matcher only: Python 0.27 s, 91 MB; Rust 0.03 s, 24 MB.  Python's matcher is not the
  bottleneck for sparse differences, so measure loading/filtering/drawing before optimising.

* Whole program, two files (time until changes are shown / CPU until idle / peak memory), 2026-12-29:

  | files | Python | Rust |
  |---|---|---|
  | 100k lines, 100 changes | 23.3 s / 22.4 s / 268 MB | 0.8 s / 12.3 s / 140 MB |
  | 100k lines, 10k changes | 24.3 s / 25.2 s / 287 MB | 0.8 s / 11.5 s / 151 MB |
  | 1M lines, 500 changes | not within 170 s / more than 168 s / more than 835 MB | 2.7 s / 87 s / 624 MB |

  | 3M lines (130 MB each), 3k changes | not measured | 9.6 s / more than 159 s / more than 1309 MB (other tests ran meanwhile) |

  The rest of the CPU time is GTK measuring lines; the window can be used meanwhile.

## Test approach
* `oxymeld-core/tests/matcher_cases.py` generates random cases and the original's answers; 25,200 cases equal.
* GUI: same C widgets, so screenshots of both programs under Xvfb can be compared pixel by pixel.
* Use `dbus-run-session` per instance: both versions own the D-Bus name org.gnome.Meld.
