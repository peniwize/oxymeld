// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later
//
// This file is part of Oxymeld.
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

//! Tests of the `filters` and `misc` modules: the ones of Meld, and
//! comparisons with the Python functions.

mod common;

use common::*;
use pyre::filters::{shell_to_regex, FilterEntry, FilterType};
use pyre::misc::{
    apply_text_filters, apply_text_filters_bytes, merge_intervals, FilterError, TextRange,
};
use pyre::{escape, BytesRegex, Flags, Regex};
use std::cell::RefCell;

thread_local! {
    static MESSAGES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Collects the log messages of each thread, i.e. of each test.
struct Logger;

impl log::Log for Logger {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        assert_eq!(record.level(), log::Level::Warn);
        assert_eq!(record.target(), "meld.filters");
        MESSAGES.with_borrow_mut(|m| m.push(record.args().to_string()));
    }

    fn flush(&self) {}
}

fn start_logging() {
    // This fails if another test has done it.
    let _ = log::set_logger(&Logger);
    log::set_max_level(log::LevelFilter::Trace);
}

// test/test_filters.py

#[test]
fn file_filters() {
    let cases: [(&[&str], &str, bool); 10] = [
        (&["*.csv"], "foo.csv", true),
        (&["*.cvs"], "foo.csv", false),
        (&["*.csv *.xml"], "foo.csv", true),
        (&["*.csv *.xml"], "foo.xml", true),
        (&["*.csv", "*.xml"], "foo.csv", true),
        (&["*.csv", "*.xml"], "foo.xml", true),
        (&["*.csv", "*.xml"], "dumbtest", false),
        (&["thing*csv"], "thingcsv", true),
        (&["thing*csv"], "thingwhatevercsv", true),
        (&["thing*csv"], "csvthing", false),
    ];
    for (patterns, filename, expected) in cases {
        let matched = patterns.iter().any(|p| {
            FilterEntry::new_from_gsetting(("name", true, p), FilterType::Shell)
                .filter
                .unwrap()
                .is_match_at_start(filename)
        });
        assert_eq!(matched, expected, "{patterns:?} {filename}");
    }
}

#[test]
fn bad_regex_compilation() {
    for pattern in ["*.foo*", r"\xfoo"] {
        let f = FilterEntry::new_from_gsetting(("name", true, pattern), FilterType::Regex);
        assert!(f.filter.is_none());
        assert!(!f.active);
    }
}

// test/test_misc.py

#[test]
fn merge() {
    type Intervals<'a> = &'a [(i32, i32)];
    let cases: [(Intervals, Intervals); 8] = [
        // Dominated by a single range
        (&[(1, 5), (5, 9), (10, 11), (0, 20)], &[(0, 20)]),
        // No overlap
        (&[(1, 5), (6, 9), (10, 11)], &[(1, 5), (6, 9), (10, 11)]),
        // Two overlap points between ranges
        (&[(1, 5), (5, 9), (10, 12), (11, 20)], &[(1, 9), (10, 20)]),
        // Two overlap points between ranges, out of order
        (&[(5, 9), (1, 5), (11, 20), (10, 12)], &[(1, 9), (10, 20)]),
        // Two equal ranges
        (&[(1, 5), (7, 8), (1, 5)], &[(1, 5), (7, 8)]),
        // Three ranges overlap
        (&[(1, 5), (4, 10), (9, 15)], &[(1, 15)]),
        (&[], &[]),
        (&[(3, 4)], &[(3, 4)]),
    ];
    for (intervals, expected) in cases {
        assert_eq!(merge_intervals(intervals), expected);
    }
}

// test/test_filediff.py: test_filter_text

