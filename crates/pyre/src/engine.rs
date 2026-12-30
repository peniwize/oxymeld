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

//! Port of `Modules/_sre/sre_lib.h`: the backtracking matcher.
//!
//! It interprets the same code as the C version and keeps the same state, so
//! it takes the same decisions, including the odd ones.  The differences are
//! about speed only, and marked with "Shortcut":  they skip attempts that are
//! known to fail without side effects.
//!
//! Text is UTF-8 (or bytes) instead of an array of characters, so positions
//! are byte offsets, and counts of characters are converted where the C code
//! uses pointer arithmetic.

use crate::compiler::{
    at, ch, lower_ascii, op, INFO_CHARSET, INFO_LITERAL, INFO_PREFIX, UNLIMITED,
};
use crate::unicode;
use memchr::{memchr, memchr2, memmem, memrchr};
use std::marker::PhantomData;

/// "NULL" for positions and repeat indices.
const NONE: usize = usize::MAX;

/// Why matching stopped with an error instead of a result.  Python raises an
/// exception in these cases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchError {
    /// Not enough memory for backtracking (`MemoryError`)
    OutOfMemory,
    /// The matcher got into an invalid state (`RuntimeError`, `SystemError`)
    Internal,
}

impl std::fmt::Display for MatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            MatchError::OutOfMemory => "out of memory while matching",
            MatchError::Internal => "internal error in regular expression engine",
        })
    }
}

impl std::error::Error for MatchError {}

/// How the bytes of a text form characters.
pub trait Encoding {
    /// Bytes below this value are complete characters.
    const SINGLE: usize;

    /// The character at `pos`, which is not the end, and the position after it.
    fn next(text: &[u8], pos: usize) -> (u32, usize);

    /// The start of the character before `pos`, which is not the beginning.
    fn before(text: &[u8], pos: usize) -> usize;

    /// The position `n` characters before `pos`.
    fn back(text: &[u8], pos: usize, n: usize) -> Option<usize>;

    /// Are there at least `n` characters after `pos`?
    fn has(text: &[u8], pos: usize, n: usize) -> bool;

    /// Encodes a character; false if it can not occur in a text.
    fn encode(c: u32, out: &mut Vec<u8>) -> bool;
}

pub struct Utf8;
pub struct Raw;

impl Encoding for Raw {
    const SINGLE: usize = 256;

    #[inline(always)]
    fn next(text: &[u8], pos: usize) -> (u32, usize) {
        (text[pos] as u32, pos + 1)
    }

    #[inline(always)]
    fn before(_: &[u8], pos: usize) -> usize {
        pos - 1
    }

    fn back(_: &[u8], pos: usize, n: usize) -> Option<usize> {
        pos.checked_sub(n)
    }

    fn has(text: &[u8], pos: usize, n: usize) -> bool {
        text.len() - pos >= n
    }

    fn encode(c: u32, out: &mut Vec<u8>) -> bool {
        u8::try_from(c).map(|b| out.push(b)).is_ok()
    }
}

fn is_continuation(b: u8) -> bool {
    b & 0xc0 == 0x80
}

impl Encoding for Utf8 {
    const SINGLE: usize = 128;

    #[inline(always)]
    fn next(text: &[u8], pos: usize) -> (u32, usize) {
        let first = text[pos];
        if first < 0x80 {
            return (first as u32, pos + 1);
        }
        let (mut c, len) = match first {
            0..=0xdf => (first as u32 & 0x1f, 2),
            0xe0..=0xef => (first as u32 & 0x0f, 3),
            _ => (first as u32 & 0x07, 4),
        };
        for &b in &text[pos + 1..pos + len] {
            c = c << 6 | (b & 0x3f) as u32;
        }
        (c, pos + len)
    }

    #[inline(always)]
    fn before(text: &[u8], mut pos: usize) -> usize {
        pos -= 1;
        while is_continuation(text[pos]) {
            pos -= 1;
        }
        pos
    }

    fn back(text: &[u8], mut pos: usize, n: usize) -> Option<usize> {
        for _ in 0..n {
            if pos == 0 {
                return None;
            }
            pos = Self::before(text, pos);
        }
        Some(pos)
    }

    fn has(text: &[u8], pos: usize, n: usize) -> bool {
        let rest = &text[pos..];
        // Most of the time the number of bytes is enough to decide.
        if rest.len() < n || n == 0 {
            return n == 0;
        }
        if rest.len() / 4 >= n {
            return true;
        }
        rest.iter().filter(|b| !is_continuation(**b)).nth(n - 1).is_some()
    }

    fn encode(c: u32, out: &mut Vec<u8>) -> bool {
        let c = char::from_u32(c);
        if let Some(c) = c {
            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        }
        c.is_some()
    }
}

/// Does the category contain the character?
fn category(category: u32, c: u32) -> bool {
    let byte = u8::try_from(c).unwrap_or(0xff);
    let negate = category & 1 == 1;
    negate
        != match category & !1 {
            ch::DIGIT => byte.is_ascii_digit(),
            ch::SPACE => matches!(byte, b' ' | 9..=13),
            // Characters above 127 are not alphanumeric in the C locale and
            // in UTF-8 locales.
            ch::WORD | ch::LOC_WORD => byte.is_ascii_alphanumeric() || byte == b'_',
            ch::UNI_DIGIT => unicode::is_decimal(c),
            ch::UNI_SPACE => unicode::is_space(c),
            ch::UNI_WORD => unicode::is_word(c),
            _ => false,
        }
}

/// The C function `charset()`: is the character in the set at `set`?
fn charset(code: &[u32], mut set: usize, c: u32) -> bool {
    let bit = |word: u32| word & 1 << (c & 31) != 0;
    let mut ok = true;
    loop {
        let opcode = code[set];
        set += 1;
        match opcode {
            op::FAILURE => return !ok,
            op::LITERAL => {
                if c == code[set] {
                    return ok;
                }
                set += 1;
            }
            op::CATEGORY => {
                if category(code[set], c) {
                    return ok;
                }
                set += 1;
            }
            op::CHARSET => {
                if c < 256 && bit(code[set + (c >> 5) as usize]) {
                    return ok;
                }
                set += 8;
            }
            op::RANGE | op::RANGE_UNI_IGNORE => {
                let range = code[set]..=code[set + 1];
                if range.contains(&c)
                    || opcode == op::RANGE_UNI_IGNORE && range.contains(&unicode::to_upper(c))
                {
                    return ok;
                }
                set += 2;
            }
            op::NEGATE => ok = !ok,
            op::BIGCHARSET => {
                let count = code[set] as usize;
                set += 1;
                if c < 0x10000 {
                    let chunk = (c >> 8) as usize;
                    let block = code[set + chunk / 4].to_le_bytes()[chunk % 4] as usize;
                    if bit(code[set + 64 + block * 8 + (c as usize & 255) / 32]) {
                        return ok;
                    }
                }
                set += 64 + count * 8;
            }
            _ => return false,
        }
    }
}

