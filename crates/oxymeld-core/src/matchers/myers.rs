// SPDX-FileCopyrightText: 2009-2013 Piotr Piastucki <the_leech@users.berlios.de>
// SPDX-FileCopyrightText: 2012-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/matchers/myers.py` of Meld 3.24.1.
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

//! Myers/Wu O(NP) sequence matchers; a port of `meld/matchers/myers.py`.
//!
//! The algorithm is kept step for step, because which of several equally short edit scripts it
//! finds decides what the user sees.

use crate::line::Line;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::Hash;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Tag {
    Replace,
    Insert,
    Delete,
    Conflict,
    Equal,
}

impl Tag {
    /// The tag of the same change seen from the other side.
    pub fn reversed(self) -> Tag {
        match self {
            Tag::Insert => Tag::Delete,
            Tag::Delete => Tag::Insert,
            other => other,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Tag::Replace => "replace",
            Tag::Insert => "insert",
            Tag::Delete => "delete",
            Tag::Conflict => "conflict",
            Tag::Equal => "equal",
        }
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A change between lines `start_a..end_a` of one text and `start_b..end_b` of another.
///
/// Signed, because the merge code does arithmetic whose intermediate results are allowed to be
/// negative.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct DiffChunk {
    pub tag: Tag,
    pub start_a: i64,
    pub end_a: i64,
    pub start_b: i64,
    pub end_b: i64,
}

impl DiffChunk {
    pub fn new(tag: Tag, start_a: i64, end_a: i64, start_b: i64, end_b: i64) -> Self {
        DiffChunk { tag, start_a, end_a, start_b, end_b }
    }

    /// The same change seen from the other text.
    pub fn reversed(&self) -> Self {
        DiffChunk::new(self.tag.reversed(), self.start_b, self.end_b, self.start_a, self.end_a)
    }

    /// Both ranges shifted.
    pub fn offset(&self, a: i64, b: i64) -> Self {
        DiffChunk::new(self.tag, self.start_a + a, self.end_a + a, self.start_b + b, self.end_b + b)
    }
}

/// `len` equal items starting at `a` in one sequence and at `b` in the other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MatchingBlock {
    pub a: usize,
    pub b: usize,
    pub len: usize,
}

/// Returned when the `keep_going` callback stopped a comparison.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cancelled;

/// Called regularly during long comparisons; returning false abandons the comparison.
pub type KeepGoing<'a> = &'a dyn Fn() -> bool;

const NONE: u32 = u32::MAX;

/// One run of matches on the way to a furthest-reaching point.
struct Snake {
    prev: u32,
    refs: u32,
    x: u32,
    y: u32,
    len: u32,
}

/// Reference-counted linked snakes in one allocation.
///
/// Most snakes become unreachable soon after they are found, so freeing them keeps memory
/// proportional to the live paths rather than to the square of the number of differences.
#[derive(Default)]
struct SnakeArena {
    snakes: Vec<Snake>,
    free: Vec<u32>,
}

impl SnakeArena {
    /// Create a snake that owns one reference to `prev`; the result carries one reference.
    fn add(&mut self, prev: u32, x: usize, y: usize, len: usize) -> u32 {
        self.retain(prev);
        let snake = Snake { prev, refs: 1, x: x as u32, y: y as u32, len: len as u32 };
        match self.free.pop() {
            Some(id) => {
                self.snakes[id as usize] = snake;
                id
            }
            None => {
                self.snakes.push(snake);
                (self.snakes.len() - 1) as u32
            }
        }
    }

    fn retain(&mut self, id: u32) {
        if id != NONE {
            self.snakes[id as usize].refs += 1;
        }
    }

    fn release(&mut self, mut id: u32) {
        while id != NONE {
            let snake = &mut self.snakes[id as usize];
            snake.refs -= 1;
            if snake.refs > 0 {
                return;
            }
            self.free.push(id);
            id = snake.prev;
        }
    }
}

/// Which preprocessing step to use to leave out items that cannot match.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Discard {
    /// Leave out items that do not occur in the other sequence.
    Lines,
    /// Leave out items that are not in a triple occurring in the other sequence.
    Triples,
}

/// `(kept items, their indices)` for the items of `b` that occur in `a`.
fn index_matching(a: &[u32], b: &[u32], ids: usize) -> (Vec<u32>, Vec<u32>) {
    let mut present = vec![false; ids];
    for &item in a {
        present[item as usize] = true;
    }
    let (mut matches, mut index) = (Vec::new(), Vec::new());
    for (i, &item) in b.iter().enumerate() {
        if present[item as usize] {
            matches.push(item);
            index.push(i as u32);
        }
    }
    (matches, index)
}

