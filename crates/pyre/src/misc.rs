// SPDX-FileCopyrightText: 2002-2006 Stephen Kennedy <stevek@gnome.org>
// SPDX-FileCopyrightText: 2009 Vincent Legoll <vincent.legoll@gmail.com>
// SPDX-FileCopyrightText: 2012-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/misc.py` of Meld 3.24.1.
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

//! Port of the text filter functions of `meld/misc.py`.

use crate::engine::Encoding;
use crate::{BytesRegex, MatchError, Regex, Scanner};
use std::fmt;

/// Merge a list of intervals
///
/// Returns a list of intervals with all overlapping (or touching) intervals
/// merged.
pub fn merge_intervals<T: Ord + Copy>(intervals: &[(T, T)]) -> Vec<(T, T)> {
    let mut intervals = intervals.to_vec();
    merge_in_place(&mut intervals);
    intervals
}

fn merge_in_place<T: Ord + Copy>(intervals: &mut Vec<(T, T)>) {
    if intervals.len() < 2 {
        return;
    }
    if !intervals.is_sorted() {
        intervals.sort_unstable();
    }
    // `intervals[..=last]` are the merged ones.
    let mut last = 0;
    for i in 1..intervals.len() {
        let (new_start, new_end) = intervals[i];
        let (_, current_end) = intervals[last];
        if current_end >= new_end {
            continue;
        }
        if current_end < new_start {
            // Intervals do not overlap; create a new one
            last += 1;
            intervals[last] = (new_start, new_end);
        } else {
            // Intervals overlap; extend the current one
            intervals[last].1 = new_end;
        }
    }
    intervals.truncate(last + 1);
}

/// A part of a str that is removed by filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextRange {
    /// Offsets in bytes
    pub bytes: (usize, usize),
    /// Offsets in characters, as used by `GtkTextBuffer`
    pub chars: (usize, usize),
}

/// The result of filtering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filtered<Text, Range> {
    /// The text without the filtered ranges
    pub text: Text,
    /// Disjoint ranges of the original text, in ascending order.  Python calls
    /// `apply_fn` for them in descending order.
    pub ranges: Vec<Range>,
}

/// Why text could not be filtered.  Python raises an exception.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilterError<Range> {
    /// A filtered range contains a newline (AssertionError).  Python has
    /// called `apply_fn` for the ranges when it notices this.
    Newline { ranges: Vec<Range> },
    /// The regular expression engine failed.
    Match(MatchError),
}

impl<Range> fmt::Display for FilterError<Range> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FilterError::Newline { .. } => f.write_str("a text filter matched a newline"),
            FilterError::Match(error) => error.fmt(f),
        }
    }
}

impl<Range: fmt::Debug> std::error::Error for FilterError<Range> {}

/// Start and end, in bytes
pub type Span = (usize, usize);
type Spans = Vec<Span>;

/// Adds everything that a filter removes to `ranges`.
fn collect_ranges<E: Encoding>(
    mut scanner: Scanner<'_, '_, E>,
    groups: usize,
    ranges: &mut Spans,
) -> Result<(), MatchError> {
    if groups == 0 {
        // If there are no groups in the match, use the whole match
        while let Some(span) = scanner.advance_nonempty() {
            ranges.push(span);
        }
    } else {
        // If there are groups in the regex, include all groups that
        // participated in the match
        while scanner.advance().is_some() {
            let spans = (0..groups).filter_map(|i| scanner.matcher.group(i));
            ranges.extend(spans.filter(|span| span.0 != span.1));
        }
    }
    scanner.error.map_or(Ok(()), Err)
}

/// Copies the text without the ranges; `None` if one contains a newline.
fn remove_ranges(text: &[u8], ranges: &Spans) -> Option<Vec<u8>> {
    let removed: usize = ranges.iter().map(|(start, end)| end - start).sum();
    let mut result = Vec::with_capacity(text.len() - removed);
    let mut offset = 0;
    for &(start, end) in ranges {
        // Most ranges are short, so do not call memchr() for them.
        if text[start..end].contains(&b'\n') {
            return None;
        }
        result.extend_from_slice(&text[offset..start]);
        offset = end;
    }
    result.extend_from_slice(&text[offset..]);
    Some(result)
}

/// Adds character offsets to byte ranges.
fn char_ranges(text: &str, ranges: Spans) -> Vec<TextRange> {
    let (mut byte, mut char) = (0, 0);
    let mut char_at = |offset: usize| {
        let part = &text.as_bytes()[byte..offset];
        char += part.iter().filter(|&&b| b & 0xc0 != 0x80).count();
        byte = offset;
        char
    };
    ranges
        .into_iter()
        .map(|bytes| TextRange { bytes, chars: (char_at(bytes.0), char_at(bytes.1)) })
        .collect()
}

/// Apply text filters to a str
///
/// If a regular expression has groups, then the text that the groups match is
/// removed, else the whole match.
pub fn apply_text_filters<'r>(
    text: &str,
    regexes: impl IntoIterator<Item = &'r Regex>,
) -> Result<Filtered<String, TextRange>, FilterError<TextRange>> {
    let mut ranges = Vec::new();
    for regex in regexes {
        collect_ranges(regex.scanner(text), regex.groups(), &mut ranges)
            .map_err(FilterError::Match)?;
    }
    merge_in_place(&mut ranges);
    let result = remove_ranges(text.as_bytes(), &ranges);
    let ranges = char_ranges(text, ranges);
    match result {
        Some(result) => Ok(Filtered {
            text: String::from_utf8(result).expect("ranges end at characters"),
            ranges,
        }),
        None => Err(FilterError::Newline { ranges }),
    }
}

/// Apply text filters to bytes; see [`apply_text_filters`]
pub fn apply_text_filters_bytes<'r>(
    text: &[u8],
    regexes: impl IntoIterator<Item = &'r BytesRegex>,
) -> Result<Filtered<Vec<u8>, Span>, FilterError<Span>> {
    let mut ranges = Vec::new();
    for regex in regexes {
        collect_ranges(regex.scanner(text), regex.groups(), &mut ranges)
            .map_err(FilterError::Match)?;
    }
    merge_in_place(&mut ranges);
    match remove_ranges(text, &ranges) {
        Some(text) => Ok(Filtered { text, ranges }),
        None => Err(FilterError::Newline { ranges }),
    }
}
