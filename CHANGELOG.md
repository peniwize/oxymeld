# Changes

## 1.2.0 (2026-12-30)

Oxymeld runs on Windows and macOS.  On Linux, nothing changes in the program.

* There is an installer for Windows 11, which contains everything that is needed.
* There are applications for macOS, for processors of Apple and of Intel, which contain everything that is needed.
* There is a package for Arch Linux.
* The list of checksums of a release, `SHA256SUMS`, is signed.  The README tells how to check a download.

## 1.1.0 (2026-12-30)

Settings, the command line and stored comparisons are the same as in 1.0.0.

* All code that depends on the operating system is in one module, with versions for Unix and Windows, as a preparation for
  macOS and Windows.  Nothing changes for users.
* The user interface uses GTK 4, libadwaita and GtkSourceView 5 instead of GTK 3 and GtkSourceView 4.  The editors, with
  the colours and curves that show changes, look and work as before; the window, menus, dialogs and lists have the widgets
  and the design of GTK 4, and follow the dark mode of the system.  See [docs/DIFFERENCES.md](docs/DIFFERENCES.md).
* The package for Ubuntu needs Ubuntu 24.04 or later, because 22.04 does not have these libraries.

## 1.0.0 (2026-12-29)

The first release: the features of Meld 3.24.1, rewritten in Rust.  See [docs/DIFFERENCES.md](docs/DIFFERENCES.md) for what is
different on purpose.
