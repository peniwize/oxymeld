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

//! Compares patterns with the real Python: acceptance, error messages and
//! positions, number of groups, generated code, and all spans.

mod common;

use common::*;
use std::fmt::Write;

const FLAGS: [u32; 6] = [0, 8, 2, 2 | 8 | 16, 256, 64];

const TEXTS: &[&str] = &[
    "",
    "a",
    "b",
    "ab",
    "abc abd aab aaab abab abcabd",
    "aabaab\nb a\n\naé éa ÉÉ é\n",
    " \t a b  \n\x0b\x0c\r\n  # x\n",
    "x = 1; // $Id: foo $ /* c1 */ y /* c2\n */ $Rev$",
    "\"a\\\"b\" '1.25' <b>1</b> <a>a",
    "AbC aBc KkK SsſßẞİiIı µμΜ ςσΣ ǆǅǄ ﬅﬆ",
    "😀€ 𐐀𐐨 १२ \u{a0}\u{2028}\u{85}x_1",
    "bcd abcd aabbcc cba dcba",
    "[a-b] {1} {a} (a) a{,2} a{1 *+?|^$\\",
    "aa  a\nab:ab :\n a\n#a\n//\nb \n",
    "\0\x07\x08\u{1b}\u{ff}",
    "acbabcbacabaaabbbcccabababcabcacbacbabcab",
    "\n",
    "\n\n",
    "a\n",
    "a\nb",
];

const BYTE_TEXTS: &[&[u8]] = &[
    b"\xe9\xff\x00\x80a\xc3\xa9 \xa0\x85\n",
    b"\xe9a\xe9\xe9 KkK SsS \xdf\xb5 Ab\n\xc9",
    b"\xff\xfe\n\xff",
];

fn check(cases: &[Case]) {
    let (mut accepted, mut rejected, mut slow) = (0, 0, 0);
    let mut differences = Vec::new();
    Oracle::new().ask(cases, Case::encode, |case, answer| {
        match case.check(answer) {
            Ok('C') => accepted += 1,
            Ok('E') => rejected += 1,
            Ok(_) => slow += 1,
            Err(difference) => differences.push(difference),
        };
    });
    println!("{accepted} accepted, {rejected} rejected, {slow} too slow in Python");
    let count = differences.len();
    differences.truncate(10);
    assert!(count == 0, "{count} differences:\n{}", differences.join("\n"));
    assert!(slow * 100 <= cases.len());
}

fn table() -> Vec<String> {
    let patterns: Vec<String> = include_str!("common/patterns.txt")
        .lines()
        .filter(|line| !line.starts_with("#!"))
        .map(|line| line.to_string())
        .collect();
    assert!(patterns.len() > 800);
    patterns
}

#[test]
fn table_str() {
    let texts: Vec<Vec<u8>> = TEXTS.iter().map(|t| (*t).into()).collect();
    let mut cases = Vec::new();
    for pattern in table() {
        for flags in FLAGS {
            cases.push(Case {
                bytes: false,
                flags,
                pattern: pattern.clone().into(),
                texts: texts.clone(),
            });
        }
    }
    check(&cases);
}

#[test]
fn table_bytes() {
    let texts: Vec<Vec<u8>> = TEXTS
        .iter()
        .map(|t| t.as_bytes())
        .chain(BYTE_TEXTS.iter().copied())
        .map(Vec::from)
        .collect();
    let mut cases = Vec::new();
    for pattern in table() {
        for flags in FLAGS.into_iter().chain([4, 4 | 2, 4 | 2 | 8]) {
            cases.push(Case {
                bytes: true,
                flags,
                pattern: pattern.clone().into(),
                texts: texts.clone(),
            });
        }
    }
    // Patterns that are not UTF-8.
    let patterns: [&[u8]; 14] = [
        b"\xe9",
        b"\xe9+",
        b"[\xe0-\xff]",
        b"[^\xe0-\xff]",
        b"(?i)\xe9",
        b"(?Li)\xe9",
        b"\xe9a",
        b"\xff\\n",
        b"[\xe9a]*",
        b"\\\xe9",
        b"(?P<\xe9>a)",
        b"(?P=\xe9)",
        b".*\xe9",
        b".*?\xff",
    ];
    for pattern in patterns {
        for flags in [0, 2, 8] {
            cases.push(Case { bytes: true, flags, pattern: pattern.into(), texts: texts.clone() });
        }
    }
    check(&cases);
}

