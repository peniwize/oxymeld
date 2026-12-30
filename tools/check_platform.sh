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

# Check that only the platform modules depend on the operating system, and that the source compiles
# for others:
#   tools/check_platform.sh [TARGET...]
# This needs the standard library for these targets (e.g. `rustup target add`), but neither GTK nor a
# linker for them: nothing is linked, and the build scripts are told that the libraries exist.
cd "$(dirname "$0")/.." || exit 1
found=$(grep -rnE 'std::os::(unix|windows|fd)|libc::|cfg!?\((not\()?(unix|windows|target_os)' crates/*/src |
    grep -vE '^crates/[^/]+/src/platform(\.rs|/)')
[ -z "$found" ] || { echo "Outside of the platform modules:"; echo "$found"; exit 1; }

targets=("$@")
[ $# = 0 ] && targets=(x86_64-pc-windows-gnu aarch64-apple-darwin)
export PKG_CONFIG_ALLOW_CROSS=1
for library in CAIRO GDK_PIXBUF_2_0 GIO_2_0 GLIB_2_0 GOBJECT_2_0 GRAPHENE_GOBJECT_1_0 GTK4 GTKSOURCEVIEW_5 \
    LIBADWAITA_1 PANGO; do
    export "SYSTEM_DEPS_${library}_NO_PKG_CONFIG=1" "SYSTEM_DEPS_${library}_LIB=none"
done
for target in "${targets[@]}"; do
    echo "$target"
    nice -n 10 cargo check -q -j 6 --target "$target" --target-dir target/platform --workspace || exit 1
done
echo ok
