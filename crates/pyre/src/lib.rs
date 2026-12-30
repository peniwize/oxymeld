// SPDX-FileCopyrightText: 1997-2001 Secret Labs AB
// SPDX-FileCopyrightText: 2001 Python Software Foundation
// SPDX-FileCopyrightText: 2026 The Oxymeld authors
// SPDX-License-Identifier: GPL-2.0-or-later AND Python-2.0.1
//
// This file is part of Oxymeld.  It was written in Rust in 2026, based on
// the module `re` of Python.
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

//! Python's `re` module (as of Python 3.15), and the parts of Meld that are
//! built on it.
//!
//! Users of Meld write their text filters as Python regular expressions, so a
//! pattern has to be accepted or rejected, and has to match, exactly as in
//! Python.  Therefore this is not a wrapper around another regular expression
//! library, but a port of CPython's own implementation:
//!
//! * `parser`: `Lib/re/_parser.py`
//! * `compiler`: `Lib/re/_compiler.py`; generates the same code words
//! * `engine`: `Modules/_sre/sre_lib.h`, which interprets this code
//! * `unicode`: character properties and names, generated from the reference
//!   Python by `tools/gen_tables.py`
//!
//! SRE is Copyright (c) 1997-2002 by Secret Labs AB; see the license of
//! Python, which is compatible with the GPL.
//!
//! # Matching never "gives up"
//!
//! There is no limit for the number of steps.  A pattern which takes
//! exponential time in Python also does here.  Memory for backtracking is on
//! the heap, so there is no stack overflow.
//!
//! # Known differences from Python
//!
//! * Python raises exceptions other than `re.error` for some patterns and
//!   for some errors while matching.  Here they are ordinary errors; see
//!   [`ErrorKind`] and [`MatchError`].
//! * A Rust `str` can not contain surrogates.  Patterns can refer to them
//!   (`\ud800`), but they never match.
//! * The `LOCALE` flag (bytes patterns only) always behaves like in the C
//!   locale or a locale with a multibyte encoding such as UTF-8: only ASCII
//!   letters are letters.  Python asks the C library, so it is different in
//!   locales with an 8-bit encoding.
//! * Python raises `RecursionError` for patterns with too many nested groups.
//!   The number depends on the depth of the call stack when `re.compile()` is
//!   called; here it is constant (see `MAX_FRAMES` in `parser`).
//! * Python prints a `FutureWarning` for sets like `[[a]` or `[a--b]`.  This
//!   crate does not (the meaning of the pattern is the same).
//! * The `DEBUG` flag is not supported.

mod compiler;
mod engine;
pub mod filters;
pub mod misc;
mod parser;
mod tables;
mod unicode;

pub use engine::MatchError;
pub use parser::{Error, ErrorKind, Flags};
pub use unicode::repr_str;

use engine::{Encoding, Matcher, Program, Raw, Utf8};
use std::fmt;
use std::sync::Arc;

/// A match: byte offsets in the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    span: (usize, usize),
    groups: Box<[Option<(usize, usize)>]>,
}

impl Match {
    /// The span of the whole match (group 0).
    pub fn span(&self) -> (usize, usize) {
        self.span
    }

    pub fn start(&self) -> usize {
        self.span.0
    }

    pub fn end(&self) -> usize {
        self.span.1
    }

    /// The span of a group, where 0 is the whole match.  `None` if the group
    /// did not take part in the match, or if there is no such group.
    pub fn group(&self, index: usize) -> Option<(usize, usize)> {
        match index {
            0 => Some(self.span),
            _ => *self.groups.get(index - 1)?,
        }
    }

    /// The spans of the groups, starting with group 1.
    pub fn groups(&self) -> &[Option<(usize, usize)>] {
        &self.groups
    }
}

/// The parts that str and bytes patterns have in common.
struct Compiled<P> {
    pattern: P,
    flags: Flags,
    program: Program,
}

fn compile<E: Encoding, P>(
    pattern: P,
    chars: Vec<char>,
    is_text: bool,
    flags: Flags,
) -> Result<Arc<Compiled<P>>, Error> {
    // The parser and the compiler are recursive, like in Python.  The nesting
    // depth is limited, but it can still be too much for the stack of a thread.
    const MAX_GROUPS_HERE: usize = 50;
    const STACK_SIZE: usize = 64 << 20;

    let groups = chars.iter().filter(|&&c| c == '(').count();
    let compile = move || {
        let parsed = parser::parse(chars, is_text, flags)?;
        let code = compiler::compile(&parsed, flags)?;
        let program = Program::new::<E>(code, parsed.group_widths.len() - 1);
        Ok((program, flags | parsed.flags))
    };
    let (program, flags) = if groups <= MAX_GROUPS_HERE {
        compile()?
    } else {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(STACK_SIZE)
                .spawn_scoped(scope, compile)
                .ok()
                .and_then(|thread| thread.join().ok())
                .unwrap_or_else(|| Err(Error::other(ErrorKind::Recursion, "out of stack space")))
        })?
    };
    Ok(Arc::new(Compiled { pattern, flags, program }))
}

/// The state of Python's `finditer()`, without a copy of the spans.
struct Scanner<'r, 't, E> {
    matcher: Matcher<'r, 't, E>,
    done: bool,
    error: Option<MatchError>,
}

impl<'r, 't, E: Encoding> Scanner<'r, 't, E> {
    fn new(program: &'r Program, text: &'t [u8]) -> Self {
        Scanner { matcher: Matcher::new(program, text), done: false, error: None }
    }