/// Flags that are not valid for the type of the pattern.
#[test]
fn flag_combinations() {
    let mut cases = Vec::new();
    for flags in (0..512).filter(|f| f & 0b1000_0001 == 0) {
        for pattern in ["a", " A b", "(?a)\\w", "(?L)a", "(?u)a", "(?i:a)", "^a.$"] {
            for bytes in [false, true] {
                cases.push(Case {
                    bytes,
                    flags,
                    pattern: pattern.into(),
                    texts: vec!["Ab a\nb".into(), "ab\n".into()],
                });
            }
        }
    }
    check(&cases);
}

struct Generator {
    rng: Rng,
    bytes: bool,
    groups: usize,
    names: usize,
    size: usize,
}

impl Generator {
    const CHARS: [&'static str; 16] =
        ["a", "a", "a", "b", "b", "c", "A", "B", "1", " ", "_", "é", "É", "ſ", "€", "𐐀"];

    fn char(&mut self) -> &'static str {
        self.rng.pick(&Self::CHARS)
    }

    fn class_item(&mut self, out: &mut String) {
        match self.rng.below(10) {
            0 => *out += self.rng.pick(&["\\d", "\\D", "\\s", "\\S", "\\w", "\\W"]),
            1 | 2 => {
                let mut ends = [self.char(), self.char()];
                ends.sort();
                *out += &format!("{}-{}", ends[0], ends[1]);
            }
            3 => *out += self.rng.pick(&["\\n", "\\t", "\\x41", "-", "\\-", "\\]", "^", "\\101"]),
            _ => *out += self.char(),
        }
    }

    fn atom(&mut self, depth: usize, out: &mut String) {
        self.size += 1;
        let max = if depth == 0 || self.size > 25 { 14 } else { 26 };
        match self.rng.below(max) {
            0..=6 => *out += self.char(),
            7 => out.push('.'),
            8 => *out += self.rng.pick(&["^", "$", "\\b", "\\B", "\\A", "\\Z"]),
            9 => *out += self.rng.pick(&["\\d", "\\D", "\\s", "\\S", "\\w", "\\W", "\\n"]),
            10 | 11 => {
                out.push('[');
                if self.rng.chance(30) {
                    out.push('^');
                }
                for _ in 0..1 + self.rng.below(4) {
                    self.class_item(out);
                }
                out.push(']');
            }
            12 | 13 => {
                if self.groups > 0 {
                    let group = 1 + self.rng.below(self.groups);
                    let _ = write!(out, "(?:\\{group})");
                } else {
                    *out += self.char();
                }
            }
            14..=17 => {
                self.groups += 1;
                if self.rng.chance(20) {
                    self.names += 1;
                    let _ = write!(out, "(?P<n{}>", self.names);
                } else {
                    out.push('(');
                }
                self.alternatives(depth - 1, out);
                out.push(')');
            }
            18 | 19 => {
                *out += "(?:";
                self.alternatives(depth - 1, out);
                out.push(')');
            }
            20 => {
                *out += "(?>";
                self.alternatives(depth - 1, out);
                out.push(')');
            }
            21 | 22 => {
                *out += self.rng.pick(&["(?=", "(?!", "(?<=", "(?<!"]);
                self.alternatives(depth - 1, out);
                out.push(')');
            }
            23 => {
                let group = 1 + self.rng.below(self.groups + 1);
                let _ = write!(out, "(?({group})");
                self.sequence(depth - 1, out);
                if self.rng.chance(70) {
                    out.push('|');
                    self.sequence(depth - 1, out);
                }
                out.push(')');
            }
            24 => {
                let flags = ["i", "s", "m", "x", "a", "i-s", "-i", "ai", "ms-i"];
                let _ = write!(out, "(?{}:", self.rng.pick(&flags));
                self.alternatives(depth - 1, out);
                out.push(')');
            }
            _ => {
                if self.names > 0 {
                    let name = 1 + self.rng.below(self.names);
                    let _ = write!(out, "(?P=n{name})");
                } else {
                    *out += "(?#x)";
                }
            }
        }
    }

