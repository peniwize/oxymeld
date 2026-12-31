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

# Build and run the tests that work on Windows (in the UCRT64 environment of MSYS2) and macOS.
#
# The others compare with Meld: run them on Linux with tools/test.sh.  Some tests open windows, so this needs a
# desktop: an SSH session on Windows does not have one.  Do not use other windows meanwhile: the tests need the
# keyboard focus.
cd "$(dirname "$0")/.." || exit 1
data=$(mktemp -d) || exit 1
trap 'rm -rf "$data"' EXIT
folder=$data
case $(uname) in
    Darwin) LIBRARY_PATH=$(pkg-config --variable=libdir gtk4)${LIBRARY_PATH:+:$LIBRARY_PATH} && export LIBRARY_PATH ;;
    *) folder=$(cygpath -m "$data") ;;
esac
export XDG_DATA_HOME="$folder/data" XDG_CONFIG_HOME="$folder/config" XDG_CACHE_HOME="$folder/cache"
export GSETTINGS_BACKEND=memory MELD_HEADLESS=1
failed=0
run() {
    cargo test --locked "$@" || failed=1
}
run -p oxymeld-core --lib --test undo
run -p oxymeld-vc --lib --test native
run -p pyre --test limits
run -p oxymeld --lib --test dialogs --test tabs
[ $failed = 0 ] && echo "All tests passed." || echo "Some tests FAILED."
exit $failed
