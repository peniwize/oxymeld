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

//! Port of `re/_compiler.py`: syntax tree to SRE opcodes.
//!
//! The generated code is word for word the one that Python generates; the
//! differential tests compare them.

use crate::parser::{
    Category, Error, ErrorKind, Flags, Node, Parsed, RepeatKind, Seq, SetItem, MAXREPEAT,
};
use crate::unicode;

/// Opcodes, numbered as in `_constants.OPCODES`.
pub mod op {
    pub const FAILURE: u32 = 0;
    pub const SUCCESS: u32 = 1;
    pub const ANY: u32 = 2;
    pub const ANY_ALL: u32 = 3;
    pub const ASSERT: u32 = 4;
    pub const ASSERT_NOT: u32 = 5;
    pub const AT: u32 = 6;
    pub const BRANCH: u32 = 7;
    pub const CATEGORY: u32 = 8;
    pub const CHARSET: u32 = 9;
    pub const BIGCHARSET: u32 = 10;
    pub const GROUPREF: u32 = 11;
    pub const GROUPREF_EXISTS: u32 = 12;
    pub const IN: u32 = 13;
    pub const INFO: u32 = 14;
    pub const JUMP: u32 = 15;
    pub const LITERAL: u32 = 16;
    pub const MARK: u32 = 17;
    pub const MAX_UNTIL: u32 = 18;
    pub const MIN_UNTIL: u32 = 19;
    pub const NOT_LITERAL: u32 = 20;
    pub const NEGATE: u32 = 21;
    pub const RANGE: u32 = 22;
    pub const REPEAT: u32 = 23;
    pub const REPEAT_ONE: u32 = 24;
    pub const MIN_REPEAT_ONE: u32 = 26;
    pub const ATOMIC_GROUP: u32 = 27;
    pub const POSSESSIVE_REPEAT: u32 = 28;
    pub const POSSESSIVE_REPEAT_ONE: u32 = 29;
    pub const GROUPREF_IGNORE: u32 = 30;
    pub const IN_IGNORE: u32 = 31;
    pub const LITERAL_IGNORE: u32 = 32;
    pub const NOT_LITERAL_IGNORE: u32 = 33;
    pub const GROUPREF_LOC_IGNORE: u32 = 34;
    pub const IN_LOC_IGNORE: u32 = 35;
    pub const LITERAL_LOC_IGNORE: u32 = 36;
    pub const NOT_LITERAL_LOC_IGNORE: u32 = 37;
    pub const GROUPREF_UNI_IGNORE: u32 = 38;
    pub const IN_UNI_IGNORE: u32 = 39;
    pub const LITERAL_UNI_IGNORE: u32 = 40;
    pub const NOT_LITERAL_UNI_IGNORE: u32 = 41;
    pub const RANGE_UNI_IGNORE: u32 = 42;
}

/// Position codes, numbered as in `_constants.ATCODES`.
pub mod at {
    pub const BEGINNING: u32 = 0;
    pub const BEGINNING_LINE: u32 = 1;
    pub const BEGINNING_STRING: u32 = 2;
    pub const BOUNDARY: u32 = 3;
    pub const NON_BOUNDARY: u32 = 4;
    pub const END: u32 = 5;
    pub const END_LINE: u32 = 6;
    pub const END_STRING: u32 = 7;
    pub const LOC_BOUNDARY: u32 = 8;
    pub const LOC_NON_BOUNDARY: u32 = 9;
    pub const UNI_BOUNDARY: u32 = 10;
    pub const UNI_NON_BOUNDARY: u32 = 11;
}

/// Category codes, numbered as in `_constants.CHCODES`.  Each is followed by
/// the code of its complement.
pub mod ch {
    pub const DIGIT: u32 = 0;
    pub const SPACE: u32 = 2;
    pub const WORD: u32 = 4;
    pub const LOC_WORD: u32 = 8;
    pub const LOC_NOT_WORD: u32 = 9;
    pub const UNI_DIGIT: u32 = 10;
    pub const UNI_SPACE: u32 = 12;
    pub const UNI_WORD: u32 = 14;
}

pub const INFO_PREFIX: u32 = 1;
pub const INFO_LITERAL: u32 = 2;
pub const INFO_CHARSET: u32 = 4;

const MAXCODE: u32 = u32::MAX;