    fn sequence(&mut self, depth: usize, out: &mut String) {
        for _ in 0..self.rng.below(4) + (depth > 1) as usize {
            self.atom(depth, out);
            if self.rng.chance(40) {
                *out += self
                    .rng
                    .pick(&["*", "*", "+", "?", "{2}", "{1,2}", "{,2}", "{2,}", "{0}", "{0,1}"]);
                *out += self.rng.pick(&["", "", "", "?", "?", "+"]);
            }
        }
    }

    fn alternatives(&mut self, depth: usize, out: &mut String) {
        self.sequence(depth, out);
        while self.rng.chance(30) {
            out.push('|');
            self.sequence(depth, out);
        }
    }

    /// Replaces some characters by others that have a special meaning.
    fn damage(&mut self, pattern: String) -> String {
        const TOKENS: [&str; 34] = [
            "(", ")", "[", "]", "{", "}", "*", "+", "?", "|", "^", "$", "\\", "-", ",", "1", "2",
            "0", "(?", "(?P<", "(?P=", ">", "<", "=", "!", ":", "#", " ", "i", "x", "\\x", "\\u",
            "\\N{", "9",
        ];
        let mut chars: Vec<String> = pattern.chars().map(|c| c.to_string()).collect();
        for _ in 0..1 + self.rng.below(3) {
            let at = self.rng.below(chars.len() + 1);
            let token = self.rng.pick(&TOKENS).to_string();
            match self.rng.below(3) {
                0 => chars.insert(at, token),
                _ if at == chars.len() => {}
                1 => chars[at] = token,
                _ => drop(chars.remove(at)),
            }
        }
        chars.concat()
    }

    fn text(&mut self) -> Vec<u8> {
        let len = self.rng.below(14);
        let mut text = Vec::new();
        for _ in 0..len {
            if self.rng.chance(12) {
                text.push(b'\n');
            } else if self.bytes && self.rng.chance(10) {
                text.push(self.rng.below(256) as u8);
            } else {
                text.extend_from_slice(self.char().as_bytes());
            }
        }
        text
    }

    fn case(&mut self) -> Case {
        (self.groups, self.names, self.size) = (0, 0, 0);
        self.bytes = self.rng.chance(40);
        let mut pattern = String::new();
        if self.rng.chance(20) {
            pattern += self.rng.pick(&["(?i)", "(?m)", "(?s)", "(?x)", "(?a)", "(?ims)", "(?ai)"]);
        }
        let depth = self.rng.below(4);
        self.alternatives(depth, &mut pattern);
        if self.rng.chance(15) {
            pattern = self.damage(pattern);
        }
        let mut flags = 0;
        for (flag, chance) in [(2, 25), (8, 30), (16, 15), (64, 5), (256, 5)] {
            if self.rng.chance(chance) {
                flags |= flag;
            }
        }
        if self.bytes && flags & 256 == 0 && self.rng.chance(10) {
            flags |= 4;
        }
        Case {
            bytes: self.bytes,
            flags,
            pattern: pattern.into(),
            texts: (0..4).map(|_| self.text()).collect(),
        }
    }
}

/// `PYRE_CASES=1000000 PYRE_SEED=7 cargo test --release random` for more.
#[test]
fn random() {
    let mut generator =
        Generator { rng: Rng::new(seed()), bytes: false, groups: 0, names: 0, size: 0 };
    let mut left = cases(25_000);
    while left > 0 {
        let count = left.min(50_000);
        left -= count;
        let cases: Vec<Case> = (0..count).map(|_| generator.case()).collect();
        check(&cases);
    }
}

/// Every pattern of the table, with random changes.
#[test]
fn random_changes() {
    let mut generator =
        Generator { rng: Rng::new(seed()), bytes: false, groups: 0, names: 0, size: 0 };
    let table = table();
    let mut left = cases(25_000);
    while left > 0 {
        let count = left.min(50_000);
        left -= count;
        let cases: Vec<Case> = (0..count)
            .map(|i| {
                generator.bytes = generator.rng.chance(40);
                let pattern = table[(i + generator.rng.below(2)) % table.len()].clone();
                Case {
                    bytes: generator.bytes,
                    flags: FLAGS[generator.rng.below(FLAGS.len())],
                    pattern: generator.damage(pattern).into(),
                    texts: (0..3).map(|_| generator.text()).collect(),
                }
            })
            .collect();
        check(&cases);
    }
}
