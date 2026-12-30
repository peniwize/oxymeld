// SPDX-FileCopyrightText: 2001 Python Software Foundation
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND Python-2.0.1
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `difflib` of Python.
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
//
// The texts of the other licences, which apply to the parts taken over, are in the folder LICENSES.

//! Differences as a patch; the same algorithm as `unified_diff` of Python's `difflib`.

use std::collections::HashMap;
use std::fmt::Write;

/// Equal lines before and after each change
const CONTEXT: usize = 3;

/// `len` equal lines, starting at `a` in one text and at `b` in the other
type Match = (usize, usize, usize);

struct Matcher {
    /// Both texts, with a number in place of each different line
    a: Vec<usize>,
    b: Vec<usize>,
    /// The positions of each line in the second text, but none of very frequent ones
    positions: Vec<Vec<usize>>,
}

impl Matcher {
    fn new(a: &[&str], b: &[&str]) -> Self {
        let mut numbers = HashMap::new();
        let mut number = |lines: &[&str]| -> Vec<usize> {
            let mut one = |line: &&str| {
                let next = numbers.len();
                *numbers.entry((*line).to_owned()).or_insert(next)
            };
            lines.iter().map(&mut one).collect()
        };
        let (a, b) = (number(a), number(b));
        let mut positions = vec![Vec::new(); numbers.len()];
        for (i, &line) in b.iter().enumerate() {
            positions[line].push(i);
        }
        if b.len() >= 200 {
            for list in positions.iter_mut().filter(|l| l.len() > b.len() / 100 + 1) {
                list.clear();
            }
        }
        Matcher { a, b, positions }
    }

    /// The longest equal part of two ranges; the first one if there are several.
    ///
    /// `lengths` has only zeros, one more than there are lines in the second text.
    fn longest_match(
        &self,
        (a_start, a_end): (usize, usize),
        (b_start, b_end): (usize, usize),
        lengths: &mut [usize],
    ) -> Match {
        let (mut i, mut j, mut len) = (a_start, b_start, 0);
        // `lengths[p + 1]` is the length of the equal part that ends at the last line and `p`.
        let mut last: &[usize] = &[];
        for line in a_start..a_end {
            let all = &self.positions[self.a[line]];
            let from = all.partition_point(|&p| p < b_start);
            let to = all.partition_point(|&p| p < b_end);
            let current = &all[from.min(to)..to];
            // Backwards, because each length depends on the one before it in the last round.
            let mut stale = last.iter().rev().peekable();
            let mut best = None;
            for &p in current.iter().rev() {
                while let Some(&old) = stale.next_if(|&&old| old > p) {
                    lengths[old + 1] = 0;
                }
                stale.next_if(|&&old| old == p);
                let length = lengths[p] + 1;
                lengths[p + 1] = length;
                if length > len && best.is_none_or(|(_, l)| length >= l) {
                    best = Some((p, length));
                }
            }
            for &old in stale {
                lengths[old + 1] = 0;
            }
            if let Some((p, length)) = best {
                (i, j, len) = (line + 1 - length, p + 1 - length, length);
            }
            last = current;
        }
        for &old in last {
            lengths[old + 1] = 0;
        }
        while i > a_start && j > b_start && self.a[i - 1] == self.b[j - 1] {
            (i, j, len) = (i - 1, j - 1, len + 1);
        }
        while i + len < a_end && j + len < b_end && self.a[i + len] == self.b[j + len] {
            len += 1;
        }
        (i, j, len)
    }

    /// All equal parts in order, followed by an empty one at the end of the texts.
    fn matches(&self) -> Vec<Match> {
        let mut found = Vec::new();
        let mut lengths = vec![0; self.b.len() + 1];
        let mut queue = vec![((0, self.a.len()), (0, self.b.len()))];
        while let Some((a, b)) = queue.pop() {
            let (i, j, len) = self.longest_match(a, b, &mut lengths);
            if len > 0 {
                found.push((i, j, len));
                if a.0 < i && b.0 < j {
                    queue.push(((a.0, i), (b.0, j)));
                }
                if i + len < a.1 && j + len < b.1 {
                    queue.push(((i + len, a.1), (j + len, b.1)));
                }
            }
        }
        found.sort_unstable();
        let mut result: Vec<Match> = Vec::new();
        for (i, j, len) in found {
            match result.last_mut() {
                Some(last) if last.0 + last.2 == i && last.1 + last.2 == j => last.2 += len,
                _ => result.push((i, j, len)),
            }
        }
        result.push((self.a.len(), self.b.len(), 0));
        result
    }
}

/// Lines from `a.0` to `a.1` that are equal to, or replaced by, those from `b.0` to `b.1`.
#[derive(Clone, Copy)]
struct Part {
    is_equal: bool,
    a: (usize, usize),
    b: (usize, usize),
}

/// The changes with the lines around them; one element for those that are close to each other.
fn hunks(matches: &[Match]) -> Vec<Vec<Part>> {
    let mut parts = Vec::new();
    let (mut a, mut b) = (0, 0);
    for &(i, j, len) in matches {
        if a < i || b < j {
            parts.push(Part { is_equal: false, a: (a, i), b: (b, j) });
        }
        (a, b) = (i + len, j + len);
        if len > 0 {
            parts.push(Part { is_equal: true, a: (i, a), b: (j, b) });
        }
    }
    if !parts.iter().any(|p| !p.is_equal) {
        return Vec::new();
    }

    let mut hunks = vec![Vec::new()];
    let last = parts.len() - 1;
    for (index, part) in parts.into_iter().enumerate() {
        let length = part.a.1 - part.a.0;
        let kept = if part.is_equal { length.min(CONTEXT) } else { 0 };
        let start = Part { a: (part.a.0, part.a.0 + kept), b: (part.b.0, part.b.0 + kept), ..part };
        let end = Part { a: (part.a.1 - kept, part.a.1), b: (part.b.1 - kept, part.b.1), ..part };
        let hunk = hunks.last_mut().expect("never empty");
        if !part.is_equal {
            hunk.push(part);
        } else if index == 0 {
            hunk.push(end);
        } else if index == last {
            hunk.push(start);
        } else if length > 2 * CONTEXT {
            hunk.push(start);
            hunks.push(vec![end]);
        } else {
            hunk.push(part);
        }
    }
    hunks
}

