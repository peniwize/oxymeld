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

# Build and run the tests that work on Windows, in the UCRT64 environment of MSYS2.
#
# The others compare with Meld or need Unix: run them on Linux with tools/test.sh.  Some tests open windows, so
# this needs a desktop: an SSH session does not have one.
cd "$(dirname "$0")/.." || exit 1
data=$(mktemp -d) || exit 1
trap 'rm -rf "$data"' EXIT
XDG_DATA_HOME=$(cygpath -m "$data/data")
XDG_CONFIG_HOME=$(cygpath -m "$data/config")
XDG_CACHE_HOME=$(cygpath -m "$data/cache")
export XDG_DATA_HOME XDG_CONFIG_HOME XDG_CACHE_HOME GSETTINGS_BACKEND=memory MELD_HEADLESS=1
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
