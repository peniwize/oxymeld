// SPDX-FileCopyrightText: 2009-2010 Piotr Piastucki <the_leech@users.berlios.de>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/matchers/merge.py` of Meld 3.24.1.
//
// This program is free software; you can redistribute it and/or modify it under the terms of the GNU General
// Public License as published by the Free Software Foundation; either version 2 of the License, or (at your
// option) any later version.
//
// This program is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the
// implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU General Public License
// for more details.
//
// You should have received a copy of the GNU General Public License along with this program.  If not, see
// <https://www.gnu.org/licenses/>.

//! Automatic merging; a port of `meld/matchers/merge.py`.

use super::diffutil::{Differ, MergedChunk};
use super::myers::{line_opcodes, DiffChunk, Tag};
use super::slice;
use crate::line::Line;

/// The extra state of Python's `AutoMergeDiffer`.
#[derive(Clone, Default, Debug)]
pub struct AutoMerge {
    pub auto_merge: bool,
    /// Lines of the merged text that hold an unresolved conflict.
    pub unresolved: Vec<i64>,
}

impl AutoMerge {
    pub fn unresolved_count(&self) -> usize {
        self.unresolved.len()
    }

    /// Follow an edit of the merged text; removed lines count as resolved.
    pub(super) fn shift_unresolved(&mut self, startidx: i64, sizechange: i64) {
        let list = &mut self.unresolved;
        let lo = list.iter().position(|&c| startidx <= c).unwrap_or(list.len());
        if lo == list.len() {
            return;
        }
        let mut hi = lo;
        if sizechange < 0 {
            hi += list[lo..].iter().take_while(|&&c| startidx - sizechange > c).count();
        } else if sizechange == 0 && startidx == list[lo] {
            hi += 1;
        }
        for c in &mut list[hi..] {
            *c += sizechange;
        }
        list.drain(lo..hi);
    }
}

/// Try to split a conflict into parts that can be merged and smaller conflicts.
pub(super) fn resolve_conflict<T: Line>(
    using: [&[DiffChunk]; 2],
    merged: (DiffChunk, DiffChunk),
    texts: &[&[T]],
    out: &mut Vec<MergedChunk>,
) {
    let (out0, out1) = merged;
    let (l0, h0, l1, h1) = (out0.start_b, out0.end_b, out0.start_a, out0.end_a);
    let (l2, h2) = (out1.start_b, out1.end_b);
    let (len0, len1, len2) = (h0 - l0, h1 - l1, h2 - l2);
    let mut push = |a: DiffChunk, b: DiffChunk| out.push((Some(a), Some(b)));

    if len0 > 0 && len2 > 0 && (len0 == len1 || len2 == len1 || len1 == 0) {
        for chunk in line_opcodes(slice(texts[0], l0, h0), slice(texts[2], l2, h2)) {
            let (s1, e1) = if len0 == len1 {
                (l1 + chunk.start_a, l1 + chunk.end_a)
            } else if len2 == len1 {
                (l1 + chunk.start_b, l1 + chunk.end_b)
            } else {
                (l1, l1)
            };
            let tag = if chunk.tag == Tag::Equal { Tag::Replace } else { Tag::Conflict };
            push(
                DiffChunk::new(tag, s1, e1, l0 + chunk.start_a, l0 + chunk.end_a),
                DiffChunk::new(tag, s1, e1, l2 + chunk.start_b, l2 + chunk.end_b),
            );
        }
        return;
    }

    if !using.iter().all(|chunks| chunks.iter().all(|c| c.tag == Tag::Delete)) {
        push(out0, out1);
        return;
    }

    // Both sides only delete: split into common deletions and conflicts.  These chunks are no
    // use for highlighting changes, but good enough to merge the file.
    let mut left = using[0].iter();
    let mut right = using[1].iter();
    let (mut seq0, mut seq1): (Option<DiffChunk>, Option<DiffChunk>) = (None, None);
    let (mut i0, mut i1) = (0, 0);
    let (mut end0, mut end1) = (0, 0);
    loop {
        if seq0.is_none() {
            let Some(&c) = left.next() else { break };
            (seq0, i0, end0) = (Some(c), c.start_a, c.end_b);
        }
        if seq1.is_none() {
            let Some(&c) = right.next() else { break };
            (seq1, i1, end1) = (Some(c), c.start_a, c.end_b);
        }
        let (Some(c0), Some(c1)) = (seq0, seq1) else { unreachable!() };
        let highstart = i0.max(i1);
        if i0 != i1 {
            push(
                DiffChunk::new(
                    Tag::Conflict,
                    i0 - highstart + i1,
                    highstart,
                    c0.start_b - highstart + i1,
                    c0.start_b,
                ),
                DiffChunk::new(
                    Tag::Conflict,
                    i1 - highstart + i0,
                    highstart,
                    c1.start_b - highstart + i0,
                    c1.start_b,
                ),
            );
        }
        let lowend = c0.end_a.min(c1.end_a);
        if highstart != lowend {
            push(
                DiffChunk::new(Tag::Delete, highstart, lowend, c0.start_b, c0.end_b),
                DiffChunk::new(Tag::Delete, highstart, lowend, c1.start_b, c1.end_b),
            );
        }
        (i0, i1) = (lowend, lowend);
        if lowend == c0.end_a {
            seq0 = None;
        }
        if lowend == c1.end_a {
            seq1 = None;
        }
    }
    if let Some(c0) = seq0 {
        push(
            DiffChunk::new(Tag::Conflict, i0, c0.end_a, c0.start_b, c0.end_b),
            DiffChunk::new(Tag::Conflict, i0, c0.end_a, end1, end1 + c0.end_a - i0),
        );
    } else if let Some(c1) = seq1 {
        push(
            DiffChunk::new(Tag::Conflict, i1, c1.end_a, end0, end0 + c1.end_a - i1),
            DiffChunk::new(Tag::Conflict, i1, c1.end_a, c1.start_b, c1.end_b),
        );
    }
}

