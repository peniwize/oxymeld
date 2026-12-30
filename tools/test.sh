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

# Build the tests of the given packages (default: all) and run the test programs side by side:
#   tools/test.sh [PACKAGE...]
# With RELEASE=1 the optimised programs are tested.
# At low priority and with few jobs, since the machine is also used for other things.  Tests of
# the user interface run in tools/headless.sh, isolated from the user's desktop.
cd "$(dirname "$0")/.." || exit 1
out=$(mktemp -d) || exit 1
trap 'rm -rf "$out"' EXIT
packages=()
for p in "$@"; do packages+=(-p "$p"); done
[ $# = 0 ] && packages=(--workspace)
nice -n 10 taskset -c "0-$(($(nproc --all) > 2 ? $(nproc --all) - 3 : 0))" cargo test --no-run ${RELEASE:+--release} -j 6 "${packages[@]}" --message-format=json 2>"$out/err" >"$out/build"
python3 - "$out/build" >"$out/tests" <<'PY' || { grep -E "^error" "$out/err"; exit 1; }
import json, os, sys
seen, failed, finished = set(), False, False
for line in open(sys.argv[1]):
    m = json.loads(line)
    if m["reason"] == "compiler-message" and m["message"]["level"] in ("error", "warning"):
        failed |= m["message"]["level"] == "error"
        text = m["message"]["rendered"]
        if text not in seen:
            print(text, file=sys.stderr)
        seen.add(text)
    elif m["reason"] == "compiler-artifact" and m["profile"]["test"] and m["executable"]:
        folder = os.path.dirname(m["manifest_path"])
        kind = "test" if "test" in m["target"]["kind"] else "unit"
        print(folder, f"{os.path.basename(folder)}:{kind}:{m['target']['name']}", m["executable"])
    elif m["reason"] == "build-finished":
        finished = m["success"]
sys.exit(failed or not finished)
PY
[ -s "$out/tests" ] || { echo "no tests found"; exit 1; }
export out root=$PWD
run() {
    cd "$1" || exit 1
    wrapper=
    case $2 in oxymeld:*) wrapper=$root/tools/headless.sh ;; esac
    if nice -n 10 timeout 300 $wrapper "$3" >"$out/$2.log" 2>&1; then
        echo "ok      $2: $(grep -v '^$' "$out/$2.log" | tail -n 1)"
    else
        echo "FAILED  $2 ($?)"
        tail -n 40 "$out/$2.log"
        exit 1
    fi
}
export -f run
xargs -P 5 -L 1 bash -c 'run "$@"' _ <"$out/tests"