    /// Finds the next match and returns the span of group 0.
    fn advance(&mut self) -> Option<(usize, usize)> {
        if self.done {
            return None;
        }
        let matched = self.matcher.search();
        self.finish(matched)
    }

    /// Finds the next match that is not empty.  Only for patterns without
    /// groups, because empty matches can have groups that are not empty.
    fn advance_nonempty(&mut self) -> Option<(usize, usize)> {
        while !self.done {
            if !self.matcher.skip_empty() {
                self.done = true;
                return None;
            }
            match self.advance() {
                Some((start, end)) if start == end => {}
                span => return span,
            }
        }
        None
    }

    /// Matches at the current position only.
    fn advance_here(&mut self) -> Option<(usize, usize)> {
        let matched = self.matcher.match_here();
        self.finish(matched)
    }

    fn finish(&mut self, matched: Result<bool, MatchError>) -> Option<(usize, usize)> {
        if matched != Ok(true) {
            self.done = true;
            self.error = matched.err();
            return None;
        }
        let matcher = &mut self.matcher;
        let span = (matcher.start, matcher.ptr);
        // After an empty match, the next one must not be empty if it is at
        // the same position.
        matcher.must_advance = span.0 == span.1;
        matcher.start = matcher.ptr;
        Some(span)
    }

    fn to_match(&self, span: (usize, usize), groups: usize) -> Match {
        Match { span, groups: (0..groups).map(|i| self.matcher.group(i)).collect() }
    }
}

macro_rules! regex_type {
    ($(#[$doc:meta])* $name:ident, $iter:ident, $pattern:ty, $text:ty, $encoding:ty) => {
        $(#[$doc])*
        #[derive(Clone)]
        pub struct $name(Arc<Compiled<$pattern>>);

        impl $name {
            /// The flags, including inline flags and those that are implied by
            /// the type of the pattern (Python's `Pattern.flags`).
            pub fn flags(&self) -> Flags {
                self.0.flags
            }

            /// The number of groups (Python's `Pattern.groups`).
            pub fn groups(&self) -> usize {
                self.0.program.groups
            }

            /// Python's `Pattern.match()`: match at the start of the text.
            pub fn match_at_start(&self, text: &$text) -> Result<Option<Match>, MatchError> {
                let mut scanner = self.scanner(text);
                let span = scanner.advance_here();
                match scanner.error {
                    Some(error) => Err(error),
                    None => Ok(span.map(|span| scanner.to_match(span, self.groups()))),
                }
            }

            /// `Pattern.match(text) is not None`; false in case of an error.
            pub fn is_match_at_start(&self, text: &$text) -> bool {
                self.scanner(text).advance_here().is_some()
            }

            /// Python's `Pattern.finditer()`.
            pub fn find_iter<'r, 't>(&'r self, text: &'t $text) -> $iter<'r, 't> {
                $iter {
                    scanner: self.scanner(text),
                    groups: self.groups(),
                }
            }

            fn scanner<'r, 't>(&'r self, text: &'t $text) -> Scanner<'r, 't, $encoding> {
                Scanner::new(&self.0.program, text.as_ref())
            }

            /// The code that Python generates for this pattern
            /// (`re._compiler._code()`), for tests.
            #[doc(hidden)]
            pub fn code(&self) -> &[u32] {
                &self.0.program.code
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($name))
                    .field("pattern", &self.0.pattern)
                    .field("flags", &self.0.flags)
                    .finish()
            }
        }

        /// Iterator over the non-overlapping matches in a text.
        ///
        /// It ends early where Python would raise an exception while
        /// matching; use `error()` to check for that.
        pub struct $iter<'r, 't> {
            scanner: Scanner<'r, 't, $encoding>,
            groups: usize,
        }

        impl $iter<'_, '_> {
            /// Why the iterator ended, if it was not at the last match.
            pub fn error(&self) -> Option<MatchError> {
                self.scanner.error
            }
        }

        impl Iterator for $iter<'_, '_> {
            type Item = Match;

            fn next(&mut self) -> Option<Match> {
                let span = self.scanner.advance()?;
                Some(self.scanner.to_match(span, self.groups))
            }
        }
    };
}

regex_type!(
    /// A compiled str pattern, with Unicode semantics.
    Regex,
    FindIter,
    String,
    str,
    Utf8
);

regex_type!(
    /// A compiled bytes pattern, with ASCII semantics.  The text can contain
    /// any bytes.
    BytesRegex,
    BytesFindIter,
    Vec<u8>,
    [u8],
    Raw
);

impl Regex {
    /// `re.compile(pattern, flags)`
    pub fn new(pattern: &str, flags: Flags) -> Result<Regex, Error> {
        compile::<Utf8, _>(pattern.into(), pattern.chars().collect(), true, flags).map(Regex)
    }

    pub fn pattern(&self) -> &str {
        &self.0.pattern
    }
}

impl BytesRegex {
    /// `re.compile(pattern, flags)` with a bytes pattern
    pub fn new(pattern: &[u8], flags: Flags) -> Result<BytesRegex, Error> {
        let chars = pattern.iter().map(|&b| b as char).collect();
        compile::<Raw, _>(pattern.into(), chars, false, flags).map(BytesRegex)
    }

    pub fn pattern(&self) -> &[u8] {
        &self.0.pattern
    }
}

/// `re.escape()` for a str.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "()[]{}?*+-|^$\\.&~# \t\n\r\x0b\x0c".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
