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

//! Compares character properties and names with the real Python, for all
//! characters.

mod common;

use common::*;
use pyre::{Flags, Regex};

/// Each pattern is applied to a text of all characters in ascending order.
#[test]
fn classes() {
    let patterns = [
        r"\w+",
        r"\W+",
        r"\d+",
        r"\s+",
        r"(?a)\w+",
        r"(?a)\W+",
        r"(?a)\d+",
        r"(?a)\s+",
        r"\b",
        r"(?i)[a-z]+",
        r"(?i)[^a-z]+",
        r"(?i)[à-ÿ]+",
        r"(?i)[\u0100-\u0600]+",
        r"(?i)[\u1000-\U0010ffff]+",
        r"(?i)[\U00010000-\U0001ffff]+",
        r"(?i)[\U00010400-\U00010410\U0001e900-\U0001e910]+",
        r"(?i)[^\U00010400-\U00010410]+",
        r"(?ai)[a-z\u0100-\u0600]+",
        r"[\u0100-\u0600\d]+",
        r"[^\w\s]+",
        r".+",
    ];
    let mut oracle = Oracle::new();
    let text = unhex_str(&oracle.ask_one("chars"));
    assert_eq!(text.chars().count(), 0x110000 - 0x800);
    let offsets = char_offsets(text.as_bytes());
    oracle.ask(
        &patterns,
        |pattern| format!("hash s 0 {}", hex(pattern.as_bytes())),
        |pattern, answer| {
            let regex = Regex::new(pattern, Flags::NONE).unwrap();
            let own: Vec<String> = regex
                .find_iter(&text)
                .map(|m| format!("{}:{}", offsets[m.start()], offsets[m.end()]))
                .collect();
            assert!(!own.is_empty(), "{pattern}");
            assert!(own.join(",") == answer, "{pattern}");
        },
    );
}

/// Each character with case, matched against all of them.
#[test]
fn ignore_case() {
    let mut oracle = Oracle::new();
    let text = unhex(&oracle.ask_one("cased"));
    let chars: Vec<char> = std::str::from_utf8(&text).unwrap().chars().collect();
    assert!(chars.len() > 2800);
    // The default is a part of them, because this is slow without
    // optimisation.
    let step = if cfg!(debug_assertions) { 8 } else { 1 };
    let mut cases = Vec::new();
    for c in chars.iter().step_by(step).chain(&['k', 's', 'i', 'ß', 'ﬅ']) {
        for pattern in [format!("{c}"), format!("[{c}é]"), format!("[^{c}]+")] {
            cases.push(Case {
                bytes: false,
                flags: 2,
                pattern: pattern.into(),
                texts: vec![text.clone()],
            });
        }
    }
    oracle.ask(&cases, Case::encode, |case, answer| {
        assert_ne!(case.check(answer), Ok('E'));
    });
}

/// Characters that can be used in group names.
#[test]
fn identifiers() {
    let mut cases = Vec::new();
    let all = (0x80..0x110000).filter_map(char::from_u32);
    for c in all.step_by(if cfg!(debug_assertions) { 97 } else { 7 }) {
        for pattern in [format!("(?P<{c}>a)"), format!("(?P<a{c}>a)")] {
            cases.push(Case { bytes: false, flags: 0, pattern: pattern.into(), texts: vec![] });
        }
    }
    Oracle::new().ask(&cases, Case::encode, |case, answer| {
        case.check(answer).unwrap();
    });
}

#[test]
fn names() {
    let step = if cfg!(debug_assertions) { 200 } else { 10 };
    let answer = Oracle::new().ask_one(&format!("names {step}"));
    let (mut valid, mut invalid) = (0, 0);
    for entry in answer.split(',') {
        let (name, code) = entry.split_once(':').unwrap();
        let name = unhex_str(name);
        let regex = Regex::new(&format!(r"\N{{{name}}}"), Flags::NONE);
        match code.parse::<u32>().ok().and_then(char::from_u32) {
            Some(c) => {
                let regex = regex.unwrap_or_else(|e| panic!("{name}: {e}"));
                assert!(regex.is_match_at_start(&c.to_string()), "{name}");
                valid += 1;
            }
            None => {
                assert!(regex.is_err(), "{name}");
                invalid += 1;
            }
        }
    }
    println!("{valid} valid names, {invalid} invalid names");
    assert!(valid > 1000 && invalid > 1000);
}
