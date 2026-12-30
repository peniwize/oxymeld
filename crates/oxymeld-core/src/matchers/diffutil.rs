// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009, 2012-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/matchers/diffutil.py` of Meld 3.24.1.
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

//! Two- and three-way chunk bookkeeping; a port of `meld/matchers/diffutil.py`.

use super::merge::AutoMerge;
use super::myers::{
    line_differences, sync_point_differences, Cancelled, DiffChunk, KeepGoing, Tag,
};
use super::slice;
use crate::line::Line;
use std::collections::HashSet;

/// The changes at one place: text1 -> text0 and text1 -> text2.  At least one is present.
pub type MergedChunk = (Option<DiffChunk>, Option<DiffChunk>);

/// Current, previous and next chunk index for a line.
pub type ChunkLocation = (Option<usize>, Option<usize>, Option<usize>);

/// What an update did to the set of chunks (the payload of Python's `diffs-changed` signal).
///
/// Inline highlighting uses this to leave alone what did not change.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct ChunkChanges {
    pub removed: HashSet<MergedChunk>,
    pub added: HashSet<MergedChunk>,
    /// The chunk in which an edit happened, if it is still there.
    pub modified: Option<MergedChunk>,
}

pub fn merged_chunk_order(chunk: &MergedChunk) -> i64 {
    chunk.0.or(chunk.1).map_or(0, |c| c.start_a)
}

/// Shrink a chunk to leave out blank lines at its ends; `None` if nothing is left.
pub fn consume_blank_lines<T: Line>(
    chunk: Option<DiffChunk>,
    texts: &[&[T]],
    pane1: usize,
    pane2: usize,
) -> Option<DiffChunk> {
    let chunk = chunk?;
    let trim = |text: &[T], mut lo: i64, mut hi: i64| {
        while lo < hi && text[lo as usize].is_blank() {
            lo += 1;
        }
        while lo < hi && text[hi as usize - 1].is_blank() {
            hi -= 1;
        }
        (lo, hi)
    };
    let (a0, a1) = trim(texts[pane1], chunk.start_a, chunk.end_a);
    let (b0, b1) = trim(texts[pane2], chunk.start_b, chunk.end_b);
    let tag = match (a0 == a1, b0 == b1, chunk.tag) {
        (true, true, _) => return None,
        (true, false, Tag::Replace) => Tag::Insert,
        (false, true, Tag::Replace) => Tag::Delete,
        (_, _, tag) => tag,
    };
    Some(DiffChunk::new(tag, a0, a1, b0, b1))
}

/// Chunk locations for the lines of one pane, stored as runs of lines with the same location.
#[derive(Default, Debug)]
struct LineCache {
    /// `(first line, location)`, ordered by line.
    runs: Vec<(i64, ChunkLocation)>,
    len: i64,
}

impl LineCache {
    /// Set the location of the lines from `start` on.  Replaces what was set beyond `start`.
    fn set_from(&mut self, start: i64, location: ChunkLocation) {
        while self.runs.last().is_some_and(|run| run.0 >= start) {
            self.runs.pop();
        }
        self.runs.push((start, location));
    }

    fn get(&self, line: i64) -> ChunkLocation {
        if line < 0 || line >= self.len {
            return (None, None, None);
        }
        let i = self.runs.partition_point(|run| run.0 <= line);
        if i == 0 {
            (None, None, None)
        } else {
            self.runs[i - 1].1
        }
    }
}

/// Holds the chunks of a two- or three-way comparison and keeps them current across edits.
#[derive(Default)]
pub struct Differ {
    pub num_sequences: usize,
    seqlength: [i64; 3],
    pub diffs: [Vec<DiffChunk>; 2],
    /// Pinned lines for text1 against text0 and text1 against text2, as line numbers.
    pub syncpoints: [Vec<(usize, usize)>; 2],
    /// Indices of the chunks that are conflicts.
    pub conflicts: Vec<usize>,
    old_merge_cache: HashSet<MergedChunk>,
    changed_chunks: Option<MergedChunk>,
    merge_cache: Vec<MergedChunk>,
    line_cache: [LineCache; 3],
    pub ignore_blanks: bool,
    initialised: bool,
    has_mergeable_changes: [bool; 4],
    /// Set for comparisons that merge automatically (Python's `AutoMergeDiffer`).
    pub auto: Option<AutoMerge>,
}

