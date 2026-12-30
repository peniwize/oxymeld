// SPDX-FileCopyrightText: 2011-2013 Kai Willadsen <kai.willadsen@gmail.com>
// SPDX-FileCopyrightText: 2001 Python Software Foundation
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND Python-2.0.1
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `meld/filters.py` of Meld 3.24.1 and `fnmatch` of Python.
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

//! Port of `meld/filters.py`: file name filters and text filters.

use crate::{escape, unicode, BytesRegex, Flags, Regex};

/// The two kinds of filters (`FilterEntry.REGEX` and `FilterEntry.SHELL`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterType {
    /// A regular expression that is applied to text
    Regex,
    /// Space separated shell patterns that are applied to file names
    Shell,
}

/// Python's log message when `re.compile()` fails.
fn log_failure(pattern: String, flags: Flags) {
    let flags = if flags == Flags::MULTILINE {
        "re.MULTILINE".to_string()
    } else {
        flags.bits().to_string()
    };
    log::warn!(target: "meld.filters", "Error compiling regex {pattern} with flags {flags}");
}

/// `try_compile()` for a str pattern: logs a warning if it is invalid.
///
/// The Python version only handles `re.error`.  Other exceptions, such as the
/// OverflowError for `a{4294967295}`, would prevent Meld from starting; here
/// these patterns are invalid like the others.
pub fn try_compile(pattern: &str, flags: Flags) -> Option<Regex> {
    let compiled = Regex::new(pattern, flags).ok();
    if compiled.is_none() {
        log_failure(unicode::repr_str(pattern), flags);
    }
    compiled
}

/// `try_compile()` for a bytes pattern.
pub fn try_compile_bytes(pattern: &[u8], flags: Flags) -> Option<BytesRegex> {
    let compiled = BytesRegex::new(pattern, flags).ok();
    if compiled.is_none() {
        log_failure(unicode::repr_bytes(pattern), flags);
    }
    compiled
}

/// A filter from the settings.
#[derive(Clone, Debug)]
pub struct FilterEntry {
    pub label: String,
    pub active: bool,
    /// `None` if the filter is invalid or empty
    pub filter: Option<Regex>,
    /// The filter for bytes; only for [`FilterType::Regex`]
    pub byte_filter: Option<BytesRegex>,
    pub filter_string: String,
}

impl FilterEntry {
    fn compile_regex(pattern: &str) -> Option<Regex> {
        try_compile(pattern, Flags::MULTILINE)
    }

    fn compile_shell_pattern(pattern: &str) -> Option<Regex> {
        // like str.split()
        let mut bits =
            pattern.split(|c| unicode::is_space(c as u32)).filter(|bit| !bit.is_empty()).peekable();
        // An empty pattern would match everything, so skip it
        bits.peek()?;
        let regexes: Option<Vec<String>> = bits.map(shell_to_regex).collect();
        let Some(mut regexes) = regexes else {
            log::warn!(target: "meld.filters", "Invalid shell pattern {}", unicode::repr_str(pattern));
            return None;
        };
        let regex = if regexes.len() > 1 {
            format!("({})$", join_alternatives(&regexes))
        } else {
            regexes.remove(0)
        };
        try_compile(&regex, Flags::NONE)
    }

    /// Creates a filter from a `(name, active, filter)` element of the
    /// `text-filters` or `filename-filters` setting.
    pub fn new_from_gsetting(elements: (&str, bool, &str), filter_type: FilterType) -> FilterEntry {
        let (name, active, filter_string) = elements;
        let (filter, byte_filter) = match filter_type {
            FilterType::Regex => (
                Self::compile_regex(filter_string),
                try_compile_bytes(filter_string.as_bytes(), Flags::MULTILINE),
            ),
            FilterType::Shell => (Self::compile_shell_pattern(filter_string), None),
        };
        FilterEntry {
            label: name.into(),
            active: active && filter.is_some(),
            filter,
            byte_filter,
            filter_string: filter_string.into(),
        }
    }

    /// Is the text a valid filter?
    pub fn check_filter(filter_string: &str, filter_type: FilterType) -> bool {
        match filter_type {
            FilterType::Regex => Self::compile_regex(filter_string),
            FilterType::Shell => Self::compile_shell_pattern(filter_string),
        }
        .is_some()
    }
}

/// Joins regular expressions from `shell_to_regex()`, without their "$".
fn join_alternatives(regexes: &[String]) -> String {
    let regexes: Vec<&str> = regexes.iter().map(|r| &r[..r.len() - 1]).collect();
    regexes.join("|")
}

/// Translate a shell pattern to a regular expression.
///
/// We also handle {a,b,c} where fnmatch does not.
///
/// Returns `None` for a pattern with an empty set, `[]`: the Python version
/// raises an IndexError for it (from `stuff[0]`), which nothing catches.
pub fn shell_to_regex(pattern: &str) -> Option<String> {
    let mut rest = pattern;
    let mut res = String::new();
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            // A backslash at the end is ignored.
            '\\' => {
                if let Some(c) = rest.chars().next() {
                    rest = &rest[c.len_utf8()..];
                    res += &escape(c.encode_utf8(&mut [0; 4]));
                }
            }
            '*' => res += ".*",
            '?' => res.push('.'),
            '[' => match rest.split_once(']') {
                None => res += r"\[",
                Some((stuff, after)) => {
                    rest = after;
                    if stuff.is_empty() {
                        return None;
                    }
                    res.push('[');
                    if let Some(stuff) = stuff.strip_prefix('!') {
                        res.push('^');
                        res += stuff;
                    } else if stuff.starts_with('^') {
                        res.push('\\');
                        res += stuff;
                    } else {
                        res += stuff;
                    }
                    res.push(']');
                }
            },
            '{' => match rest.split_once('}') {
                None => res += r"\{",
                Some((stuff, after)) => {
                    rest = after;
                    let regexes: Option<Vec<String>> =
                        stuff.split(',').map(shell_to_regex).collect();
                    res += &format!("({})", join_alternatives(&regexes?));
                }
            },
            c => res += &escape(c.encode_utf8(&mut [0; 4])),
        }
    }
    Some(res + "$")
}
