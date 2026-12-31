# Task list

Status: `[ ]` open, `[~]` in progress, `[x]` done **and verified**.

## Phase 1: setup
- [x] Toolchain and -devel packages installed (dnf)
- [x] Reference source cloned, compared with the installed package, upstream tests run (176 pass)
- [x] GTK3/GtkSourceView 4 binding spike builds and runs
- [x] Workspace created

## Phase 2: oxymeld-core
- [x] matchers/myers, matchers/diffutil, matchers/merge (random and upstream cases equal to the original)
- [x] undo, task scheduler, command line parser (compared with the original), shorten_names, calc_syncpoint
- [x] pyre: Python-compatible regular expressions, filters (port of CPython's matcher; 25 tests, 3 million random cases)
- [x] oxymeld-vc: version control back ends (48 tests against the original on real repositories)
  - Fixed on purpose: Darcs and CVS repositories are recognised (the original's checks always fail)
  - Kept: the original's assignment of the sides of Subversion conflicts, although it looks wrong
- [x] BufferLines, Syncpoints (covered by tests/filediff.rs), unified diff (400 random cases equal to difflib)
- [x] copy2/copytree (400 cases equal, tests/folders.rs)

## Phase 3: GUI foundation (`crates/oxymeld`)
- [x] Resources in the binary, template signal handlers, subclassing of GtkSourceView (tests/foundation.rs)
- [x] tools/headless.sh: isolated display, input, D-Bus, home directory and settings for all GUI tests
- [x] conf, settings, style (tests/settings.rs: all schemes, light and dark, equal)
- [x] sourceview (tests/sourceview.rs: 7 states, pixels equal), NotebookLabel
- [x] buffer: undo is compared by tests/filediff.rs, labels by tools/command_line.py, file monitoring by the scenarios
      file-changed, file-changed-edited, file-replaced, file-saved, file-deleted
- [x] MeldDoc interface, notebook, accelerators, saved window state (tests/tabs.rs)
- [x] Recent comparisons and their selector (tests/recent.rs: shared with the original, both ways)
- [x] tools/compare.py: same input to both programs in sandboxes, pictures compared pixel by pixel
- [x] Main window, new comparison tab, menus (compared: start, two tabs, menu)
- [x] Application and command line (tools/command_line.py: parsing, errors, second instance, exit status, signals)
- [x] Preferences, image comparison, external programs (tests/preferences.rs, external.rs, images.rs)

## Phase 4: file comparison
- [x] Shared widgets: file button, path label, message area, link map, chunk map, diff grid, gutter, find bar,
      status bar, selectors (pictures equal in tools/compare.py scenarios)
- [x] filediff: tests/filediff.rs does the same random operations in both versions (texts, changes,
      highlighting, actions, messages; also that a closed comparison is freed)
- [x] Patch dialog (pictures, copied and saved patch equal)
- [x] Drag and drop of files: seven `drop-` scenarios
- [x] tools/scenarios.py: all scenarios equal, including version control

## Phase 4b: git
- [x] `git difftool` and `git mergetool`: tools/git_tools.py, 15 scenarios (a usual configuration, git's built-in
      support, automatic merge, folders, several files, unsaved changes) equal in pictures, output, exit status, files
- [x] Wayland, also with scale 2: tools/wayland.py, 11 scenarios, 19 pictures equal

## Phase 5: other views
- [x] tree, cell renderers, folder comparison (tests/dirdiff.rs, tests/folders.rs, 40 picture scenarios)
- [x] version control view, commit and push dialogs, message history (tests/vcview.rs: random repositories of git, hg,
      bzr, svn, cvs, darcs)
- [x] Packaging: tools/install.sh installs the same files, byte for byte, as `meson install` of the original (except for the
      program and its resource file)

## Phase 6: Oxymeld
- [x] Own name, version, application ID, icon, "About" dialog, settings (copied from Meld once), help, translations
- [x] Optional command `meld`: package `oxymeld-meld-link`, or `tools/install.sh --meld-link`
- [x] Licences: notices in all source files, AUTHORS, COPYING, LICENSES, THIRD-PARTY.txt; `reuse lint` has no complaints
- [x] README, CONTRIBUTING, CHANGELOG; `cargo fmt` and `cargo clippy` have no complaints
- [x] Packages for Ubuntu, Fedora and Flatpak (`packaging/build.sh`), installed and used in clean containers
      (`packaging/test.sh`: Ubuntu 22.04, 24.04, 26.04, Fedora 44, 45)

## Phase 7: platform module
- [x] `oxymeld_core::platform` (Unix, Windows) and `oxymeld/src/platform.rs`; `tools/check_platform.sh` type-checks
      `oxymeld-core` and `oxymeld-vc` for macOS and Windows; all tests, command line and git comparisons as before
- [x] Paths with drive letters and `\` in the version control back ends
- [x] Build, run and package on Windows (`packaging/windows/build.sh`, `tools/test_native.sh`)
- [x] Build, run and package on macOS (`packaging/macos/build.sh`, `tools/test_native.sh`)
- [x] Try it on a computer with a processor of Apple (M1, macOS 12)
- [ ] Try it with a current macOS
- [x] Package for Arch Linux (`packaging/arch`, `packaging/test.sh arch`); signed checksums (`packaging/sign.sh`)
- [ ] Publish it in the Arch User Repository, with the files in `dist/aur`, when the repository is public
- [ ] Sign the installer and the application, so that the systems do not warn

## Phase 8: GTK 4
The entries above about pixels that are equal and Ubuntu 22.04 are about version 1.0.0 with GTK 3.
- [x] Editors, link maps, overview maps and gutters (tests/filediff.rs: random operations; tests/sourceview.rs: 586 colours
      at places in the text and the maps, equal to the original)
- [x] Window, tabs, menus, focus (tests/tabs.rs), dialogs (tests/dialogs.rs), preferences (tests/preferences.rs), pictures
- [x] Folder comparison and version control view as lists of objects (tests/dirdiff.rs, tests/vcview.rs: random cases)
- [x] tools/command_line.py and tools/git_tools.py: equal; tools/scenarios.py (36) and tools/wayland.py (11): looked at
- [x] Time and memory of long files and large folders (FACTS.md)
- [x] Packages for Ubuntu, Fedora and Flatpak, installed and used in Ubuntu 24.04 and 26.04, Fedora 44 and 45, and as Flatpak
- [ ] Try it with screen readers