/// The C function `charset_loc_ignore()`.
fn charset_loc_ignore(code: &[u32], mut set: usize, c: u32) -> bool {
    let lo = lower_locale(c);
    let up = upper_locale(c);
    if lo == up {
        return charset(code, set, lo);
    }
    let mut ok = true;
    loop {
        // Test one member at a time, with both cases.
        let size = match code[set] {
            op::FAILURE => return !ok,
            op::NEGATE => {
                ok = !ok;
                set += 1;
                continue;
            }
            op::LITERAL | op::CATEGORY => 2,
            op::RANGE => 3,
            op::CHARSET => 9,
            _ => return false,
        };
        let mut member = [op::FAILURE; 10];
        member[..size].copy_from_slice(&code[set..set + size]);
        if charset(&member, 0, lo) || charset(&member, 0, up) {
            return ok;
        }
        set += size;
    }
}

/// `tolower()`; see `category()` about the locale.
fn lower_locale(c: u32) -> u32 {
    lower_ascii(c)
}

fn upper_locale(c: u32) -> u32 {
    match u8::try_from(c) {
        Ok(b) => b.to_ascii_uppercase() as u32,
        Err(_) => c,
    }
}

/// Does the single character item at `pc` (which is not an IN_* item with a
/// table) match?
fn matches_one(code: &[u32], pc: usize, c: u32) -> bool {
    let arg = || code[pc + 1];
    let loc_ignore = || c == arg() || lower_locale(c) == arg() || upper_locale(c) == arg();
    match code[pc] {
        op::ANY => c != '\n' as u32,
        op::ANY_ALL => true,
        op::LITERAL => c == arg(),
        op::NOT_LITERAL => c != arg(),
        op::LITERAL_IGNORE => lower_ascii(c) == arg(),
        op::NOT_LITERAL_IGNORE => lower_ascii(c) != arg(),
        op::LITERAL_UNI_IGNORE => unicode::to_lower(c) == arg(),
        op::NOT_LITERAL_UNI_IGNORE => unicode::to_lower(c) != arg(),
        op::LITERAL_LOC_IGNORE => loc_ignore(),
        op::NOT_LITERAL_LOC_IGNORE => !loc_ignore(),
        op::IN => charset(code, pc + 2, c),
        op::IN_IGNORE => charset(code, pc + 2, lower_ascii(c)),
        op::IN_UNI_IGNORE => charset(code, pc + 2, unicode::to_lower(c)),
        op::IN_LOC_IGNORE => charset_loc_ignore(code, pc + 2, c),
        op::CATEGORY => category(arg(), c),
        _ => false,
    }
}

/// Number of code words of the single character item at `pc`.
fn item_size(code: &[u32], pc: usize) -> Option<usize> {
    match code[pc] {
        op::ANY | op::ANY_ALL => Some(1),
        op::LITERAL
        | op::NOT_LITERAL
        | op::LITERAL_IGNORE
        | op::NOT_LITERAL_IGNORE
        | op::LITERAL_UNI_IGNORE
        | op::NOT_LITERAL_UNI_IGNORE
        | op::LITERAL_LOC_IGNORE
        | op::NOT_LITERAL_LOC_IGNORE
        | op::CATEGORY => Some(2),
        op::IN | op::IN_IGNORE | op::IN_UNI_IGNORE | op::IN_LOC_IGNORE => {
            Some(1 + code[pc + 1] as usize)
        }
        _ => None,
    }
}

type ByteSet = [bool; 256];

/// How to find the places where a match can start.
enum Start {
    /// The text starts with this.  If the literal is the whole pattern, then
    /// there is no need to run the matcher.
    Prefix {
        finder: Box<memmem::Finder<'static>>,
        /// Bytes and code words before the first group
        skip: (usize, usize),
        whole: bool,
    },
    /// The pattern can not match any text.
    Never,
    /// The first character is in this set.
    Charset(Box<ByteSet>),
    /// Anything else.  The set is a shortcut: the first bytes of all
    /// possible matches (except at the end of the text).
    General(Option<Box<ByteSet>>),
}

/// Compiled code and what can be computed from it in advance.
pub struct Program {
    pub code: Vec<u32>,
    pub groups: usize,
    /// For each IN_* item, the index of its table in `tables`.
    table_index: Vec<u32>,
    /// The result for each character below `Encoding::SINGLE`.
    tables: Vec<ByteSet>,
    /// Position after the INFO block
    body: usize,
    min_width: usize,
    start: Start,
    /// The first bytes of all matches that are not empty; `None` if unknown.
    nonempty: Option<Box<ByteSet>>,
}

impl Program {
    pub fn new<E: Encoding>(code: Vec<u32>, groups: usize) -> Program {
        let mut program = Program {
            groups,
            table_index: vec![0; code.len()],
            tables: Vec::new(),
            // All code starts with an INFO block.
            body: 1 + code[1] as usize,
            min_width: code[3] as usize,
            start: Start::Never,
            nonempty: None,
            code,
        };
        program.add_tables::<E>(program.body, program.code.len());
        program.start = program.find_start::<E>();
        if matches!(program.start, Start::General(_)) {
            program.nonempty = program.first_set::<E>(true);
        }
        program
    }

    /// Makes a table for each set in the code.
    fn add_tables<E: Encoding>(&mut self, mut pc: usize, end: usize) {
        while pc < end {
            let code = &self.code;
            if let Some(size) = item_size(code, pc) {
                if code[pc] != op::CATEGORY && size > 2 {
                    let mut table = [false; 256];
                    for (c, member) in table.iter_mut().enumerate().take(E::SINGLE) {
                        *member = matches_one(code, pc, c as u32);
                    }
                    self.table_index[pc] = self.tables.len() as u32;
                    self.tables.push(table);
                }
                pc += size;
                continue;
            }
            // Nested code follows its header, so there is no recursion.
            pc += match code[pc] {
                op::MARK | op::AT | op::JUMP => 2,
                op::GROUPREF
                | op::GROUPREF_IGNORE
                | op::GROUPREF_UNI_IGNORE
                | op::GROUPREF_LOC_IGNORE => 2,
                op::GROUPREF_EXISTS | op::ASSERT | op::ASSERT_NOT => 3,
                op::REPEAT
                | op::REPEAT_ONE
                | op::MIN_REPEAT_ONE
                | op::POSSESSIVE_REPEAT
                | op::POSSESSIVE_REPEAT_ONE => 4,
                op::ATOMIC_GROUP => 2,
                op::BRANCH => {
                    let mut skip = pc + 1;
                    let mut ends = Vec::new();
                    while code[skip] != 0 {
                        let next = skip + code[skip] as usize;
                        ends.push((skip + 1, next));
                        skip = next;
                    }
                    for (from, to) in ends {
                        self.add_tables::<E>(from, to);
                    }
                    skip + 1 - pc
                }
                _ => 1,
            };
        }
    }