impl Differ {
    pub fn new() -> Self {
        Self::default()
    }

    /// The counterpart of Python's `AutoMergeDiffer()`.
    pub fn new_auto_merge(auto_merge: bool) -> Self {
        Differ { auto: Some(AutoMerge { auto_merge, unresolved: Vec::new() }), ..Self::default() }
    }

    fn update_merge_cache<T: Line>(&mut self, texts: &[&[T]]) -> ChunkChanges {
        self.merge_cache = if self.num_sequences == 3 {
            self.merge_diffs(texts)
        } else {
            self.diffs[0].iter().map(|&c| (Some(c), None)).collect()
        };

        if self.ignore_blanks {
            // The type of conflicts in three-way comparisons where e.g. panes 1 and 3 differ in
            // blank lines is not changed.
            for c in &mut self.merge_cache {
                *c = (consume_blank_lines(c.0, texts, 1, 0), consume_blank_lines(c.1, texts, 1, 2));
            }
            self.merge_cache.retain(|c| c.0.is_some() || c.1.is_some());
        }

        let current: HashSet<MergedChunk> = self.merge_cache.iter().copied().collect();
        let removed: HashSet<_> = self.old_merge_cache.difference(&current).copied().collect();
        let added = current.difference(&self.old_merge_cache).copied().collect();
        let modified = self.changed_chunks.filter(|c| !removed.contains(c));

        let mergeable = |c: Option<DiffChunk>| c.is_some_and(|c| c.tag != Tag::Conflict);
        let is_conflict = |c: Option<DiffChunk>| c.is_some_and(|c| c.tag == Tag::Conflict);
        self.has_mergeable_changes = [
            false,
            self.merge_cache.iter().any(|c| mergeable(c.0)),
            self.merge_cache.iter().any(|c| mergeable(c.1)),
            false,
        ];
        // Conflicts need three panes, and always involve the middle one.
        self.conflicts = self
            .merge_cache
            .iter()
            .enumerate()
            .filter(|(_, c)| is_conflict(c.0) || is_conflict(c.1))
            .map(|(i, _)| i)
            .collect();

        self.update_line_cache();
        ChunkChanges { removed, added, modified }
    }

    /// Prepare quick lookups of the current, previous and next chunk of a line.
    fn update_line_cache(&mut self) {
        let count = self.merge_cache.len();
        // next_in[d][i]: the first chunk at or after `i` which has a change in diff `d`.
        let mut next_in = [vec![None; count + 1], vec![None; count + 1]];
        for i in (0..count).rev() {
            let c = &self.merge_cache[i];
            next_in[0][i] = if c.0.is_some() { Some(i) } else { next_in[0][i + 1] };
            next_in[1][i] = if c.1.is_some() { Some(i) } else { next_in[1][i + 1] };
        }
        // Every chunk involves the middle pane.
        let find_next = |diff: usize, seq: usize, from: usize| match seq {
            1 => (from < count).then_some(from),
            _ => next_in[diff][from.min(count)],
        };

        for seq in 0..3 {
            let mut cache = LineCache {
                runs: Vec::new(),
                // One more, because positions after the last line are asked for as well.
                len: if seq < self.num_sequences { self.seqlength[seq] + 1 } else { 0 },
            };
            let default_diff = if seq == 2 { 1 } else { 0 };
            let mut prev = None;
            let mut next = find_next(default_diff, seq, 0);
            let mut old_end = 0;
            for (i, c) in self.merge_cache.iter().enumerate() {
                let (diff, chunk) = match (seq, c) {
                    (0, c) => (0, c.0),
                    (2, c) => (1, c.1),
                    (_, (Some(c0), _)) => (0, Some(*c0)),
                    (_, (None, c1)) => (1, *c1),
                };
                let Some(chunk) = chunk else { continue };
                let (start, mut end) = if seq == 1 {
                    (chunk.start_a, chunk.end_a)
                } else {
                    (chunk.start_b, chunk.end_b)
                };
                if start > old_end {
                    cache.set_from(old_end, (None, prev, next));
                }
                // An insertion claims the line that follows it.
                if start == end {
                    end += 1;
                }
                next = find_next(diff, seq, i + 1);
                cache.set_from(start, (Some(i), prev, next));
                prev = Some(i);
                old_end = end;
            }
            cache.set_from(old_end, (None, prev, next));
            self.line_cache[seq] = cache;
        }
    }

