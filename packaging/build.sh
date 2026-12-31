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

# Make packages of the committed state, in the folder dist: packaging/build.sh [source|deb|rpm|arch|flatpak]...
#
# source    the source code, and that of the libraries (which have to be published together with the packages)
# deb       for Ubuntu 24.04 and later; built in a container with Ubuntu 24.04
# rpm       for Fedora; built in a container for each of $FEDORA (default: "44 45")
# arch      for Arch Linux, and the files for the Arch User Repository in dist/aur; built in a container
# flatpak   a file that can be installed anywhere with Flatpak; needs org.flatpak.Builder from Flathub
# Without arguments, all are made side by side.  Containers are run by podman.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
name=oxymeld-$version
dist=$PWD/dist
mkdir -p dist
# Two threads are left for other programs.
cores=$(nproc --all)
limit="nice -n 10 taskset -c 0-$((cores > 2 ? cores - 3 : 0))"
container="$limit podman run --rm --security-opt label=disable -v $dist:/dist"

make_source() {
    [ -z "$(git status --porcelain)" ] || echo "Note: changes that are not committed are left out" >&2
    git archive --prefix="$name/" HEAD | xz -T4 >"$dist/$name.tar.xz.new"
    local tmp
    tmp=$(mktemp -d)
    cargo vendor --locked --quiet "$tmp/vendor" >/dev/null
    tar -C "$tmp" --sort=name --owner=0 --group=0 --mtime="@$(git log -1 --format=%ct)" -c vendor |
        xz -T4 >"$dist/$name-vendor.tar.xz.new"
    rm -rf "$tmp"
    mv "$dist/$name.tar.xz.new" "$dist/$name.tar.xz"
    mv "$dist/$name-vendor.tar.xz.new" "$dist/$name-vendor.tar.xz"
}

make_deb() {
    $container -i docker.io/library/ubuntu:24.04 bash -euo pipefail -s "$name" <<'IN'
export DEBIAN_FRONTEND=noninteractive
apt-get -qq update
apt-get -qq install -y --no-install-recommends devscripts equivs xz-utils >/dev/null
mkdir /build && cd /build
tar -xf "/dist/$1.tar.xz" && cd "$1" && tar -xf "/dist/$1-vendor.tar.xz"
cp -r packaging/debian debian
mk-build-deps -i -r -t 'apt-get -qq -y --no-install-recommends' debian/control >/dev/null
dpkg-buildpackage -b -us -uc
cp ../*.deb /dist/
IN
}

make_rpm() {
    $container -i "registry.fedoraproject.org/fedora:$1" bash -euo pipefail -s "$name" <<'IN'
dnf -q -y install rpm-build 'dnf5-command(builddep)' >/dev/null
mkdir -p ~/rpmbuild/SOURCES
cp "/dist/$1.tar.xz" "/dist/$1-vendor.tar.xz" ~/rpmbuild/SOURCES/
tar -xOf "/dist/$1.tar.xz" "$1/packaging/fedora/oxymeld.spec" >/tmp/oxymeld.spec
dnf -q -y builddep /tmp/oxymeld.spec >/dev/null
rpmbuild -ba /tmp/oxymeld.spec
cp ~/rpmbuild/RPMS/*/*.rpm ~/rpmbuild/SRPMS/*.rpm /dist/
IN
}

make_arch() {
    $container -i docker.io/library/archlinux:latest bash -euo pipefail -s "$name" <<'IN'
pacman -Syu --disable-download-timeout --noconfirm --needed base-devel pacman-contrib >/dev/null
useradd -m build
mkdir /build
tar -xOf "/dist/$1.tar.xz" "$1/packaging/arch/PKGBUILD" >/build/PKGBUILD
# With these beside it, nothing is downloaded from the release, which does not exist yet.
cp "/dist/$1.tar.xz" "/dist/$1-vendor.tar.xz" /build/
chown -R build /build
cd /build
export HOME=/home/build
(source ./PKGBUILD && pacman -S --disable-download-timeout --noconfirm --needed --asdeps "${makedepends[@]%%[<>=]*}" "${checkdepends[@]}") >/dev/null
# makepkg refuses to run as root.
runuser -u build -- updpkgsums
runuser -u build -- makepkg
mkdir -p /dist/aur
cp PKGBUILD /dist/aur/
runuser -u build -- makepkg --printsrcinfo >/dist/aur/.SRCINFO
cp ./*.pkg.tar.zst /dist/
IN
}

make_flatpak() {
    local work=$PWD/target/pkg/flatpak id=io.github.peniwize.Oxymeld other=()
    mkdir -p "$work"
    if [ -n "${FLATPAK_USER_DIR:-}" ]; then
        # The wrapper of the builder only uses the usual installation, and commands outside of the sandbox do not
        # get the variable.
        printf '#!/bin/sh\nFLATPAK_USER_DIR="%s" exec flatpak "$@"\n' "$FLATPAK_USER_DIR" >"$work/flatpak"
        chmod +x "$work/flatpak"
        other=(--command=flatpak-builder --filesystem="$FLATPAK_USER_DIR" --env=FLATPAK_BINARY="$work/flatpak")
    fi
    # Without the cache, because that does not notice when the archive with the source code has changed
    $limit flatpak run --filesystem="$PWD" ${other[@]+"${other[@]}"} org.flatpak.Builder --user --force-clean \
        --disable-cache --disable-rofiles-fuse --state-dir="$work/state" --repo="$work/repo" "$work/build" "packaging/flatpak/$id.yml"
    flatpak build-bundle --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
        "$work/repo" "$dist/$name.flatpak" "$id"
}

[ $# -gt 0 ] || set -- source deb rpm arch flatpak
status=0 jobs=()
start() {
    echo "$*: see dist/$1${2:+-$2}.log"
    "make_$@" >"$dist/$1${2:+-$2}.log" 2>&1 &
    jobs+=("$!:$*")
}
case " $* " in *' source '*) make_source ;; esac
for kind in "$@"; do
    case $kind in
        source) ;;
        deb|arch|flatpak) start "$kind" ;;
        rpm) for release in ${FEDORA:-44 45}; do start rpm "$release"; done ;;
        *) echo "usage: $0 [source|deb|rpm|arch|flatpak]..." >&2; exit 2 ;;
    esac
done
for job in ${jobs[@]+"${jobs[@]}"}; do
    if wait "${job%%:*}"; then echo "${job#*:}: done"; else echo "${job#*:}: FAILED"; status=1; fi
done
exit $status
