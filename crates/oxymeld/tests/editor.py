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

"""Print random editor commands and what the original makes of them; see editor.rs.

Each line has the command, file name, line number and either the arguments or "error"; texts are
in hexadecimal.
"""
import logging
import os
import random
import sys

sys.path.insert(0, sys.argv[1])
from meld import externalhelpers  # noqa: E402

logging.disable(logging.CRITICAL)
rng = random.Random(int(sys.argv[2]))
WORDS = ["gedit", "/usr/bin/code", "emacsclient -n", "--goto", "+{line}", "{file}", "{file}:{line}", "{line}",
         "'{file}'", '"{file}"', "'{file}:{line}'", "\\{file}", "{{", "}}", "{{file}}", "{", "}", "'", '"', "\\", "$HOME",
         "sh -c 'vim +{line} {file}'", "-e 'x y'", "é", "#", "''", '""', '"a\\"b\\c"', "a\\ b", "\t", "\n", ";", "&&",
         "{}", "{0}", "{name}", "{file.x}", "{file[0]}", "{file[:}]}", "{ file }", "{file!}", "{line!x}", "{file:{line}}"]
NAMES = ["/tmp/a", "/tmp/a b", "/tmp/it's", '/tmp/"q"', "/tmp/'\"", "/tmp/é ü.txt", "/tmp/back\\slash", "/tmp/new\nline",
         "/tmp/$HOME `x`", "/tmp/{file}", "/tmp/{line} {", "/tmp/a%20b", "/tmp/-x", "/tmp/a:12", "/tmp/😀", "/", "/tmp/~",
         b"/tmp/caf\xe9", b"/tmp/\xff \xfe'", b"/tmp/\xc3", "/tmp/a\u200bb", "/tmp/\x01"]


def spec(for_line):
    text = rng.choice(["", "", rng.choice("x0 é<")]) + rng.choice(["", "<", ">", "^", "="])
    text += rng.choice(["", "", "", "+", "-", " "]) + rng.choice(["", "", "0"])
    text += rng.choice(["", str(rng.randrange(40))]) + rng.choice(["", "", "", ".", ".3", ".0", ".50"])
    return text + rng.choice(["", "", "", "s", "d"])


def field():
    name = rng.choice(["file", "line"])
    text = name + rng.choice(["", "", "!s", "!r"])
    return "{" + text + rng.choice(["", ":" + spec(name == "line")]) + "}"


def command():
    parts = [rng.choice([rng.choice(WORDS), rng.choice(WORDS), field()]) for _ in range(rng.randrange(6))]
    if rng.random() < 0.15:
        return "".join(rng.choice("{}!:[]'\"\\ fileline0") for _ in range(rng.randrange(14)))
    return rng.choice([" ", " ", ""]).join(parts)


def show(text):
    return "x" + os.fsencode(text).hex()


for _ in range(int(sys.argv[3])):
    cmd, path, line = command(), os.fsdecode(rng.choice(NAMES)), rng.choice([0, 1, 7, 12345])
    externalhelpers.get_settings = lambda: type("S", (), {"get_string": lambda self, key: cmd})()
    try:
        result = [show(a) for a in externalhelpers.make_custom_editor_command(path, line)]
    except (ValueError, KeyError, IndexError, AttributeError):
        result = ["error"]
    print(show(cmd), show(path), line, *result)