    /// Update the chunks after `sizechange` lines were added at (or removed after) `startidx`.
    ///
    /// `texts` are the texts after the change.
    pub fn change_sequence<T: Line>(
        &mut self,
        sequence: usize,
        startidx: i64,
        sizechange: i64,
        texts: &[&[T]],
    ) -> ChunkChanges {
        assert!(sequence < 3);
        if sequence == 1 {
            if let Some(auto) = &mut self.auto {
                auto.shift_unresolved(startidx, sizechange);
            }
        }
        if sequence == 0 || sequence == 1 {
            self.change_one_diff(0, sequence, startidx, sizechange, texts);
        }
        if sequence == 2 || (sequence == 1 && self.num_sequences == 3) {
            self.change_one_diff(1, sequence, startidx, sizechange, texts);
        }
        self.seqlength[sequence] += sizechange;

        // Move everything after the changed lines.
        let shift = |v: i64, by: i64| if v > startidx { v + by } else { v };
        let offset = |c: Option<DiffChunk>, a: i64, b: i64| {
            c.map(|c| {
                DiffChunk::new(
                    c.tag,
                    shift(c.start_a, a),
                    shift(c.end_a, a),
                    shift(c.start_b, b),
                    shift(c.end_b, b),
                )
            })
        };

        // The chunks to expect if the change has no consequences for other chunks.  The changed
        // chunk itself is remembered.
        self.old_merge_cache.clear();
        self.changed_chunks = None;
        let in_a =
            |c: Option<DiffChunk>| c.is_some_and(|c| c.start_a <= startidx && startidx < c.end_a);
        let in_b =
            |c: Option<DiffChunk>| c.is_some_and(|c| c.start_b <= startidx && startidx < c.end_b);
        for &(mut c1, mut c2) in &self.merge_cache {
            let changed = match sequence {
                0 => {
                    let changed = in_b(c1);
                    c1 = offset(c1, 0, sizechange);
                    changed
                }
                2 => {
                    let changed = in_b(c2);
                    c2 = offset(c2, 0, sizechange);
                    changed
                }
                _ => {
                    let changed = in_a(c1);
                    c1 = offset(c1, sizechange, 0);
                    if self.num_sequences == 3 {
                        c2 = offset(c2, sizechange, 0);
                    }
                    changed
                }
            };
            if changed {
                self.changed_chunks = Some((c1, c2));
            }
            self.old_merge_cache.insert((c1, c2));
        }
        self.update_merge_cache(texts)
    }

    /// The index of the first chunk that ends after `line`.
    fn locate_diff(&self, which: usize, sequence: usize, line: i64) -> usize {
        let diffs = &self.diffs[which];
        diffs
            .iter()
            .position(|c| line < if sequence == 1 { c.end_a } else { c.end_b })
            .unwrap_or(diffs.len())
    }

