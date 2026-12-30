# Meld in Rust

A port of [Meld](https://meld.app/) 3.24.1, the visual diff and merge tool, from Python to Rust.  It uses the same
toolkit (GTK 3, GtkSourceView 4), the same window descriptions, styles, icons, settings (`org.gnome.meld`) and
translations, and accepts the same command line, so it can replace `meld`, also for `git difftool` and
`git mergetool`.

What is different on purpose is in [docs/DIFFERENCES.md](docs/DIFFERENCES.md); measurements are in
[docs/FACTS.md](docs/FACTS.md).

## Build and install

Needed: Rust (developed with version 1.100), a C linker and `mold` (see `.cargo/config.toml`), and the development
files of GTK 3 and GtkSourceView 4; for the installation also `gettext` and `itstool`.  In Fedora:

    sudo dnf install cargo mold gtksourceview4-devel gettext itstool

To try it without installing:

    cargo run --release -p meld -- FILE1 FILE2

To install it for all users below `/usr/local`, or somewhere else with `--prefix`:

    cargo build --release -p meld       # as yourself
    sudo tools/install.sh

`/usr/local/bin` usually comes before `/usr/bin` in `PATH`, so that `meld` then is this version, and Meld of the
distribution remains installed.  `--prefix /usr` would overwrite files of its package.

## Use with git

As with the original, for example:

    git config --global diff.tool meld
    git config --global merge.tool meld

## Tests

`tools/test.sh [PACKAGE...]` runs the tests of the Rust packages.  Many compare with the original, which must be
installed as `/usr/bin/meld` (3.24.1).  These compare whole programs, by pictures, output and files:

* `tools/scenarios.py`: many situations
* `tools/git_tools.py`: `git difftool` and `git mergetool`
* `tools/command_line.py`: options, exit status, several instances
* `tools/wayland.py`: some situations in a Wayland session, also with scale 2 (needs `weston`)
* `tools/measure.py FILE FILE`: time and memory

`MELD_RUST` is the program to test, by default `target/debug/meld`.  All programs with windows run in
`tools/headless.sh`, isolated from the desktop.

## Source

* `crates/meld`: the application; `data` and `resources` have the files taken from the original
* `crates/meld-core`: comparison, merging, undo and others, without GTK
* `crates/meld-vc`: version control systems
* `crates/pyre`: Python's regular expressions, for text filters
* `reference`: the original
* `docs`: the plan, tasks, facts found out, and how modules were ported

## Licence

GPL 2 or later ([COPYING](COPYING)), like Meld, which is copyright of Stephen Kennedy, Kai
Willadsen and others (see the files in `reference`).  `crates/pyre` and `crates/meld-core/src/unifieddiff.rs` are derived from Python
([LICENSE.python](LICENSE.python)).
