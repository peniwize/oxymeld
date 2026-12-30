#!/bin/bash
# Build and install Meld: tools/install.sh [--prefix PREFIX] [--destdir DIR]
#
# Installs what the build system of the original (meson.build) installs, except for the Python
# modules and the file with the resources, which are both in the program.  With --destdir, for
# packages, everything is put below DIR, and the caches of the system are not updated.
# As root, a program that has been built before is installed, so that nothing is built as root.
set -euo pipefail
prefix=/usr/local destdir=
while [ $# -gt 0 ]; do
    case $1 in
        --prefix) prefix=${2:?} ; shift 2 ;;
        --destdir) destdir=$(realpath -m -- "${2:?}") ; shift 2 ;;
        *) echo "usage: $0 [--prefix PREFIX] [--destdir DIR]" >&2; exit 2 ;;
    esac
done
case $prefix in /*) ;; *) echo "$0: the prefix must be an absolute path" >&2; exit 2 ;; esac

cd "$(dirname "$0")/.."
target=$(realpath -m -- "${CARGO_TARGET_DIR:-target}")
if [ "$(id -u)" = 0 ] && [ -x "$target/release/meld" ]; then
    echo "Installing the program built at $(stat -c %y "$target/release/meld")"
else
    cargo build --release -p meld --target-dir "$target"
fi
cd crates/meld/data
id=org.gnome.Meld
share=$destdir$prefix/share
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

file() { install -Dm644 -- "$1" "$2"; }
# Merge the translations into a file: TYPE TEMPLATE RESULT
merge() {
    GETTEXTDATADIRS=$PWD/gettext msgfmt "--$1" -d po --template "$2" -o "$tmp/merged"
    file "$tmp/merged" "$3"
}

install -Dm755 "$target/release/meld" "$destdir$prefix/bin/meld"
file COPYING "$share/meld/COPYING"
for style in meld-base meld-dark; do
    merge xml "styles/$style.style-scheme.xml.in" "$share/meld/styles/$style.style-scheme.xml"
done
file "$id.gschema.xml" "$share/glib-2.0/schemas/$id.gschema.xml"
sed "s/@icon@/$id/" "$id.desktop.in.in" >"$tmp/desktop"
merge desktop "$tmp/desktop" "$share/applications/$id.desktop"
# msgfmt finds out by the name of this file what is to be translated.
sed "s/@appid@/$id/" "$id.metainfo.xml.in.in" >"$tmp/$id.metainfo.xml.in"
merge xml "$tmp/$id.metainfo.xml.in" "$share/metainfo/$id.metainfo.xml"
merge xml "mime/$id.xml.in" "$share/mime/packages/$id.xml"
for icon in "scalable/apps/$id.svg" "symbolic/apps/$id-symbolic.svg"; do
    file "icons/hicolor/$icon" "$share/icons/hicolor/$icon"
done
file meld.1 "$share/man/man1/meld.1"

for lang in $(cat po/LINGUAS); do
    msgfmt -o "$tmp/mo" "po/$lang.po"
    file "$tmp/mo" "$share/locale/$lang/LC_MESSAGES/meld.mo"
done

for page in help/C/*.*; do
    file "$page" "$share/help/C/meld/${page##*/}"
done
file help/C/figures/Meld.svg "$share/help/C/meld/figures/Meld.svg"
for lang in $(cat help/LINGUAS); do
    msgfmt -o "$tmp/$lang.mo" "help/$lang/$lang.po"
    mkdir "$tmp/$lang"
    itstool -m "$tmp/$lang.mo" --lang "$lang" -o "$tmp/$lang" help/C/*.*
    for page in "$tmp/$lang"/*; do
        file "$page" "$share/help/$lang/meld/${page##*/}"
    done
    mkdir -p "$share/help/$lang/meld/figures"
    ln -sfn ../../../C/meld/figures/Meld.svg "$share/help/$lang/meld/figures/Meld.svg"
done

[ -z "$destdir" ] || exit 0
update() { ! command -v "$1" >/dev/null || "$@"; }
update glib-compile-schemas "$share/glib-2.0/schemas"
update gtk-update-icon-cache -q -t -f "$share/icons/hicolor"
update update-desktop-database -q "$share/applications"
# The original leaves this one to the user.  Without it, stored comparisons are not recognised.
update update-mime-database "$share/mime"
