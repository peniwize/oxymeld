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

//! The connection to the real Python, and helpers for test data.
#![allow(dead_code)]

use pyre::misc::{
    apply_text_filters, apply_text_filters_bytes, merge_intervals, FilterError, Filtered,
};
use pyre::{BytesRegex, Flags, Match, MatchError, Regex};
use std::io::{BufRead, BufReader, Write};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::process::{Child, Command, Stdio};

pub const MELD: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../reference/meld-3.24.1");

/// One long-lived Python process.
pub struct Oracle(Child);

impl Oracle {
    pub fn new() -> Oracle {
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/common/oracle.py");
        let child = Command::new("python3")
            .args(["-I", script, MELD])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("python3 is installed");
        Oracle(child)
    }

    /// Sends all requests, and calls `check` with each request and answer.
    pub fn ask<T: Sync>(
        &mut self,
        requests: &[T],
        encode: impl Fn(&T) -> String + Sync,
        mut check: impl FnMut(&T, &str),
    ) {
        let stdin = self.0.stdin.as_mut().unwrap();
        let mut stdout = BufReader::new(self.0.stdout.as_mut().unwrap());
        std::thread::scope(|scope| {
            // Write in a thread, because the pipes have a limited capacity.
            scope.spawn(|| {
                let mut out = std::io::BufWriter::new(stdin);
                for request in requests {
                    writeln!(out, "{}", encode(request)).unwrap();
                }
            });
            let mut line = String::new();
            let mut failure = None;
            for request in requests {
                line.clear();
                stdout.read_line(&mut line).unwrap();
                assert!(line.ends_with('\n'), "the oracle has stopped");
                // After a failure, read the other answers: the thread above
                // can not finish otherwise.
                if failure.is_none() {
                    let check = AssertUnwindSafe(|| check(request, line.trim_end()));
                    failure = catch_unwind(check).err();
                }
            }
            if let Some(failure) = failure {
                resume_unwind(failure);
            }
        });
    }

    pub fn ask_one(&mut self, request: &str) -> String {
        let mut answer = String::new();
        self.ask(&[request], |r| r.to_string(), |_, a| answer = a.into());
        answer
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

pub fn hex(data: &[u8]) -> String {
    if data.is_empty() {
        return "-".into();
    }
    data.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Vec<u8> {
    if text == "-" {
        return Vec::new();
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

pub fn unhex_str(text: &str) -> String {
    String::from_utf8(unhex(text)).unwrap()
}

/// A small random number generator (xorshift64*).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 33) as usize % n
    }

    pub fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    pub fn pick<'a, T: ?Sized>(&mut self, items: &[&'a T]) -> &'a T {
        items[self.below(items.len())]
    }
}

/// Number of random cases: `PYRE_CASES`, or the default.
pub fn cases(default: usize) -> usize {
    std::env::var("PYRE_CASES").map_or(default, |n| n.parse().unwrap())
}

pub fn seed() -> u64 {
    std::env::var("PYRE_SEED").map_or(1, |n| n.parse().unwrap())
}

/// A compiled pattern of either type.
pub enum Any {
    Str(Regex),
    Bytes(BytesRegex),
}

/// A pattern and the texts to match, in the encoding of the texts.
#[derive(Clone, Debug)]
pub struct Case {
    pub bytes: bool,
    pub flags: u32,
    pub pattern: Vec<u8>,
    pub texts: Vec<Vec<u8>>,
}

impl Case {
    pub fn encode(&self) -> String {
        let mut line = format!(
            "re {} {} {}",
            if self.bytes { 'b' } else { 's' },
            self.flags,
            hex(&self.pattern)
        );
        for text in &self.texts {
            line.push(' ');
            line += &hex(text);
        }
        line
    }