type Result<T> = std::result::Result<T, Error>;
type GroupWidths = [Option<(u128, u128)>];

fn error(message: &str) -> Error {
    Error::other(ErrorKind::Pattern, message)
}

/// How characters are compared when ignoring case.
#[derive(Clone, Copy, PartialEq)]
enum CaseFold {
    /// Case matters, or it is left to the locale functions.
    None,
    Ascii,
    Unicode,
}

impl CaseFold {
    /// For the compiler: LOCALE is handled when matching.
    fn new(flags: Flags) -> CaseFold {
        if flags.contains(Flags::LOCALE) {
            CaseFold::None
        } else {
            CaseFold::of_prefix(flags)
        }
    }

    /// `_get_iscased()`
    fn of_prefix(flags: Flags) -> CaseFold {
        if !flags.contains(Flags::IGNORECASE) {
            CaseFold::None
        } else if flags.contains(Flags::UNICODE) {
            CaseFold::Unicode
        } else {
            CaseFold::Ascii
        }
    }

    fn is_cased(self, c: u32) -> bool {
        match self {
            CaseFold::None => false,
            CaseFold::Ascii => char::from_u32(c).is_some_and(|c| c.is_ascii_alphabetic()),
            CaseFold::Unicode => unicode::is_cased(c),
        }
    }

    fn lower(self, c: u32) -> u32 {
        match self {
            CaseFold::None => c,
            CaseFold::Ascii => lower_ascii(c),
            CaseFold::Unicode => unicode::to_lower(c),
        }
    }

    fn extra(self, c: u32) -> &'static [u32] {
        match self {
            CaseFold::Unicode => unicode::extra_cases(c).unwrap_or(&[]),
            _ => &[],
        }
    }
}

pub fn lower_ascii(c: u32) -> u32 {
    match u8::try_from(c) {
        Ok(b) => b.to_ascii_lowercase() as u32,
        Err(_) => c,
    }
}

fn is_locale_ignore(flags: Flags) -> bool {
    flags.contains(Flags::IGNORECASE | Flags::LOCALE)
}

/// `_code()`
pub fn compile(parsed: &Parsed, flags: Flags) -> Result<Vec<u32>> {
    let flags = parsed.flags | flags;
    let mut compiler = Compiler { code: Vec::new(), widths: &parsed.group_widths };
    compiler.info(&parsed.seq, flags);
    compiler.seq(&parsed.seq, flags)?;
    compiler.code.push(op::SUCCESS);
    Ok(compiler.code)
}

struct Compiler<'a> {
    code: Vec<u32>,
    widths: &'a GroupWidths,
}

