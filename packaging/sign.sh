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

# List the checksums of all packages of this version in dist/SHA256SUMS, and sign the list: packaging/sign.sh KEY
#
# KEY is the private key that belongs to packaging/oxymeld-release-key.signers.  README.md tells how to check the
# signature.  All packages must be in the folder dist, also those that are made on Windows and macOS.
set -euo pipefail
[ $# = 1 ] || { echo "usage: $0 KEY" >&2; exit 2; }
key=$(realpath -- "$1")
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
signers=$PWD/packaging/oxymeld-release-key.signers
files=("oxymeld-$version.tar.xz" "oxymeld-$version-vendor.tar.xz" "oxymeld-$version.flatpak"
    "oxymeld_$version-1_amd64.deb" "oxymeld-meld-link_$version-1_all.deb"
    "oxymeld-$version-1-x86_64.pkg.tar.zst" "oxymeld-meld-link-$version-1-any.pkg.tar.zst"
    "oxymeld-$version-windows-x86_64.exe" "oxymeld-$version-macos-"{arm64,x86_64}.dmg)
for release in ${FEDORA:-44 45}; do
    files+=("oxymeld-$version-1.fc$release.x86_64.rpm" "oxymeld-meld-link-$version-1.fc$release.noarch.rpm")
done
cd dist
rm -f SHA256SUMS SHA256SUMS.sig
# Fails if a file is missing
sha256sum -- "${files[@]}" >SHA256SUMS.new
mv SHA256SUMS.new SHA256SUMS
ssh-keygen -q -Y sign -f "$key" -n file SHA256SUMS
ssh-keygen -Y verify -f "$signers" -I oxymeld -n file -s SHA256SUMS.sig <SHA256SUMS
echo "${#files[@]} files"
