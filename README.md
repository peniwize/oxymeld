# Oxymeld

Oxymeld is a visual diff and merge tool.  It compares two or three files or folders, lets you edit them and move
changes between them, and shows the changes in working copies of Git, Mercurial, Subversion, Bazaar, CVS and Darcs.

![Two versions of a file, side by side](docs/screenshot.png)

It is inspired by [Meld](https://meld.app/) 3.24.1 and works like it: the same editors, keys, settings and command
line, also for `git difftool` and `git mergetool`.  It is rewritten in Rust, to be faster and to handle very large files:

| Comparing two files | Meld 3.24.1 | Oxymeld |
| --- | --- | --- |
| 100,000 lines: changes are shown after | 18.2 s | 0.5 s |
| 1,000,000 lines: changes are shown after | not within 170 s | 2.8 s |
| 100,000 lines: memory | 268 MB | 126 MB |

(Measured with `tools/measure.py` on one computer; more in [docs/FACTS.md](docs/FACTS.md).)  Mistakes of the original that
are corrected, and other differences, are listed in [docs/DIFFERENCES.md](docs/DIFFERENCES.md).

**Oxymeld is an independent project.**  It is not made or supported by the developers of Meld or by GNOME.  Please
[report problems here](https://github.com/peniwize/oxymeld/issues), not to them.

## Install

Oxymeld and Meld can be installed at the same time.  At its first start, Oxymeld takes over the settings of Meld; after
that, both have their own.

* **Ubuntu** 24.04 or later: `sudo apt install ./oxymeld_1.2.0-1_amd64.deb`
* **Fedora**: `sudo dnf install ./oxymeld-1.2.0-1.fc45.x86_64.rpm`
* **Arch Linux**: `sudo pacman -U ./oxymeld-1.2.0-1-x86_64.pkg.tar.zst`
* **Flatpak**: `flatpak install --user oxymeld-1.2.0.flatpak`
* **Windows** 11: start `oxymeld-1.2.0-windows-x86_64.exe`.  It installs for you, or, if you are an administrator and
  choose it, for all users.
* **macOS**: open `oxymeld-1.2.0-macos-arm64.dmg` (Apple processors, macOS 12 or later) or
  `oxymeld-1.2.0-macos-x86_64.dmg` (Intel processors, macOS 11 or later) and move Oxymeld to the applications.
* **From source**: see below

The programs for Windows and macOS are not signed.  Windows warns before it opens the installer.  macOS refuses to open
Oxymeld at first; after that, allow it with "Open Anyway" in the settings for security, as
[Apple explains](https://support.apple.com/en-us/102445).

### Check the download (optional)

Each release has a list of checksums, `SHA256SUMS`, and since 1.2.0 its signature, `SHA256SUMS.sig`.  Download both into
the folder with the package, together with the public key of Oxymeld,
[oxymeld-release-key.signers](packaging/oxymeld-release-key.signers).  In a terminal in this folder (on Windows the
Command Prompt, not PowerShell), first check that the list is genuine:

    ssh-keygen -Y verify -f oxymeld-release-key.signers -I oxymeld -n file -s SHA256SUMS.sig < SHA256SUMS

This must answer `Good "file" signature for oxymeld with ED25519 key SHA256:eJdVRbrcvE0GCzyhAcC2RHKRrKuBMloWMrS5FtzBgZ4`.
Then compare the package with the list:

* **Linux**: `sha256sum --check --ignore-missing SHA256SUMS`
* **macOS**: `shasum -a 256 --check --ignore-missing SHA256SUMS`
* **Windows**: `certutil -hashfile oxymeld-1.2.0-windows-x86_64.exe SHA256` must show the same checksum as the list.

### The command `meld` (optional, on Linux)

To use Oxymeld wherever `meld` is called, install the package `oxymeld-meld-link`, which replaces the one of Meld, or use
the option `--meld-link` when installing from source.

### Use with Git

Git knows how to start Meld; tell it to start Oxymeld instead:

    git config --global merge.tool meld
    git config --global mergetool.meld.path oxymeld
    git config --global diff.tool meld
    git config --global difftool.meld.path oxymeld

If you have set `mergetool.meld.cmd` or `difftool.meld.cmd`, change the name of the program there.  With Flatpak, the path is
`~/.local/share/flatpak/exports/bin/io.github.peniwize.Oxymeld`.

On Windows, this works in terminals that were opened after the installation.  On macOS, use the path
`/Applications/Oxymeld.app/Contents/MacOS/oxymeld`.

The Flatpak version contains Git, but no other version control system, and it does not take over the settings of Meld.

## Build from source

Needed: Rust 1.92 or later, a C compiler, the development files of GTK 4.14, libadwaita 1.5 and GtkSourceView 5.12 (or
later), `gettext` and `itstool`.  The linker `mold` is used on x86-64; without it, set `RUSTFLAGS=-Cdebuginfo=0`, which
replaces the options in `.cargo/config.toml`.

    sudo dnf install cargo mold gtksourceview5-devel libadwaita-devel gettext itstool        # Fedora
    sudo apt install cargo-1.97 mold libgtksourceview-5-dev libadwaita-1-dev libglib2.0-dev-bin gettext itstool   # Ubuntu

    cargo run --release -p oxymeld -- FILE1 FILE2      # try it without installing

    cargo build --release -p oxymeld                   # as yourself
    sudo tools/install.sh                              # to /usr/local; see the options at the top of the file
    sudo tools/uninstall.sh

`packaging/build.sh` makes the packages for Ubuntu, Fedora, Arch Linux and Flatpak; `packaging/test.sh` installs and starts them in clean
containers.

On Windows, build with [MSYS2](https://www.msys2.org/), and on macOS with [MacPorts](https://www.macports.org/).
`packaging/windows/build.sh` and `packaging/macos/build.sh` make the installer and the application; at the top, they tell
which packages they need.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md), which also explains the tests and the folders.

## Licence

Copyright © 2026 The Oxymeld authors.  Portions copyright © 2002–2024 Stephen Kennedy, Kai Willadsen and the other authors
of Meld.  See [AUTHORS](AUTHORS).

This program is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as
published by the Free Software Foundation, either version 2 of the License, or (at your option) any later version.  It is
distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of
MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See [COPYING](COPYING) for details.

Some parts also have other licences that are compatible with it: the texts are in [LICENSES](LICENSES), and those of the
libraries in [THIRD-PARTY.txt](THIRD-PARTY.txt).
