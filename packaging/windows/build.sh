#!/bin/bash
# Make an installer for Windows, in the folder dist: packaging/windows/build.sh [--no-build]
#
# Run it on Windows, in the UCRT64 environment of MSYS2 (https://www.msys2.org), with these packages:
#   pacman -S --needed git mingw-w64-ucrt-x86_64-{rust,gcc,pkgconf,gtksourceview5,libadwaita,gettext-tools,itstool,nsis}
#
# The installer contains GTK and everything else that is needed, as MSYS2 has it.  The file PACKAGES.txt in it
# tells which versions these are, and where their source code is; the licences are beside it.
set -euo pipefail
cd "$(dirname "$0")/../.."
[ "${MSYSTEM:-}" = UCRT64 ] || { echo "$0: this needs the UCRT64 environment of MSYS2" >&2; exit 1; }
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
[ "${1:-}" = --no-build ] || cargo build --release --locked -p oxymeld

root=$MINGW_PREFIX
work=$PWD/target/pkg/windows stage=$PWD/target/pkg/windows/files
rm -rf "$stage"
mkdir -p "$stage" dist
tools/install.sh --no-build --prefix / --destdir "$stage"
# The help is read on the web, and the rest is for desktops of Linux.  (To MSYS2, `oxymeld` is also `oxymeld.exe`.)
rm -rf "$stage/bin/oxymeld" "$stage"/share/{applications,help,man,metainfo,mime}
install -Dm755 target/release/oxymeld.exe "$stage/bin/oxymeld.exe"

# Copy files and folders of MSYS2, given relative to its root
copy() {
    local path
    for path in "$@"; do
        mkdir -p "$stage/$(dirname "$path")"
        cp -r "$root/$path" "$stage/$path"
    done
}
# For D-Bus, which gives the files to a program that already runs, and for starting other programs
copy bin/{gdbus,gspawn-win64-helper,gspawn-win64-helper-console}.exe
# For the formats of pictures
copy $(cd "$root" && ls lib/gdk-pixbuf-2.0/*/loaders.cache lib/gdk-pixbuf-2.0/*/loaders/*.dll)
# All libraries that these need, except for those of Windows
find "$stage" -name '*.exe' -o -name '*.dll' | while read -r file; do ldd "$file"; done |
    sed -n "s,.* => \($root/bin/.*\.dll\) .*,\1,p" | sort -u >"$work/libraries"
cp $(cat "$work/libraries") "$stage/bin/"
ls "$stage"/bin/{oxymeld.exe,libgtk-4-1.dll,libadwaita-1-0.dll,libgtksourceview-5-0.dll}

copy share/glib-2.0/schemas/org.gtk.gtk4.Settings.{ColorChooser,Debug,EmojiChooser,FileChooser}.gschema.xml
glib-compile-schemas --strict "$stage/share/glib-2.0/schemas"
copy share/gtksourceview-5 share/icons/hicolor/index.theme share/icons/Adwaita/{index.theme,symbolic,scalable}
for language in $(cat crates/oxymeld/data/po/LINGUAS); do
    for domain in glib20 gtk40 gtksourceview-5 libadwaita; do
        file=share/locale/$language/LC_MESSAGES/$domain.mo
        [ ! -e "$root/$file" ] || copy "$file"
    done
done

# Licences, and where to get the source code; the two files are generated and not from a package
packages=$(cd "$stage" && find . -type f ! -name loaders.cache ! -name gschemas.compiled | sed "s,^\.,$root," | while read -r file; do
    [ ! -e "$file" ] || echo "$file"
done | xargs pacman -Qqo | sort -u)
{
    echo "Oxymeld $version for Windows contains files of these packages of MSYS2."
    echo "Their source code is at the given places; the licences are in the folder share/licenses."
    echo
    for package in $packages; do
        # The database of pacman: asking it for every package would take minutes.
        IFS='|' read -r number base <<<"$(awk -v ORS= '/^%VERSION%/ { getline; print $0 "|" } /^%BASE%/ { getline; print }' \
            "/var/lib/pacman/local/$package"-[0-9]*/desc)"
        echo "$package $number"
        echo "    https://repo.msys2.org/mingw/sources/$base-$number.src.tar.zst"
        folder=$root/share/licenses/${package#mingw-w64-ucrt-x86_64-}
        [ ! -d "$folder" ] || { mkdir -p "$stage/share/licenses"; cp -r "$folder" "$stage/share/licenses/"; }
    done
} >"$stage/share/doc/oxymeld/PACKAGES.txt"
sed -i 's/$/\r/' "$stage/share/doc/oxymeld/PACKAGES.txt"
strip --strip-unneeded "$stage"/bin/*.{dll,exe}

# What the uninstaller deletes: only these files, and folders if nothing else is in them
cd "$stage"
find . -type f | LC_ALL=C sort | sed 's,^\./,,; s,/,\\,g; s,.*,!insertmacro remove "&",' >"$work/uninstall.nsh"
find . -mindepth 1 -type d | LC_ALL=C sort -r | sed 's,^\./,,; s,/,\\,g; s,.*,RMDir "$INSTDIR\\&",' >>"$work/uninstall.nsh"
size=$(du -sk . | cut -f1)
cd - >/dev/null
makensis -V2 -INPUTCHARSET UTF8 "-DVERSION=$version" "-DSIZE=$size" "-DFILES=$(cygpath -w "$stage")" \
    "-DUNINSTALL=$(cygpath -w "$work/uninstall.nsh")" "-DOUTPUT=$(cygpath -w "$PWD/dist/oxymeld-$version-windows-x86_64.exe")" \
    packaging/windows/oxymeld.nsi
(cd dist && sha256sum "oxymeld-$version-windows-x86_64.exe")