    /// Compare again the part of one pair of texts that is affected by a change.
    fn change_one_diff<T: Line>(
        &mut self,
        which: usize,
        sequence: usize,
        startidx: i64,
        sizechange: i64,
        texts: &[&[T]],
    ) {
        let mut lines_added = [0; 3];
        lines_added[sequence] = sizechange;
        let mut lo = self.locate_diff(which, sequence, startidx);
        let mut hi = if sizechange < 0 {
            self.locate_diff(which, sequence, startidx - sizechange)
        } else {
            lo
        };
        let diffs = &self.diffs[which];
        let lo_range = if lo > 0 {
            lo -= 1;
            (diffs[lo].start_b, diffs[lo].start_a)
        } else {
            (0, 0)
        };
        let x = which * 2;
        let hi_range = if hi < diffs.len() {
            hi += 1;
            (diffs[hi - 1].end_b, diffs[hi - 1].end_a)
        } else {
            (self.seqlength[x], self.seqlength[1])
        };
        let range_x = (lo_range.0, hi_range.0 + lines_added[x]);
        let range_1 = (lo_range.1, hi_range.1 + lines_added[1]);
        assert!(range_x.0 <= range_x.1 && range_1.0 <= range_1.1);
        let new = line_differences(
            slice(texts[1], range_1.0, range_1.1),
            slice(texts[x], range_x.0, range_x.1),
            &|| true,
        )
        .expect("never cancelled");

        let diffs = &mut self.diffs[which];
        for c in &mut diffs[hi..] {
            *c = c.offset(lines_added[1], lines_added[x]);
        }
        diffs.splice(lo..hi, new.into_iter().map(|c| c.offset(range_1.0, range_x.0)));
    }

    /// Whether the chunk (as seen from the middle pane, going to `to_pane`) exists.
    pub fn has_chunk(&self, to_pane: usize, chunk: &DiffChunk) -> bool {
        let (Some(index), _, _) = self.locate_chunk(1, chunk.start_a) else { return false };
        let c = &self.merge_cache[index];
        (if to_pane == 2 { c.1 } else { c.0 }) == Some(*chunk)
    }

    /// The change with the given index, seen from `from_pane`.
    ///
    /// With `to_pane`, only a change between these two panes is returned.
    pub fn get_chunk(
        &self,
        index: usize,
        from_pane: usize,
        to_pane: Option<usize>,
    ) -> Option<DiffChunk> {
        let c = self.merge_cache.get(index)?;
        let chunk = if from_pane == 2 || to_pane == Some(2) { c.1 } else { c.0 };
        if from_pane == 0 || from_pane == 2 {
            chunk.map(|c| c.reversed())
        } else if to_pane.is_none() {
            chunk.or(c.1)
        } else {
            chunk
        }
    }

    /// The first line, in each pane, of the change with the given index.
    pub fn get_chunk_starts(&self, index: usize) -> [Option<i64>; 3] {
        let c = &self.merge_cache[index];
        [c.0.map(|c| c.start_b), c.0.map(|c| c.start_a), c.1.map(|c| c.start_b)]
    }

    /// The current, previous and next chunk for a line.
    pub fn locate_chunk(&self, pane: usize, line: i64) -> ChunkLocation {
        self.line_cache[pane].get(line)
    }

    pub fn diff_count(&self) -> usize {
        self.merge_cache.len()
    }

    /// Whether there are changes to merge from the left and from the right of a pane.
    pub fn has_mergeable_changes(&self, which: usize) -> (bool, bool) {
        (self.has_mergeable_changes[which], self.has_mergeable_changes[which + 1])
    }

    fn range_from_lines(&self, pane: usize, lines: (i64, i64)) -> (Option<usize>, Option<usize>) {
        let top = self.locate_chunk(pane, lines.0);
        let bottom = self.locate_chunk(pane, lines.1);
        (top.0.or(top.2), bottom.0.or(bottom.1))
    }

    pub fn all_changes(&self) -> &[MergedChunk] {
        &self.merge_cache
    }

    /// The part of the merge cache from chunk `start` to and including `end`.
    fn cached(&self, start: usize, end: usize) -> &[MergedChunk] {
        slice(&self.merge_cache, start as i64, end as i64 + 1)
    }