fn range((start, end): (usize, usize)) -> String {
    match end - start {
        1 => (start + 1).to_string(),
        // An empty range is after the line with its number.
        0 => format!("{start},0"),
        length => format!("{},{length}", start + 1),
    }
}

/// The changes from one text to another in the "unified" format, or "" if they are equal.
///
/// The lines include their line ends.
pub fn unified_diff(a: &[&str], b: &[&str], name_a: &str, name_b: &str) -> String {
    let hunks = hunks(&Matcher::new(a, b).matches());
    if hunks.is_empty() {
        return String::new();
    }
    let mut out = format!("--- {name_a}\n+++ {name_b}\n");
    let add = |out: &mut String, sign: char, lines: &[&str]| {
        for line in lines {
            out.push(sign);
            out.push_str(line);
        }
    };
    for hunk in hunks {
        let (Some(first), Some(last)) = (hunk.first(), hunk.last()) else { continue };
        let ranges = [(first.a.0, last.a.1), (first.b.0, last.b.1)].map(range);
        // Writing to a string cannot fail.
        let _ = writeln!(out, "@@ -{} +{} @@", ranges[0], ranges[1]);
        for part in hunk {
            if part.is_equal {
                add(&mut out, ' ', &a[part.a.0..part.a.1]);
            } else {
                add(&mut out, '-', &a[part.a.0..part.a.1]);
                add(&mut out, '+', &b[part.b.0..part.b.1]);
            }
        }
    }
    out
}

/// Split text into lines with their ends for [`unified_diff`].  A missing one at the end is added.
///
/// Unlike in the original only characters that end a line for `patch` as well do so here.  Others,
/// such as a form feed in the middle of a line, resulted in invalid patches.
pub fn patch_lines(text: &str) -> Vec<String> {
    let end = if text.contains('\n') { '\n' } else { '\r' };
    let mut lines: Vec<String> = text.split_inclusive(end).map(str::to_owned).collect();
    let previous = lines.len().checked_sub(2).map(|i| lines[i].ends_with("\r\n"));
    if let Some(last) = lines.last_mut().filter(|l| !l.ends_with(end)) {
        match (previous, end) {
            (Some(true), _) => last.push_str("\r\n"),
            (Some(false), '\r') => last.push('\r'),
            _ => last.push('\n'),
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    #[test]
    fn line_ends() {
        assert_eq!(patch_lines(""), Vec::<String>::new());
        assert_eq!(patch_lines("a"), ["a\n"]);
        assert_eq!(patch_lines("a\n"), ["a\n"]);
        assert_eq!(patch_lines("a\r\nb\u{c}c"), ["a\r\n", "b\u{c}c\r\n"]);
        assert_eq!(patch_lines("a\rb\nc"), ["a\rb\n", "c\n"]);
        assert_eq!(patch_lines("a\rb"), ["a\r", "b\r"]);
    }

    /// Random texts must give the same patches as with Python.
    #[test]
    fn same_as_python() {
        const SCRIPT: &str = "
import difflib, sys
sys.stdout.reconfigure(newline='\\n')
texts = [t.splitlines(True) for t in sys.stdin.read().split('\\x01')]
for i in range(0, len(texts), 2):
    sys.stdout.write(''.join(difflib.unified_diff(texts[i], texts[i + 1], 'a', 'b')) + '\\x01')
";
        let mut state = 12345u64;
        let mut random = move |limit: usize| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 33) as usize % limit
        };
        let mut texts: Vec<Vec<String>> = Vec::new();
        for case in 0..400 {
            let kinds = [2, 5, 30, 400][case % 4];
            let size = [8, 40, 150, 900][(case / 4) % 4];
            let count = random(size);
            let a: Vec<String> = (0..count).map(|_| format!("{}\n", random(kinds))).collect();
            let mut b = a.clone();
            for _ in 0..random(12) {
                let at = random(b.len() + 1);
                let end = (at + random(5)).min(b.len());
                let new: Vec<_> = (0..random(5)).map(|_| format!("{}\n", random(kinds))).collect();
                b.splice(at..end, new);
            }
            texts.extend([a, b]);
        }
        let input: Vec<String> = texts.iter().map(|t| t.concat()).collect();
        let mut python = Command::new("python3")
            .args(["-I", "-c", SCRIPT])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("python3 is needed for this test");
        let mut stdin = python.stdin.take().unwrap();
        let writer = std::thread::spawn(move || stdin.write_all(input.join("\u{1}").as_bytes()));
        let output = python.wait_with_output().unwrap();
        writer.join().unwrap().unwrap();
        let expected = String::from_utf8(output.stdout).unwrap();
        let expected: Vec<&str> = expected.split_terminator('\u{1}').collect();
        assert_eq!(expected.len(), texts.len() / 2);
        for (pair, expected) in texts.chunks(2).zip(expected) {
            let [a, b] = [&pair[0], &pair[1]].map(|t| t.iter().map(|l| &l[..]).collect::<Vec<_>>());
            assert_eq!(unified_diff(&a, &b, "a", "b"), expected);
        }
    }
}
