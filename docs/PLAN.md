# Oxymeld: root plan

This is the overarching plan.  Read this first when resuming.  Detailed task state is in
[TASKS.md](TASKS.md); facts found by research (with their evidence) are in [FACTS.md](FACTS.md).

## Goals

* All features of Meld 3.24.1, working in the same way except for corrected mistakes.
* The editors, and how they show changes and conflicts, look and work as much like Meld as possible.  The rest of the
  user interface has all functions of Meld, but uses the widgets and design guidelines of GTK 4.
* Faster and more stable, able to handle extremely large files, and with less memory where possible.
* A drop-in replacement, above all for `git difftool` and `git mergetool`.
* Behaviour is checked against the original with tests, never assumed.
* Progress is documented here and in the task list, so that work can be resumed at any time.

## Name, licence and packages

Oxymeld has its own name and icon.  The "About" dialog says that it is inspired by Meld, with links to Meld and credits for its
authors.  The command `meld` is an optional link.  There are packages for Ubuntu, Fedora,
Arch Linux and Flatpak, an installer for Windows and applications for macOS.

Decisions: the copyright notices stay, because the GPL depends on copyright and requires that the notices of the Meld authors
are kept.  The application ID `io.github.peniwize.Oxymeld` belongs to the repository https://github.com/peniwize/oxymeld.

## Reference

* Meld 3.24.1, upstream commit `ccd728f4f3fdcd8917d5f72efc6ceb5a02ae7734`
  (`git clone --branch 3.24.1 https://gitlab.gnome.org/GNOME/meld.git`).
* The Fedora package `meld-3.24.1-1.fc45` has byte-identical `.py` files, so `/usr/bin/meld` is the
  behavioural oracle.
* Upstream's own suite: 176 tests, all passing here (baseline).

## Architecture decisions

| Decision | Reason |
| --- | --- |
| GTK 4.14, libadwaita 1.5, GtkSourceView 5.12 or later | GTK 3 only gets corrections, and GTK 4 is the better base for macOS and Windows.  These versions are in Ubuntu 24.04, the oldest system with packages.  Version 1.0.0 used GTK 3, like Meld. |
| Widgets are made in Rust, not from `.ui` files | Most widgets of the files of Meld do not exist in GTK 4. |
| Reuse upstream icons, styles, gschema, translations | These define much of the UI; reusing them avoids divergence. |
| `crates/oxymeld-core`: no GTK | Diff engine, filters, VC, undo etc. are testable in seconds and against the Python code. |
| `crates/oxymeld`: the GTK application | Thin port of the widget classes. |
| `oxymeld_core::platform`: what depends on the system | macOS and Windows need changes in one place only, and the compiler can check them on Linux. |
| Differential tests against the Python modules | Equality with the oracle is checked, not assumed. |

## Phases

1. Setup, reference, plan.
2. `oxymeld-core`: matchers, merge, filters, misc, undo, VC back ends, with differential tests.
3. Application shell: CLI, window, tabs, settings, preferences.
4. File comparison (2/3 pane), gutters, link map, chunk map, find bar, patches, save paths.
5. Folder comparison, version control view, image comparison, new-comparison tab.
6. `git difftool` / `git mergetool` end-to-end tests on both implementations.
7. Large files and memory: measure against Python, then optimise.
8. Packaging (binary, desktop file, schema, icons, locale, man page), final parity audit.
9. Platform module.
10. GTK 4.

## State

All phases are done (1 to 8 on 2026-12-29, the others on 2026-12-30).  Differences that remain, and those made on purpose, are in
[DIFFERENCES.md](DIFFERENCES.md).  To check everything after a change: `tools/test.sh`, then with `OXYMELD` set to
the release program `tools/scenarios.py`, `tools/command_line.py`, `tools/git_tools.py` and
`tools/wayland.py`.  Known gaps in what has been
tested:

* Since the port to GTK 4, pictures are compared by eye and not by the pixel.  Those of the version control view were made
  for git only, not the other systems.
* The tests draw in software; one picture was compared with OpenGL.  With Vulkan
  and a card of NVIDIA, 62 starts in a Wayland session without a screen were correct.
* Pushing was not tried from the real window, and conflicts were not tested with Darcs.
* Only on Fedora 45; most of it with X11, and the main situations with Wayland (`tools/wayland.py`, in Weston, not
  KWin or Mutter).
* Windows: used by hand in Windows 11 in a virtual machine, not on a real computer.  macOS: used by hand on a
  computer with a processor of Intel and macOS 11, and on one with an M1 and macOS 12, not with a later macOS.
  On both, version control was tried with git only, and the comparisons with the original do not run there.
* Arch Linux: the package was used in a container only.  Arch replaces its libraries all the time, so the package of a
  release can stop working after an update; one that is built on the computer itself, from `dist/aur`, does not.
* The version control test compares with a corrected original; see DIFFERENCES.md.

## Running tests beside other work

* Start every GUI program, of either version, through `tools/headless.sh`, which isolates it from the desktop.
* Send input with xdotool or AT-SPI inside that sandbox only.  Never use ydotool: it acts on the whole system.
* Keep the machine usable: low priority (`nice`), and builds that leave some threads free.

## Version control

Commit each finished and tested step, on `main`.