    fn find_start<E: Encoding>(&self) -> Start {
        let code = &self.code;
        let flags = code[2];
        if flags & INFO_PREFIX != 0 {
            let len = code[5] as usize;
            let skip = code[6] as usize;
            let mut text = Vec::new();
            let mut skip_bytes = 0;
            for (i, &c) in code[7..7 + len].iter().enumerate() {
                if i == skip {
                    skip_bytes = text.len();
                }
                if !E::encode(c, &mut text) {
                    return Start::Never;
                }
            }
            if skip == len {
                skip_bytes = text.len();
            }
            return Start::Prefix {
                finder: Box::new(memmem::Finder::new(&text).into_owned()),
                skip: (skip_bytes, 2 * skip),
                whole: flags & INFO_LITERAL != 0,
            };
        }
        let mut set = Box::new([true; 256]);
        if flags & INFO_CHARSET != 0 {
            for (c, member) in set.iter_mut().enumerate().take(E::SINGLE) {
                *member = charset(code, 5, c as u32);
            }
            return Start::Charset(set);
        }
        Start::General(self.first_set::<E>(false))
    }

    /// The bytes that a match can start with; `None` if that is all of them.
    fn first_set<E: Encoding>(&self, nonempty: bool) -> Option<Box<ByteSet>> {
        let mut set = Box::new([true; 256]);
        self.first_bytes::<E>(self.body, &mut set, nonempty, &mut 1000);
        set.contains(&false).then_some(set)
    }

    /// Reduces `live` to the bytes that the text can start with if the code at
    /// `pc` matches.  The result may contain too many bytes, but never too few.
    fn first_bytes<E: Encoding>(
        &self,
        mut pc: usize,
        live: &mut ByteSet,
        nonempty: bool,
        fuel: &mut u32,
    ) {
        let code = &self.code;
        loop {
            if *fuel == 0 {
                return;
            }
            *fuel -= 1;
            if item_size(code, pc).is_some() {
                self.retain_first::<E>(pc, live);
                return;
            }
            match code[pc] {
                op::MARK => pc += 2,
                op::JUMP => pc += 1 + code[pc + 1] as usize,
                op::AT => {
                    match code[pc + 1] {
                        // The end of the text is not handled here.
                        at::END | at::END_LINE => {
                            let newline = live[b'\n' as usize];
                            *live = [false; 256];
                            live[b'\n' as usize] = newline;
                        }
                        at::END_STRING => *live = [false; 256],
                        _ => {}
                    }
                    pc += 2;
                }
                op::FAILURE => {
                    *live = [false; 256];
                    return;
                }
                op::ASSERT | op::ASSERT_NOT => pc += 1 + code[pc + 1] as usize,
                op::BRANCH => {
                    let mut any = [false; 256];
                    let mut skip = pc + 1;
                    while code[skip] != 0 {
                        // This continues after the branch, due to the JUMP.
                        let mut alternative = *live;
                        self.first_bytes::<E>(skip + 1, &mut alternative, nonempty, fuel);
                        unite(&mut any, &alternative);
                        skip += code[skip] as usize;
                    }
                    *live = any;
                    return;
                }
                op::REPEAT_ONE
                | op::MIN_REPEAT_ONE
                | op::POSSESSIVE_REPEAT_ONE
                | op::REPEAT
                | op::POSSESSIVE_REPEAT => {
                    let mut tail = pc + 1 + code[pc + 1] as usize;
                    if matches!(code[pc], op::REPEAT | op::POSSESSIVE_REPEAT) {
                        // the UNTIL or SUCCESS after the item
                        tail += 1;
                    }
                    let mut item = *live;
                    self.first_bytes::<E>(pc + 4, &mut item, nonempty, fuel);
                    if code[pc + 2] == 0 {
                        self.first_bytes::<E>(tail, live, nonempty, fuel);
                        unite(live, &item);
                    } else {
                        *live = item;
                    }
                    return;
                }
                // The item can be empty, so the tail can be first.
                op::MAX_UNTIL | op::MIN_UNTIL => pc += 1,
                op::ATOMIC_GROUP => pc += 2,
                // The end of the pattern, without an item before it.
                op::SUCCESS if nonempty && pc == code.len() - 1 => {
                    *live = [false; 256];
                    return;
                }
                // Other SUCCESS codes are the end of an atomic group, and
                // references can be empty: anything can follow.
                _ => return,
            }
        }
    }

    fn retain_first<E: Encoding>(&self, pc: usize, live: &mut ByteSet) {
        for (c, member) in live.iter_mut().enumerate().take(E::SINGLE) {
            *member = *member && matches_one(&self.code, pc, c as u32);
        }
    }

    #[inline(always)]
    fn matches<E: Encoding>(&self, pc: usize, c: u32) -> bool {
        let is_set =
            matches!(self.code[pc], op::IN | op::IN_IGNORE | op::IN_UNI_IGNORE | op::IN_LOC_IGNORE);
        if is_set && (c as usize) < E::SINGLE {
            return self.tables[self.table_index[pc] as usize][c as usize & 255];
        }
        matches_one(&self.code, pc, c)
    }
}

fn unite(set: &mut ByteSet, other: &ByteSet) {
    set.iter_mut().zip(other).for_each(|(a, b)| *a |= b);
}

/// Where to continue when a nested match is finished.
#[derive(Clone, Copy)]
enum Jump {
    MaxUntil1,
    MaxUntil2,
    MaxUntil3,
    MinUntil1,
    MinUntil2,
    MinUntil3,
    Repeat,
    RepeatOne,
    MinRepeatOne,
    Branch,
    Assert,
    AssertNot,
    PossRepeat1,
    PossRepeat2,
    AtomicGroup,
}

/// `match_context`; the C code allocates these on its data stack.
#[derive(Clone, Copy)]
struct Context {
    pc: usize,
    ptr: usize,
    count: usize,
    /// Index of the repeat, or for `REPEAT_ONE` the position after the
    /// minimum number of items.
    rep: usize,
    lastmark: i32,
    toplevel: bool,
    /// What to do after the match that this context has started.
    jump: Jump,
}

impl Context {
    fn new(toplevel: bool) -> Context {
        Context { pc: 0, ptr: 0, count: 0, rep: NONE, lastmark: -1, toplevel, jump: Jump::Assert }
    }
}

/// `SRE_REPEAT`
#[derive(Clone, Copy)]
struct Repeat {
    /// Number of matched items; `NONE` (that is, -1) before the first one.
    count: usize,
    pattern: usize,
    last_ptr: usize,
    prev: usize,
}

/// What to do next.
enum Step {
    /// Continue with the next opcode.
    Go,
    /// Start a nested match, at `state.ptr`.
    Call(Jump, usize, bool),
    Return(bool),
}