impl Compiler<'_> {
    fn emit(&mut self, words: &[u32]) {
        self.code.extend_from_slice(words);
    }

    /// Emits a placeholder for the distance to a later position.
    fn begin_skip(&mut self) -> usize {
        self.code.push(0);
        self.code.len() - 1
    }

    fn end_skip(&mut self, skip: usize) {
        self.code[skip] = (self.code.len() - skip) as u32;
    }

    fn seq(&mut self, seq: &Seq, flags: Flags) -> Result<()> {
        for node in &seq.items {
            self.node(node, flags)?;
        }
        Ok(())
    }

    fn node(&mut self, node: &Node, flags: Flags) -> Result<()> {
        let ignore_case = flags.contains(Flags::IGNORECASE);
        let locale = flags.contains(Flags::LOCALE);
        let unicode = flags.contains(Flags::UNICODE);
        match node {
            Node::Literal(c) => self.literal(*c, false, flags),
            Node::NotLiteral(c) => self.literal(*c, true, flags),
            Node::In(set) => {
                let fold = CaseFold::new(flags);
                let (set, has_cased) = optimize_charset(set, fold);
                if set.is_empty() {
                    self.emit(&[op::FAILURE]);
                } else if set == [SetCode::Negate] {
                    self.emit(&[op::ANY_ALL]);
                } else {
                    self.emit(&[if ignore_case && locale {
                        op::IN_LOC_IGNORE
                    } else if !has_cased {
                        op::IN
                    } else if fold == CaseFold::Ascii {
                        op::IN_IGNORE
                    } else {
                        op::IN_UNI_IGNORE
                    }]);
                    let skip = self.begin_skip();
                    self.charset(&set, flags);
                    self.end_skip(skip);
                }
            }
            Node::Any => {
                self.emit(&[if flags.contains(Flags::DOTALL) { op::ANY_ALL } else { op::ANY }])
            }
            Node::Repeat { kind, min, max, body } => {
                let simple = is_simple(body);
                self.emit(&[match (kind, simple) {
                    (RepeatKind::Max, true) => op::REPEAT_ONE,
                    (RepeatKind::Min, true) => op::MIN_REPEAT_ONE,
                    (RepeatKind::Possessive, true) => op::POSSESSIVE_REPEAT_ONE,
                    (RepeatKind::Possessive, false) => op::POSSESSIVE_REPEAT,
                    (_, false) => op::REPEAT,
                }]);
                let skip = self.begin_skip();
                self.emit(&[*min, *max]);
                self.seq(body, flags)?;
                if simple {
                    self.emit(&[op::SUCCESS]);
                    self.end_skip(skip);
                } else {
                    self.end_skip(skip);
                    self.emit(&[match kind {
                        RepeatKind::Max => op::MAX_UNTIL,
                        RepeatKind::Min => op::MIN_UNTIL,
                        RepeatKind::Possessive => op::SUCCESS,
                    }]);
                }
            }
            Node::Group { group, add, del, body } => {
                if let Some(group) = group {
                    self.emit(&[op::MARK, (group - 1) * 2]);
                }
                self.seq(body, flags.combine(*add, *del))?;
                if let Some(group) = group {
                    self.emit(&[op::MARK, (group - 1) * 2 + 1]);
                }
            }
            Node::Atomic(body) => {
                self.emit(&[op::ATOMIC_GROUP]);
                let skip = self.begin_skip();
                self.seq(body, flags)?;
                self.emit(&[op::SUCCESS]);
                self.end_skip(skip);
            }
            Node::Failure => self.emit(&[op::FAILURE]),
            Node::Assert { behind, negate, body } => {
                self.emit(&[if *negate { op::ASSERT_NOT } else { op::ASSERT }]);
                let skip = self.begin_skip();
                let back = if *behind {
                    let (lo, hi) = body.width(self.widths);
                    let back = u32::try_from(lo).map_err(|_| error("looks too much behind"))?;
                    if lo != hi {
                        return Err(error("look-behind requires fixed-width pattern"));
                    }
                    back
                } else {
                    0
                };
                self.emit(&[back]);
                self.seq(body, flags)?;
                self.emit(&[op::SUCCESS]);
                self.end_skip(skip);
            }
            Node::At(position) => {
                let position = match *position as u32 {
                    at::BEGINNING if flags.contains(Flags::MULTILINE) => at::BEGINNING_LINE,
                    at::END if flags.contains(Flags::MULTILINE) => at::END_LINE,
                    at::BOUNDARY if locale => at::LOC_BOUNDARY,
                    at::BOUNDARY if unicode => at::UNI_BOUNDARY,
                    at::NON_BOUNDARY if locale => at::LOC_NON_BOUNDARY,
                    at::NON_BOUNDARY if unicode => at::UNI_NON_BOUNDARY,
                    position => position,
                };
                self.emit(&[op::AT, position]);
            }
            Node::Branch(items) => {
                self.emit(&[op::BRANCH]);
                let mut tails = Vec::with_capacity(items.len());
                for item in items {
                    let skip = self.begin_skip();
                    self.seq(item, flags)?;
                    self.emit(&[op::JUMP]);
                    tails.push(self.begin_skip());
                    self.end_skip(skip);
                }
                self.emit(&[op::FAILURE]); // end of branch
                for tail in tails {
                    self.end_skip(tail);
                }
            }
            Node::GroupRef(group) => self.emit(&[
                if !ignore_case {
                    op::GROUPREF
                } else if locale {
                    op::GROUPREF_LOC_IGNORE
                } else if unicode {
                    op::GROUPREF_UNI_IGNORE
                } else {
                    op::GROUPREF_IGNORE
                },
                group - 1,
            ]),
            Node::GroupRefExists { group, yes, no } => {
                self.emit(&[op::GROUPREF_EXISTS, group - 1]);
                let skip_yes = self.begin_skip();
                self.seq(yes, flags)?;
                match no {
                    Some(no) if !no.items.is_empty() => {
                        self.emit(&[op::JUMP]);
                        let skip_no = self.begin_skip();
                        self.end_skip(skip_yes);
                        self.code[skip_yes] += 1;
                        self.seq(no, flags)?;
                        self.end_skip(skip_no);
                    }
                    _ => {
                        self.end_skip(skip_yes);
                        self.code[skip_yes] += 1;
                    }
                }
            }
        }
        Ok(())
    }

    fn literal(&mut self, c: u32, negate: bool, flags: Flags) {
        let choose = |literal, not_literal| if negate { not_literal } else { literal };
        let fold = CaseFold::new(flags);
        if is_locale_ignore(flags) {
            let code = choose(op::LITERAL_LOC_IGNORE, op::NOT_LITERAL_LOC_IGNORE);
            self.emit(&[code, c]);
        } else if !fold.is_cased(c) {
            self.emit(&[choose(op::LITERAL, op::NOT_LITERAL), c]);
        } else {
            let lower = fold.lower(c);
            let extra = fold.extra(lower);
            if fold == CaseFold::Ascii {
                let code = choose(op::LITERAL_IGNORE, op::NOT_LITERAL_IGNORE);
                self.emit(&[code, lower]);
            } else if extra.is_empty() {
                let code = choose(op::LITERAL_UNI_IGNORE, op::NOT_LITERAL_UNI_IGNORE);
                self.emit(&[code, lower]);
            } else {
                self.emit(&[op::IN_UNI_IGNORE]);
                let skip = self.begin_skip();
                if negate {
                    self.emit(&[op::NEGATE]);
                }
                self.emit(&[op::LITERAL, lower]);
                for &c in extra {
                    self.emit(&[op::LITERAL, c]);
                }
                self.emit(&[op::FAILURE]);
                self.end_skip(skip);
            }
        }
    }

    /// `_compile_charset()`
    fn charset(&mut self, set: &[SetCode], flags: Flags) {
        for item in set {
            match item {
                SetCode::Negate => self.emit(&[op::NEGATE]),
                SetCode::Literal(c) => self.emit(&[op::LITERAL, *c]),
                SetCode::Range(lo, hi) => self.emit(&[op::RANGE, *lo, *hi]),
                SetCode::RangeUniIgnore(lo, hi) => self.emit(&[op::RANGE_UNI_IGNORE, *lo, *hi]),
                SetCode::Charset(data) => {
                    self.emit(&[op::CHARSET]);
                    self.emit(data);
                }
                SetCode::BigCharset(data) => {
                    self.emit(&[op::BIGCHARSET]);
                    self.emit(data);
                }
                SetCode::Category(category) => {
                    let code = *category as u32;
                    self.emit(&[
                        op::CATEGORY,
                        if flags.contains(Flags::LOCALE) {
                            match *category {
                                Category::Word => ch::LOC_WORD,
                                Category::NotWord => ch::LOC_NOT_WORD,
                                _ => code,
                            }
                        } else if flags.contains(Flags::UNICODE) {
                            code + ch::UNI_DIGIT
                        } else {
                            code
                        },
                    ]);
                }
            }
        }
        self.emit(&[op::FAILURE]);
    }

    /// `_compile_info()`
    fn info(&mut self, seq: &Seq, flags: Flags) {
        let (lo, hi) = seq.width(self.widths);
        let code = |width| u32::try_from(width).unwrap_or(MAXCODE);
        let (lo, hi) = (code(lo), code(hi));
        if lo == 0 {
            self.emit(&[op::INFO, 4, 0, lo, hi]);
            return;
        }
        let mut prefix = Prefix::default();
        let mut charset = None;
        let mut got_all = false;
        if !is_locale_ignore(flags) {
            got_all = literal_prefix(seq, flags, &mut prefix);
            if prefix.chars.is_empty() {
                charset = charset_prefix(seq, flags)
                    .filter(|set| !set.is_empty())
                    .map(|set| optimize_charset(&set, CaseFold::None).0)
                    .filter(|set| !set.is_empty() && set != &[SetCode::Negate]);
            }
        }
        self.emit(&[op::INFO]);
        let skip = self.begin_skip();
        let has_prefix = !prefix.chars.is_empty();
        self.emit(&[if has_prefix {
            if prefix.skip.is_none() && got_all {
                INFO_PREFIX | INFO_LITERAL
            } else {
                INFO_PREFIX
            }
        } else if charset.is_some() {
            INFO_CHARSET
        } else {
            0
        }]);
        self.emit(&[lo, hi]);
        if has_prefix {
            let len = prefix.chars.len();
            self.emit(&[len as u32, prefix.skip.unwrap_or(len) as u32]);
            self.emit(&prefix.chars);
            self.emit(&overlap_table(&prefix.chars));
        } else if let Some(charset) = charset {
            self.charset(&charset, flags);
        }
        self.end_skip(skip);
    }
}

