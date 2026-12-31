# Contributing to Oxymeld

Contributions are welcome.  By contributing, you agree that your work is distributed under the licence of the file you
change, normally the GPL, version 2 or later.  You keep the copyright; there is no agreement to sign.

## Rules

* Oxymeld has the functions of Meld 3.24.1, and its editors, with everything that shows changes, look and work like those of
  Meld.  The rest of the user interface follows the design guidelines of GNOME for GTK 4.  Any other deliberate difference
  needs a reason and an entry in [docs/DIFFERENCES.md](docs/DIFFERENCES.md).
* The program must build with GTK 4.14, libadwaita 1.5 and GtkSourceView 5.12, the versions of Ubuntu 24.04.
* Add or extend a test for every change of behaviour, and an entry in [CHANGELOG.md](CHANGELOG.md).
* `cargo fmt --check` and `cargo clippy --workspace --all-targets` show nothing to change.
* Never change `reference`: it is the source of Meld, which tests use.
* New source files start with the same notice as the others.  If you take code from somewhere else, keep its copyright
  notices, name it in [AUTHORS](AUTHORS), and make sure that its licence is compatible with the GPL, version 2 or later.
  `reuse lint` (from <https://reuse.software/>) must succeed.
* After changing `Cargo.lock`, run `tools/third_party.py`.
* Code that depends on the operating system belongs into `oxymeld_core::platform`, or, if it needs GLib, into
  `crates/oxymeld/src/platform.rs` and the folder next to it.  `tools/check_platform.sh` checks this, and that everything
  compiles for macOS and Windows.
* Please say in the pull request if parts were made with generative AI.  (The first version was, to a large extent.)

[docs/PORTING.md](docs/PORTING.md) has the conventions of the code, and [docs/FACTS.md](docs/FACTS.md) what was found out about
GTK and Meld.

## Folders

* `crates/oxymeld`: the application; `data` and `resources` have files that were taken from Meld and adapted
* `crates/oxymeld-core`: comparison, merging, undo and others, without GTK; its folder `platform` has everything that
  is different on Linux, macOS and Windows
* `crates/oxymeld-vc`: version control systems
* `crates/pyre`: Python's regular expressions, for text filters
* `packaging`: packages for Ubuntu, Fedora, Arch Linux and Flatpak, the installer for Windows and the application for macOS
* `reference`: Meld 3.24.1

Types keep the names that they have in Meld, such as `MeldWindow`, so that the two are easy to compare.

## Tests

`tools/test.sh [PACKAGE...]` runs the tests of the Rust packages.  Many compare with Meld, which must be installed as
`/usr/bin/meld` (3.24.1).  These run both programs in the same way.  They compare the output and files, and
put pictures side by side in `target/compare`, which are to be looked at:

* `tools/scenarios.py`: many situations
* `tools/git_tools.py`: `git difftool` and `git mergetool`
* `tools/command_line.py`: options, exit status, several instances
* `tools/wayland.py`: some situations in a Wayland session, also with scale 2 (needs `weston`)
* `tools/measure.py FILE FILE`: time and memory

They use a copy of the installed Meld in which only the name is changed (`tools/original.py`).  `OXYMELD` is the program to
test, by default `target/debug/oxymeld`.  All programs with windows run in `tools/headless.sh`, isolated from the desktop.

On Windows and macOS, `tools/test_native.sh` runs the tests that do not need Meld:

* on Windows in the UCRT64 environment of [MSYS2](https://www.msys2.org/), with the packages listed in
  `packaging/windows/build.sh` and `mingw-w64-ucrt-x86_64-python-gobject`
* on macOS with the packages listed in `packaging/macos/build.sh` and a current Python (3.14 was used) as `python3`