    fn pair_from<'a>(
        chunks: &'a [MergedChunk],
        from: usize,
        to: usize,
    ) -> impl Iterator<Item = DiffChunk> + 'a {
        let seq = if from == 1 { to / 2 } else { from / 2 };
        chunks.iter().filter_map(move |c| {
            let c = if seq == 0 { c.0 } else { c.1 }?;
            Some(if from == 1 { c } else { c.reversed() })
        })
    }

    /// All changes between the middle pane and an outer one.
    pub fn pair_changes(&self, from: usize, to: usize) -> impl Iterator<Item = DiffChunk> + '_ {
        Self::pair_from(&self.merge_cache, from, to)
    }

    /// The changes between two panes that touch the given (inclusive) line ranges.
    pub fn pair_changes_in(
        &self,
        from: usize,
        to: usize,
        from_lines: (i64, i64),
        to_lines: (i64, i64),
    ) -> impl Iterator<Item = DiffChunk> + '_ {
        let (start1, end1) = self.range_from_lines(from, from_lines);
        let (start2, end2) = self.range_from_lines(to, to_lines);
        let nothing = (start1.is_none() || end1.is_none()) && (start2.is_none() || end2.is_none());
        let start = [start1, start2].into_iter().flatten().min();
        let end = [end1, end2].into_iter().flatten().max();
        let chunks = match (nothing, start, end) {
            (false, Some(start), Some(end)) => self.cached(start, end),
            _ => &[],
        };
        Self::pair_from(chunks, from, to)
    }

    fn single_from(chunks: &[MergedChunk], pane: usize) -> impl Iterator<Item = DiffChunk> + '_ {
        chunks.iter().filter_map(move |c| match pane {
            0 => c.0.map(|c| c.reversed()),
            2 => c.1.map(|c| c.reversed()),
            _ => c.0.or(c.1),
        })
    }

    /// All changes as seen by a single pane.
    pub fn single_changes(&self, pane: usize) -> impl Iterator<Item = DiffChunk> + '_ {
        Self::single_from(&self.merge_cache, pane)
    }

    /// The changes in a single pane that touch the given (inclusive) line range.
    pub fn single_changes_in(
        &self,
        pane: usize,
        lines: (i64, i64),
    ) -> impl Iterator<Item = DiffChunk> + '_ {
        let chunks = match self.range_from_lines(pane, lines) {
            (Some(start), Some(end)) => self.cached(start, end),
            _ => &[],
        };
        Self::single_from(chunks, pane)
    }

    /// Whether the texts were compared and found equal.
    pub fn sequences_identical(&self) -> bool {
        self.initialised && self.diffs.iter().all(Vec::is_empty)
    }

    /// Join the changes of both sides into chunks, for a three-way comparison.
    fn merge_diffs<T: Line>(&self, texts: &[&[T]]) -> Vec<MergedChunk> {
        let seq = [&self.diffs[0][..], &self.diffs[1][..]];
        let mut pos = [0, 0];
        let mut out = Vec::new();
        loop {
            let mut high_seq = match (seq[0].get(pos[0]), seq[1].get(pos[1])) {
                (None, None) => break,
                (None, Some(_)) => 1,
                (Some(_), None) => 0,
                (Some(c0), Some(c1)) if c0.start_a == c1.start_a => {
                    // Insertions come first.
                    usize::from(c0.tag != Tag::Insert && c1.tag == Tag::Insert)
                }
                (Some(c0), Some(c1)) => usize::from(c0.start_a > c1.start_a),
            };
            let high_diff = seq[high_seq][pos[high_seq]];
            let first = pos;
            pos[high_seq] += 1;
            let mut high_mark = high_diff.end_a;
            let mut other_seq = 1 - high_seq;

            while let Some(other) = seq[other_seq].get(pos[other_seq]) {
                let both_insert = high_diff.tag == Tag::Insert && other.tag == Tag::Insert;
                if high_mark < other.start_a || (high_mark == other.start_a && !both_insert) {
                    break;
                }
                pos[other_seq] += 1;
                if high_mark < other.end_a {
                    (high_seq, other_seq) = (other_seq, high_seq);
                    high_mark = other.end_a;
                }
            }

            let using = [&seq[0][first[0]..pos[0]], &seq[1][first[1]..pos[1]]];
            match using {
                [[], one] => out.push((None, Some(one[0]))),
                [one, []] => out.push((Some(one[0]), None)),
                _ => {
                    let merged = merge_blocks(using, texts);
                    match &self.auto {
                        Some(auto) if auto.auto_merge && merged.0.tag == Tag::Conflict => {
                            super::merge::resolve_conflict(using, merged, texts, &mut out);
                        }
                        _ => out.push((Some(merged.0), Some(merged.1))),
                    }
                }
            }
        }
        out
    }

    /// Set the texts to compare, forgetting everything about earlier ones.
    ///
    /// This may take long; see [`compute_diffs`] for doing the slow part elsewhere.
    pub fn set_sequences<T: Line>(&mut self, texts: &[&[T]]) -> ChunkChanges {
        let diffs = compute_diffs(texts, &self.syncpoints, &|| true).expect("never cancelled");
        self.set_diffs(texts, diffs)
    }

    /// Install the result of [`compute_diffs`] for the same texts.
    pub fn set_diffs<T: Line>(
        &mut self,
        texts: &[&[T]],
        diffs: [Vec<DiffChunk>; 2],
    ) -> ChunkChanges {
        assert!(texts.len() <= 3);
        self.num_sequences = texts.len();
        self.seqlength = [0; 3];
        for (length, text) in self.seqlength.iter_mut().zip(texts) {
            *length = text.len() as i64;
        }
        self.diffs = diffs;
        self.initialised = true;
        self.update_merge_cache(texts)
    }

    /// Forget the comparison.
    pub fn clear(&mut self) -> ChunkChanges {
        self.diffs = Default::default();
        self.seqlength = [0; 3];
        self.initialised = false;
        self.old_merge_cache.clear();
        let empty: [&[String]; 3] = [&[]; 3];
        self.update_merge_cache(&empty[..self.num_sequences])
    }
}

