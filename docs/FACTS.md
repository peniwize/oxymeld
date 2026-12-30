# Facts and design notes (each one checked, evidence in brackets)

## Bindings and GTK 4
(Up to version 1.0.0 the program used GTK 3; what was found out about that is in the history of this file.)
* `gtk4` 0.11 with `v4_14`, `libadwaita` 0.9 with `v1_5`, `sourceview5` 0.11 with `v5_12` build on Rust 1.92 or later, and
  with the libraries of Ubuntu 24.04 [package build].
* Subclassing is missing in the bindings for some classes, for example GutterRendererText.  Possible anyway: `unsafe impl
  IsSubclassable<OurImp> for X` is allowed by the orphan rule because `OurImp` is local (`subclassable!`).
* `sourceview5::init()` must be called.  Without it all works, but the style sheet of the library is missing: the map has no
  slider and wrong line heights, and the text no transparent background.
* `queue_draw` of a text view does not redraw the gutter renderers beside it: each widget keeps what it has drawn.
* After a popover is closed, GTK gives the focus to the button that opened it.  `keep_focus_after_menus` in `window.rs`
  gives it back to the text.
* `GtkSearchEntry` does not leave the Escape key to a popover around it; connect `stop-search`.
* `EventControllerFocus` misses changes, so the program follows `focus-widget` of the window.
* GTK keeps references to the widgets that had the focus as long as the object of the window exists.  Tests that check
  whether a document is freed must drop the window as well.
* The colour scheme "classic" of GtkSourceView 5 has pale line numbers, that of version 4 did not (`gutterrendererchunk.rs`).
* With the Vulkan renderer and the driver of NVIDIA, GTK 4.24 sometimes hangs in Xvfb (in `gdk_vulkan_context_end_frame`), but
  not in Wayland (62 starts in Weston).
  `tools/headless.sh` therefore draws in software.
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
* The version control view finds repositories in all folders above.  Tests must not have their repositories below
  this one, or commands run here; `tests/vcview.rs` checks this.
* `history.ini` has Python's `unicode-escape` for texts, and is read in the order of the keys (item10 before item2).
* Without a focused pane the original acts on pane -1, i.e. the last of three.  Here nothing happens.

## Performance baseline
* 200k lines / 3k edits, matcher only: Python 0.27 s, 91 MB; Rust 0.03 s, 24 MB.  Python's matcher is not the
  bottleneck for sparse differences, so measure loading/filtering/drawing before optimising.

* Whole program, two files (time until changes are shown / CPU until idle / peak memory), 2026-12-30, with GTK 4:

  | files | Python | Rust |
  |---|---|---|
  | 100k lines, 100 changes | 18.2 s / 18.6 s / 268 MB | 0.5 s / 9.0 s / 126 MB |
  | 100k lines, 10k changes | 18.6 s / 19.2 s / 281 MB | 0.7 s / 10.4 s / 140 MB |
  | 1M lines, 500 changes | not within 170 s / more than 168 s / more than 881 MB | 2.8 s / 92 s / 619 MB |

* Two folders with 200 folders and 20,000 files each, a tenth of them different: Python 10.1 s / 18.4 s / 163 MB, Rust 0.6 s /
  0.8 s / 95 MB.

  The rest of the CPU time is GTK measuring lines; the window can be used meanwhile.

## Test approach
* `oxymeld-core/tests/matcher_cases.py` generates random cases and the original's answers; 25,200 cases equal.
* GUI: the same operations in both programs, then states, texts and colours at places are compared.  Pictures are put side by
  side and looked at.
* Use `dbus-run-session` per instance: both versions own the D-Bus name org.gnome.Meld.
