# How to port a module of the user interface

Goal: a drop-in replacement.  Same features and behaviour as Meld 3.24.1; only bugs may be fixed, each with a
comment that says so.  Editors, and what shows changes in them, look as in Meld; everything else uses the widgets and the
design guidelines of GTK 4.  Work from facts: read the Python module in `reference/meld-3.24.1` completely, and check what
GTK does instead of assuming it.  Never edit `reference/`.  Read `docs/FACTS.md` first.

## Conventions
* One Rust module per Python module, starting with `//! ... a port of meld/x.py`.  Comments in plain English say why.
* Widgets are GObject subclasses with the same type name as in Python, and make their children in Rust.  See
  `ui/recentselector.rs` (small), `newdifftab.rs` and `window.rs`.  Parents without subclassing support in the bindings:
  `crate::subclassable!`.
* Use nothing newer than GTK 4.14, libadwaita 1.5 and GtkSourceView 5.12 (features in `Cargo.toml`).
* Drawing goes through `gtk::Snapshot`.  Each widget has its own cache: redraw every widget whose picture changes.
* Dialogs are `async` functions; look again at the state of the document after each `await`.
* Tabs implement `melddoc::DocImpl` and list `MeldDoc` as an interface.  Signals through `MeldDocExt`.
* `RefCell`: never hold a borrow while calling GTK, a callback or another module; clone out of the cell first.
* No `unwrap`/`expect`/indexing that input could make fail.  Unsaved work must survive any error.  Wrap handlers with
  much logic in `misc::guard`, since a panic must not unwind into C.
* Closures given to GTK hold weak references to widgets.
* Long work runs as a coroutine on the document's scheduler (`Scheduler::add_coroutine`, `pause(Step::Status(..))`),
  or on a worker thread, so that the window stays responsive also with very many or very large files.
* No `std::os`, `libc` or `cfg` for an operating system outside of the platform modules (`oxymeld_core::platform`,
  `oxymeld/src/platform.rs`).  In the first, `platform/unix.rs` and `platform/windows.rs` have the
  same functions.
* Missing C functions go to `ui/gtkutil.rs`.  Texts for the user go through `tr`/`ntr` with the original's strings.
* Simple code: no speculative options, no dead code.  `cargo clippy` without warnings.

## Tests
* Start any GUI program ONLY through `tools/headless.sh`; never use ydotool.
  Use `nice` and few build jobs.
* `tools/test.sh oxymeld` runs all tests of the crate; GUI tests have `harness = false` and use `tests/common`.
* `tools/compare.py NAME STEPS [ARGS]` gives the same input to both programs and puts their pictures side by side; set
  `OXYMELD` to your binary.  Look at the pictures.
* Compare logic (sorting, states, file operations) with the original's code wherever possible, on generated cases.
* Test files belong below `target/`, not in `/tmp`, which is a tmpfs (recent files behave differently there).
