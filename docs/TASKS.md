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
- [ ] BufferLines, Syncpoints, copy2/copytree, unified diff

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
- [~] Preferences, image comparison (agent)

## Phase 4: file comparison
- [~] Shared widgets: file button, path label, message area, link map, chunk map, diff grid
- [ ] filediff, action gutter, line numbers, find bar, status bar, selectors, patch dialog, BufferLines, Syncpoints

## Phase 5: other views
- [~] tree, cell renderers, folder comparison (agent)
- [ ] version control view, commit/push dialogs
- [ ] Packaging: merge the translations into the style schemes, desktop, metainfo and MIME files