/// `SRE_STATE`, and the operations on it.
pub struct Matcher<'p, 't, E> {
    program: &'p Program,
    text: &'t [u8],
    pub start: usize,
    pub ptr: usize,
    pub must_advance: bool,
    lastmark: i32,
    marks: Vec<usize>,
    /// Index of the current repeat
    repeat: usize,
    repeats: Vec<Repeat>,
    free_repeats: Vec<usize>,
    contexts: Vec<Context>,
    /// Saved marks and `last_ptr` values
    data: Vec<usize>,
    /// Last possible start of a match, computed when needed.
    search_end: Option<usize>,
    encoding: PhantomData<E>,
}

type Outcome<T> = Result<T, MatchError>;

/// `Vec::push()` that reports if there is not enough memory.
#[inline(always)]
fn push<T>(vec: &mut Vec<T>, value: T) -> Outcome<()> {
    if vec.len() == vec.capacity() {
        vec.try_reserve(1).map_err(|_| MatchError::OutOfMemory)?;
    }
    vec.push(value);
    Ok(())
}

impl<'p, 't, E: Encoding> Matcher<'p, 't, E> {
    pub fn new(program: &'p Program, text: &'t [u8]) -> Self {
        Matcher {
            program,
            text,
            start: 0,
            ptr: 0,
            must_advance: false,
            lastmark: -1,
            marks: vec![NONE; program.groups * 2],
            repeat: NONE,
            repeats: Vec::new(),
            free_repeats: Vec::new(),
            contexts: Vec::new(),
            data: Vec::new(),
            search_end: None,
            encoding: PhantomData,
        }
    }

    /// The span of a group (from 0, i.e. without the whole match).
    pub fn group(&self, index: usize) -> Option<(usize, usize)> {
        let end = index * 2 + 1;
        if end as i32 > self.lastmark {
            return None;
        }
        let span = (self.marks[end - 1], self.marks[end]);
        (span.0 != NONE && span.1 != NONE).then_some(span)
    }

    /// `state_reset()`
    fn reset(&mut self) {
        self.lastmark = -1;
        self.repeat = NONE;
        self.repeats.clear();
        self.free_repeats.clear();
        self.contexts.clear();
        self.data.clear();
    }

    /// Match at `self.start` (`sre_match()`).
    pub fn match_here(&mut self) -> Outcome<bool> {
        self.reset();
        self.ptr = self.start;
        if !E::has(self.text, self.ptr, self.program.min_width) {
            return Ok(false);
        }
        let matched = self.run(self.program.body, true)?;
        self.check_groups(matched)
    }

    /// Find the next match from `self.start` (`sre_search()`).
    pub fn search(&mut self) -> Outcome<bool> {
        self.reset();
        let matched = self.search_inner()?;
        self.check_groups(matched)
    }

    /// Move `self.start` past positions where only empty matches are possible.
    /// Returns false if there can not be another match that is not empty.
    pub fn skip_empty(&mut self) -> bool {
        let Some(set) = &self.program.nonempty else {
            return true;
        };
        let mut rest = self.text[self.start..].iter();
        match rest.position(|&b| set[b as usize]) {
            Some(0) => true,
            Some(skipped) => {
                self.start += skipped;
                self.must_advance = false;
                true
            }
            None => false,
        }
    }

    /// `pattern_new_match()` raises an exception for wrong spans.
    fn check_groups(&self, matched: bool) -> Outcome<bool> {
        let wrong = |i| self.group(i).is_some_and(|(start, end)| start > end);
        if matched && (0..self.program.groups).any(wrong) {
            return Err(MatchError::Internal);
        }
        Ok(matched)
    }

    /// Run the matcher at `start` after an unsuccessful one.
    fn attempt(&mut self, start: usize, skip: usize, pc: usize) -> Outcome<bool> {
        self.lastmark = -1;
        self.start = start;
        self.ptr = start + skip;
        self.run(pc, false)
    }

