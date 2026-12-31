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

# Make an application for macOS, in the folder dist: packaging/macos/build.sh [--no-build]
#
# Run it on macOS.  It needs GTK with native windows, not those of X11; from MacPorts (https://www.macports.org):
#   sudo port install rust cargo pkgconfig gettext itstool coreutils adwaita-icon-theme librsvg \
#       glib2 +quartz gtk4 +quartz gtksourceview5 +quartz libadwaita
# If the Command Line Tools are older than the system, add use_xcode=yes to use the compiler of Xcode.
#
# The application contains GTK and everything else that is needed.  The file PACKAGES.txt in it tells which versions
# these are, and where their source code is; the licences are beside it.  They come from the source code, which is
# downloaded once to target/pkg/sources.
# It runs on the processor and the version of macOS that it was made on, or a later version.
# Set IDENTITY to the name of a certificate to sign it; without one macOS refuses to open a
# downloaded copy until the user allows it in the settings.
set -euo pipefail
cd "$(dirname "$0")/../.."
[ "$(uname)" = Darwin ] || { echo "$0: this needs macOS" >&2; exit 1; }
root=$(pkg-config --variable=prefix gtk4)
export PATH="$root/libexec/gnubin:$PATH" LIBRARY_PATH="$root/lib${LIBRARY_PATH:+:$LIBRARY_PATH}"
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-$(sw_vers -productVersion | cut -d. -f1).0}"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
case " $(pkg-config --variable=targets gtk4) " in *" macos "*) ;; *) echo "$0: GTK has no native windows" >&2; exit 1 ;; esac
[ "${1:-}" = --no-build ] || cargo build --release --locked -p oxymeld

work=$PWD/target/pkg/macos
app=$work/Oxymeld.app
contents=$app/Contents resources=$app/Contents/Resources frameworks=$app/Contents/Frameworks
rm -rf "$work"
mkdir -p "$contents/MacOS" "$frameworks" "$resources" dist
tools/install.sh --no-build --prefix / --destdir "$work/files"
mv "$work/files/bin/oxymeld" "$contents/MacOS/oxymeld"
mv "$work/files/share" "$resources/share"
# The help is read on the web, and the rest is for desktops of Linux.
rm -rf "$work/files" "$resources"/share/{applications,help,man,metainfo,mime}
cp crates/oxymeld/data/macos/oxymeld.icns "$resources/"
sed "s/@VERSION@/$version/g; s/@SYSTEM@/$MACOSX_DEPLOYMENT_TARGET/" packaging/macos/Info.plist >"$contents/Info.plist"
plutil -lint -s "$contents/Info.plist"
: >"$work/sources"

