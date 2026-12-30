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

# Remove what tools/install.sh has installed: tools/uninstall.sh [--prefix PREFIX]
# Settings and the history of the users remain.
set -euo pipefail
prefix=/usr/local
case ${1:-} in
    --prefix) prefix=${2:?} ;;
    '') ;;
    *) echo "usage: $0 [--prefix PREFIX]" >&2; exit 2 ;;
esac
case $prefix in /*) ;; *) echo "$0: the prefix must be an absolute path" >&2; exit 2 ;; esac
share=$prefix/share id=io.github.peniwize.Oxymeld
for link in "$prefix/bin/meld:oxymeld" "$share/man/man1/meld.1:oxymeld.1"; do
    [ "$(readlink "${link%:*}")" != "${link##*:}" ] || rm -f -- "${link%:*}"
done
rm -f -- "$prefix/bin/oxymeld" "$share/man/man1/oxymeld.1" "$share/glib-2.0/schemas/$id.gschema.xml" \
    "$share/applications/$id.desktop" "$share/metainfo/$id.metainfo.xml" "$share/mime/packages/$id.xml" \
    "$share/icons/hicolor/scalable/apps/$id.svg" "$share/icons/hicolor/symbolic/apps/$id-symbolic.svg" \
    "$share"/locale/*/LC_MESSAGES/oxymeld.mo
rm -rf -- "$share/oxymeld" "$share/doc/oxymeld" "$share"/help/*/oxymeld
update() { ! command -v "$1" >/dev/null || "$@"; }
update glib-compile-schemas "$share/glib-2.0/schemas"
update gtk-update-icon-cache -q -t -f "$share/icons/hicolor"
update update-desktop-database -q "$share/applications"
update update-mime-database "$share/mime"