fn index_matching_triples(a: &[u32], b: &[u32]) -> (Vec<u32>, Vec<u32>) {
    let triples: HashSet<&[u32]> = a.windows(3).collect();
    let (mut matches, mut index) = (Vec::new(), Vec::new());
    let mut next_poss_match = 0;
    for i in 2..b.len() {
        if !triples.contains(&b[i - 2..=i]) {
            continue;
        }
        // Do not record an item twice when triples overlap.
        for (j, &item) in b.iter().enumerate().take(i + 1).skip(next_poss_match.max(i - 2)) {
            matches.push(item);
            index.push(j as u32);
        }
        next_poss_match = i + 1;
    }
    (matches, index)
}

/// Replace items by small integers, equal exactly when the items are equal.
fn intern<T: Eq + Hash>(a: &[T], b: &[T]) -> (Vec<u32>, Vec<u32>, usize) {
    let mut ids: HashMap<&T, u32> = HashMap::with_capacity(a.len().max(b.len()));
    let mut convert = |seq| {
        let mut out = Vec::with_capacity(<[T]>::len(seq));
        for item in seq {
            let next = ids.len() as u32;
            out.push(*ids.entry(item).or_insert(next));
        }
        out
    };
    let (ia, ib) = (convert(a), convert(b));
    let count = ids.len();
    (ia, ib, count)
}

/// The O(NP) search.  Returns the matching runs `(x, y, len)` in ascending order.
fn find_snakes(
    a: &[u32],
    b: &[u32],
    keep_going: KeepGoing,
) -> Result<Vec<(usize, usize, usize)>, Cancelled> {
    let (m, n) = (a.len() as i64, b.len() as i64);
    if m == 0 || n == 0 {
        return Ok(Vec::new());
    }
    let middle = m + 1;
    let delta = n - m + middle;
    let (dmin, dmax) = (middle.min(delta), middle.max(delta));
    let mut arena = SnakeArena::default();
    // Furthest reaching points: position in `b` and the last snake on the way there.
    let mut fp: Vec<(i64, u32)> = vec![(-1, NONE); (n + m + 2) as usize];

    // Follow a run of matches from (x, y).  Consumes the reference to `node` and returns one.
    let follow = |arena: &mut SnakeArena, y: i64, km: i64, node: u32| -> (i64, u32) {
        let x = y - km + middle;
        debug_assert!(x >= 0);
        if x >= m || y >= n {
            return (y, node);
        }
        let len = a[x as usize..].iter().zip(&b[y as usize..]).take_while(|(p, q)| p == q).count();
        if len == 0 {
            return (y, node);
        }
        let new = arena.add(node, x as usize, y as usize, len);
        arena.release(node);
        (y + len as i64, new)
    };
    let store = |arena: &mut SnakeArena, fp: &mut [(i64, u32)], km: i64, y: i64, node: u32| {
        arena.retain(node);
        let old = std::mem::replace(&mut fp[km as usize], (y, node));
        arena.release(old.1);
    };

    let mut p = -1;
    let last = loop {
        p += 1;
        if p % 100 == 0 && !keep_going() {
            return Err(Cancelled);
        }
        // Move along the vertical edge.
        let (mut yv, mut node) = (-1, NONE);
        for km in dmin - p..delta {
            let t = fp[(km + 1) as usize];
            if yv < t.0 {
                arena.retain(t.1);
                arena.release(node);
                (yv, node) = t;
            } else {
                yv += 1;
            }
            (yv, node) = follow(&mut arena, yv, km, node);
            store(&mut arena, &mut fp, km, yv, node);
        }
        arena.release(node);
        // Move along the horizontal edge.
        let (mut yh, mut node) = (-1, NONE);
        for km in (delta + 1..=dmax + p).rev() {
            let t = fp[(km - 1) as usize];
            if yh <= t.0 {
                arena.retain(t.1);
                arena.release(node);
                (yh, node) = t;
                yh += 1;
            }
            (yh, node) = follow(&mut arena, yh, km, node);
            store(&mut arena, &mut fp, km, yh, node);
        }
        arena.release(node);
        // The point on the diagonal that leads to the sink.
        let (y, node) = if yv < yh {
            fp[(delta + 1) as usize]
        } else {
            let t = fp[(delta - 1) as usize];
            (t.0 + 1, t.1)
        };
        arena.retain(node);
        let (y, node) = follow(&mut arena, y, delta, node);
        store(&mut arena, &mut fp, delta, y, node);
        arena.release(node);
        if y >= n {
            break node;
        }
    };

    let mut snakes = Vec::new();
    let mut id = last;
    while id != NONE {
        let s = &arena.snakes[id as usize];
        snakes.push((s.x as usize, s.y as usize, s.len as usize));
        id = s.prev;
    }
    snakes.reverse();
    Ok(snakes)
}