#[test]
fn filter_text() {
    let regexes = ["#.*", r"/\*.*\*/", "a(.*)b", "x(.*)y(.*)z", r"\$\w+:([^\n$]+)\$"].map(|p| {
        FilterEntry::new_from_gsetting(("name", true, p), FilterType::Regex).filter.unwrap()
    });
    type Case<'a> = (&'a str, &'a [(usize, usize)], &'a str);
    let cases: [Case; 10] = [
        // Matching without groups
        ("# asdasdasdasdsad", &[(0, 17)], ""),
        // Matching with single group
        ("asdasdasdasdsab", &[(1, 14)], "ab"),
        // Matching with multiple groups
        ("xasdyasdz", &[(1, 4), (5, 8)], "xyz"),
        // Matching with multiple partially overlapping filters
        ("qaqxqbyqzq", &[(2, 6), (7, 8)], "qayzq"),
        // Matching with multiple fully overlapping filters
        ("qaqxqybqzq", &[(2, 8)], "qazq"),
        // Matching with and without groups, with single dominated match
        ("# asdasdasdasdsab", &[(0, 17)], ""),
        // Matching with and without groups, with partially overlapping filters
        ("/*a*/ub", &[(0, 6)], "b"),
        // Non-matching with groups
        ("xasdyasdx", &[], "xasdyasdx"),
        // Multiple lines with non-overlapping filters
        ("#ab\na2b", &[(0, 3), (5, 6)], "\nab"),
        // CVS keyword
        ("$Author: John Doe $", &[(8, 18)], "$Author:$"),
    ];
    for (text, ignored_ranges, expected_text) in cases {
        let result = apply_text_filters(text, &regexes).unwrap();
        let ranges: Vec<_> = result.ranges.iter().map(|r| r.chars).collect();
        assert_eq!(ranges, ignored_ranges);
        assert_eq!(result.text, expected_text);
    }
}

#[test]
fn character_offsets() {
    let regex = Regex::new("<([^>]*)>|#.*", Flags::MULTILINE).unwrap();
    let result = apply_text_filters("ä<é€>\n<1>", [&regex]).unwrap();
    assert_eq!(result.text, "ä<>\n<>");
    let ranges = [((3, 8), (2, 4)), ((11, 12), (7, 8))];
    assert_eq!(result.ranges, ranges.map(|(bytes, chars)| TextRange { bytes, chars }));
}

#[test]
fn newline_in_range() {
    let regex = Regex::new("é\\s+", Flags::MULTILINE).unwrap();
    let ranges = vec![TextRange { bytes: (1, 4), chars: (1, 3) }];
    assert_eq!(apply_text_filters("aé\nb", [&regex]), Err(FilterError::Newline { ranges }));
    let regex = BytesRegex::new(b"\\s+", Flags::MULTILINE).unwrap();
    assert_eq!(
        apply_text_filters_bytes(b"a\nb", [&regex]),
        Err(FilterError::Newline { ranges: vec![(1, 2)] })
    );
}

// Comparisons with Python

fn check_filters(cases: &[(FilterType, bool, String)]) {
    start_logging();
    let encode = |(kind, active, text): &(FilterType, bool, String)| {
        let kind = format!("{kind:?}").to_uppercase();
        format!("filter {kind} {} {}", *active as u8, hex(text.as_bytes()))
    };
    let (mut valid, mut invalid, mut raised) = (0, 0, 0);
    Oracle::new().ask(cases, encode, |(kind, active, text), answer| {
        MESSAGES.take();
        let f = FilterEntry::new_from_gsetting(("name", *active, text), *kind);
        let messages = MESSAGES.take().join("\n");
        assert_eq!((&f.label[..], &f.filter_string), ("name", text));
        let check = FilterEntry::check_filter(text, *kind);
        if answer.starts_with('X') {
            // An exception that is not handled: the filter is invalid here.
            let expected = match kind {
                FilterType::Shell => "X IndexError",
                FilterType::Regex => "X OverflowError",
            };
            if answer != expected {
                assert_eq!(answer, "X ValueError", "{text:?}");
            }
            assert!(!f.active && f.filter.is_none() && !check, "{text:?}");
            raised += 1;
            return;
        }
        let pattern = f.filter.as_ref().map(|r| hex(r.pattern().as_bytes()));
        let byte_pattern = f.byte_filter.as_ref().map(|r| hex(r.pattern()));
        let own = format!(
            "F {} {} {} {} {}",
            f.active as u8,
            check as u8,
            pattern.as_deref().unwrap_or("N"),
            byte_pattern.as_deref().unwrap_or("N"),
            hex(messages.as_bytes())
        );
        assert_eq!(own, answer, "{kind:?} {text:?} {messages}");
        *(if check { &mut valid } else { &mut invalid }) += 1;
    });
    println!("{valid} valid, {invalid} invalid, {raised} with exceptions in Python");
}