    fn search_inner(&mut self) -> Outcome<bool> {
        let program = self.program;
        let text = self.text;
        let mut ptr = self.start;
        if !E::has(text, ptr, program.min_width) {
            return Ok(false);
        }
        match &program.start {
            Start::Never => Ok(false),
            Start::Prefix { finder, skip, whole } => {
                self.must_advance = false;
                while let Some(found) = finder.find(&text[ptr..]) {
                    ptr += found;
                    if *whole {
                        self.start = ptr;
                        self.ptr = ptr + skip.0;
                        return Ok(true);
                    }
                    if self.attempt(ptr, skip.0, program.body + skip.1)? {
                        return Ok(true);
                    }
                    ptr = E::next(text, ptr).1;
                }
                Ok(false)
            }
            Start::Charset(set) => {
                self.must_advance = false;
                while let Some(found) = text[ptr..].iter().position(|&b| set[b as usize]) {
                    ptr += found;
                    let (c, next) = E::next(text, ptr);
                    let member = (c as usize) < E::SINGLE || charset(&program.code, 5, c);
                    if member && self.attempt(ptr, 0, program.body)? {
                        return Ok(true);
                    }
                    ptr = next;
                }
                Ok(false)
            }
            Start::General(set) => {
                let set = set.as_deref();
                let end = match self.search_end {
                    Some(end) => end,
                    None => {
                        let after = program.min_width.saturating_sub(1);
                        E::back(text, text.len(), after).unwrap_or(0)
                    }
                };
                self.search_end = Some(end);
                let end = end.max(ptr);
                let possible = |ptr: usize| match (set, text.get(ptr)) {
                    (Some(set), Some(&b)) => set[b as usize],
                    _ => true,
                };

                self.ptr = ptr;
                if possible(ptr) && self.run(program.body, true)? {
                    return Ok(true);
                }
                self.must_advance = false;
                let first_at = match program.code[program.body] {
                    op::AT => Some(program.code[program.body + 1]),
                    _ => None,
                };
                if matches!(first_at, Some(at::BEGINNING | at::BEGINNING_STRING)) {
                    return Ok(false);
                }
                while ptr < end {
                    // The next character start, or shortcuts to a later one.
                    if first_at == Some(at::BEGINNING_LINE) {
                        match memchr(b'\n', &text[ptr..end]) {
                            Some(found) => ptr += found + 1,
                            None => return Ok(false),
                        }
                    } else {
                        ptr = E::next(text, ptr).1;
                        if let Some(set) = set {
                            // All bytes of multibyte characters are in the set,
                            // so this finds the start of a character.
                            let rest = text[ptr..].iter();
                            ptr = match rest.copied().position(|b| set[b as usize]) {
                                Some(found) => ptr + found,
                                None => text.len(),
                            };
                            if ptr > end {
                                return Ok(false);
                            }
                        }
                    }
                    if possible(ptr) && self.attempt(ptr, 0, program.body)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
        }
    }

    /// The C function `at()`.
    #[inline(always)]
    fn at(&self, ptr: usize, position: u32) -> bool {
        let text = self.text;
        let boundary = |is_word: fn(u32) -> bool| {
            let before = ptr > 0 && is_word(E::next(text, E::before(text, ptr)).0);
            let after = ptr < text.len() && is_word(E::next(text, ptr).0);
            before != after
        };
        let ascii_word = |c| category(ch::WORD, c);
        match position {
            at::BEGINNING | at::BEGINNING_STRING => ptr == 0,
            at::BEGINNING_LINE => ptr == 0 || text[ptr - 1] == b'\n',
            at::END => ptr == text.len() || ptr + 1 == text.len() && text[ptr] == b'\n',
            at::END_LINE => ptr == text.len() || text[ptr] == b'\n',
            at::END_STRING => ptr == text.len(),
            at::BOUNDARY | at::LOC_BOUNDARY => boundary(ascii_word),
            at::NON_BOUNDARY | at::LOC_NON_BOUNDARY => !boundary(ascii_word),
            at::UNI_BOUNDARY => boundary(unicode::is_word),
            at::UNI_NON_BOUNDARY => !boundary(unicode::is_word),
            _ => false,
        }
    }

    #[inline(always)]
    fn is_char(&self, ptr: usize, c: u32) -> bool {
        match self.text.get(ptr) {
            None => false,
            Some(&b) if (b as usize) < E::SINGLE => b as u32 == c,
            Some(_) => E::next(self.text, ptr).0 == c,
        }
    }

    /// Matches the single character item at `pc`; returns the next position.
    #[inline(always)]
    fn one(&self, pc: usize, ptr: usize) -> Option<usize> {
        if ptr >= self.text.len() {
            return None;
        }
        let (c, next) = E::next(self.text, ptr);
        self.program.matches::<E>(pc, c).then_some(next)
    }

    /// Matches the item at `pc` at most `max` times (the C function `count()`,
    /// but it returns the position).
    #[inline(always)]
    fn count(&self, pc: usize, mut ptr: usize, max: u32) -> usize {
        let text = self.text;
        if max == UNLIMITED {
            let program = self.program;
            let stop = |byte| memchr(byte, &text[ptr..]).map_or(text.len(), |found| ptr + found);
            match program.code[pc] {
                op::ANY => return stop(b'\n'),
                op::ANY_ALL => return text.len(),
                op::NOT_LITERAL if program.code[pc + 1] < E::SINGLE as u32 => {
                    return stop(program.code[pc + 1] as u8)
                }
                op::IN => {
                    let table = &program.tables[program.table_index[pc] as usize];
                    while let Some(&b) = text.get(ptr) {
                        if (b as usize) < E::SINGLE {
                            if !table[b as usize] {
                                break;
                            }
                            ptr += 1;
                        } else {
                            let (c, next) = E::next(text, ptr);
                            if !charset(&program.code, pc + 2, c) {
                                break;
                            }
                            ptr = next;
                        }
                    }
                    return ptr;
                }
                _ => {}
            }
        }
        let mut count = 0;
        while max == UNLIMITED || count < max {
            match self.one(pc, ptr) {
                Some(next) => ptr = next,
                None => break,
            }
            count += 1;
        }
        ptr
    }

    /// Matches the item at `pc` exactly `n` times.
    #[inline(always)]
    fn exactly(&self, pc: usize, mut ptr: usize, n: u32) -> Option<usize> {
        for _ in 0..n {
            ptr = self.one(pc, ptr)?;
        }
        Some(ptr)
    }

    fn mark_push(&mut self, lastmark: i32) -> Outcome<()> {
        let count = (lastmark + 1) as usize;
        self.data.try_reserve(count).map_err(|_| MatchError::OutOfMemory)?;
        self.data.extend_from_slice(&self.marks[..count]);
        Ok(())
    }

    fn mark_pop_keep(&mut self, lastmark: i32) {
        let count = (lastmark + 1) as usize;
        let from = self.data.len() - count;
        self.marks[..count].copy_from_slice(&self.data[from..]);
    }

    fn mark_pop_discard(&mut self, lastmark: i32) {
        self.data.truncate(self.data.len() - (lastmark + 1) as usize);
    }

    fn mark_pop(&mut self, lastmark: i32) {
        self.mark_pop_keep(lastmark);
        self.mark_pop_discard(lastmark);
    }

    /// `LASTMARK_SAVE()`, and `MARK_PUSH()` inside a repeat
    #[inline(always)]
    fn save_marks(&mut self, ctx: &mut Context) -> Outcome<()> {
        ctx.lastmark = self.lastmark;
        if self.repeat != NONE {
            self.mark_push(ctx.lastmark)?;
        }
        Ok(())
    }

    /// `MARK_POP_KEEP()` inside a repeat, and `LASTMARK_RESTORE()`
    #[inline(always)]
    fn restore_marks(&mut self, ctx: &Context) {
        if self.repeat != NONE {
            self.mark_pop_keep(ctx.lastmark);
        }
        self.lastmark = ctx.lastmark;
    }

    /// `MARK_POP_DISCARD()` inside a repeat
    #[inline(always)]
    fn drop_marks(&mut self, ctx: &Context) {
        if self.repeat != NONE {
            self.mark_pop_discard(ctx.lastmark);
        }
    }

    fn new_repeat(&mut self, pattern: usize) -> Outcome<usize> {
        let repeat = Repeat { count: NONE, pattern, last_ptr: NONE, prev: self.repeat };
        let index = match self.free_repeats.pop() {
            Some(index) => {
                self.repeats[index] = repeat;
                index
            }
            None => {
                push(&mut self.repeats, repeat)?;
                self.repeats.len() - 1
            }
        };
        self.repeat = index;
        Ok(index)
    }

    fn free_repeat(&mut self, index: usize) -> Outcome<()> {
        self.repeat = self.repeats[index].prev;
        push(&mut self.free_repeats, index)
    }

    /// Would the pattern end be rejected at `ptr`?
    fn is_stuck(&self, ctx: &Context, ptr: usize) -> bool {
        ctx.toplevel && self.must_advance && ptr == self.start
    }

    /// The loop of `BRANCH`: try the alternative at `pc`, or a later one.
    fn next_branch(&mut self, ctx: &Context, pc: &mut usize, ptr: usize) -> Step {
        let code = &self.program.code;
        while code[*pc] != 0 {
            let item = *pc + 1;
            let skip = match code[item] {
                op::LITERAL => !self.is_char(ptr, code[item + 1]),
                op::IN => self.one(item, ptr).is_none(),
                _ => false,
            };
            if !skip {
                self.ptr = ptr;
                return Step::Call(Jump::Branch, item, ctx.toplevel);
            }
            *pc += code[*pc] as usize;
        }
        self.drop_marks(ctx);
        Step::Return(false)
    }

    /// The loop of `REPEAT_ONE`: try the tail at `ptr`, or before.
    #[inline(always)]
    fn next_repeat_one(&mut self, ctx: &Context, pc: usize, ptr: &mut usize) -> Step {
        let code = &self.program.code;
        let min_ptr = ctx.rep;
        let tail = pc + code[pc] as usize;
        let found = match code[tail] {
            op::LITERAL if code[tail + 1] < 128 => {
                let end = self.text.len().min(*ptr + 1);
                memrchr(code[tail + 1] as u8, &self.text[min_ptr..end]).map(|i| min_ptr + i)
            }
            op::LITERAL | op::AT => loop {
                // Shortcut for AT: the C code only does this for LITERAL.
                if match code[tail] {
                    op::LITERAL => self.is_char(*ptr, code[tail + 1]),
                    _ => self.at(*ptr, code[tail + 1]),
                } {
                    break Some(*ptr);
                }
                if *ptr == min_ptr {
                    break None;
                }
                *ptr = E::before(self.text, *ptr);
            },
            _ => Some(*ptr),
        };
        match found {
            Some(found) => {
                *ptr = found;
                self.ptr = found;
                Step::Call(Jump::RepeatOne, tail, ctx.toplevel)
            }
            None => {
                self.drop_marks(ctx);
                Step::Return(false)
            }
        }
    }

    /// The loop of `MIN_REPEAT_ONE`: try the tail at `ptr`, or after.
    #[inline(always)]
    fn next_min_repeat_one(&mut self, ctx: &mut Context, pc: usize, ptr: &mut usize) -> Step {
        let code = &self.program.code;
        let max = code[pc + 2];
        let tail = pc + code[pc] as usize;
        while max == UNLIMITED || ctx.count <= max as usize {
            // Shortcut: skip positions where a literal does not match.
            if code[tail] == op::LITERAL && !self.is_char(*ptr, code[tail + 1]) {
                let literal = code[tail + 1];
                if max == UNLIMITED && code[pc + 3] == op::ANY && literal < 128 {
                    let rest = &self.text[*ptr..];
                    match memchr2(literal as u8, b'\n', rest) {
                        Some(found) if rest[found] == literal as u8 => *ptr += found,
                        _ => break,
                    }
                } else {
                    match self.one(pc + 3, *ptr) {
                        Some(next) => *ptr = next,
                        None => break,
                    }
                    ctx.count += 1;
                    continue;
                }
            }
            self.ptr = *ptr;
            return Step::Call(Jump::MinRepeatOne, tail, ctx.toplevel);
        }
        self.drop_marks(ctx);
        Step::Return(false)
    }

    /// The second loop of `POSSESSIVE_REPEAT`; `ptr` is the position before
    /// the last item.
    fn next_possessive(
        &mut self,
        ctx: &mut Context,
        pc: &mut usize,
        ptr: &mut usize,
    ) -> Outcome<Step> {
        let max = self.program.code[*pc + 2];
        if (max == UNLIMITED || ctx.count < max as usize) && self.ptr != *ptr {
            ctx.lastmark = self.lastmark;
            self.mark_push(ctx.lastmark)?;
            *ptr = self.ptr;
            return Ok(Step::Call(Jump::PossRepeat2, *pc + 3, false));
        }
        self.end_possessive(ctx, pc, ptr)
    }

    fn end_possessive(&mut self, ctx: &Context, pc: &mut usize, ptr: &mut usize) -> Outcome<Step> {
        self.free_repeat(ctx.rep)?;
        *pc += self.program.code[*pc] as usize + 1;
        *ptr = self.ptr;
        Ok(Step::Go)
    }

    /// The first loop of `POSSESSIVE_REPEAT`
    fn min_possessive(
        &mut self,
        ctx: &mut Context,
        pc: &mut usize,
        ptr: &mut usize,
    ) -> Outcome<Step> {
        if ctx.count < self.program.code[*pc + 1] as usize {
            return Ok(Step::Call(Jump::PossRepeat1, *pc + 3, false));
        }
        *ptr = NONE;
        self.next_possessive(ctx, pc, ptr)
    }

    /// The text of a group for a back reference.
    fn reference(&self, group: u32) -> Option<(usize, usize)> {
        let index = group as usize * 2;
        if index as i32 >= self.lastmark {
            return None;
        }
        let span = (self.marks[index], self.marks[index + 1]);
        (span.0 != NONE && span.1 != NONE && span.1 >= span.0).then_some(span)
    }

    /// Matches the text of a group, ignoring case; returns the next position.
    fn reference_ignore(&self, group: u32, mut ptr: usize, fold: fn(u32) -> u32) -> Option<usize> {
        let (mut p, e) = self.reference(group)?;
        while p < e {
            if ptr >= self.text.len() {
                return None;
            }
            let (a, next_ptr) = E::next(self.text, ptr);
            let (b, next_p) = E::next(self.text, p);
            if fold(a) != fold(b) {
                return None;
            }
            (ptr, p) = (next_ptr, next_p);
        }
        Some(ptr)
    }

    /// The C function `match()`: run the code at `pc` from `self.ptr`.
    fn run(&mut self, mut pc: usize, toplevel: bool) -> Outcome<bool> {
        let mut ctx = Context::new(toplevel);
        let mut ptr = self.ptr;
        loop {
            let mut step = self.dispatch(&mut ctx, &mut pc, &mut ptr)?;
            loop {
                match step {
                    Step::Go => break,
                    Step::Call(jump, next, toplevel) => {
                        ctx.pc = pc;
                        ctx.ptr = ptr;
                        ctx.jump = jump;
                        push(&mut self.contexts, ctx)?;
                        ctx = Context::new(toplevel);
                        pc = next;
                        ptr = self.ptr;
                        break;
                    }
                    Step::Return(matched) => {
                        match self.contexts.pop() {
                            Some(caller) => ctx = caller,
                            None => return Ok(matched),
                        }
                        pc = ctx.pc;
                        ptr = ctx.ptr;
                        step = self.resume(matched, &mut ctx, &mut pc, &mut ptr)?;
                    }
                }
            }
        }
    }

    /// Runs opcodes until there is something to do for `run()`.
    #[inline(always)]
    fn dispatch(&mut self, ctx: &mut Context, pc: &mut usize, ptr: &mut usize) -> Outcome<Step> {
        const FAIL: Outcome<Step> = Ok(Step::Return(false));
        let program = self.program;
        let code = &program.code[..];
        loop {
            let opcode = code[*pc];
            *pc += 1;
            match opcode {
                op::MARK => {
                    let i = code[*pc] as i32;
                    if i > self.lastmark {
                        // The skipped marks have not been encountered.
                        self.marks[(self.lastmark + 1) as usize..i as usize].fill(NONE);
                        self.lastmark = i;
                    }
                    self.marks[i as usize] = *ptr;
                    *pc += 1;
                }
                op::LITERAL => {
                    if *ptr >= self.text.len() {
                        return FAIL;
                    }
                    let (c, next) = E::next(self.text, *ptr);
                    if c != code[*pc] {
                        return FAIL;
                    }
                    *ptr = next;
                    *pc += 1;
                }
                op::SUCCESS => {
                    if self.is_stuck(ctx, *ptr) {
                        return FAIL;
                    }
                    self.ptr = *ptr;
                    return Ok(Step::Return(true));
                }
                op::AT => {
                    if !self.at(*ptr, code[*pc]) {
                        return FAIL;
                    }
                    *pc += 1;
                }
                op::ANY | op::ANY_ALL => match self.one(*pc - 1, *ptr) {
                    Some(next) => *ptr = next,
                    None => return FAIL,
                },
                op::NOT_LITERAL
                | op::LITERAL_IGNORE
                | op::NOT_LITERAL_IGNORE
                | op::LITERAL_UNI_IGNORE
                | op::NOT_LITERAL_UNI_IGNORE
                | op::LITERAL_LOC_IGNORE
                | op::NOT_LITERAL_LOC_IGNORE
                | op::CATEGORY => match self.one(*pc - 1, *ptr) {
                    Some(next) => {
                        *ptr = next;
                        *pc += 1;
                    }
                    None => return FAIL,
                },
                op::IN | op::IN_IGNORE | op::IN_UNI_IGNORE | op::IN_LOC_IGNORE => {
                    match self.one(*pc - 1, *ptr) {
                        Some(next) => {
                            *ptr = next;
                            *pc += code[*pc] as usize;
                        }
                        None => return FAIL,
                    }
                }
                op::JUMP | op::INFO => *pc += code[*pc] as usize,
                op::BRANCH => {
                    self.save_marks(ctx)?;
                    return Ok(self.next_branch(ctx, pc, *ptr));
                }
                op::REPEAT_ONE | op::POSSESSIVE_REPEAT_ONE => {
                    let (min, max) = (code[*pc + 1], code[*pc + 2]);
                    let Some(min_ptr) = self.exactly(*pc + 3, *ptr, min) else {
                        return FAIL;
                    };
                    let rest = if max == UNLIMITED { max } else { max - min };
                    *ptr = self.count(*pc + 3, min_ptr, rest);
                    let tail = *pc + code[*pc] as usize;
                    if code[tail] == op::SUCCESS {
                        // tail is empty.  we're finished
                        // Shortcut: if stuck, then no item has matched, so
                        // there is no shorter match to try.
                        self.ptr = *ptr;
                        return Ok(Step::Return(!self.is_stuck(ctx, *ptr)));
                    }
                    if opcode == op::POSSESSIVE_REPEAT_ONE {
                        *pc = tail;
                        continue;
                    }
                    ctx.rep = min_ptr;
                    self.save_marks(ctx)?;
                    return Ok(self.next_repeat_one(ctx, *pc, ptr));
                }
                op::MIN_REPEAT_ONE => {
                    let min = code[*pc + 1];
                    let Some(min_ptr) = self.exactly(*pc + 3, *ptr, min) else {
                        return FAIL;
                    };
                    *ptr = min_ptr;
                    ctx.count = min as usize;
                    let tail = *pc + code[*pc] as usize;
                    if code[tail] == op::SUCCESS && !self.is_stuck(ctx, *ptr) {
                        // tail is empty.  we're finished
                        self.ptr = *ptr;
                        return Ok(Step::Return(true));
                    }
                    self.save_marks(ctx)?;
                    return Ok(self.next_min_repeat_one(ctx, *pc, ptr));
                }
                op::REPEAT => {
                    // All the hard work is done by the UNTIL operator.
                    ctx.rep = self.new_repeat(*pc)?;
                    self.ptr = *ptr;
                    let until = *pc + code[*pc] as usize;
                    return Ok(Step::Call(Jump::Repeat, until, ctx.toplevel));
                }
                op::MAX_UNTIL => {
                    if self.repeat == NONE {
                        return Err(MatchError::Internal);
                    }
                    ctx.rep = self.repeat;
                    self.ptr = *ptr;
                    let Repeat { count, pattern, last_ptr, .. } = self.repeats[ctx.rep];
                    ctx.count = count.wrapping_add(1);
                    if ctx.count < code[pattern + 1] as usize {
                        // not enough matches
                        self.repeats[ctx.rep].count = ctx.count;
                        return Ok(Step::Call(Jump::MaxUntil1, pattern + 3, ctx.toplevel));
                    }
                    let max = code[pattern + 2];
                    if (max == UNLIMITED || ctx.count < max as usize) && *ptr != last_ptr {
                        // we may have enough matches, but if we can match
                        // another item, do so
                        self.repeats[ctx.rep].count = ctx.count;
                        ctx.lastmark = self.lastmark;
                        self.mark_push(ctx.lastmark)?;
                        // zero-width match protection
                        push(&mut self.data, last_ptr)?;
                        self.repeats[ctx.rep].last_ptr = *ptr;
                        return Ok(Step::Call(Jump::MaxUntil2, pattern + 3, ctx.toplevel));
                    }
                    // Cannot match more repeated items here.  Make sure the
                    // tail matches.
                    self.repeat = self.repeats[ctx.rep].prev;
                    return Ok(Step::Call(Jump::MaxUntil3, *pc, ctx.toplevel));
                }
                op::MIN_UNTIL => {
                    if self.repeat == NONE {
                        return Err(MatchError::Internal);
                    }
                    ctx.rep = self.repeat;
                    self.ptr = *ptr;
                    let Repeat { count, pattern, prev, .. } = self.repeats[ctx.rep];
                    ctx.count = count.wrapping_add(1);
                    if ctx.count < code[pattern + 1] as usize {
                        // not enough matches
                        self.repeats[ctx.rep].count = ctx.count;
                        return Ok(Step::Call(Jump::MinUntil1, pattern + 3, ctx.toplevel));
                    }
                    // see if the tail matches
                    self.repeat = prev;
                    self.save_marks(ctx)?;
                    return Ok(Step::Call(Jump::MinUntil2, *pc, ctx.toplevel));
                }
                op::POSSESSIVE_REPEAT => {
                    self.ptr = *ptr;
                    ctx.rep = self.new_repeat(NONE)?;
                    ctx.count = 0;
                    match self.min_possessive(ctx, pc, ptr)? {
                        Step::Go => {}
                        step => return Ok(step),
                    }
                }
                op::ATOMIC_GROUP => {
                    self.ptr = *ptr;
                    return Ok(Step::Call(Jump::AtomicGroup, *pc + 1, false));
                }
                op::GROUPREF => {
                    let Some((start, end)) = self.reference(code[*pc]) else {
                        return FAIL;
                    };
                    if !self.text[*ptr..].starts_with(&self.text[start..end]) {
                        return FAIL;
                    }
                    *ptr += end - start;
                    *pc += 1;
                }
                op::GROUPREF_IGNORE | op::GROUPREF_UNI_IGNORE | op::GROUPREF_LOC_IGNORE => {
                    let fold = match opcode {
                        op::GROUPREF_IGNORE => lower_ascii,
                        op::GROUPREF_UNI_IGNORE => unicode::to_lower,
                        _ => lower_locale,
                    };
                    let Some(next) = self.reference_ignore(code[*pc], *ptr, fold) else {
                        return FAIL;
                    };
                    *ptr = next;
                    *pc += 1;
                }
                op::GROUPREF_EXISTS => {
                    *pc += match self.reference(code[*pc]) {
                        Some(_) => 2,
                        None => code[*pc + 1] as usize,
                    }
                }
                op::ASSERT => {
                    let Some(back) = E::back(self.text, *ptr, code[*pc + 1] as usize) else {
                        return FAIL;
                    };
                    self.ptr = back;
                    return Ok(Step::Call(Jump::Assert, *pc + 2, false));
                }
                op::ASSERT_NOT => match E::back(self.text, *ptr, code[*pc + 1] as usize) {
                    Some(back) => {
                        self.ptr = back;
                        self.save_marks(ctx)?;
                        return Ok(Step::Call(Jump::AssertNot, *pc + 2, false));
                    }
                    None => *pc += code[*pc] as usize,
                },
                op::FAILURE => return FAIL,
                _ => return Err(MatchError::Internal),
            }
        }
    }

    /// Continues a context after the match that it has started.
    #[inline(always)]
    fn resume(
        &mut self,
        matched: bool,
        ctx: &mut Context,
        pc: &mut usize,
        ptr: &mut usize,
    ) -> Outcome<Step> {
        const FAIL: Outcome<Step> = Ok(Step::Return(false));
        const SUCCEED: Outcome<Step> = Ok(Step::Return(true));
        let code = &self.program.code[..];
        match ctx.jump {
            Jump::Branch => {
                if matched {
                    self.drop_marks(ctx);
                    return SUCCEED;
                }
                self.restore_marks(ctx);
                *pc += code[*pc] as usize;
                Ok(self.next_branch(ctx, pc, *ptr))
            }
            Jump::RepeatOne => {
                if matched {
                    self.drop_marks(ctx);
                    return SUCCEED;
                }
                self.restore_marks(ctx);
                if *ptr == ctx.rep {
                    self.drop_marks(ctx);
                    return FAIL;
                }
                *ptr = E::before(self.text, *ptr);
                Ok(self.next_repeat_one(ctx, *pc, ptr))
            }
            Jump::MinRepeatOne => {
                if matched {
                    self.drop_marks(ctx);
                    return SUCCEED;
                }
                self.restore_marks(ctx);
                self.ptr = *ptr;
                let Some(next) = self.one(*pc + 3, *ptr) else {
                    self.drop_marks(ctx);
                    return FAIL;
                };
                *ptr = next;
                ctx.count += 1;
                Ok(self.next_min_repeat_one(ctx, *pc, ptr))
            }
            Jump::Repeat => {
                self.free_repeat(ctx.rep)?;
                Ok(Step::Return(matched))
            }
            Jump::MaxUntil1 | Jump::MinUntil1 => {
                if matched {
                    return SUCCEED;
                }
                self.repeats[ctx.rep].count = ctx.count.wrapping_sub(1);
                self.ptr = *ptr;
                FAIL
            }
            Jump::MaxUntil2 => {
                self.repeats[ctx.rep].last_ptr = self.data.pop().unwrap_or(NONE);
                if matched {
                    self.mark_pop_discard(ctx.lastmark);
                    return SUCCEED;
                }
                self.mark_pop(ctx.lastmark);
                self.lastmark = ctx.lastmark;
                let repeat = &mut self.repeats[ctx.rep];
                repeat.count = ctx.count.wrapping_sub(1);
                self.repeat = repeat.prev;
                self.ptr = *ptr;
                Ok(Step::Call(Jump::MaxUntil3, *pc, ctx.toplevel))
            }
            Jump::MaxUntil3 => {
                self.repeat = ctx.rep;
                if matched {
                    return SUCCEED;
                }
                self.ptr = *ptr;
                FAIL
            }
            Jump::MinUntil2 => {
                // These depend on the repeat of the tail.
                if matched {
                    self.drop_marks(ctx);
                    self.repeat = ctx.rep;
                    return SUCCEED;
                }
                self.restore_marks(ctx);
                self.drop_marks(ctx);
                self.repeat = ctx.rep;
                self.ptr = *ptr;

                let Repeat { pattern, last_ptr, .. } = self.repeats[ctx.rep];
                let max = code[pattern + 2];
                if max != UNLIMITED && ctx.count >= max as usize || *ptr == last_ptr {
                    return FAIL;
                }
                self.repeats[ctx.rep].count = ctx.count;
                // zero-width match protection
                push(&mut self.data, last_ptr)?;
                self.repeats[ctx.rep].last_ptr = *ptr;
                Ok(Step::Call(Jump::MinUntil3, pattern + 3, ctx.toplevel))
            }
            Jump::MinUntil3 => {
                self.repeats[ctx.rep].last_ptr = self.data.pop().unwrap_or(NONE);
                if matched {
                    return SUCCEED;
                }
                self.repeats[ctx.rep].count = ctx.count.wrapping_sub(1);
                self.ptr = *ptr;
                FAIL
            }
            Jump::PossRepeat1 => {
                if !matched {
                    self.ptr = *ptr;
                    self.free_repeat(ctx.rep)?;
                    return FAIL;
                }
                ctx.count += 1;
                self.min_possessive(ctx, pc, ptr)
            }
            Jump::PossRepeat2 => {
                if matched {
                    self.mark_pop_discard(ctx.lastmark);
                    ctx.count += 1;
                    return self.next_possessive(ctx, pc, ptr);
                }
                self.mark_pop(ctx.lastmark);
                self.lastmark = ctx.lastmark;
                self.ptr = *ptr;
                self.end_possessive(ctx, pc, ptr)
            }
            Jump::AtomicGroup => {
                if !matched {
                    self.ptr = *ptr;
                    return FAIL;
                }
                *pc += code[*pc] as usize;
                *ptr = self.ptr;
                Ok(Step::Go)
            }
            Jump::Assert => {
                if !matched {
                    return FAIL;
                }
                *pc += code[*pc] as usize;
                Ok(Step::Go)
            }
            Jump::AssertNot => {
                if matched {
                    self.drop_marks(ctx);
                    return FAIL;
                }
                self.restore_marks(ctx);
                self.drop_marks(ctx);
                *pc += code[*pc] as usize;
                Ok(Step::Go)
            }
        }
    }
}
