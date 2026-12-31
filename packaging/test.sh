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

# Install the packages from the folder dist in clean containers, and use them: packaging/test.sh [deb|rpm|arch|flatpak]...
#
# Checks: installing, the version, a window with a comparison, git mergetool, translations, the files that the desktop
# needs, `oxymeld-meld-link` in the place of Meld, installing beside Meld, and removing.
set -uo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
dist=$PWD/dist
cores=$(nproc --all)
limit="nice -n 10 taskset -c 0-$((cores > 2 ? cores - 3 : 0))"
container="$limit podman run --rm -i --security-opt label=disable -v $dist:/dist:ro"

# What is checked inside of each container, once installed
read -r -d '' checks <<'IN'
fail() { echo "FAILED: $*"; exit 1; }
# Some versions of xvfb-run add the messages of the graphics driver to the output.
[ "$(xvfb-run -a oxymeld --version | tail -n 1)" = "oxymeld $version" ] || fail version
cd "$(mktemp -d)"
seq 100 >a; seq 100 | sed 's/^50$/fifty/' >b
MELD_SCREENSHOT_AND_EXIT=/tmp/shot.png xvfb-run -a dbus-run-session oxymeld a b 2>/tmp/log || fail "window: $(cat /tmp/log)"
[ "$(stat -c %s /tmp/shot.png)" -gt 10000 ] || fail picture
grep -i 'critical\|schema' /tmp/log && fail "messages"
LANG=C.UTF-8 LANGUAGE=de xvfb-run -a oxymeld --help >/tmp/help
[ -e /usr/share/locale/de/LC_MESSAGES/oxymeld.mo ] || fail translations
for file in applications/$id.desktop metainfo/$id.metainfo.xml mime/packages/$id.xml \
    icons/hicolor/scalable/apps/$id.svg glib-2.0/schemas/$id.gschema.xml help/de/oxymeld/index.page; do
    [ -e "/usr/share/$file" ] || fail "$file is missing"
done
gsettings list-keys $id | grep -qx wrap-mode || fail "settings"
# The program gsettings of GLib 2.80 lists inherited keys, but only gets them like this (2.88 also gets them directly):
gsettings get $id.Keys:/io/github/peniwize/Oxymeld/ wrap-mode >/dev/null || fail "getting settings"
grep -q x-meld-comparison /usr/share/mime/globs2 || fail "file type"
# git starts it as a merge tool.  A stand-in for the user: --auto-merge, then the file is saved by git's own means.
git init -q r && cd r && git config user.name t && git config user.email t@example.com
echo base >f && git add f && git commit -qm base && git checkout -qb other && echo theirs >f && git commit -qam 2
git checkout -q - && echo ours >f && git commit -qam 3 && git merge -q other >/dev/null 2>&1
git config merge.tool meld && git config mergetool.meld.path oxymeld && git config mergetool.meld.trustExitCode false
export MELD_SCREENSHOT_AND_EXIT=/tmp/merge.png
printf 'n\n' | xvfb-run -a dbus-run-session git mergetool >/tmp/log 2>&1
[ -s /tmp/merge.png ] || fail "git mergetool: $(cat /tmp/log)"
unset MELD_SCREENSHOT_AND_EXIT
IN
checks="id=io.github.peniwize.Oxymeld version=$version
$checks"

test_deb() {
    $container "docker.io/library/ubuntu:$1" bash -s <<IN
export DEBIAN_FRONTEND=noninteractive
rm -f /etc/dpkg/dpkg.cfg.d/excludes  # Containers leave out translations and manuals.
apt-get -qq update && apt-get -qq install -y --no-install-recommends xvfb xauth dbus git libglib2.0-bin >/dev/null 2>&1
apt-get -qq install -y /dist/oxymeld_${version}-1_amd64.deb >/tmp/install 2>&1 || { cat /tmp/install; exit 1; }
$checks
apt-get -qq install -y meld >/dev/null 2>&1 && [ -e /usr/bin/oxymeld ] || fail "beside Meld"
apt-get -qq install -y /dist/oxymeld-meld-link_${version}-1_all.deb >/dev/null 2>&1 || fail "link"
[ "\$(xvfb-run -a meld --version | tail -n 1)" = "meld 3.24.1 (Oxymeld ${version})" ] || fail "meld --version"
[ -e /usr/share/man/man1/meld.1.gz ] || fail "manual"
apt-get -qq purge -y oxymeld >/dev/null 2>&1
left=\$(find /usr/bin /usr/share -iname '*oxymeld*' -not -path '/usr/share/doc/*'); [ -z "\$left" ] || fail "left: \$left"
echo "deb on Ubuntu $1: ok"
IN
}

