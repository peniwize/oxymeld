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

"""Answers questions of the Rust tests with the real Python code.

One request per line on stdin, one answer per line on stdout.  Fields are
separated by spaces, and all text is hex encoded ("-" is empty).
"""

import ast
import logging
import os
import re
import signal
import sys
import unicodedata
import warnings
from re import _compiler, _parser

warnings.simplefilter("ignore")
MELD = sys.argv[1] if len(sys.argv) > 1 else None


class TooSlow(BaseException):
    pass


def on_alarm(*args):
    raise TooSlow


signal.signal(signal.SIGALRM, on_alarm)


def enc(text):
    data = text if isinstance(text, bytes) else text.encode("utf8", "surrogatepass")
    return data.hex() or "-"


def dec(field, kind="s"):
    data = b"" if field == "-" else bytes.fromhex(field)
    return data if kind == "b" else data.decode("utf8")


def spans(matches):
    return ";".join(
        ",".join("%d:%d" % m.span(i) for i in range(m.re.groups + 1))
        for m in matches) or "-"


def cmd_re(kind, flags, pattern, *texts):
    """Compile, then for each text: match() and finditer()."""
    pattern = dec(pattern, kind)
    flags = int(flags)
    try:
        compiled = re.compile(pattern, flags)
        code = _compiler._code(_parser.parse(pattern, flags), flags)
    except re.error as e:
        return f"E error {e.pos if e.pos is not None else -1} {enc(e.msg)}"
    except (OverflowError, ValueError, RecursionError) as e:
        return f"E {type(e).__name__} -1 {enc(str(e))}"
    out = [f"C {compiled.groups} {compiled.flags} " + ",".join("%d" % c for c in code)]
    for text in texts:
        text = dec(text, kind)
        signal.setitimer(signal.ITIMER_REAL, 0.5)
        try:
            m = compiled.match(text)
            out.append(spans([m] if m else []) + "/" + spans(compiled.finditer(text)))
        except TooSlow:
            out.append("T")
        except (RuntimeError, SystemError, MemoryError) as e:
            out.append("X")
        finally:
            signal.setitimer(signal.ITIMER_REAL, 0)
    return " ".join(out)


def cmd_chars():
    """All characters, for the tests of character classes."""
    return enc("".join(map(chr, [*range(0xd800), *range(0xe000, 0x110000)])))


def cmd_hash(kind, flags, pattern):
    """findall() spans of single characters in all characters."""
    chars = "".join(map(chr, [*range(0xd800), *range(0xe000, 0x110000)]))
    compiled = re.compile(dec(pattern, kind), int(flags))
    return ",".join(f"{m.start()}:{m.end()}" for m in compiled.finditer(chars)) or "-"


def cmd_cased():
    """All characters that have some relation to another case."""
    return enc("".join(
        c for c in map(chr, range(0x110000))
        if c.lower() != c or c.upper() != c or c.casefold() != c))


def cmd_names(step):
    """Valid and invalid character names, and what they stand for."""
    out = []

    def add(name):
        try:
            char = unicodedata.lookup(name)
            code = ord(char) if len(char) == 1 else -1
        except KeyError:
            code = -1
        out.append(f"{enc(name)}:{code}")

    for i, code in enumerate(range(0x110000)):
        name = unicodedata.name(chr(code), "")
        if name and (i % int(step) == 0 or code < 0x250):
            add(name)
            add(name.title())
            add(name[:-1])
            add(name + "A")
    for code in range(0xF0000, 0xF0800):  # aliases and sequences
        text = chr(code).encode("ascii", "namereplace").decode()
        if text.startswith(r"\N{"):
            add(text[3:-1])
    for name in ("CJK UNIFIED IDEOGRAPH-04E00", "CJK UNIFIED IDEOGRAPH-4e00",
                 "CJK UNIFIED IDEOGRAPH-", "CJK UNIFIED IDEOGRAPH-20", " ",
                 "CJK UNIFIED IDEOGRAPH-1234567", "TANGUT IDEOGRAPH-17000",
                 "CJK UNIFIED IDEOGRAPH-17000", "HANGUL SYLLABLE ",
                 "HANGUL SYLLABLE A", "HANGUL SYLLABLE GAG", "HANGUL SYLLABLE GG",
                 "HANGUL SYLLABLE GAGGG", "hangul syllable ssangss", "A\tB",
                 "LATIN SMALL LETTER \u00e4", "A" * 300, "SPACE\n", "X\n"):
        add(name)
    return ",".join(out)


def meld_function(module, name):
    """A function from the source, because meld.misc needs GTK."""
    tree = ast.parse(open(os.path.join(MELD, "meld", module)).read())
    body = [n for n in tree.body if getattr(n, "name", None) == name]
    for node in body:
        node.returns = None
        for arg in node.args.args:
            arg.annotation = None
    scope = {"collections": __import__("collections"), "re": re}
    if name == "apply_text_filters":
        scope["merge_intervals"] = meld_function(module, "merge_intervals")
    exec(compile(ast.Module(body, []), module, "exec"), scope)
    return scope[name]


messages = []


class Handler(logging.Handler):
    def emit(self, record):
        messages.append(record.getMessage())


if MELD:
    spec = __import__("importlib.util").util.spec_from_file_location(
        "filters", os.path.join(MELD, "meld", "filters.py"))
    filters = __import__("importlib.util").util.module_from_spec(spec)
    spec.loader.exec_module(filters)
    filters.log.addHandler(Handler())
    filters.log.propagate = False
    merge_intervals = meld_function("misc.py", "merge_intervals")
    apply_text_filters = meld_function("misc.py", "apply_text_filters")


def cmd_filter(kind, active, text):
    """FilterEntry: its properties, patterns and log messages."""
    messages.clear()
    text = dec(text)
    kind = getattr(filters.FilterEntry, kind)
    try:
        f = filters.FilterEntry.new_from_gsetting(("name", active == "1", text), kind)
    except Exception as e:
        return "X " + type(e).__name__
    log = enc("\n".join(messages))
    check = filters.FilterEntry.check_filter(text, kind)
    pattern = enc(f.filter.pattern) if f.filter else "N"
    byte_pattern = enc(f.byte_filter.pattern) if f.byte_filter else "N"
    return f"F {int(f.active)} {int(check)} {pattern} {byte_pattern} {log}"


def cmd_escape(text):
    return enc(re.escape(dec(text)))


def cmd_apply(kind, text, *patterns):
    """apply_text_filters() with the valid ones of the patterns."""
    text = dec(text, kind)
    regexes = [filters.try_compile(dec(p, kind), re.M) for p in patterns]
    ranges = []
    result = "-"
    try:
        result = "R" + enc(apply_text_filters(
            text, regexes, lambda a, b: ranges.append((a, b))))
    except AssertionError:
        result = "A"
    return result + " " + (",".join("%d:%d" % r for r in reversed(ranges)) or "-")


def cmd_merge(*pairs):
    pairs = [tuple(map(int, p.split(":"))) for p in pairs]
    return ",".join("%d:%d" % r for r in merge_intervals(pairs)) or "-"


for line in sys.stdin:
    command, *args = line.split()
    print(globals()["cmd_" + command](*args), flush=True)