/// `_generate_overlap_table()`
fn overlap_table(prefix: &[u32]) -> Vec<u32> {
    let mut table = vec![0u32; prefix.len()];
    for i in 1..prefix.len() {
        let mut index = table[i - 1] as usize;
        loop {
            if prefix[i] == prefix[index] {
                table[i] = index as u32 + 1;
                break;
            }
            if index == 0 {
                break;
            }
            index = table[index - 1] as usize;
        }
    }
    table
}

#[derive(Default)]
struct Prefix {
    chars: Vec<u32>,
    /// Number of characters before the first group.
    skip: Option<usize>,
}

/// `_get_literal_prefix()`; true if the whole pattern is in the prefix.
fn literal_prefix(seq: &Seq, flags: Flags, prefix: &mut Prefix) -> bool {
    let fold = CaseFold::of_prefix(flags);
    for node in &seq.items {
        match node {
            Node::Literal(c) if !fold.is_cased(*c) => prefix.chars.push(*c),
            Node::Group { group, add, del, body } => {
                let flags = flags.combine(*add, *del);
                if is_locale_ignore(flags) {
                    return false;
                }
                if group.is_some() && prefix.skip.is_none() {
                    prefix.skip = Some(prefix.chars.len());
                }
                if !literal_prefix(body, flags, prefix) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

/// `_get_charset_prefix()`
fn charset_prefix(mut seq: &Seq, mut flags: Flags) -> Option<Vec<SetItem>> {
    let first = loop {
        match seq.items.first()? {
            Node::Group { add, del, body, .. } => {
                seq = body;
                flags = flags.combine(*add, *del);
                if is_locale_ignore(flags) {
                    return None;
                }
            }
            node => break node,
        }
    };
    let fold = CaseFold::of_prefix(flags);
    match first {
        Node::Literal(c) => (!fold.is_cased(*c)).then(|| vec![SetItem::Literal(*c)]),
        Node::Branch(items) => items
            .iter()
            .map(|item| match item.items.first() {
                Some(Node::Literal(c)) if !fold.is_cased(*c) => Some(SetItem::Literal(*c)),
                _ => None,
            })
            .collect(),
        Node::In(set) => {
            let has_cased = fold != CaseFold::None
                && set.iter().any(|item| match *item {
                    SetItem::Literal(c) => fold.is_cased(c),
                    SetItem::Range(lo, hi) => hi > 0xffff || (lo..=hi).any(|c| fold.is_cased(c)),
                    _ => false,
                });
            (!has_cased).then(|| set.clone())
        }
        _ => None,
    }
}

/// `_simple()`: the item always matches exactly one character.
fn is_simple(seq: &Seq) -> bool {
    match &seq.items[..] {
        [Node::Group { group: None, body, .. }] => is_simple(body),
        [Node::Literal(_) | Node::NotLiteral(_) | Node::Any | Node::In(_)] => true,
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq)]
enum SetCode {
    Negate,
    Literal(u32),
    Range(u32, u32),
    RangeUniIgnore(u32, u32),
    Category(Category),
    Charset(Vec<u32>),
    BigCharset(Vec<u32>),
}

impl From<&SetItem> for SetCode {
    fn from(item: &SetItem) -> SetCode {
        match *item {
            SetItem::Negate => SetCode::Negate,
            SetItem::Literal(c) => SetCode::Literal(c),
            SetItem::Range(lo, hi) => SetCode::Range(lo, hi),
            SetItem::Category(category) => SetCode::Category(category),
        }
    }
}

fn negated(category: Category) -> Category {
    match category {
        Category::Digit => Category::NotDigit,
        Category::NotDigit => Category::Digit,
        Category::Space => Category::NotSpace,
        Category::NotSpace => Category::Space,
        Category::Word => Category::NotWord,
        Category::NotWord => Category::Word,
    }
}

/// The characters below 256, or below 65536 once a larger one was added.
struct CharMap(Vec<bool>);

impl CharMap {
    /// False if the character does not fit, after growing if possible.
    fn add(&mut self, c: u32) -> bool {
        if c >= 0x10000 {
            self.grow();
            return false;
        }
        if c as usize >= self.0.len() {
            self.grow();
        }
        self.0[c as usize] = true;
        true
    }

    fn grow(&mut self) {
        self.0.resize(0x10000, false);
    }
}

/// `_optimize_charset()`; also returns whether there are cased characters.
fn optimize_charset(set: &[SetItem], fold: CaseFold) -> (Vec<SetCode>, bool) {
    let mut out = Vec::new();
    let mut tail = Vec::new();
    let mut map = CharMap(vec![false; 256]);
    let mut has_cased = false;

    for item in set {
        match *item {
            SetItem::Negate => out.push(SetCode::Negate),
            SetItem::Category(category) => {
                if tail.contains(&SetCode::Category(negated(category))) {
                    // Optimize [\s\S] etc.
                    let all = if out.is_empty() { vec![SetCode::Negate] } else { Vec::new() };
                    return (all, false);
                }
                tail.push(SetCode::Category(category));
            }
            SetItem::Literal(c) => {
                let c = fold.lower(c);
                if map.add(c) {
                    for &extra in fold.extra(c) {
                        map.add(extra);
                    }
                } else {
                    // not in the BMP
                    tail.push(SetCode::Literal(c));
                }
                has_cased |= fold.is_cased(c);
            }
            SetItem::Range(lo, hi) => {
                // Characters outside of the BMP never have a lower case
                // variant or an extra case in the BMP or vice versa.
                for c in lo..=hi.min(0xffff) {
                    let c = fold.lower(c);
                    map.add(c);
                    for &extra in fold.extra(c) {
                        map.add(extra);
                    }
                }
                if hi < 0x10000 {
                    has_cased = has_cased || (lo..=hi).any(|c| fold.is_cased(c));
                } else {
                    map.grow();
                    if fold == CaseFold::Unicode {
                        tail.push(SetCode::RangeUniIgnore(lo, hi));
                    } else {
                        tail.push(SetCode::Range(lo, hi));
                    }
                    has_cased |= fold != CaseFold::None;
                }
            }
        }
    }

    // compress character map
    let map = map.0;
    let mut runs: Vec<(u32, u32)> = Vec::new();
    let mut start = None;
    for (i, &member) in map.iter().chain([&false]).enumerate() {
        match (start, member) {
            (None, true) => start = Some(i as u32),
            (Some(first), false) => {
                runs.push((first, i as u32 - 1));
                start = None;
                if runs.len() > 2 {
                    break;
                }
            }
            _ => {}
        }
    }
    if runs.len() <= 2 {
        // use literal/range
        out.extend(runs.iter().map(|&(first, last)| {
            if first == last {
                SetCode::Literal(first)
            } else {
                SetCode::Range(first, last)
            }
        }));
        out.append(&mut tail);
        // if the case was changed or new representation is more compact
        if has_cased || out.len() < set.len() {
            return (out, has_cased);
        }
        // else original character set is good enough
        return (set.iter().map(SetCode::from).collect(), has_cased);
    }

    if map.len() == 256 {
        out.push(SetCode::Charset(bitmap(&map)));
    } else {
        // Split into chunks of 256 characters and store each different chunk
        // once.
        let mut chunks: Vec<&[bool]> = Vec::new();
        let mut mapping = Vec::with_capacity(256);
        for chunk in map.chunks(256) {
            let index = chunks.iter().position(|c| *c == chunk).unwrap_or_else(|| {
                chunks.push(chunk);
                chunks.len() - 1
            });
            mapping.push(index as u8);
        }
        let mut data = vec![chunks.len() as u32];
        data.extend(mapping.chunks(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])));
        data.extend(chunks.iter().flat_map(|chunk| bitmap(chunk)));
        out.push(SetCode::BigCharset(data));
    }
    out.append(&mut tail);
    (out, has_cased)
}

fn bitmap(map: &[bool]) -> Vec<u32> {
    map.chunks(32)
        .map(|bits| bits.iter().rev().fold(0, |word, &bit| word << 1 | bit as u32))
        .collect()
}

/// `MAXREPEAT` as it appears in the code.
pub const UNLIMITED: u32 = MAXREPEAT;
