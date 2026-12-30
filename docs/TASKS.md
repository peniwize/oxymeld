# Task list

Status: `[ ]` open, `[~]` in progress, `[x]` done **and verified**.

## Phase 1: setup
- [x] Toolchain and -devel packages installed (dnf)
- [x] Reference source cloned, compared with the installed package, upstream tests run (176 pass)
- [x] GTK3/GtkSourceView 4 binding spike builds and runs
- [x] Workspace created

## Phase 2: meld-core
- [x] matchers/myers, matchers/diffutil, matchers/merge (random and upstream cases equal to the original)
- [x] undo, task scheduler, command line parser (compared with the original), shorten_names, calc_syncpoint
- [x] pyre: Python-compatible regular expressions, filters (port of CPython's matcher; 25 tests, 3 million random cases)
- [x] meld-vc: version control back ends (48 tests against the original on real repositories)
  - Fixed on purpose: Darcs and CVS repositories are recognised (the original's checks always fail)
  - Kept: the original's assignment of the sides of Subversion conflicts, although it looks wrong
- [x] BufferLines, Syncpoints (covered by tests/filediff.rs), unified diff (400 random cases equal to difflib)
- [~] copy2/copytree (folder agent)

## Phase 3: GUI foundation (`crates/meld`)
- [x] Resources in the binary, template signal handlers, subclassing of GtkSourceView (tests/foundation.rs)
- [x] tools/headless.sh: isolated display, input, D-Bus, home directory and settings for all GUI tests
- [x] conf, settings, style (tests/settings.rs: all schemes, light and dark, equal)
- [x] sourceview (tests/sourceview.rs: 7 states, pixels equal), NotebookLabel
- [~] buffer: written; file monitoring, labels and undo actions have no test yet
- [x] MeldDoc interface, notebook, accelerators, saved window state (tests/tabs.rs)
- [x] Recent comparisons and their selector (tests/recent.rs: shared with the original, both ways)
- [x] tools/compare.py: same input to both programs in sandboxes, pictures compared pixel by pixel
- [x] Main window, new comparison tab, menus (compared: start, two tabs, menu)
- [~] Application and command line (compared: parsing; to do: errors, second instance, exit status)
- [x] Preferences, image comparison, external programs (tests/preferences.rs, external.rs, images.rs)

## Phase 4: file comparison
- [x] Shared widgets: file button, path label, message area, link map, chunk map, diff grid, gutter, find bar,
      status bar, selectors (pictures equal in tools/compare.py scenarios)
- [x] filediff: tests/filediff.rs does the same random operations in both versions (texts, changes,
      highlighting, actions, messages; also that a closed comparison is freed)
- [~] Patch dialog: written, not compared yet
- [ ] Pictures still to compare: patch dialog, copy menu of the gutter, external file change, link map wheel,
      dragging the chunk map, drag and drop, blank pane, right-to-left, translations
- [ ] Put the picture scenarios into a script that can be repeated

## Phase 4b: git
- [x] `git difftool` and `git mergetool`: tools/git_tools.py, 15 scenarios (a usual configuration, git's built-in
      support, automatic merge, folders, several files, unsaved changes) equal in pictures, output, exit status, files

## Phase 5: other views
- [~] tree, cell renderers, folder comparison (agent)
- [ ] version control view, commit/push dialogs
- [ ] Packaging: merge the translations into the style schemes, desktop, metainfo and MIME files
