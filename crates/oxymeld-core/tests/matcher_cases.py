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

"""Print random matcher test cases with the results of the original Python code (JSON lines)."""

import copy
import json
import pathlib
import random
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parents[3] / "reference/meld-3.24.1"))

import gi  # noqa: E402

gi.require_version("Gtk", "3.0")
gi.require_version("GtkSource", "4")

from meld.matchers import myers  # noqa: E402
from meld.matchers.diffutil import Differ  # noqa: E402
from meld.matchers.merge import AutoMergeDiffer, Merger  # noqa: E402

seed, count = int(sys.argv[1]), int(sys.argv[2])
rnd = random.Random(seed)


def emit(**case):
    print(json.dumps(case))


def text(alphabet, size):
    return [rnd.choice(alphabet) for _ in range(rnd.randint(0, size))]


def mutate(lines, alphabet, edits):
    lines = lines[:]
    for _ in range(rnd.randint(0, edits)):
        at = rnd.randint(0, len(lines))
        kind = rnd.random()
        n = rnd.choice([1, 1, 1, 2, 3, 12])
        if kind < 0.35:
            lines[at:at] = [rnd.choice(alphabet) for _ in range(n)]
        elif kind < 0.7:
            del lines[at:at + n]
        else:
            lines[at:at + n] = [rnd.choice(alphabet) for _ in range(n)]
    return lines


def alphabet():
    size = rnd.choice([2, 4, 10, 60, 1000])
    return [""] + [f"l{i}" for i in range(size)]


def matcher_case():
    letters = alphabet()
    size = rnd.choice([3, 10, 40, 200])
    a = text(letters, size)
    b = mutate(a, letters, 12) if rnd.random() < 0.7 else text(letters, size)
    m = myers.MyersSequenceMatcher(None, a, b)
    emit(kind="lines", a=a, b=b, blocks=m.get_matching_blocks(), ops=m.get_opcodes())


def inline_case():
    letters = "ab c" if rnd.random() < 0.3 else "abcdefgh ijklmnop\u00e9\U0001f600"
    size = rnd.choice([3, 10, 40, 200])
    a = text(letters, size)
    b = mutate(a, letters, 8) if rnd.random() < 0.7 else text(letters, size)
    a, b = "".join(a), "".join(b)
    m = myers.InlineMyersSequenceMatcher(None, a, b)
    emit(kind="inline", a=a, b=b, blocks=m.get_matching_blocks(), ops=m.get_opcodes())


def syncpoints(a, b):
    n = rnd.randint(1, 3)
    return list(zip(sorted(rnd.randint(0, len(a)) for _ in range(n)),
                    sorted(rnd.randint(0, len(b)) for _ in range(n))))


def sync_case():
    letters = alphabet()
    a = text(letters, 40)
    b = mutate(a, letters, 8)
    points = syncpoints(a, b)
    m = myers.SyncPointMyersSequenceMatcher(None, a, b, points)
    blocks = m.get_matching_blocks()
    emit(kind="sync", a=a, b=b, points=points, blocks=blocks, ops=m.get_difference_opcodes())


def pairs(differ):
    out = [(1, 0)] if differ.num_sequences > 1 else []
    if differ.num_sequences == 3:
        out += [(1, 2)]
    return out + [(b, a) for a, b in out]