test_rpm() {
    $container "registry.fedoraproject.org/fedora:$1" bash -s <<IN
# Containers leave out translations and documentation.
rm -f /etc/rpm/macros.image-language-conf
sed -i /tsflags/d /etc/dnf/dnf.conf
dnf -q -y install xorg-x11-server-Xvfb xauth dbus-daemon git-core glib2 >/dev/null 2>&1
dnf -q -y install /dist/oxymeld-${version}-1.fc$1.x86_64.rpm >/tmp/install 2>&1 || { cat /tmp/install; exit 1; }
$checks
dnf -q -y install meld >/dev/null 2>&1 && [ -e /usr/bin/oxymeld ] || fail "beside Meld"
dnf -q -y install --allowerasing /dist/oxymeld-meld-link-${version}-1.fc$1.noarch.rpm >/dev/null 2>&1 || fail "link"
[ "\$(xvfb-run -a meld --version | tail -n 1)" = "meld 3.24.1 (Oxymeld ${version})" ] || fail "meld --version"
dnf -q -y remove oxymeld >/dev/null 2>&1
left=\$(find /usr/bin /usr/share -iname '*oxymeld*'); [ -z "\$left" ] || fail "left: \$left"
echo "rpm on Fedora $1: ok"
IN
}

test_arch() {
    $container docker.io/library/archlinux:latest bash -s <<IN
# Containers leave out translations and documentation.
sed -i /^NoExtract/d /etc/pacman.conf
pacman -Syu --disable-download-timeout --noconfirm --needed xorg-server-xvfb xorg-xauth dbus git >/dev/null 2>&1
pacman -U --disable-download-timeout --noconfirm /dist/oxymeld-${version}-1-x86_64.pkg.tar.zst >/tmp/install 2>&1 || { cat /tmp/install; exit 1; }
$checks
pacman -S --disable-download-timeout --noconfirm meld >/dev/null 2>&1 && [ -e /usr/bin/oxymeld ] || fail "beside Meld"
yes | pacman -U /dist/oxymeld-meld-link-${version}-1-any.pkg.tar.zst >/dev/null 2>&1 || fail "link"
[ "\$(xvfb-run -a meld --version 2>/dev/null | tail -n 1)" = "meld 3.24.1 (Oxymeld ${version})" ] || fail "meld --version"
[ -e /usr/share/man/man1/meld.1.gz ] || fail "manual"
pacman -Rs --noconfirm oxymeld-meld-link oxymeld >/dev/null 2>&1
left=\$(find /usr/bin /usr/share -iname '*oxymeld*'); [ -z "\$left" ] || fail "left: \$left"
echo "Arch: ok"
IN
}

# In an installation of its own, so that nothing changes for the user
test_flatpak() {
    local id=io.github.peniwize.Oxymeld folder
    # Flatpak hides the folders of the system, and /tmp is what git difftool uses.
    folder=$(mktemp -d /tmp/oxymeld-test.XXXXXX)
    flatpak install --user --noninteractive --reinstall "$dist/oxymeld-$version.flatpak" >/dev/null || return 1
    seq 100 >"$folder/a"
    seq 100 | sed 's/^50$/fifty/' >"$folder/b"
    (
        cd "$folder" || exit 1
        git init -q r && cp a r/f && git -C r add f
        git -C r -c user.name=t -c user.email=t@example.com commit -qm 1 && cp b r/f
        cat >run <<IN
# Pictures are loaded by a process that is started by this service; the isolated session has no services.
/usr/libexec/flatpak-portal & portal=\$!
sleep 1
flatpak run --user --env=MELD_SCREENSHOT_AND_EXIT=$folder/files.png $id a b
flatpak run --user --env=MELD_SCREENSHOT_AND_EXIT=$folder/git.png $id r
flatpak run --user $id --version >$folder/version
kill \$portal
IN
        "$OLDPWD/tools/headless.sh" env XDG_DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}" \
            FLATPAK_USER_DIR="${FLATPAK_USER_DIR:-$HOME/.local/share/flatpak}" bash run
    )
    [ -s "$folder/files.png" ] && [ -s "$folder/git.png" ] && [ "$(cat "$folder/version")" = "oxymeld $version" ] ||
        { echo "FAILED: see $folder"; return 1; }
    mkdir -p target/compare/flatpak && cp "$folder"/*.png target/compare/flatpak/
    rm -rf "$folder"
    echo "flatpak: ok"
}

[ $# -gt 0 ] || set -- deb rpm arch flatpak
jobs=() status=0
for kind in "$@"; do
    case $kind in
        deb) for release in ${UBUNTU:-24.04 26.04}; do test_deb "$release" & jobs+=($!); done ;;
        rpm) for release in ${FEDORA:-44 45}; do test_rpm "$release" & jobs+=($!); done ;;
        arch) test_arch & jobs+=($!) ;;
        flatpak) test_flatpak & jobs+=($!) ;;
        *) echo "usage: $0 [deb|rpm|arch|flatpak]..." >&2; exit 2 ;;
    esac
done
for job in "${jobs[@]}"; do wait "$job" || status=1; done
exit $status