/// Compare text1 with text0 and, if there are three, with text2.
pub fn compute_diffs<T: Line>(
    texts: &[&[T]],
    syncpoints: &[Vec<(usize, usize)>; 2],
    keep_going: KeepGoing,
) -> Result<[Vec<DiffChunk>; 2], Cancelled> {
    let mut diffs = [Vec::new(), Vec::new()];
    for i in 0..texts.len().saturating_sub(1) {
        diffs[i] = sync_point_differences(texts[1], texts[i * 2], &syncpoints[i], keep_going)?;
    }
    Ok(diffs)
}

/// Join overlapping changes of both sides into one change per side.
fn merge_blocks<T: Line>(using: [&[DiffChunk]; 2], texts: &[&[T]]) -> (DiffChunk, DiffChunk) {
    let first = [using[0][0], using[1][0]];
    let last = [using[0][using[0].len() - 1], using[1][using[1].len() - 1]];
    let l1 = first[0].start_a.min(first[1].start_a);
    let h1 = last[0].end_a.max(last[1].end_a);
    let low = first.map(|d| l1 - d.start_a + d.start_b);
    let high = last.map(|d| h1 - d.end_a + d.end_b);
    let ((l0, h0), (l2, h2)) = ((low[0], high[0]), (low[1], high[1]));
    let same = h0 - l0 == h2 - l2 && slice(texts[0], l0, h0) == slice(texts[2], l2, h2);
    let tag = match (same, l1 != h1, l0 == h0) {
        (false, _, _) => Tag::Conflict,
        (true, true, true) => Tag::Delete,
        (true, true, false) => Tag::Replace,
        (true, false, _) => Tag::Insert,
    };
    (DiffChunk::new(tag, l1, h1, l0, h0), DiffChunk::new(tag, l1, h1, l2, h2))
}
