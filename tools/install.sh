#!/bin/bash
# SPDX-FileCopyrightText: 2026 The Oxymeld authors
# SPDX-License-Identifier: GPL-2.0-or-later
#
# This file is part of Oxymeld.
#
# This program is free software; you can redistribute it and/or modify it under the terms of the GNU General
# Public License as published by the Free Software Foundation; either version 2 of the License, or (at your
# option) any later version.
#
# This program is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the
# implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU General Public License
# for more details.
#
# You should have received a copy of the GNU General Public License along with this program.  If not, see
# <https://www.gnu.org/licenses/>.

# Build and install Oxymeld:
#   tools/install.sh [--prefix PREFIX] [--destdir DIR] [--meld-link] [--no-build]
#
# --prefix     where to install; /usr/local if not given
# --meld-link  also make it available as `meld`, for scripts and configurations that use this name
# --destdir    for packages: put everything below DIR, and do not update the caches of the system
# --no-build   use the program in target/release as it is
# As root, a program that has been built before is installed, so that nothing is built as root.
# tools/uninstall.sh removes everything again.
set -euo pipefail
prefix=/usr/local destdir='' link='' build=1
while [ $# -gt 0 ]; do
    case $1 in
        --prefix) prefix=${2:?} ; shift 2 ;;
        --destdir) destdir=$(realpath -m -- "${2:?}") ; shift 2 ;;
        --meld-link) link=1 ; shift ;;
        --no-build) build='' ; shift ;;
        *) echo "usage: $0 [--prefix PREFIX] [--destdir DIR] [--meld-link] [--no-build]" >&2; exit 2 ;;
    esac
done
case $prefix in /*) ;; *) echo "$0: the prefix must be an absolute path" >&2; exit 2 ;; esac
bin=$destdir$prefix/bin share=$destdir$prefix/share
if [ -n "$link" ] && { [ -e "$bin/meld" ] || [ -L "$bin/meld" ]; } && [ "$(readlink "$bin/meld")" != oxymeld ]; then
    echo "$0: $bin/meld exists and is another program; nothing has been installed" >&2
    exit 1
fi

cd "$(dirname "$0")/.."
target=$(realpath -m -- "${CARGO_TARGET_DIR:-target}")
if [ -n "$build" ] && { [ "$(id -u)" != 0 ] || [ ! -x "$target/release/oxymeld" ]; }; then
    cargo build --release --locked -p oxymeld --target-dir "$target"
else
    echo "Installing the program built at $(stat -c %y "$target/release/oxymeld")"
fi
id=io.github.peniwize.Oxymeld
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

file() { install -Dm644 -- "$1" "$2"; }
for document in AUTHORS COPYING THIRD-PARTY.txt LICENSES/*.txt; do
    file "$document" "$share/doc/oxymeld/$document"
done
cd crates/oxymeld/data
# Merge the translations into a file: TYPE TEMPLATE RESULT
merge() {
    GETTEXTDATADIRS=$PWD/gettext msgfmt "--$1" -d po --template "$2" -o "$tmp/merged"
    file "$tmp/merged" "$3"
}

install -Dm755 "$target/release/oxymeld" "$bin/oxymeld"
for style in meld-base meld-dark; do
    merge xml "styles/$style.style-scheme.xml.in" "$share/oxymeld/styles/$style.style-scheme.xml"
done
file "$id.gschema.xml" "$share/glib-2.0/schemas/$id.gschema.xml"
merge desktop "$id.desktop.in" "$share/applications/$id.desktop"
merge xml "$id.metainfo.xml.in" "$share/metainfo/$id.metainfo.xml"
merge xml "mime/$id.xml.in" "$share/mime/packages/$id.xml"
for icon in "scalable/apps/$id.svg" "symbolic/apps/$id-symbolic.svg"; do
    file "icons/hicolor/$icon" "$share/icons/hicolor/$icon"
done
file oxymeld.1 "$share/man/man1/oxymeld.1"
if [ -n "$link" ]; then
    ln -sfn oxymeld "$bin/meld"
    ln -sfn oxymeld.1 "$share/man/man1/meld.1"
fi

for lang in $(cat po/LINGUAS); do
    msgfmt -o "$tmp/mo" "po/$lang.po"
    file "$tmp/mo" "$share/locale/$lang/LC_MESSAGES/oxymeld.mo"
done

for page in help/C/*.*; do
    file "$page" "$share/help/C/oxymeld/${page##*/}"
done
file help/C/figures/Oxymeld.svg "$share/help/C/oxymeld/figures/Oxymeld.svg"
for lang in $(cat help/LINGUAS); do
    msgfmt -o "$tmp/$lang.mo" "help/$lang/$lang.po"
    mkdir "$tmp/$lang"
    itstool -m "$tmp/$lang.mo" --lang "$lang" -o "$tmp/$lang" help/C/*.*
    for page in "$tmp/$lang"/*; do
        file "$page" "$share/help/$lang/oxymeld/${page##*/}"
    done
    mkdir -p "$share/help/$lang/oxymeld/figures"
    ln -sfn ../../../C/oxymeld/figures/Oxymeld.svg "$share/help/$lang/oxymeld/figures/Oxymeld.svg"
done

[ -z "$destdir" ] || exit 0
update() { ! command -v "$1" >/dev/null || "$@"; }
update glib-compile-schemas "$share/glib-2.0/schemas"
update gtk-update-icon-cache -q -t -f "$share/icons/hicolor"
update update-desktop-database -q "$share/applications"
# Without it, stored comparisons are not recognised.
update update-mime-database "$share/mime"