    /// What the oracle should answer.  `skip` are the texts without an answer.
    pub fn answer(&self, skip: &[bool]) -> String {
        let flags = Flags::from_bits(self.flags).unwrap();
        let compiled = if self.bytes {
            BytesRegex::new(&self.pattern, flags).map(Any::Bytes)
        } else {
            Regex::new(std::str::from_utf8(&self.pattern).unwrap(), flags).map(Any::Str)
        };
        let compiled = match compiled {
            Ok(compiled) => compiled,
            Err(e) => {
                let kind = match e.kind {
                    pyre::ErrorKind::Pattern => "error",
                    pyre::ErrorKind::Overflow => "OverflowError",
                    pyre::ErrorKind::Value => "ValueError",
                    pyre::ErrorKind::Recursion => "RecursionError",
                };
                let position = e.position.map_or(-1, |p| p as i64);
                return format!("E {kind} {position} {}", hex(e.message.as_bytes()));
            }
        };
        let (groups, flags, code) = match &compiled {
            Any::Str(r) => (r.groups(), r.flags(), r.code()),
            Any::Bytes(r) => (r.groups(), r.flags(), r.code()),
        };
        let code: Vec<String> = code.iter().map(|c| c.to_string()).collect();
        let mut out = format!("C {groups} {} {}", flags.bits(), code.join(","));
        for (i, text) in self.texts.iter().enumerate() {
            out.push(' ');
            if skip.get(i) == Some(&true) {
                out.push('T');
                continue;
            }
            let result = match &compiled {
                Any::Str(r) => {
                    let text = std::str::from_utf8(text).unwrap();
                    let mut iter = r.find_iter(text);
                    let all: Vec<Match> = iter.by_ref().collect();
                    let first = r.match_at_start(text);
                    assert_eq!(
                        first.as_ref().is_ok_and(|m| m.is_some()),
                        r.is_match_at_start(text)
                    );
                    let ranges = match apply_text_filters(text, [r]) {
                        Ok(Filtered { ranges, .. }) | Err(FilterError::Newline { ranges }) => {
                            Some(ranges.iter().map(|r| r.bytes).collect())
                        }
                        Err(FilterError::Match(_)) => None,
                    };
                    check_ranges(&all, ranges, iter.error());
                    answer_spans(first, all, iter.error())
                }
                Any::Bytes(r) => {
                    let mut iter = r.find_iter(text);
                    let all: Vec<Match> = iter.by_ref().collect();
                    let ranges = match apply_text_filters_bytes(text, [r]) {
                        Ok(Filtered { ranges, .. }) | Err(FilterError::Newline { ranges }) => {
                            Some(ranges)
                        }
                        Err(FilterError::Match(_)) => None,
                    };
                    check_ranges(&all, ranges, iter.error());
                    answer_spans(r.match_at_start(text), all, iter.error())
                }
            };
            match result {
                Ok((first, all)) => {
                    // Python counts characters.
                    let offsets = (!self.bytes).then(|| char_offsets(text));
                    out += &spans(&first, offsets.as_deref());
                    out.push('/');
                    out += &spans(&all, offsets.as_deref());
                }
                Err(_) => out.push('X'),
            }
        }
        out
    }

    /// Compares the answer of the oracle; returns the kind of the answer, or a
    /// description of the difference.
    pub fn check(&self, answer: &str) -> Result<char, String> {
        let skip: Vec<bool> = answer.split(' ').skip(4).map(|t| t == "T").collect();
        let is_error = answer.starts_with('E');
        let own = self.answer(if is_error { &[] } else { &skip });
        if own != answer {
            let texts: Vec<_> = self.texts.iter().map(|t| String::from_utf8_lossy(t)).collect();
            let show = |a: &str| match a.split(' ').collect::<Vec<_>>()[..] {
                ["E", kind, position, message] => {
                    format!("{kind} {position} {}", unhex_str(message))
                }
                _ => a.to_string(),
            };
            return Err(format!(
                "{:?} (bytes: {}, flags: {}) on {texts:?}\n  Python: {}\n  Rust:   {}",
                String::from_utf8_lossy(&self.pattern),
                self.bytes,
                self.flags,
                show(answer),
                show(&own),
            ));
        }
        Ok(if is_error {
            'E'
        } else if skip.contains(&true) {
            'T'
        } else {
            'C'
        })
    }
}

/// Text filters do not use the iterator, because they can skip empty matches.
fn check_ranges(all: &[Match], ranges: Option<Vec<(usize, usize)>>, error: Option<MatchError>) {
    let mut expected: Vec<_> = all
        .iter()
        .flat_map(|m| {
            if m.groups().is_empty() {
                vec![m.span()]
            } else {
                m.groups().iter().copied().flatten().collect()
            }
        })
        .collect();
    expected.retain(|(start, end)| start != end);
    let expected = merge_intervals(&expected);
    assert_eq!(ranges, error.is_none().then_some(expected));
}

type Spans = (Vec<Match>, Vec<Match>);

fn answer_spans(
    first: Result<Option<Match>, MatchError>,
    all: Vec<Match>,
    error: Option<MatchError>,
) -> Result<Spans, MatchError> {
    match error {
        Some(error) => Err(error),
        None => Ok((first?.into_iter().collect(), all)),
    }
}

/// For each byte offset, the number of characters before it.
pub fn char_offsets(text: &[u8]) -> Vec<usize> {
    let mut count = 0;
    let mut offsets = Vec::with_capacity(text.len() + 1);
    for b in text {
        offsets.push(count);
        count += (b & 0xc0 != 0x80) as usize;
    }
    // Inside of a character this is one too many, which makes tests fail.
    offsets.push(count);
    offsets
}

fn spans(matches: &[Match], offsets: Option<&[usize]>) -> String {
    let convert = |offset: usize| offsets.map_or(offset, |o| o[offset]);
    let span = |span: Option<(usize, usize)>| match span {
        Some((start, end)) => format!("{}:{}", convert(start), convert(end)),
        None => "-1:-1".into(),
    };
    if matches.is_empty() {
        return "-".into();
    }
    let matches: Vec<String> = matches
        .iter()
        .map(|m| {
            let mut out = span(Some(m.span()));
            for group in m.groups() {
                out.push(',');
                out += &span(*group);
            }
            out
        })
        .collect();
    matches.join(";")
}