#[test]
fn shell_filters() {
    let defaults = [
        "#*# .#* ~* *~ *.{orig,bak,swp}",
        ".DS_Store ._* .Spotlight-V100 .Trashes Thumbs.db Desktop.ini",
        "_MTN .bzr .svn .svn .hg .fslckout _FOSSIL_ .fos CVS _darcs .git .svn .osc",
        "*.{pyc,a,obj,o,so,la,lib,dll,exe}",
        "",
        " \t ",
        "a\u{a0}b\u{1c}c\u{2003}d\u{85}e\u{200b}f",
        "[]",
        "[!]",
        "[^]",
        "[!a-c]x",
        "[^a-c]x",
        "[c-a]",
        "[",
        "]",
        "{",
        "}",
        "{}",
        "{a}",
        "{a,b",
        "{a,{b,c},d}",
        "{[ab],?}",
        "{[],a}",
        "[{a,b}]",
        "\\",
        "a\\",
        "\\*",
        "\\[a]",
        "a.b+c(d)|e$^",
        "é*",
        "*.é a'b",
        "[é-a] '\"",
        "[\\w]",
        "[\\]",
        "[a\\]b]",
    ];
    let mut rng = Rng::new(seed());
    let mut cases: Vec<_> = defaults.iter().map(|d| d.to_string()).collect();
    let tokens = [
        "a", "b", ".", "*", "?", "[", "]", "[", "]", "{", "}", ",", "!", "^", "\\", "-", " ", "é",
        "'", "\"", "\n", "(", "|",
    ];
    for _ in 0..common::cases(20_000) {
        let len = rng.below(12);
        cases.push((0..len).map(|_| rng.pick(&tokens)).collect());
    }
    let cases: Vec<_> = cases.into_iter().map(|c| (FilterType::Shell, true, c)).collect();
    check_filters(&cases);
}

#[test]
fn regex_filters() {
    let patterns = include_str!("common/patterns.txt").lines();
    let extra = ["\u{7f}\u{ad}\u{378}\u{e000}(", "\u{1f600}\u{e0001}\t\r\n'(", "'\"(", "'\\("];
    let cases: Vec<_> = patterns
        .chain(extra)
        .enumerate()
        .map(|(i, p)| (FilterType::Regex, i % 3 != 0, p.to_string()))
        .collect();
    check_filters(&cases);
}

#[test]
fn escapes() {
    let mut cases: Vec<String> = (0..0x250).filter_map(char::from_u32).map(String::from).collect();
    cases.push(cases.concat());
    Oracle::new().ask(
        &cases,
        |c| format!("escape {}", hex(c.as_bytes())),
        |case, answer| assert_eq!(escape(case), unhex_str(answer)),
    );
    // The result of shell_to_regex() is checked with the filters above.
    assert_eq!(shell_to_regex("{a,b*}.c").unwrap(), r"(a|b.*)\.c$");
}

fn show(ranges: impl Iterator<Item = (usize, usize)>) -> String {
    let ranges: Vec<_> = ranges.map(|(a, b)| format!("{a}:{b}")).collect();
    if ranges.is_empty() {
        "-".into()
    } else {
        ranges.join(",")
    }
}