/// Join chunks that turn out to be adjacent copies of each other, which reduces "chaff".
fn postprocess<T: Eq>(a: &[T], b: &[T], blocks: &[MatchingBlock]) -> Vec<MatchingBlock> {
    let Some((&last, rest)) = blocks.split_last() else { return Vec::new() };
    let mut out = vec![last];
    let mut i = rest.len();
    while i > 0 {
        i -= 1;
        let mut cur = rest[i];
        while i > 0 {
            let prev = rest[i - 1];
            let adjacent = prev.b + prev.len == cur.b || prev.a + prev.len == cur.a;
            if !adjacent || a[cur.a - prev.len..cur.a] != b[cur.b - prev.len..cur.b] {
                break;
            }
            cur.a -= prev.len;
            cur.b -= prev.len;
            cur.len += prev.len;
            i -= 1;
        }
        out.push(cur);
    }
    out.reverse();
    out
}

fn compute_blocks<T: Eq + Hash>(
    a: &[T],
    b: &[T],
    discard: Discard,
    keep_going: KeepGoing,
) -> Result<Vec<MatchingBlock>, Cancelled> {
    let prefix = a.iter().zip(b).take_while(|(p, q)| p == q).count();
    let (rest_a, rest_b) = (&a[prefix..], &b[prefix..]);
    let suffix = rest_a.iter().rev().zip(rest_b.iter().rev()).take_while(|(p, q)| p == q).count();
    let (rest_a, rest_b) = (&rest_a[..rest_a.len() - suffix], &rest_b[..rest_b.len() - suffix]);

    let (ids_a, ids_b, count) = intern(rest_a, rest_b);
    let skip = match discard {
        Discard::Lines => ids_a.is_empty() || ids_b.is_empty(),
        Discard::Triples => ids_a.len() <= 2 && ids_b.len() <= 2,
    };
    let mut reduced = None;
    if !skip {
        let ((kept_b, index_b), (kept_a, index_a)) = match discard {
            Discard::Lines => {
                (index_matching(&ids_a, &ids_b, count), index_matching(&ids_b, &ids_a, count))
            }
            Discard::Triples => {
                (index_matching_triples(&ids_a, &ids_b), index_matching_triples(&ids_b, &ids_a))
            }
        };
        // Only worth it if enough was left out; the constant is Meld's heuristic.
        if ids_b.len() - kept_b.len() > 10 || ids_a.len() - kept_a.len() > 10 {
            reduced = Some((kept_a, index_a, kept_b, index_b));
        }
    }

    let mut blocks = Vec::new();
    if prefix > 0 {
        blocks.push(MatchingBlock { a: 0, b: 0, len: prefix });
    }
    match &reduced {
        None => {
            for (x, y, len) in find_snakes(&ids_a, &ids_b, keep_going)? {
                blocks.push(MatchingBlock { a: x + prefix, b: y + prefix, len });
            }
        }
        Some((kept_a, index_a, kept_b, index_b)) => {
            for (x, y, len) in find_snakes(kept_a, kept_b, keep_going)? {
                // Split the run wherever something was left out in between.
                let at =
                    |i: usize| (index_a[x + i] as usize + prefix, index_b[y + i] as usize + prefix);
                let (mut start, mut run) = (at(0), 1);
                for i in 1..len {
                    let (prev, next) = (at(i - 1), at(i));
                    if next.0 - prev.0 != 1 || next.1 - prev.1 != 1 {
                        blocks.push(MatchingBlock { a: start.0, b: start.1, len: run });
                        (start, run) = (next, 0);
                    }
                    run += 1;
                }
                blocks.push(MatchingBlock { a: start.0, b: start.1, len: run });
            }
        }
    }
    if suffix > 0 {
        blocks.push(MatchingBlock { a: a.len() - suffix, b: b.len() - suffix, len: suffix });
    }
    blocks.push(MatchingBlock { a: a.len(), b: b.len(), len: 0 });
    Ok(postprocess(a, b, &blocks))
}

/// Append the opcodes described by terminated matching blocks, continuing at `(i, j)`.
fn push_opcodes(out: &mut Vec<DiffChunk>, pos: &mut (i64, i64), blocks: &[MatchingBlock]) {
    for block in blocks {
        let (ai, bj, size) = (block.a as i64, block.b as i64, block.len as i64);
        let (i, j) = *pos;
        let tag = match (i < ai, j < bj) {
            (true, true) => Some(Tag::Replace),
            (true, false) => Some(Tag::Delete),
            (false, true) => Some(Tag::Insert),
            (false, false) => None,
        };
        if let Some(tag) = tag {
            out.push(DiffChunk::new(tag, i, ai, j, bj));
        }
        *pos = (ai + size, bj + size);
        if size > 0 {
            out.push(DiffChunk::new(Tag::Equal, ai, pos.0, bj, pos.1));
        }
    }
}