def state(differ, texts):
    """Everything the user interface can ask."""
    n = differ.num_sequences
    lines = [[differ.locate_chunk(p, i) for i in range(len(texts[p]) + 3)] for p in range(n)]
    queries = []
    for frm, to in pairs(differ):
        args = []
        for pane in (frm, to):
            lo = rnd.randint(0, len(texts[pane]))
            args += [lo, rnd.randint(lo, len(texts[pane]))]
        queries.append([frm, to, args, list(differ.pair_changes(frm, to, tuple(args))),
                        list(differ.pair_changes(frm, to))])
    singles = []
    for pane in range(n):
        lo = rnd.randint(0, len(texts[pane]))
        hi = rnd.randint(lo, len(texts[pane]))
        singles.append([pane, lo, hi, list(differ.single_changes(pane, (lo, hi))),
                        list(differ.single_changes(pane))])
    chunks = []
    for i in range(differ.diff_count()):
        row = [differ.get_chunk(i, frm, to) for frm, to in pairs(differ)]
        row += [differ.get_chunk(i, pane) for pane in range(n)]
        chunks.append([row, differ.get_chunk_starts(i)])
    # Copied, because the differ changes these lists in place later on.
    return copy.deepcopy(dict(
        diffs=differ.diffs, merged=list(differ.all_changes()), conflicts=differ.conflicts,
        lines=lines, queries=queries, singles=singles, chunks=chunks,
        identical=differ.sequences_identical(),
        mergeable=[differ.has_mergeable_changes(p) for p in range(n)],
        unresolved=getattr(differ, "unresolved", None),
    ))


def changes_json(changes):
    return [sorted(map(repr_key, changes[0])), sorted(map(repr_key, changes[1])),
            repr_key(changes[2]) if changes[2] else None]


def repr_key(merged):
    return json.dumps(merged, separators=(",", ":"))


def differ_case():
    letters = alphabet()
    n = rnd.choice([2, 3, 3, 3])
    auto = n == 3 and rnd.random() < 0.6
    base = text(letters, rnd.choice([5, 20, 60]))
    edits = rnd.choice([1, 3, 8])
    texts = [mutate(base, letters, edits), base[:], mutate(base, letters, edits)][:n]
    differ = AutoMergeDiffer() if auto else Differ()
    if auto:
        differ.auto_merge = rnd.random() < 0.8
        differ.unresolved = sorted(rnd.sample(range(len(base) + 1), min(len(base), 4)))
    unresolved = getattr(differ, "unresolved", [])[:]
    differ.ignore_blanks = rnd.random() < 0.3
    points = []
    if rnd.random() < 0.2:
        points = [syncpoints(base, texts[i * 2]) for i in range(n - 1)]
        length = min(map(len, points))
        points = [p[:length] for p in points]
        differ.syncpoints = [
            [(lambda v=p[k][0]: v, lambda v=p[k][1]: v) for p in points] for k in range(length)]
    seen = []
    differ.connect("diffs-changed", lambda d, changes: seen.append(changes_json(changes)))
    for _ in differ.set_sequences_iter(texts):
        pass
    case = dict(kind="differ", texts=[t[:] for t in texts], auto=auto,
                auto_merge=getattr(differ, "auto_merge", False), unresolved=unresolved,
                blanks=differ.ignore_blanks, points=points,
                changes=seen.pop(), state=state(differ, texts), edits=[])

    if n == 3:
        merger = Merger()
        merger.differ, merger.texts = differ, texts
        case["merge3"] = []
        for mark in (True, False):
            for result in merger.merge_3_files(mark):
                pass
            case["merge3"].append([result, merger.unresolved])
    merger = Merger()
    merger.differ, merger.texts = differ, texts
    case["merge2"] = []
    for frm, to in pairs(differ):
        for result in merger.merge_2_files(frm, to):
            pass
        case["merge2"].append([frm, to, result])

    for _ in range(rnd.randint(0, 6)):
        pane = rnd.randrange(n)
        lines = texts[pane]
        if not lines:
            break
        # As in a text buffer: an edit always replaces at least the line it starts in.
        at = rnd.randrange(len(lines))
        removed = rnd.randint(1, min(6, len(lines) - at))
        inserted = 1 if rnd.random() < 0.5 else rnd.randint(1, 5)
        if removed > 1:
            inserted = 1
        new = [rnd.choice(letters) for _ in range(inserted)]
        lines[at:at + removed] = new
        try:
            differ.change_sequence(pane, at, inserted - removed, texts)
        except AssertionError:
            break
        case["edits"].append(dict(pane=pane, at=at, removed=removed, new=new,
                                  changes=seen.pop(), state=state(differ, texts)))
    if rnd.random() < 0.1:
        differ.clear()
    emit(**case)


for i in range(count):
    rnd.choice([matcher_case, inline_case, sync_case, differ_case, differ_case, differ_case])()
