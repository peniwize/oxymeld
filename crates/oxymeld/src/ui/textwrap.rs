// SPDX-FileCopyrightText: 1999-2001 Gregory P. Ward
// SPDX-FileCopyrightText: 2002 Python Software Foundation
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND Python-2.0.1
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// `textwrap` of Python.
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

//! Python's `textwrap.fill`, with which Meld breaks the lines of commit messages.

use pyre::{Flags, Regex};
use std::sync::OnceLock;

/// Where a text can be broken: `TextWrapper.wordsep_re` of Python.
fn separators() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        let pattern = r#"
            ( # any whitespace
              {ws}+
            | # em-dash between words
              (?<={wp}) -{2,} (?=\w)
            | # word, possibly hyphenated
              {nws}+? (?:
                # hyphenated word
                  -(?: (?<={lt}{2}-) | (?<={lt}-{lt}-))
                  (?= {lt} -? {lt})
                | # end of word
                  (?={ws}|\z)
                | # em-dash
                  (?<={wp}) (?=-{2,}\w)
                )
            )"#;
        let pattern = pattern
            .replace("{ws}", r"[\t\n\x0b\x0c\r\ ]")
            .replace("{nws}", r"[^\t\n\x0b\x0c\r\ ]")
            .replace("{wp}", r#"[\w!"'&.,?]"#)
            .replace("{lt}", r"[^\d\W]");
        Regex::new(&pattern, Flags::VERBOSE).expect("a valid pattern")
    })
}

/// Python's `str.expandtabs(8)`, and spaces in place of other white space.
fn expand_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut column = 0;
    for c in text.chars() {
        match c {
            '\t' => {
                let width = 8 - column % 8;
                out.extend(std::iter::repeat_n(' ', width));
                column += width;
            }
            '\n' | '\r' => {
                out.push(' ');
                column = 0;
            }
            '\x0b' | '\x0c' => {
                out.push(' ');
                column += 1;
            }
            c => {
                out.push(c);
                column += 1;
            }
        }
    }
    out
}

/// The first `count` characters of a text, and the rest.
fn split_at_char(text: &str, count: usize) -> (&str, &str) {
    text.split_at(text.char_indices().nth(count).map_or(text.len(), |(at, _)| at))
}

/// Where to break a word that does not fit in a line, if there is room for `room` characters.
fn break_point(word: &str, room: usize) -> usize {
    let (start, _) = split_at_char(word, room);
    match start.rfind('-') {
        // After a hyphen, but not after one of those at the start
        Some(at) if start[..at].contains(|c| c != '-') => start[..=at].chars().count(),
        _ => room,
    }
}

/// Make one paragraph of a text, with lines of at most `width` characters.
pub fn fill(text: &str, width: usize) -> String {
    let width = width.max(1);
    let text = expand_whitespace(text);
    let mut chunks: Vec<&str> = Vec::new();
    let mut end = 0;
    for m in separators().find_iter(&text) {
        chunks.extend([&text[end..m.start()], &text[m.start()..m.end()]]);
        end = m.end();
    }
    chunks.push(&text[end..]);
    chunks.retain(|chunk| !chunk.is_empty());
    chunks.reverse();

    // What `str.strip` of Python removes
    let is_space = |c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c);
    let is_blank = |chunk: &str| chunk.chars().all(is_space);
    let mut lines: Vec<String> = Vec::new();
    while let Some(&first) = chunks.last() {
        if is_blank(first) && !lines.is_empty() {
            chunks.pop();
        }
        let mut line: Vec<&str> = Vec::new();
        let mut length = 0;
        while let Some(&chunk) = chunks.last() {
            let count = chunk.chars().count();
            if length + count > width {
                if count > width && length < width {
                    // Too long for any line
                    let (start, rest) = split_at_char(chunk, break_point(chunk, width - length));
                    line.push(start);
                    chunks.pop();
                    chunks.push(rest);
                }
                break;
            }
            line.push(chunk);
            length += count;
            chunks.pop();
        }
        if line.last().is_some_and(|chunk| is_blank(chunk)) {
            line.pop();
        }
        if !line.is_empty() {
            lines.push(line.concat());
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// Random texts, wrapped by Python
    const SCRIPT: &str = r#"
import random, textwrap
rng = random.Random(1)
parts = ["word", "a", "goof-ball", "--", "-", "x--y", "-b", "don't", "é", "ünï-cödé", "e.g.", "42-x",
         "https://example.org/a-long/path-with-hyphens_and?more=1", " ", "  ", "\t", "\n", "\r\n",
         "\x0b", "\u00a0", "\u2003", "🎉", "----", "---a", "a-b-c-d", '"quoted"-text', "\x1c"]
for _ in range(4000):
    n = rng.randint(0, 25)
    text = rng.choice(["", " "]).join(rng.choice(parts) for _ in range(n))
    width = rng.choice([1, 2, 5, 10, 20, 72])
    print("%d|%s|%s" % (width, text.encode().hex(), textwrap.fill(text, width).encode().hex()))
"#;

    #[test]
    fn same_as_python() {
        let output = Command::new("python3").args(["-c", SCRIPT]).output().unwrap();
        assert!(output.status.success());
        let decode = |hex: &str| {
            let byte = |i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap();
            String::from_utf8((0..hex.len()).step_by(2).map(byte).collect()).unwrap()
        };
        let output = String::from_utf8(output.stdout).unwrap();
        for line in output.lines() {
            let [width, text, expected] = line.split('|').collect::<Vec<_>>()[..] else { panic!() };
            let text = decode(text);
            assert_eq!(fill(&text, width.parse().unwrap()), decode(expected), "{width} {text:?}");
        }
        assert_eq!(output.lines().count(), 4000);
    }
}