# Loaders for the formats of pictures, except for HEIF, which would need large libraries
loaders=$(pkg-config --variable=gdk_pixbuf_moduledir gdk-pixbuf-2.0)
for loader in "$loaders"/*.so "$loaders"/*.dylib; do
    case $loader in *\** | *heif* | *avif* | *jxl*) continue ;; esac
    cp "$loader" "$frameworks/"
    echo "$loader" >>"$work/sources"
done

# All libraries that these need, except for those of macOS
libraries() { otool -L "$1" | sed -n '2,$s/^[[:space:]]*\(.*\) (compat.*/\1/p' | grep -vE '^(/usr/lib|/System)/' || true; }
add() {
    local file=$1 from=$2 library path
    for library in $(libraries "$file"); do
        case $library in
            @rpath/* | @loader_path/*) path=$(dirname "$from")/${library##*/} ;;
            *) path=$library ;;
        esac
        [ ! -e "$frameworks/${library##*/}" ] || continue
        [ -e "$path" ] || { echo "$0: $library, for $from, was not found" >&2; exit 1; }
        cp -L "$path" "$frameworks/${library##*/}"
        chmod u+w "$frameworks/${library##*/}"
        echo "$path" >>"$work/sources"
        add "$path" "$path"
    done
}
add "$contents/MacOS/oxymeld" "$root/lib/x"
for loader in $(cat "$work/sources"); do add "$loader" "$loader"; done
ls "$frameworks"/libgtk-4.*.dylib "$frameworks"/libadwaita-1.*.dylib "$frameworks"/libgtksourceview-5.*.dylib
# They find each other in the application.
for file in "$contents/MacOS/oxymeld" "$frameworks"/*; do
    changes=()
    for library in $(libraries "$file"); do
        changes+=(-change "$library" "@executable_path/../Frameworks/${library##*/}")
    done
    case $file in *.dylib) changes+=(-id "@executable_path/../Frameworks/${file##*/}") ;; esac
    chmod u+w "$file"
    strip -S -x "$file" 2>/dev/null || true
    [ ${#changes[@]} = 0 ] || install_name_tool "${changes[@]}" "$file" 2>/dev/null
done
GDK_PIXBUF_MODULEDIR=$loaders gdk-pixbuf-query-loaders $(grep "^$loaders/" "$work/sources") |
    sed "s,\"$loaders/,\"@executable_path/../Frameworks/,; /^#/d" >"$resources/loaders.cache"

# The fonts of macOS
cat >"$resources/fonts.conf" <<'END'
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
	<dir>/System/Library/Fonts</dir>
	<dir>/Library/Fonts</dir>
	<dir>~/Library/Fonts</dir>
	<cachedir prefix="xdg">fontconfig</cachedir>
</fontconfig>
END

# Copy files and folders, given relative to the root of the libraries
copy() {
    local path
    for path in "$@"; do
        mkdir -p "$resources/$(dirname "$path")"
        cp -RL "$root/$path" "$resources/$path"
        find "$root/$path" -type f | head -n 1 >>"$work/sources"
    done
}
copy share/glib-2.0/schemas/org.gtk.gtk4.Settings.{ColorChooser,Debug,EmojiChooser,FileChooser}.gschema.xml
glib-compile-schemas --strict "$resources/share/glib-2.0/schemas"
copy share/gtksourceview-5 share/icons/hicolor/index.theme share/icons/Adwaita/{index.theme,symbolic,scalable}
for language in $(cat crates/oxymeld/data/po/LINGUAS); do
    for domain in glib20 gtk40 gtksourceview-5 libadwaita; do
        file=share/locale/$language/LC_MESSAGES/$domain.mo
        [ ! -e "$root/$file" ] || copy "$file"
    done
done

# The texts of the licences of a package of MacPorts, which it does not install
licences() {
    local package=$1 file hash folder found=
    while read -r file hash; do
        # Only the changes by MacPorts have no licence of their own.
        case $file in *.diff | *.patch | *.diff.* | *.patch.*) continue ;; esac
        if ! echo "$hash  $sources/$file" | shasum -a 256 -c --status 2>/dev/null; then
            mkdir -p "$sources/$(dirname "$file")"
            curl -fsSL --retry 3 -o "$sources/$file" "https://distfiles.macports.org/$file"
            echo "$hash  $sources/$file" | shasum -a 256 -c --status || { echo "$0: $file is damaged" >&2; return 1; }
        fi
        folder=$resources/share/licenses/$package
        while read -r text; do
            mkdir -p "$folder"
            tar -xOf "$sources/$file" "$text" >"$folder/$(echo "$text" | cut -d/ -f2- | tr / -)"
            found=1
        done < <(tar -tf "$sources/$file" | grep -iE '^[^/]+/([^/]+/)?(LICEN[CS]ES?/[^/]+|(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)[^/]*)$' |
            grep -vE '\.(c|h|py|rs|in|am|m4|html|xml|cmake|sh)$')
    done < <(port -q distfiles "$package" | sed -n 's,^\[.*\] .*/distfiles/,,p; s/^ sha256: /sha256 /p' | paste -s -d ' \n' - | sed 's/ sha256 / /')
    [ -n "$found" ] || { echo "$0: no licence found for $package" >&2; return 1; }
}
sources=$PWD/target/pkg/sources

if command -v port >/dev/null; then
    packages=$(port -q provides $(sort -u "$work/sources") | sed 's/.* is provided by: //' | sort -u)
    {
        echo "Oxymeld $version for macOS contains files of these packages of MacPorts."
        echo "The licences are in the folder share/licenses.  The source code is at the given places, and changes by MacPorts at"
        echo "https://github.com/macports/macports-ports"
        echo
        for package in $packages; do
            port -q installed "$package" | sed -n 's/^ *\([^ ]*\) @\([^ ]*\) (active).*/\1 \2/p'
            echo "    License: $(port -q info --line --license "$package")"
            echo "    https://distfiles.macports.org/$(port -q info --line --name "$package")/"
            echo "    $(port -q info --line --homepage "$package")"
        done
    } >"$resources/share/doc/oxymeld/PACKAGES.txt"
    for package in $packages; do licences "$package"; done
fi

# On computers with a processor of Apple, programs without any signature do not start.
sign() { codesign --force --sign "${IDENTITY:--}" ${IDENTITY:+--options runtime --timestamp} "$@"; }
sign "$frameworks"/*
sign "$app"
codesign --verify --deep --strict "$app"

name=oxymeld-$version-macos-$(uname -m)
mkdir "$work/image"
cp -R "$app" "$work/image/"
ln -s /Applications "$work/image/Applications"
hdiutil create -quiet -ov -volname "Oxymeld $version" -srcfolder "$work/image" -format UDZO "dist/$name.dmg"
(cd dist && shasum -a 256 "$name.dmg")