/// Collects the lines of a merged text.
struct Merged<'a> {
    text: String,
    first: bool,
    line_source: &'a dyn Fn(usize, i64) -> String,
}

impl Merged<'_> {
    fn push(&mut self, line: &str) {
        if !std::mem::take(&mut self.first) {
            self.text.push('\n');
        }
        self.text.push_str(line);
    }

    fn copy(&mut self, pane: usize, lines: std::ops::Range<i64>) {
        for i in lines {
            let line = (self.line_source)(pane, i);
            self.push(&line);
        }
    }

    /// Take over a change; returns how many lines of the base text it replaces.
    fn apply(&mut self, pane: usize, change: &DiffChunk) -> i64 {
        if matches!(change.tag, Tag::Insert | Tag::Replace) {
            self.copy(pane, change.start_b..change.end_b);
        }
        if change.tag == Tag::Insert {
            0
        } else {
            change.end_a - change.start_a
        }
    }
}

/// Merge three texts.  Returns the text and the lines with unresolved conflicts.
///
/// `line(pane, i)` returns the text of a line and `base_len` is the number of lines in the middle
/// text.  Lines are joined with "\n" as in Python; `mark_conflicts` marks them with "(??)".
pub fn merge_3_files(
    differ: &Differ,
    line: &dyn Fn(usize, i64) -> String,
    base_len: i64,
    mark_conflicts: bool,
) -> (String, Vec<i64>) {
    let mut out = Merged { text: String::new(), first: true, line_source: line };
    let mut unresolved = Vec::new();
    let (mut lastline, mut mergedline) = (0, 0);
    for change in differ.all_changes() {
        let mut low_mark = lastline;
        if let Some(c) = change.0 {
            low_mark = c.start_a;
        }
        if let Some(c) = change.1 {
            low_mark = low_mark.max(c.start_a);
        }
        out.copy(1, lastline..low_mark);
        mergedline += low_mark - lastline;
        lastline = low_mark;
        match change {
            (Some(c0), Some(c1)) if c0.tag == Tag::Conflict => {
                let high_mark = c0.end_a.max(c1.end_a);
                if mark_conflicts {
                    if low_mark < high_mark {
                        for i in low_mark..high_mark {
                            out.push(&format!("(??){}", line(1, i)));
                            unresolved.push(mergedline);
                            mergedline += 1;
                        }
                    } else {
                        out.push("(??)");
                        unresolved.push(mergedline);
                        mergedline += 1;
                    }
                    lastline = high_mark;
                }
            }
            (Some(c), _) => {
                lastline += out.apply(0, c);
                mergedline += c.end_b - c.start_b;
            }
            (None, Some(c)) => {
                lastline += out.apply(2, c);
                mergedline += c.end_b - c.start_b;
            }
            (None, None) => {}
        }
    }
    out.copy(1, lastline..base_len);
    (out.text, unresolved)
}

/// Copy all changes without conflicts from one pane to the one next to it.
pub fn merge_2_files(
    differ: &Differ,
    line: &dyn Fn(usize, i64) -> String,
    from: usize,
    to: usize,
    to_len: i64,
) -> String {
    let mut out = Merged { text: String::new(), first: true, line_source: line };
    let mut lastline = 0;
    for change in differ.pair_changes(to, from) {
        let conflict = change.tag == Tag::Conflict;
        let low_mark = if conflict { change.end_a } else { change.start_a };
        out.copy(to, lastline..low_mark);
        lastline = low_mark;
        if !conflict {
            lastline += out.apply(from, &change);
        }
    }
    out.copy(to, lastline..to_len);
    out.text
}