#[test]
fn apply() {
    start_logging();
    let patterns = [
        r"\$\w+(:[^\n$]+)?\$",
        r"//.*",
        r"/\*.*?\*/",
        r"[ \t\r\f\v]*",
        r"^[ \t\r\f\v]*",
        r"[ \t\r\f\v]*$",
        r"#.*",
        r"(a)|b",
        r"((a)b)?",
        r"é+",
        r"x(é)?(#)?",
        r"\s+",
        r"(?s)a.",
        r"*",
        r"a|(?=(b))",
    ];
    let tokens = [
        "a",
        "b",
        "é",
        "\u{1f600}",
        " ",
        "\t",
        "\n",
        "#",
        "//",
        "/*",
        "*/",
        "$Id: x $",
        "$Id$",
        "x",
        "\r",
        "\x0b",
    ];
    let mut rng = Rng::new(seed());
    let cases: Vec<_> = (0..common::cases(20_000))
        .map(|_| {
            let bytes = rng.chance(40);
            let mut text = Vec::new();
            for _ in 0..rng.below(20) {
                text.extend_from_slice(rng.pick(&tokens).as_bytes());
                if bytes && rng.chance(10) {
                    text.push(rng.below(256) as u8);
                }
            }
            let patterns: Vec<&str> = (0..rng.below(4)).map(|_| rng.pick(&patterns)).collect();
            (bytes, text, patterns)
        })
        .collect();
    let encode = |(bytes, text, patterns): &(bool, Vec<u8>, Vec<&str>)| {
        let mut line = format!("apply {} {}", if *bytes { 'b' } else { 's' }, hex(text));
        for pattern in patterns {
            line = line + " " + &hex(pattern.as_bytes());
        }
        line
    };
    let (mut filtered, mut newlines) = (0, 0);
    Oracle::new().ask(&cases, encode, |(bytes, text, patterns), answer| {
        let own = if *bytes {
            let regexes: Vec<_> = patterns
                .iter()
                .filter_map(|p| BytesRegex::new(p.as_bytes(), Flags::MULTILINE).ok())
                .collect();
            match apply_text_filters_bytes(text, &regexes) {
                Ok(f) => format!("R{} {}", hex(&f.text), show(f.ranges.into_iter())),
                Err(FilterError::Newline { ranges }) => format!("A {}", show(ranges.into_iter())),
                Err(e) => panic!("{e}"),
            }
        } else {
            let regexes: Vec<_> =
                patterns.iter().filter_map(|p| Regex::new(p, Flags::MULTILINE).ok()).collect();
            let text = std::str::from_utf8(text).unwrap();
            let offsets = char_offsets(text.as_bytes());
            let check = |ranges: Vec<TextRange>| {
                for r in &ranges {
                    let chars = (offsets[r.bytes.0], offsets[r.bytes.1]);
                    assert_eq!(chars, r.chars);
                }
                show(ranges.into_iter().map(|r| r.chars))
            };
            match apply_text_filters(text, &regexes) {
                Ok(f) => format!("R{} {}", hex(f.text.as_bytes()), check(f.ranges)),
                Err(FilterError::Newline { ranges }) => format!("A {}", check(ranges)),
                Err(e) => panic!("{e}"),
            }
        };
        assert_eq!(own, answer, "{patterns:?} on {:?}", String::from_utf8_lossy(text));
        newlines += own.starts_with('A') as usize;
        filtered += (own.starts_with('R') && !own.ends_with('-')) as usize;
    });
    println!("{filtered} filtered, {newlines} with newlines");
    assert!(filtered > 1000 && newlines > 500);
}

#[test]
fn random_intervals() {
    let mut rng = Rng::new(seed());
    let cases: Vec<Vec<(usize, usize)>> = (0..5000)
        .map(|_| {
            (0..rng.below(8))
                .map(|_| {
                    let start = rng.below(30);
                    (start, start + rng.below(8))
                })
                .collect()
        })
        .collect();
    let encode = |case: &Vec<(usize, usize)>| {
        let pairs: String = case.iter().map(|(a, b)| format!(" {a}:{b}")).collect();
        format!("merge{pairs}")
    };
    Oracle::new().ask(&cases, encode, |case, answer| {
        assert_eq!(show(merge_intervals(case).into_iter()), answer, "{case:?}");
    });
}