fn opcodes(blocks: &[MatchingBlock]) -> Vec<DiffChunk> {
    let mut out = Vec::new();
    push_opcodes(&mut out, &mut (0, 0), blocks);
    out
}

fn without_equal(mut chunks: Vec<DiffChunk>) -> Vec<DiffChunk> {
    chunks.retain(|c| c.tag != Tag::Equal);
    chunks
}

/// Matching blocks between two sequences of lines (`MyersSequenceMatcher`).
pub fn matching_blocks<T: Line>(a: &[T], b: &[T]) -> Vec<MatchingBlock> {
    compute_blocks(a, b, Discard::Lines, &|| true).expect("never cancelled")
}

/// All opcodes, including the equal ones.
pub fn line_opcodes<T: Line>(a: &[T], b: &[T]) -> Vec<DiffChunk> {
    opcodes(&matching_blocks(a, b))
}

/// The opcodes of the differences only.
pub fn line_differences<T: Line>(
    a: &[T],
    b: &[T],
    keep_going: KeepGoing,
) -> Result<Vec<DiffChunk>, Cancelled> {
    Ok(without_equal(opcodes(&compute_blocks(a, b, Discard::Lines, keep_going)?)))
}

/// Matching blocks between two strings (`InlineMyersSequenceMatcher`).
pub fn inline_matching_blocks(a: &[char], b: &[char]) -> Vec<MatchingBlock> {
    compute_blocks(a, b, Discard::Triples, &|| true).expect("never cancelled")
}

/// Opcodes between two strings, for highlighting changes inside a chunk.
pub fn inline_opcodes(
    a: &[char],
    b: &[char],
    keep_going: KeepGoing,
) -> Result<Vec<DiffChunk>, Cancelled> {
    Ok(opcodes(&compute_blocks(a, b, Discard::Triples, keep_going)?))
}

/// The matching blocks of each part between synchronisation points, each part terminated.
fn sync_point_parts<T: Line>(
    a: &[T],
    b: &[T],
    syncpoints: &[(usize, usize)],
    keep_going: KeepGoing,
) -> Result<Vec<Vec<MatchingBlock>>, Cancelled> {
    let mut parts = Vec::new();
    let (mut ai, mut bi) = (0, 0);
    let ends = syncpoints.iter().map(|&(aj, bj)| (aj, bj, true));
    for (aj, bj, inner) in ends.chain([(a.len(), b.len(), false)]) {
        if !inner && ai >= a.len() && bi >= b.len() {
            break;
        }
        let part_a = super::slice(a, ai as i64, aj as i64);
        let part_b = super::slice(b, bi as i64, bj as i64);
        let mut blocks = compute_blocks(part_a, part_b, Discard::Lines, keep_going)?;
        for block in &mut blocks {
            block.a += ai;
            block.b += bi;
        }
        parts.push(blocks);
        (ai, bi) = (aj, bj);
    }
    Ok(parts)
}

/// Matching blocks when some lines are pinned to each other (`SyncPointMyersSequenceMatcher`).
pub fn sync_point_matching_blocks<T: Line>(
    a: &[T],
    b: &[T],
    syncpoints: &[(usize, usize)],
) -> Vec<MatchingBlock> {
    if syncpoints.is_empty() {
        return matching_blocks(a, b);
    }
    let parts = sync_point_parts(a, b, syncpoints, &|| true).expect("never cancelled");
    let mut out: Vec<_> = parts.iter().flat_map(|part| &part[..part.len() - 1]).copied().collect();
    out.push(MatchingBlock { a: a.len(), b: b.len(), len: 0 });
    out
}

/// The differences when some lines are pinned to each other.
pub fn sync_point_differences<T: Line>(
    a: &[T],
    b: &[T],
    syncpoints: &[(usize, usize)],
    keep_going: KeepGoing,
) -> Result<Vec<DiffChunk>, Cancelled> {
    if syncpoints.is_empty() {
        return line_differences(a, b, keep_going);
    }
    let mut out = Vec::new();
    let mut pos = (0, 0);
    for part in sync_point_parts(a, b, syncpoints, keep_going)? {
        push_opcodes(&mut out, &mut pos, &part);
    }
    Ok(without_equal(out))
}
